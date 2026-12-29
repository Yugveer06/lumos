//! Currency conversion with rates supplied by the host.

use super::{Answer, calculate, format_number, in_engine_notation, tokenize};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{PoisonError, RwLock};
use std::time::Duration;

/// Words that name a currency, matched before plain currency codes.
const NAMES: &[(&str, &str)] = &[
    ("$", "usd"),
    ("dollar", "usd"),
    ("dollars", "usd"),
    ("bucks", "usd"),
    ("€", "eur"),
    ("euro", "eur"),
    ("euros", "eur"),
    ("£", "gbp"),
    ("pound", "gbp"),
    ("pounds", "gbp"),
    ("sterling", "gbp"),
    ("₹", "inr"),
    ("rs", "inr"),
    ("rupee", "inr"),
    ("rupees", "inr"),
    ("¥", "jpy"),
    ("yen", "jpy"),
    ("yuan", "cny"),
    ("rmb", "cny"),
    ("won", "krw"),
    ("₩", "krw"),
    ("franc", "chf"),
    ("francs", "chf"),
    ("zloty", "pln"),
    ("bitcoin", "btc"),
    ("ethereum", "eth"),
];

/// Currency units per US dollar, as published by the documented rate feed.
#[derive(Debug, Deserialize)]
struct Rates {
    date: String,
    usd: HashMap<String, f64>,
}

/// Written after an amount, these are nothing but money.
const CODES: &[&str] = &[
    "aed", "aud", "brl", "btc", "cad", "chf", "cny", "czk", "dkk", "eth", "eur", "gbp", "hkd",
    "huf", "idr", "ils", "inr", "jpy", "krw", "mxn", "myr", "nok", "nzd", "php", "pkr", "pln",
    "sek", "sgd", "thb", "usd", "zar",
];

/// Filled by the host once rates are loaded or fetched.
#[derive(Default)]
pub struct ExchangeRates {
    rates: RwLock<Option<Rates>>,
    home: Option<String>,
}

impl ExchangeRates {
    /// `home` is the code of the currency that amounts in others are turned into.
    #[must_use]
    pub fn at_home(home: Option<String>) -> Self {
        Self {
            rates: RwLock::default(),
            home: home.map(|code| code.to_lowercase()),
        }
    }

    /// Replace the rates with a feed document. Returns whether it was usable.
    pub fn load(&self, feed: &str) -> bool {
        let Ok(rates) = serde_json::from_str::<Rates>(feed) else {
            return false;
        };
        if rates.usd.is_empty() {
            return false;
        }
        *self.rates.write().unwrap_or_else(PoisonError::into_inner) = Some(rates);
        true
    }
}

pub fn evaluate(query: &str, rates: &ExchangeRates, limit: Duration) -> Option<Answer> {
    let query = query.trim().trim_end_matches('=').to_lowercase();
    let home = rates.home.as_deref();
    let rates = rates.rates.read().unwrap_or_else(PoisonError::into_inner);
    let rates = rates.as_ref()?;
    let (source, target) = [" to ", " in ", " as "]
        .iter()
        .find_map(|keyword| query.rsplit_once(keyword))
        .or_else(|| Some((query.as_str(), counterpart(&query, home, rates)?)))?;

    let (target, to_rate) = rates.currency(target.trim())?;
    let source = source.trim();
    let is_named = |code| NAMES.iter().any(|(_, named)| *named == code);
    let (amount, source) = split_amount(source, rates).or_else(|| {
        // The feed lists codes such as `doc`, so `doc to pdf` could be one too.
        let code = rates.currency(source)?.0;
        (is_named(code) && is_named(target)).then_some(("1", source))
    })?;
    let (source, from_rate) = rates.currency(source)?;
    if source == target {
        return None;
    }
    let amount = in_engine_notation(&mut tokenize(amount));
    let amount: f64 = calculate(&amount, limit)?.0.parse().ok()?;

    let converted = amount / from_rate * to_rate;
    let code = target.to_uppercase();
    let decimals = match converted.abs() {
        1.0.. => 2,
        0.01.. => 4,
        _ => 6,
    };
    let value = format!("{converted:.decimals$}");
    Some(Answer {
        display: format!("{} {code}", format_number(&value)),
        value: format!("{value} {code}"),
        label: format!("Rate from {}", rates.date),
    })
}

/// What `$100` alone is turned into.
fn counterpart<'a>(query: &str, home: Option<&'a str>, rates: &Rates) -> Option<&'a str> {
    let (amount, currency) = split_amount(query, rates)?;
    let is_number = |c: char| c.is_ascii_digit() || matches!(c, '.' | ',');
    // Without a currency, a pound is a weight.
    let is_weight = matches!(currency, "pound" | "pounds");
    let (source, _) = rates.currency(currency)?;
    if !amount.trim().chars().all(is_number) || is_weight || !CODES.contains(&source) {
        return None;
    }
    let home = home.filter(|home| rates.usd.contains_key(*home));
    let choices = [home, Some("usd"), Some("eur")];
    choices.into_iter().flatten().find(|code| *code != source)
}

impl Rates {
    fn currency<'a>(&self, name: &'a str) -> Option<(&'a str, f64)> {
        let code = NAMES
            .iter()
            .find_map(|(alias, code)| (*alias == name).then_some(*code))
            .unwrap_or(name);
        let rate = *self.usd.get(code)?;
        (rate > 0.0).then_some((code, rate))
    }
}

/// Splits `$100`, `100$`, `100 usd` and `(20 + 5) euros`.
fn split_amount<'a>(text: &'a str, rates: &Rates) -> Option<(&'a str, &'a str)> {
    let first = text.chars().next()?;
    let (amount, currency) = if !first.is_ascii() && !first.is_alphanumeric() || first == '$' {
        let (symbol, amount) = text.split_at(first.len_utf8());
        (amount, symbol)
    } else {
        let end = text.rfind(|c: char| c.is_ascii_digit() || c.is_whitespace() || c == ')')?;
        text.split_at(end + text[end..].chars().next()?.len_utf8())
    };
    (!amount.is_empty() && rates.currency(currency).is_some()).then_some((amount, currency))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = r#"{"date":"2026-12-23","usd":{"usd":1,"eur":0.8,"inr":90.5,"gbp":0.75,
        "jpy":160,"btc":0.00002,"all":83,"one":100}}"#;

    fn convert(query: &str) -> Option<Answer> {
        let rates = ExchangeRates::default();
        assert!(rates.load(FEED));
        evaluate(query, &rates, Duration::from_secs(5))
    }

    #[test]
    fn converts_in_the_forms_people_type() {
        for (query, display) in [
            ("100 usd to eur", "80.00 EUR"),
            ("100 USD in INR", "9,050.00 INR"),
            ("$100 to euros", "80.00 EUR"),
            ("100$ to £", "75.00 GBP"),
            ("€40 to $", "50.00 USD"),
            ("5 usd to $", ""),
            ("(20 + 5) * 2 dollars to yen", "8,000.00 JPY"),
            ("100usd to eur", "80.00 EUR"),
            ("2,5 eur to usd", "3.12 USD"),
            ("€2,500 to usd", "3,125.00 USD"),
            ("$100 + 10% to eur", "88.00 EUR"),
            ("1 usd to btc", "0.000020 BTC"),
            ("₹905 as usd", "10.00 USD"),
            ("usd to eur", "0.8000 EUR"),
            ("$ in yen", "160.00 JPY"),
        ] {
            let got = convert(query)
                .map(|answer| answer.display)
                .unwrap_or_default();
            assert_eq!(got, display, "{query}");
        }
    }

    #[test]
    fn an_amount_alone_becomes_the_currency_of_the_user() {
        let shown = |query: &str, home: Option<&str>| {
            let rates = ExchangeRates::at_home(home.map(String::from));
            assert!(rates.load(FEED));
            evaluate(query, &rates, Duration::from_secs(5)).map(|answer| answer.display)
        };
        for (query, home, expected) in [
            ("$100", Some("INR"), "9,050.00 INR"),
            ("100 usd", Some("INR"), "9,050.00 INR"),
            ("₹905", Some("INR"), "10.00 USD"),
            ("5 euros", Some("INR"), "565.62 INR"),
            ("$100", Some("USD"), "80.00 EUR"),
            ("€40", Some("XYZ"), "50.00 USD"),
            ("€40", None, "50.00 USD"),
        ] {
            assert_eq!(shown(query, home).as_deref(), Some(expected), "{query}");
        }
        for query in ["2 all", "5 pounds", "usd", "$", "$100 / 3", "20% off €50"] {
            assert_eq!(shown(query, Some("INR")), None, "{query}");
        }
    }

    #[test]
    fn copies_without_grouping_and_shows_the_rate_date() {
        let answer = convert("100 usd to inr").unwrap();
        assert_eq!(answer.value, "9050.00 INR");
        assert_eq!(answer.label, "Rate from 2026-12-23");
    }

    #[test]
    fn ignores_words_that_happen_to_be_currency_codes() {
        for query in [
            "all in one",
            "2 all",
            "all to usd",
            "5 pounds to kg",
            "docs to pdf",
            "10 km to mi",
        ] {
            assert_eq!(convert(query), None, "{query}");
        }
    }

    #[test]
    fn needs_rates_and_rejects_a_broken_feed() {
        let rates = ExchangeRates::default();
        assert!(!rates.load("not json"));
        assert!(!rates.load(r#"{"date":"x","usd":{}}"#));
        assert_eq!(
            evaluate("1 usd to eur", &rates, Duration::from_secs(5)),
            None
        );
    }

    #[test]
    fn a_broken_update_keeps_the_previous_rates() {
        let rates = ExchangeRates::default();
        rates.load(FEED);
        rates.load("not json");
        assert!(evaluate("1 usd to eur", &rates, Duration::from_secs(5)).is_some());
    }
}

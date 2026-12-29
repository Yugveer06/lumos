//! `lumos.calculator` built-in plugin: evaluates root queries as you type.

mod currency;
mod date_time;
mod history;
mod phrases;

use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::plugins::builtin_manifest;
use crate::plugins::user_items::action;
use api::{
    ActionTarget, AfterAction, ApiError, ClipboardApi, Command, CommandProvider, PageAction,
    PluginManifest, Source, WidgetAction, WidgetDescriptor, WidgetLayout, WidgetProvider,
};
pub use currency::ExchangeRates;
pub use history::History;

const COPY_ACTION: &str = "copy";

/// Ordinary queries take well under 1 ms. This only cuts off input such as
/// `9^9^9`, which would otherwise freeze typing.
const TIME_LIMIT: Duration = Duration::from_millis(5);

const TRIGGER_WORDS: &[&str] = &[
    "to", "in", "as", "of", "mod", "sqrt", "cbrt", "sin", "cos", "tan", "ln", "log", "abs",
];

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("calculator/plugin.toml"))
}

pub struct CalculatorPlugin {
    history: Arc<History>,
    clipboard: Rc<dyn ClipboardApi>,
}

impl CalculatorPlugin {
    #[must_use]
    pub fn new(history: Arc<History>, clipboard: Rc<dyn ClipboardApi>) -> Self {
        Self { history, clipboard }
    }
}

impl CommandProvider for CalculatorPlugin {
    fn id(&self) -> &'static str {
        "lumos.calculator"
    }

    fn name(&self) -> &'static str {
        "Calculator"
    }

    fn view_items(
        &self,
        _command_id: &str,
        text: &str,
        _filter: usize,
        max_results: usize,
    ) -> Vec<Command> {
        self.history
            .matching(text, max_results)
            .into_iter()
            .map(|entry| Command {
                id: entry.expression.clone(),
                title: shown(&entry.value, &entry.expression),
                subtitle: entry.expression,
                source: Source::Answer,
                kind: "Answer".to_string(),
                icon: Some("calculator".to_string()),
                ..Command::default()
            })
            .collect()
    }

    fn view_actions(&self, _command_id: &str, _item_id: &str) -> Vec<PageAction> {
        vec![
            action("copy", "Copy Answer", "Enter"),
            action("copy-expression", "Copy Expression", "Ctrl Enter"),
            action("delete", "Delete Entry", "Ctrl X"),
            action("clear", "Clear History", ""),
        ]
    }

    fn run_view_action(
        &self,
        _command_id: &str,
        item_id: &str,
        action_id: &str,
    ) -> Result<AfterAction, ApiError> {
        match action_id {
            "copy" => {
                let value = self.history.value_of(item_id);
                let value = value.ok_or_else(|| ApiError::ItemNotFound(item_id.to_string()))?;
                self.clipboard.set_text(&value)?;
                Ok(AfterAction::Close)
            }
            "copy-expression" => {
                self.clipboard.set_text(item_id)?;
                Ok(AfterAction::Close)
            }
            "delete" => {
                self.history.remove(item_id)?;
                Ok(AfterAction::Reload)
            }
            "clear" => {
                self.history.clear()?;
                Ok(AfterAction::Reload)
            }
            _ => Err(ApiError::ItemNotFound(action_id.to_string())),
        }
    }
}

pub struct CalculatorWidget {
    history: Arc<History>,
    exchange_rates: Arc<ExchangeRates>,
    time_limit: Duration,
}

impl CalculatorWidget {
    #[must_use]
    pub fn new(history: Arc<History>, exchange_rates: Arc<ExchangeRates>) -> Self {
        Self {
            history,
            exchange_rates,
            time_limit: TIME_LIMIT,
        }
    }

    fn answer(&self, query: &str) -> Option<Answer> {
        let query = phrases::normalize(query);
        let conversion =
            phrases::conversion(&query).or_else(|| phrases::implied_conversion(&query));
        let expression = conversion.as_deref().unwrap_or(&query);
        currency::evaluate(expression, &self.exchange_rates, self.time_limit)
            .or_else(|| date_time::evaluate(&query, &jiff::ZonedDateTime::now()))
            .or_else(|| evaluate(expression, self.time_limit))
    }
}

impl WidgetProvider for CalculatorWidget {
    fn evaluate_sync(&self, query: &str) -> Option<WidgetDescriptor> {
        self.answer(query).map(|answer| card(query, answer))
    }

    /// Keeps what was copied; the answer can be another one by now.
    fn action_ran(&self, query: &str, action: &WidgetAction) {
        if action.id == COPY_ACTION
            && let ActionTarget::CopyToClipboard(value) = &action.target
        {
            self.history.record(history::Entry {
                expression: query.trim().to_string(),
                value: value.clone(),
            });
        }
    }
}

fn card(query: &str, answer: Answer) -> WidgetDescriptor {
    let copy = |id: &str, title: &str, text: String| WidgetAction {
        id: id.to_string(),
        title: title.to_string(),
        icon: None,
        shortcut: None,
        target: ActionTarget::CopyToClipboard(text),
    };
    let expression = query.trim().to_string();
    WidgetDescriptor {
        source_label: "Calculator".to_string(),
        primary_action: copy(COPY_ACTION, "Copy Answer", answer.value),
        actions: vec![copy(
            "copy-expression",
            "Copy Expression",
            expression.clone(),
        )],
        layout: WidgetLayout::SplitPanel {
            left_value: expression,
            left_label: "Expression".to_string(),
            right_value: answer.display,
            right_label: answer.label,
        },
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Answer {
    /// What copying yields, at full precision.
    value: String,
    display: String,
    label: String,
}

struct Deadline(Instant);

impl Deadline {
    fn after(limit: Duration) -> Self {
        Self(Instant::now() + limit)
    }
}

impl fend_core::Interrupt for Deadline {
    fn should_interrupt(&self) -> bool {
        Instant::now() >= self.0
    }
}

fn evaluate(query: &str, limit: Duration) -> Option<Answer> {
    let query = query.trim().trim_end_matches('=');
    let (query, symbol) = without_currency_symbol(query)?;
    let phrase = phrases::expression(&query);
    let mut tokens = tokenize(&phrase.text);
    if !looks_like_calculation(&tokens) {
        return None;
    }
    let expression = in_engine_notation(&mut tokens);
    let (value, approximate) = calculate(&expression, limit)?;
    let value = value.as_str();
    if value.is_empty() || value == query {
        return None;
    }
    if let Some(symbol) = symbol {
        return price(value, symbol, phrase.label);
    }
    let display = shown(value, &phrase.text);
    let label = if let Some(label) = phrase.label {
        label
    } else if approximate || display.replace(',', "") != value {
        "Approximate result"
    } else {
        "Result"
    };
    Some(Answer {
        value: value.to_string(),
        display,
        label: label.to_string(),
    })
}

fn in_engine_notation(tokens: &mut Vec<Token>) -> String {
    rewrite_everyday_notation(tokens);
    tokens.iter().map(|token| token.text.as_str()).collect()
}

/// What the engine makes of `expression`, and whether that is approximate.
fn calculate(expression: &str, limit: Duration) -> Option<(String, bool)> {
    let result = fend_core::evaluate_with_interrupt(
        expression,
        &mut fend_core::Context::new(),
        &Deadline::after(limit),
    )
    .ok()?;
    let output = result.get_main_result();
    Some(match output.strip_prefix("approx. ") {
        Some(value) => (value.to_string(), true),
        None => (output.to_string(), false),
    })
}

/// The engine has no money. Amounts in one currency still add up without
/// knowing it, but a price per price is not a price.
fn without_currency_symbol(query: &str) -> Option<(Cow<'_, str>, Option<char>)> {
    let mut symbols = query.chars().filter(|c| "$€£₹¥".contains(*c));
    let Some(symbol) = symbols.next() else {
        return Some((Cow::Borrowed(query), None));
    };
    let is_repeated = symbols.clone().next().is_some();
    if symbols.any(|other| other != symbol)
        || is_repeated && query.contains(['/', '*', '×', '÷', '^'])
    {
        return None;
    }
    Some((Cow::Owned(query.replace(symbol, "")), Some(symbol)))
}

fn price(value: &str, symbol: char, label: Option<&str>) -> Option<Answer> {
    let amount: f64 = value.parse().ok()?;
    let sign = if amount < 0.0 { "-" } else { "" };
    let amount = format!("{:.2}", amount.abs());
    Some(Answer {
        display: format!("{sign}{symbol}{}", format_number(&amount)),
        value: format!("{sign}{symbol}{amount}"),
        label: label.unwrap_or("Result").to_string(),
    })
}

fn shown(value: &str, expression: &str) -> String {
    let target = expression.split_whitespace().next_back().unwrap_or("");
    if ["binary", "octal", "hex", "hexadecimal"].contains(&target) {
        return value.to_string();
    }
    readable(value, is_conversion(expression)).replace(" / ", "/")
}

fn is_conversion(expression: &str) -> bool {
    expression
        .split_whitespace()
        .any(|word| ["to", "in", "as"].contains(&word))
}

/// Shortens a leading decimal number and groups its thousands.
fn readable(value: &str, is_conversion: bool) -> String {
    let end = value
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(end);
    // Anything else directly after the digits is part of a date, time or hex number.
    if number.is_empty() || !(unit.is_empty() || unit.starts_with(' ')) {
        return value.to_string();
    }
    let Ok(parsed) = number.parse::<f64>() else {
        return value.to_string();
    };
    let magnitude = parsed.abs();
    let decimals = if is_conversion && magnitude > 0.0 {
        if magnitude >= 1000.0 {
            2
        } else {
            4 - magnitude.log10().floor() as i32
        }
    } else {
        6
    };
    let decimals = usize::try_from(decimals).unwrap_or(0);
    let written = number.split_once('.').map_or(0, |(_, digits)| digits.len());
    if written <= decimals || (!is_conversion && magnitude < 0.001) {
        return format!("{}{unit}", format_number(number));
    }
    let rounded = format!("{parsed:.decimals$}");
    let rounded = rounded.trim_end_matches('0').trim_end_matches('.');
    format!("{}{unit}", format_number(rounded))
}

fn format_number(number: &str) -> String {
    let (sign, digits) = number
        .strip_prefix('-')
        .map_or(("", number), |digits| ("-", digits));
    let (whole, fraction) = digits
        .find('.')
        .map_or((digits, ""), |point| digits.split_at(point));
    let mut grouped = String::with_capacity(number.len() + whole.len() / 3);
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    format!("{sign}{grouped}{fraction}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    Number,
    Word,
    Symbol,
    Space,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Token {
    kind: TokenKind,
    text: String,
}

impl Token {
    fn symbol(text: &str) -> Self {
        Self {
            kind: TokenKind::Symbol,
            text: text.to_string(),
        }
    }

    fn is(&self, text: &str) -> bool {
        self.text == text
    }
}

fn tokenize(query: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut rest = query;
    while let Some(first) = rest.chars().next() {
        let (kind, length) = if first.is_ascii_digit() {
            (TokenKind::Number, number_length(rest))
        } else if is_word_char(first) {
            (TokenKind::Word, prefix_length(rest, is_word_char))
        } else if first.is_whitespace() {
            (TokenKind::Space, prefix_length(rest, char::is_whitespace))
        } else {
            (TokenKind::Symbol, first.len_utf8())
        };
        let (text, remainder) = rest.split_at(length);
        tokens.push(Token {
            kind,
            text: text.to_string(),
        });
        rest = remainder;
    }
    tokens
}

fn is_word_char(c: char) -> bool {
    c.is_alphabetic() || c == '°'
}

fn prefix_length(text: &str, matches: impl Fn(char) -> bool) -> usize {
    text.find(|c| !matches(c)).unwrap_or(text.len())
}

fn number_length(text: &str) -> usize {
    if ["0x", "0b", "0o"]
        .iter()
        .any(|prefix| text.starts_with(prefix))
    {
        return prefix_length(text, |c| c.is_ascii_alphanumeric());
    }
    let mantissa = prefix_length(text, |c| c.is_ascii_digit() || matches!(c, '.' | ',' | '_'));
    let Some(exponent) = text[mantissa..].strip_prefix(['e', 'E']) else {
        return mantissa;
    };
    let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
    let digit_count = prefix_length(digits, |c| c.is_ascii_digit());
    if digit_count == 0 {
        mantissa
    } else {
        text.len() - digits.len() + digit_count
    }
}

/// The card takes over the Enter key, so names, dates and bare numbers must
/// not produce one.
fn looks_like_calculation(tokens: &[Token]) -> bool {
    let has_number = tokens.iter().any(|token| token.kind == TokenKind::Number);
    let has_statement = tokens
        .iter()
        .any(|token| ["=", ";", "#", "@", "\\"].contains(&token.text.as_str()));
    let has_operation = tokens.iter().any(|token| match token.kind {
        TokenKind::Symbol => "+-*/^%×÷!(".contains(token.text.as_str()),
        TokenKind::Word => {
            is_times_letter(token)
                || TRIGGER_WORDS.contains(&token.text.to_ascii_lowercase().as_str())
        }
        TokenKind::Number | TokenKind::Space => false,
    });
    has_number
        && has_operation
        && !has_statement
        && !is_iso_date(tokens)
        && !converts_to_number(tokens)
}

/// `one to one` is no conversion.
fn converts_to_number(tokens: &[Token]) -> bool {
    let Some(last) = tokens.len().checked_sub(1) else {
        return false;
    };
    tokens[last].kind == TokenKind::Number
        && neighbor(tokens, last, -1).is_some_and(|i| is_keyword(&tokens[i]))
}

fn is_keyword(token: &Token) -> bool {
    ["to", "in", "as"].contains(&token.text.as_str())
}

fn is_iso_date(tokens: &[Token]) -> bool {
    let [year, first_dash, month, second_dash, day] = tokens else {
        return false;
    };
    year.kind == TokenKind::Number
        && year.text.len() == 4
        && first_dash.is("-")
        && second_dash.is("-")
        && month.text.len() == 2
        && day.text.len() == 2
}

fn is_times_letter(token: &Token) -> bool {
    token.is("x") || token.is("X")
}

/// The engine reads some everyday notation as something else entirely:
/// `100 + 10%` is 100.1, `100km / 2h` is 50 km·h and `gb` is a gigabit.
fn rewrite_everyday_notation(tokens: &mut Vec<Token>) {
    rewrite_decimal_commas(tokens);
    rewrite_two_word_units(tokens);
    rewrite_aliases(tokens);
    rewrite_shared_names(tokens);
    rewrite_temperatures(tokens);
    group_quantity_divisors(tokens);
    rewrite_trailing_percentage(tokens);
}

/// `2,5` is two and a half, while `2,500` keeps its thousands separator.
fn rewrite_decimal_commas(tokens: &mut [Token]) {
    for token in tokens {
        if token.kind == TokenKind::Number
            && let Some((whole, fraction)) = token.text.split_once(',')
            && fraction.len() != 3
            && !whole.is_empty()
            && !fraction.is_empty()
            && fraction.chars().all(|c| c.is_ascii_digit())
        {
            token.text = format!("{whole}.{fraction}");
        }
    }
}

fn neighbor(tokens: &[Token], index: usize, step: isize) -> Option<usize> {
    let mut index = index.checked_add_signed(step)?;
    while tokens.get(index)?.kind == TokenKind::Space {
        index = index.checked_add_signed(step)?;
    }
    Some(index)
}

fn rewrite_aliases(tokens: &mut [Token]) {
    for token in tokens {
        let alias = match token.text.as_str() {
            "x" | "X" => "*",
            "kph" | "kmh" => "km/h",
            "kms" => "km",
            "kgs" | "kilos" => "kg",
            "millilitre" | "millilitres" => "ml",
            "ton" => "tonne",
            "tons" => "tonnes",
            "mach" => "(340.29 m/s)",
            "px" => "(1/96 inch)",
            "mbps" => "Mbps",
            "gbps" => "Gbps",
            "kib" => "KiB",
            "mib" => "MiB",
            "gib" => "GiB",
            "tib" => "TiB",
            "kb" => "kB",
            "mb" => "MB",
            "gb" => "GB",
            "tb" => "TB",
            "pb" => "PB",
            _ => continue,
        };
        token.text = alias.to_string();
    }
}

fn rewrite_two_word_units(tokens: &mut Vec<Token>) {
    let mut index = 0;
    while index + 2 < tokens.len() {
        let pair = (tokens[index].text.as_str(), tokens[index + 2].text.as_str());
        let unit = match pair {
            ("sq" | "square", "ft" | "feet" | "foot") => "ft^2",
            ("sq" | "square", "m" | "meters" | "metres" | "meter" | "metre") => "m^2",
            ("sq" | "square", "km" | "kilometers" | "kilometres") => "km^2",
            ("sq" | "square", "mi" | "miles" | "mile") => "mi^2",
            ("sq" | "square", "in" | "inches" | "inch") => "inch^2",
            ("sq" | "square", "yd" | "yards" | "yard") => "yard^2",
            ("fl" | "fluid", "oz" | "ounces" | "ounce") => "floz",
            ("nautical", "miles" | "mile") => "nautical_miles",
            _ => {
                index += 1;
                continue;
            }
        };
        if tokens[index + 1].kind == TokenKind::Space {
            tokens[index].text = unit.to_string();
            tokens.drain(index + 1..=index + 2);
        }
        index += 1;
    }
}

/// `in` is also inches, `kilo` alone is a weight, and `m` after hours means minutes.
fn rewrite_shared_names(tokens: &mut [Token]) {
    for index in 0..tokens.len() {
        let previous = neighbor(tokens, index, -1);
        let follows = |matches: fn(&Token) -> bool| previous.is_some_and(|i| matches(&tokens[i]));
        let is_target = index + 1 == tokens.len() && follows(is_keyword);
        let is_amount = follows(|token| token.kind == TokenKind::Number)
            && neighbor(tokens, index, 1).is_some_and(|i| is_keyword(&tokens[i]));
        if tokens[index].is("in") && (is_target || is_amount) {
            tokens[index].text = "inches".to_string();
        } else if tokens[index].is("kilo") && (is_target || is_amount) {
            tokens[index].text = "kg".to_string();
        } else if tokens[index].is("m")
            && let Some(number) = previous
            && tokens[number].kind == TokenKind::Number
            && neighbor(tokens, number, -1).is_some_and(|i| tokens[i].is("h"))
        {
            tokens[index].text = "min".to_string();
        }
    }
}

fn temperature_unit(token: &Token) -> Option<&'static str> {
    match token.text.trim_start_matches('°') {
        "c" | "C" | "celsius" | "Celsius" => Some("°C"),
        "f" | "F" | "fahrenheit" | "Fahrenheit" => Some("°F"),
        "k" | "K" => Some("K"),
        _ => None,
    }
}

fn rewrite_temperatures(tokens: &mut [Token]) {
    let Some(target) = tokens.len().checked_sub(1) else {
        return;
    };
    let Some(keyword) = neighbor(tokens, target, -1) else {
        return;
    };
    let Some(source) = neighbor(tokens, keyword, -1) else {
        return;
    };
    if !is_keyword(&tokens[keyword]) {
        return;
    }
    if let (Some(from), Some(to)) = (
        temperature_unit(&tokens[source]),
        temperature_unit(&tokens[target]),
    ) {
        tokens[source].text = from.to_string();
        tokens[target].text = to.to_string();
    }
}

/// `100km / 2h` divides by two hours, while `1/2 cup` is half a cup.
fn group_quantity_divisors(tokens: &mut Vec<Token>) {
    let mut index = 0;
    while index < tokens.len() {
        if (tokens[index].is("/") || tokens[index].is("÷"))
            && neighbor(tokens, index, -1).is_some_and(|i| tokens[i].kind == TokenKind::Word)
            && let Some(number) = neighbor(tokens, index, 1)
            && tokens[number].kind == TokenKind::Number
            && let Some(unit) = neighbor(tokens, number, 1)
            && tokens[unit].kind == TokenKind::Word
            && !TRIGGER_WORDS.contains(&tokens[unit].text.as_str())
        {
            let is_rate = tokens.get(unit + 1).is_some_and(|token| token.is("/"))
                && tokens
                    .get(unit + 2)
                    .is_some_and(|token| token.kind == TokenKind::Word);
            let unit = if is_rate { unit + 2 } else { unit };
            tokens.insert(unit + 1, Token::symbol(")"));
            tokens.insert(number, Token::symbol("("));
        }
        index += 1;
    }
}

fn rewrite_trailing_percentage(tokens: &mut Vec<Token>) {
    let Some(percent) = tokens.len().checked_sub(1) else {
        return;
    };
    let Some(number) = neighbor(tokens, percent, -1) else {
        return;
    };
    let Some(sign) = neighbor(tokens, number, -1) else {
        return;
    };
    let applies = tokens[percent].is("%")
        && tokens[number].kind == TokenKind::Number
        && (tokens[sign].is("+") || tokens[sign].is("-"))
        && neighbor(tokens, sign, -1).is_some()
        && !tokens[..sign]
            .iter()
            .any(|token| token.is("%") || token.is("("));
    if applies {
        tokens.push(Token::symbol(")"));
        tokens.splice(sign..sign, [")", "*", "(", "1"].map(Token::symbol));
        tokens.insert(0, Token::symbol("("));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemoryStorage;

    fn value(query: &str) -> Option<String> {
        evaluate(query, Duration::from_secs(5)).map(|answer| answer.value)
    }

    #[test]
    fn evaluates_everyday_queries() {
        for (query, expected) in [
            ("2+2", "4"),
            ("  2 + 2 ", "4"),
            ("4-2=", "2"),
            ("1,000 + 1", "1001"),
            ("1e3 * 2", "2000"),
            ("20% of 50", "10"),
            ("sqrt 16", "4"),
            ("5 mod 3", "2"),
            ("10!", "3628800"),
            ("0xff to decimal", "255"),
            ("0b101 + 1", "0b110"),
            ("30km in mi", "18.6411357671 mi"),
            ("5 mm to in", "0.1968503937 inches"),
            ("100 sq ft to sq m", "9.290304 m^2"),
            ("5 fl oz to ml", "147.8676478125 ml"),
            ("5 nautical miles to km", "9.26 km"),
            ("1 ton to kg", "1000 kg"),
            ("1 mach to km/h", "1225.044 km / h"),
            ("96 px to in", "1 inch"),
            ("100 mbps to MB/s", "12.5 MB / s"),
            ("1 gib to mb", "1073.741824 MB"),
            ("2h 30m to minutes", "150 minutes"),
            ("6 m to cm", "600 cm"),
            ("60 mph to kph", "96.56064 km / h"),
            ("2 hours in minutes", "120 minutes"),
            ("5'3\" to cm", "160.02 cm"),
            ("10 km/h to mph", "6.2137119224 mph"),
            // Rewritten: the engine alone gets these wrong or rejects them.
            ("100 + 10%", "110"),
            ("100 - 10%", "90"),
            ("2 * 50 + 10%", "110"),
            ("10% + 5%", "15%"),
            ("5 x 3", "15"),
            ("5x3", "15"),
            ("(1+1) x (2+1)", "6"),
            ("0x10 + 1", "0x11"),
            ("100km / 2h", "50 km / h"),
            ("6 kg / 2 kg", "3"),
            ("1/2 cup to ml", "118.29411825 ml"),
            ("1 gb to mb", "1000 MB"),
            ("8 Mb to MB", "1 MB"),
            ("72f to c", "22.2222222222 °C"),
            ("72 °F in C", "22.2222222222 °C"),
            ("0 c to k", "273.15 K"),
            ("5 GB / 20 MB/s", "250 s"),
            ("5 ft 11 in to cm", "180.34 cm"),
            ("2,5 + 1", "3.5"),
            ("2,500 + 1", "2501"),
            ("√16 + 5²", "29"),
            ("5 plus 3 times 2", "11"),
            ("10 divided by 4", "2.5"),
            ("5 squared", "25"),
            ("2 to the power of 8", "256"),
            ("square root of 144", "12"),
            ("half of 50", "25"),
            ("20 percent of 50", "10"),
            ("20% off 50", "40"),
            ("20% Off 50", "40"),
            ("15% Tip On 80", "92"),
            ("20% VAT on 10", "12"),
            ("15% tip on 80", "92"),
            ("50 as a percentage of 200", "25%"),
            ("50 is what % of 200", "25%"),
            ("what percent of 200 is 50", "25%"),
            ("percentage change from 50 to 75", "50%"),
            ("80 to 60 % change", "-25%"),
            ("average of 10, 20 and 30", "20"),
            ("sum of 1 2 3", "6"),
            ("mile to km", "1.609344 km"),
            ("$50 + $20", "$70.00"),
            ("$100 / 3", "$33.33"),
            ("20% off €50", "€40.00"),
        ] {
            assert_eq!(value(query).as_deref(), Some(expected), "{query}");
        }
    }

    #[test]
    fn stays_silent_for_searches() {
        for query in [
            "",
            "note",
            "visual studio 2022",
            "7-zip",
            "5 in",
            "7z",
            "3d",
            "5g",
            "2022",
            "office 365",
            "2026-12-24",
            "x = 5",
            "2;3+1",
            "1.5+",
            "pi",
            "in",
            "100 usd to eur",
            "caf\u{e9} + 1",
            "$50 / $25",
            "$5 + €5",
            "docs to pdf",
            "face to face",
            "windows 10 plus",
            "times new roman",
            "sum of us",
            "20% off",
            "1 to 1",
        ] {
            assert_eq!(value(query), None, "{query}");
        }
    }

    #[test]
    fn marks_rounded_answers_as_approximate() {
        let limit = Duration::from_secs(5);
        let label = |query| evaluate(query, limit).unwrap().label;
        assert_eq!(label("1/3"), "Approximate result");
        assert_eq!(label("1/4"), "Result");
        assert_eq!(label("1000 * 1000"), "Result");
        assert_eq!(label("5 kg + 2lb"), "Approximate result");
    }

    #[test]
    fn displays_readable_numbers() {
        for (value, is_conversion, expected) in [
            ("18.6411357671 mi", true, "18.641 mi"),
            ("1.609344 km", true, "1.6093 km"),
            ("2204.6226218488 lbs", true, "2,204.62 lbs"),
            ("0.3937007874 inches", true, "0.3937 inches"),
            ("0.0000001 m", true, "0.0000001 m"),
            ("22 °C", true, "22 °C"),
            ("0 °C", true, "0 °C"),
            ("33.3333333333", false, "33.333333"),
            ("-1234567.5", false, "-1,234,567.5"),
            ("0.0000012345678", false, "0.0000012345678"),
            ("0x11", false, "0x11"),
            ("18:30", false, "18:30"),
            ("Thu, 14 Jan 2027", false, "Thu, 14 Jan 2027"),
        ] {
            assert_eq!(readable(value, is_conversion), expected, "{value}");
        }
    }

    #[test]
    fn answers_whole_questions() {
        let widget = CalculatorWidget {
            history: Arc::new(History::open(Arc::new(MemoryStorage::default()))),
            exchange_rates: Arc::default(),
            time_limit: Duration::from_secs(5),
        };
        for (query, expected) in [
            ("what is 2 + 2?", "4"),
            ("two plus two", "4"),
            ("how many feet in a mile", "5280 feet"),
            ("How many ml are there in 2 liters?", "2000 ml"),
            ("how many days in 3 weeks", "21 days"),
            ("convert 5 km into m", "5000 m"),
        ] {
            let answer = widget.answer(query).map(|answer| answer.value);
            assert_eq!(answer.as_deref(), Some(expected), "{query}");
        }
        for (query, expected) in [
            ("40km", "24.855 miles"),
            ("5 miles", "8.0467 km"),
            ("1,500 m", "4,921.26 feet"),
            ("72f", "22.222 °C"),
            ("-5c", "23 °F"),
            ("30 °C", "86 °F"),
            ("180 lbs", "81.647 kg"),
            ("5 pounds", "2.268 kg"),
            ("500g", "17.637 ounces"),
            ("two cups", "473.18 ml"),
            ("60 mph", "96.561 km/h"),
            ("100 km/h", "62.137 mph"),
            ("27\"", "68.58 cm"),
            ("5'11\"", "180.34 cm"),
            ("5 ft 11 in", "180.34 cm"),
            ("6ft", "1.8288 m"),
        ] {
            let answer = widget.answer(query).map(|answer| answer.display);
            assert_eq!(answer.as_deref(), Some(expected), "{query}");
        }
        for query in [
            "7z",
            "5g",
            "3d",
            "4k",
            "1080p",
            "5 in",
            "5c",
            "-5 km",
            "km",
            "3 cups of tea",
            "8 mile soundtrack",
            "o'reilly",
            "catch 22",
            "5'13",
            "one to one",
            "one in a million",
            "three in a row",
            "what is love",
            "how many",
            "how many roads in",
            "convert",
            "one note",
        ] {
            assert_eq!(widget.answer(query), None, "{query}");
        }
    }

    #[test]
    fn answers_every_spelling_of_a_unit() {
        let spellings = phrases::COUNTERPARTS.iter().flat_map(|(units, _)| *units);
        let unanswered: Vec<&str> = spellings
            .copied()
            .filter(|unit| {
                let conversion = phrases::implied_conversion(&format!("20 {unit}"));
                conversion.and_then(|query| value(&query)).is_none()
            })
            .collect();
        assert_eq!(unanswered, [""; 0]);
        for (query, expected) in [
            ("20 celsius to fahrenheit", "68 °F"),
            ("20 Celsius to F", "68 °F"),
            ("2 kilos to g", "2000 g"),
            ("5 lbs to kilo", "2.26796185 kg"),
            ("5 kilo meters to m", "5000 m"),
        ] {
            assert_eq!(value(query).as_deref(), Some(expected), "{query}");
        }
    }

    #[test]
    fn number_bases_are_not_grouped() {
        let answer = evaluate("255 in binary", Duration::from_secs(5)).unwrap();
        assert_eq!(answer.display, "11111111");
    }

    #[test]
    fn gives_up_on_runaway_expressions() {
        for query in ["9^9^9", "1000000!", "1/7^100000"] {
            let started = Instant::now();
            assert_eq!(evaluate(query, TIME_LIMIT), None, "{query}");
            assert!(started.elapsed() < Duration::from_millis(500), "{query}");
        }
    }

    #[test]
    fn enter_copies_the_answer() {
        let card = card(
            "100 + 10%",
            evaluate("100 + 10%", Duration::from_secs(5)).unwrap(),
        );
        assert!(matches!(
            card.primary_action.target,
            ActionTarget::CopyToClipboard(text) if text == "110"
        ));
        assert!(matches!(
            &card.actions[0].target,
            ActionTarget::CopyToClipboard(text) if text == "100 + 10%"
        ));
    }
}

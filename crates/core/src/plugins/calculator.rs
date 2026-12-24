//! `lumos.calculator` built-in plugin: evaluates root queries as you type.

use std::time::{Duration, Instant};

use crate::plugins::plugin_manifest_from_toml;
use api::{
    ActionTarget, ApiError, Command, CommandProvider, PluginManifest, WidgetAction,
    WidgetDescriptor, WidgetLayout, WidgetProvider,
};

pub const MANIFEST_TOML: &str = include_str!("calculator/plugin.toml");

/// Ordinary queries take well under 1 ms. This only cuts off input such as
/// `9^9^9`, which would otherwise freeze typing.
const TIME_LIMIT: Duration = Duration::from_millis(5);

const TRIGGER_WORDS: &[&str] = &[
    "to", "in", "as", "of", "mod", "sqrt", "cbrt", "sin", "cos", "tan", "ln", "log", "abs",
];

/// Manifest parsed from the embedded `plugin.toml` — single source of truth.
#[must_use]
pub fn manifest() -> PluginManifest {
    plugin_manifest_from_toml(MANIFEST_TOML).expect("embedded calculator/plugin.toml is invalid")
}

pub struct CalculatorPlugin;

impl CommandProvider for CalculatorPlugin {
    fn id(&self) -> &'static str {
        "lumos.calculator"
    }

    fn name(&self) -> &'static str {
        "Calculator"
    }

    fn query(&self, _text: &str, _max_results: usize) -> Vec<Command> {
        Vec::new()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        Err(ApiError::ItemNotFound(command_id.to_string()))
    }
}

pub struct CalculatorWidget;

impl WidgetProvider for CalculatorWidget {
    fn evaluate_sync(&self, query: &str) -> Option<WidgetDescriptor> {
        evaluate(query, TIME_LIMIT).map(|answer| card(query, answer))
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
    let label = if answer.approximate {
        "Approximate result"
    } else {
        "Result"
    };
    let expression = query.trim().to_string();
    WidgetDescriptor {
        source_label: "Calculator".to_string(),
        primary_action: copy("copy", "Copy Answer", answer.value.clone()),
        actions: vec![copy(
            "copy-expression",
            "Copy Expression",
            expression.clone(),
        )],
        layout: WidgetLayout::SplitPanel {
            left_value: expression,
            left_label: "Expression".to_string(),
            right_value: answer.value,
            right_label: label.to_string(),
        },
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Answer {
    value: String,
    approximate: bool,
}

struct Deadline(Instant);

impl fend_core::Interrupt for Deadline {
    fn should_interrupt(&self) -> bool {
        Instant::now() >= self.0
    }
}

fn evaluate(query: &str, limit: Duration) -> Option<Answer> {
    let query = query.trim().trim_end_matches('=');
    let mut tokens = tokenize(query);
    if !looks_like_calculation(&tokens) {
        return None;
    }
    rewrite_everyday_notation(&mut tokens);
    let expression: String = tokens.iter().map(|token| token.text.as_str()).collect();

    let result = fend_core::evaluate_with_interrupt(
        &expression,
        &mut fend_core::Context::new(),
        &Deadline(Instant::now() + limit),
    )
    .ok()?;
    let output = result.get_main_result();
    let (value, approximate) = match output.strip_prefix("approx. ") {
        Some(value) => (value, true),
        None => (output, false),
    };
    (!value.is_empty() && value != query).then(|| Answer {
        value: value.to_string(),
        approximate,
    })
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
    has_number && has_operation && !has_statement && !is_iso_date(tokens)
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
    rewrite_aliases(tokens);
    rewrite_temperatures(tokens);
    group_quantity_divisors(tokens);
    rewrite_trailing_percentage(tokens);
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

fn temperature_unit(token: &Token) -> Option<&'static str> {
    match token.text.trim_start_matches('°') {
        "c" | "C" => Some("°C"),
        "f" | "F" => Some("°F"),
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
    if !["to", "in", "as"].contains(&tokens[keyword].text.as_str()) {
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
        ] {
            assert_eq!(value(query), None, "{query}");
        }
    }

    #[test]
    fn marks_rounded_answers_as_approximate() {
        let limit = Duration::from_secs(5);
        assert!(evaluate("1/3", limit).unwrap().approximate);
        assert!(!evaluate("1/4", limit).unwrap().approximate);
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

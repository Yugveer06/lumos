//! Turns everyday wording into notation the engine understands.

const QUESTIONS: &[&[&str]] = &[
    &["what", "is"],
    &["how", "much", "is"],
    &["what's"],
    &["whats"],
    &["calculate"],
    &["convert"],
];

const NUMBERS: &[(&str, &str)] = &[
    ("one", "1"),
    ("two", "2"),
    ("three", "3"),
    ("four", "4"),
    ("five", "5"),
    ("six", "6"),
    ("seven", "7"),
    ("eight", "8"),
    ("nine", "9"),
    ("ten", "10"),
    ("eleven", "11"),
    ("twelve", "12"),
    ("fifteen", "15"),
    ("twenty", "20"),
    ("thirty", "30"),
    ("fifty", "50"),
    ("hundred", "100"),
];

/// Longer phrases come before the shorter ones they contain.
const NOTATION: &[(&[&str], &str)] = &[
    (&["to", "the", "power", "of"], "^"),
    (&["square", "root", "of"], "sqrt"),
    (&["cube", "root", "of"], "cbrt"),
    (&["divided", "by"], "/"),
    (&["multiplied", "by"], "*"),
    (&["a", "quarter", "of"], "0.25 *"),
    (&["quarter", "of"], "0.25 *"),
    (&["half", "of"], "0.5 *"),
    (&["as", "a", "percentage"], "as %"),
    (&["as", "a", "percent"], "as %"),
    (&["as", "a", "%"], "as %"),
    (&["twice"], "2 *"),
    (&["double"], "2 *"),
    (&["plus"], "+"),
    (&["minus"], "-"),
    (&["times"], "*"),
    (&["squared"], "^2"),
    (&["cubed"], "^3"),
    (&["percent"], "%"),
    (&["percentage"], "%"),
    (&["into"], "to"),
];

/// Drops the question around a query and writes its numbers as digits.
pub fn normalize(query: &str) -> String {
    let query = query.trim().trim_end_matches(['?', '=']);
    let words: Vec<&str> = query.split_whitespace().collect();
    let words = QUESTIONS
        .iter()
        .find_map(|question| strip_start(&words, question))
        .unwrap_or(&words);
    let words: Vec<&str> = words
        .iter()
        .map(|word| {
            let number = NUMBERS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(word));
            number.map_or(*word, |(_, digits)| digits)
        })
        .collect();
    words.join(" ")
}

/// `how many feet in 2 miles` is `2 miles to feet`.
pub fn conversion(query: &str) -> Option<String> {
    let words: Vec<&str> = query.split_whitespace().collect();
    let words = strip_start(&words, &["how", "many"])?;
    let link = words
        .iter()
        .position(|word| is_any(word, &["in", "is", "are"]))?;
    let (unit, mut amount) = (&words[..link], &words[link + 1..]);
    if let Some(rest) = strip_start(amount, &["there", "in"]) {
        amount = rest;
    }
    let (first, rest) = amount.split_first()?;
    let first = if is_any(first, &["a", "an"]) {
        "1"
    } else {
        first
    };
    (!unit.is_empty()).then(|| format!("{first} {} to {}", rest.join(" "), unit.join(" ")))
}

/// Units people meet in one place and know by another in the next, and what
/// each is turned into when nothing else is asked for.
pub const COUNTERPARTS: &[(&[&str], &str)] = &[
    (
        &[
            "km",
            "kms",
            "kilometer",
            "kilometers",
            "kilometre",
            "kilometres",
        ],
        "miles",
    ),
    (&["mi", "mile", "miles"], "km"),
    (&["m", "meter", "meters", "metre", "metres"], "feet"),
    (&["ft", "foot", "feet"], "m"),
    (&["yd", "yard", "yards"], "m"),
    (
        &[
            "cm",
            "centimeter",
            "centimeters",
            "centimetre",
            "centimetres",
        ],
        "inches",
    ),
    (
        &[
            "mm",
            "millimeter",
            "millimeters",
            "millimetre",
            "millimetres",
        ],
        "inches",
    ),
    (&["inch", "inches", "\""], "cm"),
    (
        &["kg", "kgs", "kilo", "kilos", "kilogram", "kilograms"],
        "lbs",
    ),
    (&["lb", "lbs", "pound", "pounds"], "kg"),
    (&["stone"], "kg"),
    (&["g", "gram", "grams"], "ounces"),
    (&["oz", "ounce", "ounces"], "grams"),
    (&["l", "liter", "liters", "litre", "litres"], "gallons"),
    (&["gal", "gallon", "gallons"], "liters"),
    (
        &[
            "ml",
            "milliliter",
            "milliliters",
            "millilitre",
            "millilitres",
        ],
        "floz",
    ),
    (
        &["cup", "cups", "tbsp", "tablespoons", "tsp", "teaspoons"],
        "ml",
    ),
    (&["mph"], "km/h"),
    (&["kmh", "kph", "km/h"], "mph"),
    (&["c", "°c", "celsius"], "f"),
    (&["f", "°f", "fahrenheit"], "c"),
];

/// `40km` is `40 km to miles`. Names such as `7z` and `5g` are not meant so.
pub fn implied_conversion(query: &str) -> Option<String> {
    let query = query.trim().to_lowercase();
    if let Some(height) = height(&query) {
        return Some(height);
    }
    let start = usize::from(query.starts_with('-'));
    let end =
        start + query[start..].find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',')))?;
    let (amount, unit) = (&query[..end], query[end..].trim_start());
    let digits = amount.chars().filter(char::is_ascii_digit).count();
    let is_letter = unit.len() == 1 && unit != "\"";
    if digits == 0 || is_letter && digits < 2 && start == 0 {
        return None;
    }
    let (_, target) = COUNTERPARTS
        .iter()
        .find(|(units, _)| units.contains(&unit))?;
    let unit = if unit == "\"" { "inches" } else { unit };
    let is_temperature = matches!(*target, "c" | "f");
    (start == 0 || is_temperature).then(|| format!("{amount} {unit} to {target}"))
}

/// `5'11"` and `5 ft 11 in`.
fn height(query: &str) -> Option<String> {
    let (feet, inches) = ["'", "ft", "feet"]
        .iter()
        .find_map(|mark| query.split_once(mark))?;
    let inches = ["\"", "inches", "inch", "in"]
        .iter()
        .find_map(|mark| inches.strip_suffix(mark))
        .unwrap_or(inches);
    let feet: u8 = feet.trim().parse().ok()?;
    let inches: u8 = inches.trim().parse().ok()?;
    (inches < 12).then(|| format!("{} inches to cm", u32::from(feet) * 12 + u32::from(inches)))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Expression {
    pub text: String,
    pub label: Option<&'static str>,
}

pub fn expression(query: &str) -> Expression {
    let query = query.replace('√', "sqrt ").replace('²', "^2");
    let query = query.replace('³', "^3");
    let words = with_notation(&query);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (text, label) = percentage(&words)
        .or_else(|| list(&words).map(|text| (text, None)))
        .or_else(|| single_unit(&words).map(|text| (text, None)))
        .unwrap_or_else(|| (words.join(" "), None));
    Expression { text, label }
}

fn with_notation(query: &str) -> Vec<String> {
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut rest = words.as_slice();
    let mut written: Vec<String> = Vec::with_capacity(words.len());
    while let Some((first, following)) = rest.split_first() {
        let phrase = NOTATION
            .iter()
            .find_map(|(phrase, symbol)| Some((strip_start(rest, phrase)?, *symbol)));
        let (remaining, symbol) = phrase.unwrap_or((following, first));
        rest = remaining;
        match written.last_mut() {
            Some(number)
                if symbol == "%"
                    && number.ends_with(|c: char| c.is_ascii_digit())
                    && rest.first() != Some(&"change") =>
            {
                number.push('%');
            }
            _ => written.extend(symbol.split(' ').map(str::to_string)),
        }
    }
    written
}

/// What follows a rate, how it changes an amount, and what that is called.
const RATES: [(&[&str], char, &str); 6] = [
    (&["off"], '-', "After discount"),
    (&["discount", "on"], '-', "After discount"),
    (&["tip", "on"], '+', "Total with tip"),
    (&["tax", "on"], '+', "Total with tax"),
    (&["vat", "on"], '+', "Total with tax"),
    (&["on"], '+', "Total"),
];

fn percentage(words: &[&str]) -> Option<(String, Option<&'static str>)> {
    let is_rate = |word: &str| word.len() > 1 && word.ends_with('%');
    let share = |part: &[&str], whole: &[&str]| {
        let (part, whole) = (part.join(" "), whole.join(" "));
        (!part.is_empty() && !whole.is_empty())
            .then(|| (format!("(({part}) / ({whole})) to %"), None))
    };
    if let [rate, rest @ ..] = words
        && is_rate(rate)
    {
        let (amount, sign, label) = RATES
            .iter()
            .find_map(|(start, sign, label)| Some((strip_start(rest, start)?, sign, *label)))?;
        if amount.is_empty() {
            return None;
        }
        let amount = amount.join(" ");
        return Some((format!("({amount}) * (1 {sign} {rate})"), Some(label)));
    }
    if let Some((part, whole)) =
        split_at(words, &["as", "%", "of"]).or_else(|| split_at(words, &["is", "what", "%", "of"]))
    {
        return share(part, whole);
    }
    if let Some(rest) = strip_start(words, &["what", "%", "of"]) {
        let (whole, part) = split_at(rest, &["is"])?;
        return share(part, whole);
    }
    let change = strip_start(words, &["%", "change", "from"])
        .or_else(|| strip_start(words, &["%", "change"]))
        .or_else(|| words.strip_suffix(&["%", "change"]))?;
    let (before, after) = split_at(change, &["to"])?;
    let (before, after) = (before.join(" "), after.join(" "));
    (!before.is_empty() && !after.is_empty()).then(|| {
        (
            format!("((({after}) - ({before})) / ({before})) to %"),
            None,
        )
    })
}

/// `average of 10, 20 and 30` and `sum of 1 2 3`.
fn list(words: &[&str]) -> Option<String> {
    let (name, numbers) = words.split_first()?;
    let is_average = is_any(name, &["average", "avg", "mean"]);
    if !is_average && !is_any(name, &["sum", "total"]) {
        return None;
    }
    let numbers = strip_start(numbers, &["of"]).unwrap_or(numbers);
    let numbers: Vec<&str> = numbers
        .iter()
        .flat_map(|word| word.split(','))
        .filter(|word| !word.is_empty() && *word != "and")
        .collect();
    let are_numbers = numbers.iter().all(|word| word.parse::<f64>().is_ok());
    if numbers.len() < 2 || !are_numbers {
        return None;
    }
    let sum = numbers.join(") + (");
    let count = if is_average { numbers.len() } else { 1 };
    Some(format!("(({sum})) / {count}"))
}

/// `km to miles` asks about one kilometer.
fn single_unit(words: &[&str]) -> Option<String> {
    let [from, "to", to] = words else {
        return None;
    };
    let is_unit = |word: &str| word.len() > 1 && word.chars().all(char::is_alphabetic);
    (is_unit(from) && is_unit(to) && !from.eq_ignore_ascii_case(to))
        .then(|| format!("1 {from} to {to}"))
}

fn is_any(word: &str, options: &[&str]) -> bool {
    options
        .iter()
        .any(|option| option.eq_ignore_ascii_case(word))
}

fn strip_start<'a, 'b>(words: &'a [&'b str], start: &[&str]) -> Option<&'a [&'b str]> {
    let (head, rest) = words.split_at_checked(start.len())?;
    head.iter()
        .zip(start)
        .all(|(word, expected)| word.eq_ignore_ascii_case(expected))
        .then_some(rest)
}

fn split_at<'a, 'b>(
    words: &'a [&'b str],
    separator: &[&str],
) -> Option<(&'a [&'b str], &'a [&'b str])> {
    (0..words.len())
        .find_map(|index| Some((&words[..index], strip_start(&words[index..], separator)?)))
}

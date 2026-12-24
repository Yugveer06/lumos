//! Date arithmetic, countdowns and time-zone conversion.

use super::Answer;
use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp, Unit, ZonedDateTime};

const DATE_FORMAT: &str = "%a, %-d %b %Y";

/// Names the time-zone database does not contain as a city.
const PLACES: &[(&str, &str)] = &[
    ("utc", "UTC"),
    ("gmt", "UTC"),
    ("est", "America/New_York"),
    ("edt", "America/New_York"),
    ("et", "America/New_York"),
    ("nyc", "America/New_York"),
    ("boston", "America/New_York"),
    ("washington", "America/New_York"),
    ("miami", "America/New_York"),
    ("atlanta", "America/New_York"),
    ("cst", "America/Chicago"),
    ("ct", "America/Chicago"),
    ("texas", "America/Chicago"),
    ("austin", "America/Chicago"),
    ("dallas", "America/Chicago"),
    ("houston", "America/Chicago"),
    ("mst", "America/Denver"),
    ("pst", "America/Los_Angeles"),
    ("pdt", "America/Los_Angeles"),
    ("pt", "America/Los_Angeles"),
    ("la", "America/Los_Angeles"),
    ("sf", "America/Los_Angeles"),
    ("california", "America/Los_Angeles"),
    ("san francisco", "America/Los_Angeles"),
    ("seattle", "America/Los_Angeles"),
    ("las vegas", "America/Los_Angeles"),
    ("uk", "Europe/London"),
    ("england", "Europe/London"),
    ("bst", "Europe/London"),
    ("cet", "Europe/Berlin"),
    ("cest", "Europe/Berlin"),
    ("germany", "Europe/Berlin"),
    ("munich", "Europe/Berlin"),
    ("frankfurt", "Europe/Berlin"),
    ("hamburg", "Europe/Berlin"),
    ("france", "Europe/Paris"),
    ("spain", "Europe/Madrid"),
    ("barcelona", "Europe/Madrid"),
    ("italy", "Europe/Rome"),
    ("milan", "Europe/Rome"),
    ("netherlands", "Europe/Amsterdam"),
    ("geneva", "Europe/Zurich"),
    ("switzerland", "Europe/Zurich"),
    ("poland", "Europe/Warsaw"),
    ("ist", "Asia/Kolkata"),
    ("india", "Asia/Kolkata"),
    ("delhi", "Asia/Kolkata"),
    ("new delhi", "Asia/Kolkata"),
    ("mumbai", "Asia/Kolkata"),
    ("bangalore", "Asia/Kolkata"),
    ("bengaluru", "Asia/Kolkata"),
    ("chennai", "Asia/Kolkata"),
    ("hyderabad", "Asia/Kolkata"),
    ("pune", "Asia/Kolkata"),
    ("pakistan", "Asia/Karachi"),
    ("uae", "Asia/Dubai"),
    ("abu dhabi", "Asia/Dubai"),
    ("jst", "Asia/Tokyo"),
    ("japan", "Asia/Tokyo"),
    ("osaka", "Asia/Tokyo"),
    ("kst", "Asia/Seoul"),
    ("korea", "Asia/Seoul"),
    ("china", "Asia/Shanghai"),
    ("beijing", "Asia/Shanghai"),
    ("shenzhen", "Asia/Shanghai"),
    ("aest", "Australia/Sydney"),
    ("new zealand", "Pacific/Auckland"),
];

pub fn evaluate(query: &str, now: &ZonedDateTime) -> Option<Answer> {
    let query = query.trim().trim_end_matches('?').to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let words = words.strip_prefix(&["how", "many"]).unwrap_or(&words);
    time_in_place(words, now)
        .or_else(|| unix_time(words, now))
        .or_else(|| countdown(words, now))
        .or_else(|| date_expression(words, now))
}

fn answer(value: String, label: String) -> Answer {
    Answer {
        display: value.clone(),
        value,
        label,
    }
}

fn time_in_place(words: &[&str], now: &ZonedDateTime) -> Option<Answer> {
    let convert = |moment: &ZonedDateTime, place: &[&str]| {
        let there = moment.with_time_zone(time_zone(place)?);
        let days = (there.date() - now.date()).get_days();
        let day = match days {
            0 => "today".to_string(),
            1 => "tomorrow".to_string(),
            -1 => "yesterday".to_string(),
            _ => there.strftime("%a, %-d %b").to_string(),
        };
        Some(answer(
            there.strftime("%H:%M").to_string(),
            format!("{} ({day})", there.strftime("%Z")),
        ))
    };
    match words {
        ["time" | "now", "in" | "at", place @ ..] => return convert(now, place),
        [place @ .., "time"] if !place.is_empty() => return convert(now, place),
        _ => {}
    }
    let keyword = words
        .iter()
        .rposition(|word| matches!(*word, "in" | "to"))?;
    let (source, destination) = (&words[..keyword], &words[keyword + 1..]);
    let (time, origin) = leading_time(source)?;
    let zone = if origin.is_empty() {
        now.time_zone().clone()
    } else {
        time_zone(origin)?
    };
    let day = now.with_time_zone(zone.clone()).date();
    convert(
        &day.to_datetime(time).to_zoned_datetime(zone).ok()?,
        destination,
    )
}

fn leading_time<'a, 'b>(words: &'a [&'b str]) -> Option<(Time, &'a [&'b str])> {
    let (first, rest) = words.split_first()?;
    match rest {
        [suffix @ ("am" | "pm"), rest @ ..] => {
            Some((clock_time(&format!("{first}{suffix}"))?, rest))
        }
        _ => Some((clock_time(first)?, rest)),
    }
}

fn clock_time(text: &str) -> Option<Time> {
    let (digits, afternoon) = if let Some(digits) = text.strip_suffix("am") {
        (digits, Some(false))
    } else if let Some(digits) = text.strip_suffix("pm") {
        (digits, Some(true))
    } else {
        (text, None)
    };
    let (hour, minute) = match digits.split_once(':') {
        Some((hour, minute)) => (hour, minute.parse().ok()?),
        None if afternoon.is_some() => (digits, 0),
        None => return None,
    };
    let hour: i8 = hour.parse().ok()?;
    let hour = match afternoon {
        None => hour,
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some(false) => hour % 12,
        Some(true) => hour % 12 + 12,
    };
    Time::new(hour, minute, 0, 0).ok()
}

fn time_zone(words: &[&str]) -> Option<TimeZone> {
    if words.is_empty() {
        return None;
    }
    let place = words.join(" ");
    if let Some((_, zone)) = PLACES.iter().find(|(name, _)| *name == place) {
        return TimeZone::get(zone).ok();
    }
    let city = place.replace(' ', "_");
    let zone = jiff::tz::db().available().find(|zone| {
        zone.as_str()
            .rsplit_once('/')
            .is_some_and(|(_, name)| name.eq_ignore_ascii_case(&city))
    })?;
    TimeZone::get(zone.as_str()).ok()
}

fn unix_time(words: &[&str], now: &ZonedDateTime) -> Option<Answer> {
    let seconds = match words {
        ["unix", "time" | "timestamp"] | ["timestamp" | "epoch"] => {
            return Some(answer(
                now.timestamp().as_second().to_string(),
                "Unix time now".to_string(),
            ));
        }
        ["unix" | "timestamp" | "epoch", seconds] | [seconds, "to" | "in" | "as", "date"] => {
            seconds
        }
        _ => return None,
    };
    let moment = Timestamp::from_second(seconds.parse().ok()?).ok()?;
    let local = moment.to_zoned_datetime(now.time_zone().clone());
    Some(answer(
        local.strftime("%-d %b %Y, %H:%M:%S").to_string(),
        "Local time".to_string(),
    ))
}

fn countdown(words: &[&str], now: &ZonedDateTime) -> Option<Answer> {
    let today = now.date();
    let (unit, from, to) = match words {
        [unit, "until" | "till" | "to", date @ ..] => {
            (*unit, today, date_named(date, today, Occurrence::Next)?)
        }
        ["until" | "till", date @ ..] => {
            ("days", today, date_named(date, today, Occurrence::Next)?)
        }
        [unit, "since", date @ ..] => {
            (*unit, date_named(date, today, Occurrence::Previous)?, today)
        }
        [unit, "between", dates @ ..] => {
            let and = dates.iter().position(|word| *word == "and")?;
            (
                *unit,
                date_named(&dates[..and], today, Occurrence::ThisYear)?,
                date_named(&dates[and + 1..], today, Occurrence::ThisYear)?,
            )
        }
        _ => {
            let minus = words.iter().position(|word| *word == "-")?;
            (
                "days",
                date_named(&words[minus + 1..], today, Occurrence::ThisYear)?,
                date_named(&words[..minus], today, Occurrence::ThisYear)?,
            )
        }
    };
    let days = f64::from((to - from).get_days());
    let (amount, unit) = match unit.trim_end_matches('s') {
        "day" => (days, "day"),
        "week" => (days / 7.0, "week"),
        "hour" => (days * 24.0, "hour"),
        "month" => (calendar_total(from, to, Unit::Month)?, "month"),
        "year" => (calendar_total(from, to, Unit::Year)?, "year"),
        _ => return None,
    };
    let amount = (amount * 10.0).round() / 10.0;
    let target = if from == today { to } else { from };
    Some(answer(
        counted(amount, unit),
        target.strftime(DATE_FORMAT).to_string(),
    ))
}

fn calendar_total(from: Date, to: Date, unit: Unit) -> Option<f64> {
    (to - from).total((unit, from)).ok()
}

fn counted(amount: f64, unit: &str) -> String {
    let amount = amount.to_string();
    let plural = if amount.trim_start_matches('-') == "1" {
        ""
    } else {
        "s"
    };
    format!("{amount} {unit}{plural}")
}

fn date_expression(words: &[&str], now: &ZonedDateTime) -> Option<Answer> {
    let today = now.date();
    let (moment, has_time) = match words {
        [offset @ .., "ago"] => {
            let (span, has_time) = duration(offset)?;
            (now.checked_sub(span).ok()?, has_time)
        }
        ["in", offset @ ..] => {
            let (span, has_time) = duration(offset)?;
            (now.checked_add(span).ok()?, has_time)
        }
        _ if words.contains(&"from") => {
            let from = words.iter().position(|word| *word == "from")?;
            let (span, has_time) = duration(&words[..from])?;
            let base = moment_named(&words[from + 1..], now)?;
            (base.checked_add(span).ok()?, has_time)
        }
        _ => match words.iter().position(|word| matches!(*word, "+" | "-")) {
            Some(sign) => {
                let base = moment_named(&words[..sign], now)?;
                let (span, has_time) = duration(&words[sign + 1..])?;
                let moment = if words[sign] == "+" {
                    base.checked_add(span)
                } else {
                    base.checked_sub(span)
                };
                (moment.ok()?, has_time)
            }
            None => (bare_day(words, now)?, false),
        },
    };
    let format = if has_time {
        "%a, %-d %b %Y, %H:%M"
    } else {
        DATE_FORMAT
    };
    Some(answer(
        moment.strftime(format).to_string(),
        distance(today, moment.date()),
    ))
}

/// Only words nobody would type to find an app; `monday` alone is one.
fn bare_day(words: &[&str], now: &ZonedDateTime) -> Option<ZonedDateTime> {
    match words {
        ["today" | "tomorrow" | "yesterday"] | ["next" | "last", _] => moment_named(words, now),
        _ => None,
    }
}

fn distance(today: Date, date: Date) -> String {
    match (date - today).get_days() {
        0 => "Today".to_string(),
        1 => "Tomorrow".to_string(),
        -1 => "Yesterday".to_string(),
        days if days > 0 => format!("In {days} days"),
        days => format!("{} days ago", -days),
    }
}

fn duration(words: &[&str]) -> Option<(Span, bool)> {
    let mut span = Span::new();
    let mut has_time = false;
    let mut words = words.iter().filter(|word| **word != "and");
    let mut parts = 0;
    while let Some(word) = words.next() {
        let digits = word.find(|c: char| !c.is_ascii_digit());
        let (amount, unit) = match digits {
            Some(split) if split > 0 => word.split_at(split),
            Some(_) if matches!(*word, "a" | "an") => ("1", *words.next()?),
            Some(_) => return None,
            None => (*word, *words.next()?),
        };
        let amount: i64 = amount.parse().ok()?;
        span = match unit {
            "d" | "day" | "days" => span.try_days(i64::from(span.get_days()) + amount),
            "w" | "week" | "weeks" => span.try_weeks(i64::from(span.get_weeks()) + amount),
            "month" | "months" => span.try_months(i64::from(span.get_months()) + amount),
            "y" | "year" | "years" => span.try_years(i64::from(span.get_years()) + amount),
            "h" | "hr" | "hrs" | "hour" | "hours" => {
                has_time = true;
                span.try_hours(i64::from(span.get_hours()) + amount)
            }
            "m" | "min" | "mins" | "minute" | "minutes" => {
                has_time = true;
                span.try_minutes(span.get_minutes() + amount)
            }
            _ => return None,
        }
        .ok()?;
        parts += 1;
    }
    (parts > 0).then_some((span, has_time))
}

fn moment_named(words: &[&str], now: &ZonedDateTime) -> Option<ZonedDateTime> {
    if words == ["now"] {
        return Some(now.clone());
    }
    let date = date_named(words, now.date(), Occurrence::ThisYear)?;
    date.to_datetime(now.time())
        .to_zoned_datetime(now.time_zone().clone())
        .ok()
}

/// Which year a date without one refers to.
#[derive(Clone, Copy)]
enum Occurrence {
    ThisYear,
    Next,
    Previous,
}

fn date_named(words: &[&str], today: Date, occurrence: Occurrence) -> Option<Date> {
    let (month, day, year) = match words {
        ["today" | "now"] => return Some(today),
        ["tomorrow"] => return today.tomorrow().ok(),
        ["yesterday"] => return today.yesterday().ok(),
        ["next", name] => return today.nth_weekday(1, weekday(name)?).ok(),
        ["last", name] => return today.nth_weekday(-1, weekday(name)?).ok(),
        ["christmas" | "xmas"] => (12, 25, None),
        ["new", "year" | "years" | "year's"] => {
            return Date::new(today.year() + 1, 1, 1).ok();
        }
        ["halloween"] => (10, 31, None),
        [iso] => return iso.parse().ok(),
        [first, second, rest @ ..] => {
            let (month, day) = month_number(first)
                .zip(day_number(second))
                .or_else(|| month_number(second).zip(day_number(first)))?;
            let year = match rest {
                [] => None,
                [year] => Some(year.parse().ok()?),
                _ => return None,
            };
            (month, day, year)
        }
        [] => return None,
    };
    let in_year = |year| Date::new(year, month, day).ok();
    if let Some(year) = year {
        return in_year(year);
    }
    let this_year = in_year(today.year())?;
    match occurrence {
        Occurrence::Next if this_year < today => in_year(today.year() + 1),
        Occurrence::Previous if this_year > today => in_year(today.year() - 1),
        _ => Some(this_year),
    }
}

fn day_number(text: &str) -> Option<i8> {
    let text = text.trim_end_matches(',');
    let digits = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|suffix| text.strip_suffix(suffix))
        .unwrap_or(text);
    digits.parse().ok()
}

fn month_number(text: &str) -> Option<i8> {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let position = MONTHS.iter().position(|month| abbreviates(text, month))?;
    i8::try_from(position + 1).ok()
}

fn weekday(text: &str) -> Option<Weekday> {
    [
        ("monday", Weekday::Monday),
        ("tuesday", Weekday::Tuesday),
        ("wednesday", Weekday::Wednesday),
        ("thursday", Weekday::Thursday),
        ("friday", Weekday::Friday),
        ("saturday", Weekday::Saturday),
        ("sunday", Weekday::Sunday),
    ]
    .into_iter()
    .find_map(|(name, day)| abbreviates(text, name).then_some(day))
}

fn abbreviates(text: &str, name: &str) -> bool {
    text.len() >= 3 && name.starts_with(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(query: &str) -> Option<(String, String)> {
        let now: ZonedDateTime = "2026-12-24T10:30:00[Europe/Berlin]".parse().unwrap();
        evaluate(query, &now).map(|answer| (answer.value, answer.label))
    }

    fn check(cases: &[(&str, &str, &str)]) {
        for (query, value, label) in cases {
            let expected = ((*value).to_string(), (*label).to_string());
            assert_eq!(at(query), Some(expected), "{query}");
        }
    }

    #[test]
    fn converts_times_between_places() {
        check(&[
            ("time in tokyo", "18:30", "JST (today)"),
            ("Time in New York?", "04:30", "EST (today)"),
            ("india time", "15:00", "IST (today)"),
            ("5pm to tokyo", "01:00", "JST (tomorrow)"),
            ("5 pm london in berlin", "18:00", "CET (today)"),
            ("17:45 ist to pst", "04:15", "PST (today)"),
            ("12am utc in new delhi", "05:30", "IST (today)"),
        ]);
    }

    #[test]
    fn adds_and_subtracts() {
        check(&[
            ("today + 3 weeks", "Thu, 14 Jan 2027", "In 21 days"),
            ("tomorrow", "Fri, 25 Dec 2026", "Tomorrow"),
            ("in 10 days", "Sun, 3 Jan 2027", "In 10 days"),
            ("a week ago", "Thu, 17 Dec 2026", "7 days ago"),
            ("2 months from now", "Wed, 24 Feb 2027", "In 62 days"),
            ("90 days from 1 jan 2027", "Thu, 1 Apr 2027", "In 98 days"),
            ("now + 2h 45m", "Thu, 24 Dec 2026, 13:15", "Today"),
            ("next monday", "Mon, 28 Dec 2026", "In 4 days"),
            ("last fri", "Fri, 18 Dec 2026", "6 days ago"),
            ("31 jan 2027 + 1 month", "Sun, 28 Feb 2027", "In 66 days"),
        ]);
    }

    #[test]
    fn counts_between_dates() {
        check(&[
            ("days until christmas", "1 day", "Fri, 25 Dec 2026"),
            ("how many days until 1 mar", "67 days", "Mon, 1 Mar 2027"),
            ("weeks until dec 31st", "1 week", "Thu, 31 Dec 2026"),
            ("days since 25 dec", "364 days", "Thu, 25 Dec 2025"),
            ("years since 2000-12-24", "26 years", "Sun, 24 Dec 2000"),
            ("until new year", "8 days", "Fri, 1 Jan 2027"),
            ("days between 1 jan and 1 feb", "31 days", "Thu, 1 Jan 2026"),
            ("2027-01-01 - today", "8 days", "Fri, 1 Jan 2027"),
        ]);
    }

    #[test]
    fn converts_unix_time() {
        check(&[
            ("unix time", "1798104600", "Unix time now"),
            ("unix 0", "1 Jan 1970, 01:00:00", "Local time"),
            ("1700000000 to date", "14 Nov 2023, 23:13:20", "Local time"),
        ]);
    }

    #[test]
    fn stays_silent_for_searches_and_nonsense() {
        for query in [
            "",
            "monday",
            "time",
            "times",
            "real time",
            "may",
            "time in",
            "in",
            "next",
            "next js",
            "last fm",
            "5 to tokyo",
            "13pm to tokyo",
            "25:00 to tokyo",
            "in 3 parsecs",
            "31 feb + 1 day",
            "from",
            "days until",
            "today - ",
            "notes - work",
            "2026-12-24",
            "99999999999 days ago",
            "docs to pdf",
        ] {
            assert_eq!(at(query), None, "{query}");
        }
    }
}

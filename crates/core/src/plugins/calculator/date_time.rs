//! Date arithmetic, countdowns and time-zone conversion.

use super::Answer;
use jiff::civil::{Date, DateTime, Time, Weekday};
use jiff::tz::{Offset, TimeZone};
use jiff::{Span, Timestamp, Unit, ZonedDateTime};

const DATE_FORMAT: &str = "%a, %-d %b %Y";
const MOMENT_FORMAT: &str = "%a, %-d %b %Y, %H:%M";

/// Words that change nothing about what is asked.
const FILLERS: &[&str] = &["the", "are", "there", "is", "was", "will", "be", "it", "on"];

/// Far beyond any real plan, and still counted instantly.
const MAX_WORKDAYS: u32 = 10_000;

/// Short names, and those that mean something else to most people than the
/// largest place called so.
const SHORT_NAMES: &[(&str, &str)] = &[
    ("utc", "UTC"),
    ("gmt", "UTC"),
    ("est", "America/New_York"),
    ("edt", "America/New_York"),
    ("et", "America/New_York"),
    ("nyc", "America/New_York"),
    ("washington", "America/New_York"),
    ("us", "America/New_York"),
    ("usa", "America/New_York"),
    ("america", "America/New_York"),
    ("cst", "America/Chicago"),
    ("ct", "America/Chicago"),
    ("mst", "America/Denver"),
    ("pst", "America/Los_Angeles"),
    ("pdt", "America/Los_Angeles"),
    ("pt", "America/Los_Angeles"),
    ("la", "America/Los_Angeles"),
    ("sf", "America/Los_Angeles"),
    ("uk", "Europe/London"),
    ("britain", "Europe/London"),
    ("bst", "Europe/London"),
    ("cet", "Europe/Berlin"),
    ("cest", "Europe/Berlin"),
    ("netherlands", "Europe/Amsterdam"),
    ("holland", "Europe/Amsterdam"),
    ("czech republic", "Europe/Prague"),
    ("kiev", "Europe/Kyiv"),
    ("ist", "Asia/Kolkata"),
    ("uae", "Asia/Dubai"),
    ("jst", "Asia/Tokyo"),
    ("kst", "Asia/Seoul"),
    ("korea", "Asia/Seoul"),
    ("aest", "Australia/Sydney"),
];

/// A time zone per line, and the countries, regions and cities in it.
const PLACES: &str = include_str!("places.tsv");

/// Places too, but `nice time` or `reading time` asks for something else.
const EVERYDAY_WORDS: &[&str] = &[
    "acre",
    "bath",
    "batman",
    "buffalo",
    "bush",
    "commonwealth",
    "delta",
    "derby",
    "enterprise",
    "genes",
    "hitachi",
    "hub",
    "independence",
    "logos",
    "male",
    "man",
    "mary",
    "metro",
    "mobile",
    "nice",
    "normal",
    "oral",
    "orange",
    "para",
    "paradise",
    "pest",
    "reading",
    "real",
    "reunion",
    "roles",
    "sale",
    "samba",
    "san",
    "split",
    "springs",
    "surprise",
    "tours",
    "toyota",
    "tunes",
    "van",
    "vista",
    "york",
];

pub fn evaluate(query: &str, now: &ZonedDateTime) -> Option<Answer> {
    let query = query.trim().trim_end_matches('?').to_lowercase();
    let query = query
        .replace("business day", "workday")
        .replace("working day", "workday");
    let words: Vec<&str> = query
        .split_whitespace()
        .filter(|word| !FILLERS.contains(word))
        .collect();
    let words = words
        .strip_prefix(&["how", "many"])
        .or_else(|| words.strip_prefix(&["how", "long"]))
        .unwrap_or(&words);
    time_in_place(words, now)
        .or_else(|| time_difference(words, now))
        .or_else(|| unix_time(words, now))
        .or_else(|| calendar_question(words, now))
        .or_else(|| time_range(words))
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
    let shown = |there: &ZonedDateTime| {
        let zone = there.offset();
        answer(
            there.strftime("%H:%M").to_string(),
            format!("{}, {}", named_day(there.date(), now.date()), offset(zone)),
        )
    };
    let convert = |moment: &ZonedDateTime, place: &[&str]| {
        Some(shown(&moment.with_time_zone(time_zone(place)?)))
    };
    let is_clear = |place: &[&str]| !matches!(place, [word] if EVERYDAY_WORDS.contains(word));
    let words = words
        .strip_prefix(&["what"])
        .filter(|rest| rest.first() == Some(&"time"))
        .unwrap_or(words);
    if let ["time" | "now", "in" | "at", place @ ..] = words {
        return convert(now, place);
    }
    if let ["time" | "now", place @ ..] = words {
        return is_clear(place).then(|| convert(now, place))?;
    }
    let is_time = words.last() == Some(&"time");
    let words = words.strip_suffix(&["time"]).unwrap_or(words);
    if let Some((time, origin)) = leading_time(words)
        && is_clear(origin)
        && let Some(zone) = time_zone(origin)
    {
        let day = now.with_time_zone(zone.clone()).date();
        let there = day.to_datetime(time).to_zoned_datetime(zone).ok()?;
        let here = there.with_time_zone(now.time_zone().clone());
        let label = if here.date() == now.date() {
            "Your time".to_string()
        } else {
            format!("Your time, {}", named_day(here.date(), now.date()))
        };
        return Some(answer(here.strftime("%H:%M").to_string(), label));
    }
    let Some(keyword) = words.iter().rposition(|word| matches!(*word, "in" | "to")) else {
        return (is_time && is_clear(words)).then(|| convert(now, words))?;
    };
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

fn named_day(date: Date, today: Date) -> String {
    let name = match (date - today).get_days() {
        0 => "Today",
        1 => "Tomorrow",
        -1 => "Yesterday",
        _ => return date.strftime("%a, %-d %b").to_string(),
    };
    format!("{name}, {}", date.strftime("%-d %b"))
}

/// `GMT+5:30`, as it is written everywhere, unlike names such as `IST`.
fn offset(offset: jiff::tz::Offset) -> String {
    let minutes = offset.seconds() / 60;
    let sign = if minutes < 0 { '-' } else { '+' };
    let (hours, minutes) = (minutes.abs() / 60, minutes.abs() % 60);
    match minutes {
        0 => format!("GMT{sign}{hours}"),
        _ => format!("GMT{sign}{hours}:{minutes:02}"),
    }
}

fn time_difference(words: &[&str], now: &ZonedDateTime) -> Option<Answer> {
    let ["time", "difference", places @ ..] = words else {
        return None;
    };
    let places = match places {
        ["between" | "to" | "with" | "in", places @ ..] => places,
        _ => places,
    };
    let separator = places
        .iter()
        .position(|word| matches!(*word, "and" | "to" | "vs"));
    let (first, second) = match separator {
        Some(index) => (
            time_zone(&places[..index])?,
            time_zone(&places[index + 1..])?,
        ),
        None => (time_zone(places)?, now.time_zone().clone()),
    };
    let first = now.with_time_zone(first);
    let second = now.with_time_zone(second);
    let seconds = i64::from(first.offset().seconds()) - i64::from(second.offset().seconds());
    let (first, second) = (first.strftime("%Z"), second.strftime("%Z"));
    Some(match seconds {
        0 => answer("No difference".to_string(), format!("{first} and {second}")),
        1.. => answer(
            readable_time(seconds),
            format!("{first} is ahead of {second}"),
        ),
        _ => answer(
            readable_time(-seconds),
            format!("{first} is behind {second}"),
        ),
    })
}

/// `6 h 30 min`, leaving out whatever is zero.
fn readable_time(seconds: i64) -> String {
    let minutes = seconds / 60;
    let days = minutes / (24 * 60);
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{days} day{}", if days == 1 { "" } else { "s" }));
    }
    for (amount, unit) in [(minutes / 60 % 24, "h"), (minutes % 60, "min")] {
        if amount > 0 {
            parts.push(format!("{amount} {unit}"));
        }
    }
    if parts.is_empty() {
        return "0 min".to_string();
    }
    parts.join(" ")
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
    match text {
        "noon" | "midday" => return Time::new(12, 0, 0, 0).ok(),
        "midnight" => return Time::new(0, 0, 0, 0).ok(),
        _ => {}
    }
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
    if let Some((_, zone)) = SHORT_NAMES.iter().find(|(name, _)| *name == place) {
        return TimeZone::get(zone).ok();
    }
    let known = PLACES.lines().skip(1).find_map(|line| {
        let (zone, names) = line.split_once('\t')?;
        names.split('|').any(|name| name == place).then_some(zone)
    });
    if let Some(zone) = known {
        return TimeZone::get(zone).ok();
    }
    if let Some(offset) = place
        .strip_prefix("gmt")
        .or_else(|| place.strip_prefix("utc"))
    {
        return fixed_offset(offset.trim_start());
    }
    let city = place.replace(' ', "_");
    let zone = jiff::tz::db().available().find(|zone| {
        zone.as_str()
            .rsplit_once('/')
            .is_some_and(|(_, name)| name.eq_ignore_ascii_case(&city))
    })?;
    TimeZone::get(zone.as_str()).ok()
}

/// `+5` and `-3:30`. The zones that are named like this mean the opposite.
fn fixed_offset(text: &str) -> Option<TimeZone> {
    let (sign, text) = match text.strip_prefix('+') {
        Some(text) => (1, text),
        None => (-1, text.strip_prefix('-')?),
    };
    let (hours, minutes) = text.split_once(':').unwrap_or((text, "0"));
    let (hours, minutes): (i32, i32) = (hours.parse().ok()?, minutes.parse().ok()?);
    if !(0..=14).contains(&hours) || !(0..60).contains(&minutes) {
        return None;
    }
    let offset = Offset::from_seconds(sign * (hours * 60 + minutes) * 60).ok()?;
    Some(TimeZone::fixed(offset))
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

fn calendar_question(words: &[&str], now: &ZonedDateTime) -> Option<Answer> {
    let today = now.date();
    let described = |rest: &[&str]| match rest {
        [] => Some(today),
        _ => timestamp(rest, now, Occurrence::ThisYear)
            .map(|moment| moment.date())
            .or_else(|| date_named(rest, today, Occurrence::Next(now)))
            .or_else(|| Some(moment_expression(rest, now)?.0.date())),
    };
    match words {
        ["days", "in", month, year @ ..] => {
            let month = month_number(month)?;
            let year = match year {
                [] => today.year(),
                [year] => year_number(year)?,
                _ => return None,
            };
            let first = Date::new(year, month, 1).ok()?;
            Some(answer(
                counted(f64::from(first.days_in_month()), "day"),
                first.strftime("%B %Y").to_string(),
            ))
        }
        ["what" | "current" | "calendar", "week", date @ ..] | ["week", "number", date @ ..] => {
            let date = match date {
                ["number", date @ ..] => date,
                _ => date,
            };
            let date = described(date.strip_prefix(&["of"]).unwrap_or(date))?;
            let week = date.iso_week_date().week();
            Some(Answer {
                value: week.to_string(),
                display: format!("Week {week}"),
                label: date.strftime(DATE_FORMAT).to_string(),
            })
        }
        ["what", "day", "of", "week", date @ ..]
        | ["day", "of", "week", date @ ..]
        | ["what", "day" | "weekday", date @ ..]
        | ["weekday", date @ ..]
            if !date.is_empty() =>
        {
            let date = described(date)?;
            Some(answer(
                date.strftime("%A").to_string(),
                date.strftime(DATE_FORMAT).to_string(),
            ))
        }
        ["what", "day" | "date"] => Some(date_answer(today, today)),
        ["when" | "date", date @ ..] if !date.is_empty() => {
            Some(date_answer(described(date)?, today))
        }
        _ => None,
    }
}

fn date_answer(date: Date, today: Date) -> Answer {
    answer(
        date.strftime(DATE_FORMAT).to_string(),
        distance(today, date),
    )
}

/// `9am to 5:30pm`, past midnight if it has to be.
fn time_range(words: &[&str]) -> Option<Answer> {
    let words = match words {
        ["hours" | "time", "from" | "between", range @ ..] | ["from", range @ ..] => range,
        _ => words,
    };
    let separator = words
        .iter()
        .position(|word| matches!(*word, "to" | "-" | "and" | "until" | "till"))?;
    let whole = |words| {
        leading_time(words)
            .filter(|(_, rest)| rest.is_empty())
            .map(|(time, _)| time)
    };
    let (start, end) = (whole(&words[..separator])?, whole(&words[separator + 1..])?);
    let since_midnight = |time: Time| i64::from(time.hour()) * 60 + i64::from(time.minute());
    let minutes = (since_midnight(end) - since_midnight(start)).rem_euclid(24 * 60);
    Some(answer(
        readable_time(minutes * 60),
        format!("{} to {}", start.strftime("%H:%M"), end.strftime("%H:%M")),
    ))
}

/// A point in time, or a whole day when no time was given.
struct Moment {
    at: ZonedDateTime,
    has_time: bool,
}

fn countdown(words: &[&str], now: &ZonedDateTime) -> Option<Answer> {
    let next = |words: &[&str]| moment_named(words, now, Occurrence::Next(now));
    let previous = |words: &[&str]| moment_named(words, now, Occurrence::Previous(now));
    let this_moment = || Moment {
        at: now.clone(),
        has_time: true,
    };
    let is_until = |word: &str| matches!(word, "until" | "till" | "til" | "before");
    let (unit, from, to, is_from_now) = match words {
        [until, target @ ..] if is_until(until) => ("time", this_moment(), next(target)?, true),
        ["since", start @ ..] => ("time", previous(start)?, this_moment(), true),
        [
            unit,
            "left" | "remaining",
            "in",
            period @ ("week" | "month" | "year"),
        ]
        | [unit, "left" | "remaining", "in", "this", period] => {
            (*unit, this_moment(), next(&["end", "of", period])?, true)
        }
        [unit, "left", until, target @ ..] if is_until(until) => {
            (*unit, this_moment(), next(target)?, true)
        }
        [unit, "left" | "to", target @ ..] => (*unit, this_moment(), next(target)?, true),
        [unit, until, target @ ..] if is_until(until) => {
            (*unit, this_moment(), next(target)?, true)
        }
        [unit, "since", start @ ..] => (*unit, previous(start)?, this_moment(), true),
        // `week from monday` means a week after it.
        [unit, "from", date @ ..]
            if unit.ends_with('s') && !date.iter().any(|word| matches!(*word, "and" | "to")) =>
        {
            let date = previous(date)?;
            if date.at > *now {
                (*unit, this_moment(), date, true)
            } else {
                (*unit, date, this_moment(), true)
            }
        }
        [unit, "between" | "from", dates @ ..] => {
            let and = dates
                .iter()
                .position(|word| matches!(*word, "and" | "to"))?;
            let this_year = |words| moment_named(words, now, Occurrence::ThisYear);
            let (start, end) = (&dates[..and], &dates[and + 1..]);
            let from = this_year(start)?;
            let to = this_year(end).filter(|to| to.at >= from.at);
            let after_from = || moment_named(end, now, Occurrence::Next(&from.at));
            let to = to.or_else(after_from)?;
            // Only `today` and other fixed ends are still before the start.
            let from = if to.at < from.at && is_weekday(start) {
                moment_named(start, now, Occurrence::Previous(&to.at))?
            } else {
                from
            };
            (*unit, from, to, false)
        }
        _ => {
            let minus = words.iter().position(|word| *word == "-")?;
            let has_number = words
                .iter()
                .any(|word| word.starts_with(|c: char| c.is_ascii_digit()));
            if !has_number && !words.contains(&"today") {
                return None;
            }
            let written = |words| {
                let at = timestamp(words, now, Occurrence::ThisYear)?;
                Some(Moment { at, has_time: true })
            };
            // `thursday 5pm - thursday 9am` could mean two different weeks.
            let day =
                |words| moment_named(words, now, Occurrence::ThisYear).filter(|m| !m.has_time);
            let named = |words| written(words).or_else(|| day(words));
            (
                "time",
                named(&words[minus + 1..])?,
                named(&words[..minus])?,
                false,
            )
        }
    };
    let target = if is_from_now && from.has_time && from.at == *now {
        &to
    } else {
        &from
    };
    let label = target
        .at
        .strftime(moment_format(target.has_time))
        .to_string();
    // From one day to another, the time it is now does not matter.
    let has_time = if is_from_now {
        target.has_time
    } else {
        from.has_time || to.has_time
    };
    amount_between(unit, &from.at, &to.at, has_time).map(|amount| answer(amount, label))
}

fn moment_format(has_time: bool) -> &'static str {
    if has_time { MOMENT_FORMAT } else { DATE_FORMAT }
}

fn amount_between(
    unit: &str,
    from: &ZonedDateTime,
    to: &ZonedDateTime,
    has_time: bool,
) -> Option<String> {
    let (first, last) = (from.date(), to.date());
    let elapsed = to.duration_since(from);
    let seconds = elapsed.as_secs_f64();
    let days = if has_time {
        seconds / 86_400.0
    } else {
        f64::from((last - first).get_days())
    };
    let (amount, unit) = match unit.trim_end_matches('s') {
        "time" if has_time => {
            let sign = if seconds < 0.0 { "-" } else { "" };
            return Some(format!("{sign}{}", readable_time(elapsed.as_secs().abs())));
        }
        "time" | "day" => (days, "day"),
        "sleep" => (f64::from((last - first).get_days()), "sleep"),
        "workday" | "weekday" => (f64::from(workdays_between(first, last)?), "workday"),
        "week" => (days / 7.0, "week"),
        "second" => (seconds.floor(), "second"),
        "minute" | "min" => ((seconds / 60.0).floor(), "minute"),
        "hour" => (seconds / 3600.0, "hour"),
        "month" => (calendar_total(first, last, Unit::Month)?, "month"),
        "year" => (calendar_total(first, last, Unit::Year)?, "year"),
        _ => return None,
    };
    Some(counted((amount * 10.0).round() / 10.0, unit))
}

/// Monday to Friday, counting the first day and not the last.
fn workdays_between(from: Date, to: Date) -> Option<i32> {
    if to < from {
        return Some(-workdays_between(to, from)?);
    }
    let days = (to - from).get_days();
    let first = i32::from(from.weekday().to_monday_zero_offset());
    let in_last_week = (first..first + days % 7).filter(|day| day % 7 < 5).count();
    Some(days / 7 * 5 + i32::try_from(in_last_week).ok()?)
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
    let (moment, has_time) = moment_expression(words, now).or_else(|| bare_day(words, now))?;
    Some(answer(
        moment.strftime(moment_format(has_time)).to_string(),
        distance(now.date(), moment.date()),
    ))
}

fn moment_expression(words: &[&str], now: &ZonedDateTime) -> Option<(ZonedDateTime, bool)> {
    let shifted = |base: &[&str], offset: &[&str], is_later: bool| {
        let base = moment_named(base, now, Occurrence::ThisYear)?;
        let (moment, has_time) = shift(&base.at, offset, is_later)?;
        // `now` is as much a day as a time of day.
        let is_timed = base.has_time && base.at != *now;
        Some((moment, has_time || is_timed))
    };
    if let [offset @ .., "ago"] = words {
        return shift(now, offset, false);
    }
    if let ["in", offset @ ..] = words {
        return shift(now, offset, true);
    }
    if let Some((day, offset)) = match words {
        [day, "in", offset @ ..] => Some((*day, offset)),
        [day, "next", "week"] => Some((*day, &["1", "week"][..])),
        _ => None,
    } {
        let day = weekday(day)?;
        let [_, "week" | "weeks"] = offset else {
            return None;
        };
        let (within, _) = shift(now, offset, true)?;
        let monday = start_of("week", within.date())?;
        let day = monday.checked_add(Span::new().days(day.to_monday_zero_offset()));
        return Some((start_of_day(day.ok()?, now)?, false));
    }
    let separator = words
        .iter()
        .position(|word| matches!(*word, "from" | "after" | "before" | "+" | "-"))?;
    let (left, right) = (&words[..separator], &words[separator + 1..]);
    match words[separator] {
        "+" => shifted(left, right, true),
        "-" => shifted(left, right, false),
        "before" => shifted(right, left, false),
        _ => shifted(right, left, true),
    }
}

fn shift(base: &ZonedDateTime, offset: &[&str], is_later: bool) -> Option<(ZonedDateTime, bool)> {
    if let [count, "workday" | "workdays" | "weekday" | "weekdays"] = offset {
        let count: u32 = count.parse().ok().filter(|count| *count <= MAX_WORKDAYS)?;
        let step = Span::new().days(if is_later { 1 } else { -1 });
        let mut day = base.clone();
        let mut left = count;
        while left > 0 {
            day = day.checked_add(step).ok()?;
            left -= u32::from(day.weekday().to_monday_zero_offset() < 5);
        }
        return Some((day, false));
    }
    let (span, has_time) = duration(offset)?;
    let moment = if is_later {
        base.checked_add(span)
    } else {
        base.checked_sub(span)
    };
    Some((moment.ok()?, has_time))
}

/// Only words nobody would type to find an app; `monday` alone is one.
fn bare_day(words: &[&str], now: &ZonedDateTime) -> Option<(ZonedDateTime, bool)> {
    let is_date = matches!(
        words,
        ["today" | "tomorrow" | "yesterday"]
            | ["next" | "last" | "this", _]
            | ["day", "after" | "before", _]
            | ["end", "of", ..]
    );
    if !is_date {
        return None;
    }
    let moment = moment_named(words, now, Occurrence::ThisYear)?;
    Some((moment.at, moment.has_time))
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

fn moment_named(words: &[&str], now: &ZonedDateTime, occurrence: Occurrence) -> Option<Moment> {
    if words == ["now"] {
        return Some(Moment {
            at: now.clone(),
            has_time: true,
        });
    }
    if let Some(at) = timestamp(words, now, occurrence) {
        return Some(Moment { at, has_time: true });
    }
    let today = now.date();
    if let Some(date) = date_named(words, today, occurrence) {
        return Some(Moment {
            at: start_of_day(date, now)?,
            has_time: false,
        });
    }
    let (time, date) = time_and_date(words)?;
    let occurrence = match occurrence {
        Occurrence::ThisYear if is_weekday(date) => Occurrence::Next(now),
        _ => occurrence,
    };
    let at = |date: Date| local_moment(date.to_datetime(time), now, occurrence);
    let moment = if date.is_empty() {
        match occurrence {
            Occurrence::Next(start) => {
                let moment = at(start.date())?;
                if moment < *start {
                    at(start.date().tomorrow().ok()?)?
                } else {
                    moment
                }
            }
            Occurrence::Previous(_) if at(today)? > *now => at(today.yesterday().ok()?)?,
            _ => at(today)?,
        }
    } else {
        let named = |occurrence| at(date_named(date, today, occurrence)?);
        let day = Span::new().days(1);
        // Whether the day of `start` itself counts depends on the time.
        match occurrence {
            Occurrence::Next(start) => {
                let (before, after) = (start.checked_sub(day).ok()?, start.checked_add(day).ok()?);
                named(Occurrence::Next(&before))
                    .filter(|moment| moment >= start)
                    .or_else(|| named(Occurrence::Next(&after)))?
            }
            Occurrence::Previous(start) => {
                let (before, after) = (start.checked_sub(day).ok()?, start.checked_add(day).ok()?);
                named(Occurrence::Previous(&after))
                    .filter(|moment| moment <= start)
                    .or_else(|| named(Occurrence::Previous(&before)))?
            }
            Occurrence::ThisYear => named(occurrence)?,
        }
    };
    Some(Moment {
        at: moment,
        has_time: true,
    })
}

/// `2026-12-24T09:00`, in local time unless it names an offset.
fn timestamp(words: &[&str], now: &ZonedDateTime, occurrence: Occurrence) -> Option<ZonedDateTime> {
    let [text] = words else {
        return None;
    };
    if !text.contains('t') {
        return None;
    }
    match text.parse::<Timestamp>() {
        Ok(timestamp) => Some(timestamp.to_zoned_datetime(now.time_zone().clone())),
        Err(_) => local_moment(text.parse().ok()?, now, occurrence),
    }
}

fn local_moment(
    local: DateTime,
    now: &ZonedDateTime,
    occurrence: Occurrence,
) -> Option<ZonedDateTime> {
    let zone = now.time_zone();
    // An hour happens twice when the clocks go back.
    let ambiguous = zone.to_ambiguous_timestamp(local);
    let (first, second) = (ambiguous.compatible().ok()?, ambiguous.later().ok()?);
    let moment = match occurrence {
        Occurrence::Next(start) if first < start.timestamp() => second,
        Occurrence::Previous(start) if second <= start.timestamp() => second,
        _ => first,
    };
    Some(moment.to_zoned_datetime(zone.clone()))
}

fn start_of_day(date: Date, now: &ZonedDateTime) -> Option<ZonedDateTime> {
    date.to_zoned_datetime(now.time_zone().clone()).ok()
}

/// `monday` and `monday 9am`, which come again every week.
fn is_weekday(words: &[&str]) -> bool {
    let date = time_and_date(words).map_or(words, |(_, date)| date);
    matches!(date, [name] if weekday(name).is_some())
}

/// Splits `5pm tomorrow` and `friday at 17:30`.
fn time_and_date<'a, 'b>(words: &'a [&'b str]) -> Option<(Time, &'a [&'b str])> {
    let words = words.strip_prefix(&["at"]).unwrap_or(words);
    if let Some(found) = leading_time(words) {
        return Some(found);
    }
    let length = if matches!(words, [.., "am" | "pm"]) {
        2
    } else {
        1
    };
    let (date, time) = words.split_at_checked(words.len().checked_sub(length)?)?;
    let (time, _) = leading_time(time)?;
    Some((time, date.strip_suffix(&["at"]).unwrap_or(date)))
}

/// Which year a date without one refers to.
#[derive(Clone, Copy)]
enum Occurrence<'a> {
    ThisYear,
    /// The first one from then on.
    Next(&'a ZonedDateTime),
    /// The last one up to then.
    Previous(&'a ZonedDateTime),
}

fn date_named(words: &[&str], today: Date, occurrence: Occurrence) -> Option<Date> {
    let start = match occurrence {
        Occurrence::Next(start) | Occurrence::Previous(start) => start.date(),
        Occurrence::ThisYear => today,
    };
    match words {
        ["today" | "now"] => return Some(today),
        ["tomorrow"] => return today.tomorrow().ok(),
        ["yesterday"] => return today.yesterday().ok(),
        ["day", "after", "tomorrow"] => return today.tomorrow().ok()?.tomorrow().ok(),
        ["day", "before", "yesterday"] => return today.yesterday().ok()?.yesterday().ok(),
        ["end", "of", period] | ["end", "of", "this", period] => return end_of(period, today),
        ["end", "of", "next", period] => {
            return end_of(period, end_of(period, today)?.tomorrow().ok()?);
        }
        ["next", name] => {
            return match weekday(name) {
                Some(day) => today.nth_weekday(1, day).ok(),
                None => end_of(name, today)?.tomorrow().ok(),
            };
        }
        ["last", name] => {
            return match weekday(name) {
                Some(day) => today.nth_weekday(-1, day).ok(),
                None => start_of(name, start_of(name, today)?.yesterday().ok()?),
            };
        }
        ["this", name] => {
            return today.yesterday().ok()?.nth_weekday(1, weekday(name)?).ok();
        }
        [name] => {
            if let Some(day) = weekday(name) {
                let nth = match occurrence {
                    Occurrence::Previous(_) => -1,
                    Occurrence::ThisYear | Occurrence::Next(_) => 1,
                };
                return start.nth_weekday(nth, day).ok();
            }
        }
        _ => {}
    }
    if let Some(this_year) = holiday(words, start.year()) {
        return match occurrence {
            Occurrence::Previous(_) if this_year > start => holiday(words, start.year() - 1),
            Occurrence::Next(_) | Occurrence::ThisYear if this_year < start => {
                holiday(words, start.year() + 1)
            }
            _ => Some(this_year),
        };
    }
    if let [name @ .., year] = words
        && let Some(date) = year_number(year).and_then(|year| holiday(name, year))
    {
        return Some(date);
    }
    let (month, day, year) = match words {
        [date] => match month_number(date) {
            Some(month) => (month, 1, None),
            None => return written_date(date),
        },
        [month, year] if month_number(month).is_some() && year_number(year).is_some() => {
            (month_number(month)?, 1, year_number(year))
        }
        [first, second, rest @ ..] => {
            let (month, day) = month_number(first)
                .zip(day_number(second))
                .or_else(|| month_number(second).zip(day_number(first)))?;
            let year = match rest {
                [] => None,
                [year] => Some(year_number(year)?),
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
    // Around 2100, two leap days are eight years apart.
    let years = 0..=8;
    match occurrence {
        Occurrence::Next(_) => years
            .filter_map(|years| in_year(start.year() + years))
            .find(|date| *date >= start),
        Occurrence::Previous(_) => years
            .filter_map(|years| in_year(start.year() - years))
            .find(|date| *date <= start),
        Occurrence::ThisYear => in_year(start.year()),
    }
}

/// `2026-12-24`, `24.12.2026`, and slashes when they can mean only one date.
fn written_date(text: &str) -> Option<Date> {
    if let Ok(date) = text.parse() {
        return Some(date);
    }
    let separator = if text.contains('.') { '.' } else { '/' };
    let mut parts = text.split(separator);
    let (first, second, year) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (first, second): (i8, i8) = (first.parse().ok()?, second.parse().ok()?);
    let (day, month) = if separator == '.' || first > 12 {
        (first, second)
    } else if second > 12 || first == second {
        (second, first)
    } else {
        return None;
    };
    Date::new(year_number(year)?, month, day).ok()
}

fn year_number(text: &str) -> Option<i16> {
    (text.len() == 4).then(|| text.parse().ok())?
}

fn start_of(period: &str, date: Date) -> Option<Date> {
    match period {
        "week" => {
            let past = Span::new().days(date.weekday().to_monday_zero_offset());
            date.checked_sub(past).ok()
        }
        "month" => Some(date.first_of_month()),
        "year" => Some(date.first_of_year()),
        _ => None,
    }
}

fn end_of(period: &str, date: Date) -> Option<Date> {
    match period {
        "week" => start_of("week", date)?
            .checked_add(Span::new().days(6))
            .ok(),
        "month" => Some(date.last_of_month()),
        "year" => Some(date.last_of_year()),
        _ => None,
    }
}

fn holiday(words: &[&str], year: i16) -> Option<Date> {
    let words = words.strip_suffix(&["day"]).unwrap_or(words);
    let fixed = |month, day| Date::new(year, month, day).ok();
    let thanksgiving = || {
        fixed(11, 1)?
            .nth_weekday_of_month(4, Weekday::Thursday)
            .ok()
    };
    match words {
        ["christmas" | "xmas"] => fixed(12, 25),
        ["christmas" | "xmas", "eve"] => fixed(12, 24),
        ["boxing"] => fixed(12, 26),
        ["new", "year" | "years" | "year's"] => fixed(1, 1),
        ["new", "year" | "years" | "year's", "eve"] => fixed(12, 31),
        ["halloween"] => fixed(10, 31),
        ["valentine" | "valentines" | "valentine's"] => fixed(2, 14),
        ["easter"] | ["easter", "sunday"] => easter(year),
        ["easter", "monday"] => easter(year)?.tomorrow().ok(),
        ["good", "friday"] => easter(year)?.checked_sub(Span::new().days(2)).ok(),
        ["thanksgiving"] => thanksgiving(),
        ["black", "friday"] => thanksgiving()?.tomorrow().ok(),
        _ => None,
    }
}

/// The Gregorian reckoning, counted in days from 28 March.
fn easter(year: i16) -> Option<Date> {
    let years = i32::from(year);
    let century = years / 100;
    let golden = years % 19;
    let epact = (century - century / 4 - (8 * century + 13) / 25 + 19 * golden + 15) % 30;
    let moon = epact - epact / 28 * (1 - 29 / (epact + 1) * ((21 - golden) / 11));
    let weekday = (years + years / 4 + moon + 2 - century + century / 4) % 7;
    let start = Date::new(year, 3, 28).ok()?;
    start.checked_add(Span::new().days(moon - weekday)).ok()
}

fn day_number(text: &str) -> Option<i8> {
    let text = text.trim_end_matches(',');
    let digits = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|suffix| text.strip_suffix(suffix))
        .unwrap_or(text);
    digits.trim_end_matches('.').parse().ok()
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
        at_time(query, "2026-12-24T10:30:00[Europe/Berlin]")
    }

    fn at_time(query: &str, now: &str) -> Option<(String, String)> {
        let now: ZonedDateTime = now.parse().unwrap();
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
            ("time in tokyo", "18:30", "Today, 24 Dec, GMT+9"),
            ("Time in New York?", "04:30", "Today, 24 Dec, GMT-5"),
            ("india time", "15:00", "Today, 24 Dec, GMT+5:30"),
            ("5pm to tokyo", "01:00", "Tomorrow, 25 Dec, GMT+9"),
            ("5 pm london in berlin", "18:00", "Today, 24 Dec, GMT+1"),
            ("17:45 ist to pst", "04:15", "Today, 24 Dec, GMT-8"),
            ("12am utc in new delhi", "05:30", "Today, 24 Dec, GMT+5:30"),
            ("what time is it in tokyo?", "18:30", "Today, 24 Dec, GMT+9"),
            ("time tokyo", "18:30", "Today, 24 Dec, GMT+9"),
            ("time in gmt+5", "14:30", "Today, 24 Dec, GMT+5"),
            ("time in UTC-3:30", "06:00", "Today, 24 Dec, GMT-3:30"),
            ("5pm to tokyo time", "01:00", "Tomorrow, 25 Dec, GMT+9"),
            ("5pm est", "23:00", "Your time"),
            ("10pm ist", "17:30", "Your time"),
            ("8pm est", "02:00", "Your time, Tomorrow, 25 Dec"),
            ("9 am tokyo time", "01:00", "Your time"),
            ("now in india", "15:00", "Today, 24 Dec, GMT+5:30"),
            ("now in london", "09:30", "Today, 24 Dec, GMT+0"),
            ("now in delaware", "04:30", "Today, 24 Dec, GMT-5"),
            ("now in Ludhiana", "15:00", "Today, 24 Dec, GMT+5:30"),
            ("time in ontario", "04:30", "Today, 24 Dec, GMT-5"),
            ("time in cologne", "10:30", "Today, 24 Dec, GMT+1"),
            ("time in köln", "10:30", "Today, 24 Dec, GMT+1"),
            ("now in nice", "10:30", "Today, 24 Dec, GMT+1"),
            ("texas time", "03:30", "Today, 24 Dec, GMT-6"),
            (
                "5pm delaware in delhi",
                "03:30",
                "Tomorrow, 25 Dec, GMT+5:30",
            ),
            ("9pm to hawaii", "10:00", "Today, 24 Dec, GMT-10"),
            ("time difference tokyo", "8 h", "JST is ahead of CET"),
            (
                "time difference between new york and delhi",
                "10 h 30 min",
                "EST is behind IST",
            ),
        ]);
    }

    #[test]
    fn every_listed_zone_exists() {
        for line in PLACES.lines().skip(1) {
            let zone = line.split('\t').next().unwrap();
            assert!(TimeZone::get(zone).is_ok(), "{zone}");
        }
        for (name, zone) in SHORT_NAMES {
            assert!(TimeZone::get(zone).is_ok(), "{name}");
        }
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
            ("3 weeks from tuesday", "Tue, 19 Jan 2027", "In 26 days"),
            ("2 days before christmas", "Wed, 23 Dec 2026", "Yesterday"),
            ("3 days after monday", "Thu, 31 Dec 2026", "In 7 days"),
            ("friday in 2 weeks", "Fri, 8 Jan 2027", "In 15 days"),
            ("tuesday next week", "Tue, 29 Dec 2026", "In 5 days"),
            ("5pm + 3h", "Thu, 24 Dec 2026, 20:00", "Today"),
            (
                "tomorrow at 9am - 30 min",
                "Fri, 25 Dec 2026, 08:30",
                "Tomorrow",
            ),
            ("today + 3 business days", "Tue, 29 Dec 2026", "In 5 days"),
            ("end of month", "Thu, 31 Dec 2026", "In 7 days"),
            ("next month", "Fri, 1 Jan 2027", "In 8 days"),
            ("last week", "Mon, 14 Dec 2026", "10 days ago"),
            ("day after tomorrow", "Sat, 26 Dec 2026", "In 2 days"),
        ]);
    }

    #[test]
    fn counts_between_dates() {
        check(&[
            ("days until christmas", "1 day", "Fri, 25 Dec 2026"),
            ("days until 24 dec", "0 days", "Thu, 24 Dec 2026"),
            ("how many days until 1 mar", "67 days", "Mon, 1 Mar 2027"),
            ("weeks until dec 31st", "1 week", "Thu, 31 Dec 2026"),
            ("days since 25 dec", "364 days", "Thu, 25 Dec 2025"),
            ("years since 2000-12-24", "26 years", "Sun, 24 Dec 2000"),
            ("until new year", "8 days", "Fri, 1 Jan 2027"),
            ("days between 1 jan and 1 feb", "31 days", "Thu, 1 Jan 2026"),
            (
                "days between 20 dec and 5 jan",
                "16 days",
                "Sun, 20 Dec 2026",
            ),
            ("2027-01-01 - today", "8 days", "Thu, 24 Dec 2026"),
            ("days till tuesday", "5 days", "Tue, 29 Dec 2026"),
            ("how long until friday", "1 day", "Fri, 25 Dec 2026"),
            ("days till thursday", "7 days", "Thu, 31 Dec 2026"),
            ("days since monday", "3 days", "Mon, 21 Dec 2026"),
            ("days until march", "67 days", "Mon, 1 Mar 2027"),
            ("days until march 2028", "433 days", "Wed, 1 Mar 2028"),
            ("days until 24.12.2027", "365 days", "Fri, 24 Dec 2027"),
            ("days until 12/31/2026", "7 days", "Thu, 31 Dec 2026"),
            ("days left in the year", "7 days", "Thu, 31 Dec 2026"),
            ("days until easter", "94 days", "Sun, 28 Mar 2027"),
            ("days until thanksgiving", "336 days", "Thu, 25 Nov 2027"),
            ("days until christmas 2027", "366 days", "Sat, 25 Dec 2027"),
            ("days since new year", "357 days", "Thu, 1 Jan 2026"),
            ("workdays until 1 jan", "6 workdays", "Fri, 1 Jan 2027"),
            (
                "business days until sunday",
                "2 workdays",
                "Sun, 27 Dec 2026",
            ),
        ]);
    }

    #[test]
    fn counts_from_a_single_date() {
        check(&[
            ("days from 18 oct", "67 days", "Sun, 18 Oct 2026"),
            ("how many days from 25 dec", "364 days", "Thu, 25 Dec 2025"),
            ("days from 18 oct 2027", "298 days", "Mon, 18 Oct 2027"),
            ("days from 18 oct to today", "67 days", "Sun, 18 Oct 2026"),
            ("days from 18 oct and today", "67 days", "Sun, 18 Oct 2026"),
            ("days from 29 feb", "1029 days", "Thu, 29 Feb 2024"),
            (
                "hours from thursday 9am",
                "1.5 hours",
                "Thu, 24 Dec 2026, 09:00",
            ),
            ("weeks from 3 dec", "3 weeks", "Thu, 3 Dec 2026"),
            ("hours from 9am", "1.5 hours", "Thu, 24 Dec 2026, 09:00"),
            ("a week from monday", "Mon, 4 Jan 2027", "In 11 days"),
        ]);
    }

    #[test]
    fn the_end_of_a_range_follows_its_start() {
        for (now, query, value) in [
            (
                "2026-01-01T10:30",
                "days between 20 dec and 5 jan",
                "16 days",
            ),
            (
                "2026-07-01T10:30",
                "days between 20 dec and 5 jan",
                "16 days",
            ),
            (
                "2026-01-01T10:30",
                "days between boxing day and new year",
                "6 days",
            ),
            (
                "2026-12-26T10:30",
                "days between friday and monday",
                "3 days",
            ),
            (
                "2026-12-24T02:00",
                "hours between tomorrow 10pm and 6am",
                "8 hours",
            ),
            (
                "2026-12-24T10:30",
                "days between tomorrow and today",
                "-1 day",
            ),
            (
                "2026-01-01T10:30",
                "days between 20 dec 2026 and 5 jan 2026",
                "-349 days",
            ),
        ] {
            let answer = at_time(query, &format!("{now}[Europe/Berlin]"));
            assert_eq!(answer.unwrap().0, value, "{query} on {now}");
        }
    }

    #[test]
    fn a_range_from_a_weekday_reaches_back() {
        check(&[
            (
                "days between monday and today",
                "3 days",
                "Mon, 21 Dec 2026",
            ),
            (
                "days from monday to yesterday",
                "2 days",
                "Mon, 21 Dec 2026",
            ),
            ("days from thursday to today", "7 days", "Thu, 17 Dec 2026"),
            (
                "workdays from friday to today",
                "4 workdays",
                "Fri, 18 Dec 2026",
            ),
            (
                "days from friday to 20 dec 2026",
                "2 days",
                "Fri, 18 Dec 2026",
            ),
            (
                "hours from thursday 9am to now",
                "1.5 hours",
                "Thu, 24 Dec 2026, 09:00",
            ),
            (
                "hours from thursday 5pm to now",
                "161.5 hours",
                "Thu, 17 Dec 2026, 17:00",
            ),
            (
                "hours from 9am monday to now",
                "73.5 hours",
                "Mon, 21 Dec 2026, 09:00",
            ),
            ("days from monday to tomorrow", "4 days", "Mon, 21 Dec 2026"),
            (
                "days from monday to 20 dec 2026",
                "6 days",
                "Mon, 14 Dec 2026",
            ),
            (
                "days from monday to 20 jan 2027",
                "23 days",
                "Mon, 28 Dec 2026",
            ),
            ("days from friday to monday", "3 days", "Fri, 25 Dec 2026"),
            ("days from friday to tomorrow", "0 days", "Fri, 25 Dec 2026"),
            ("days from today to monday", "4 days", "Thu, 24 Dec 2026"),
            (
                "days from next monday to today",
                "-4 days",
                "Mon, 28 Dec 2026",
            ),
            (
                "days between christmas and today",
                "-1 day",
                "Fri, 25 Dec 2026",
            ),
        ]);
    }

    #[test]
    fn counts_hours_and_minutes() {
        check(&[
            ("hours until 5pm", "6.5 hours", "Thu, 24 Dec 2026, 17:00"),
            ("time until 17:00", "6 h 30 min", "Thu, 24 Dec 2026, 17:00"),
            ("minutes till noon", "90 minutes", "Thu, 24 Dec 2026, 12:00"),
            ("time until 9am", "22 h 30 min", "Fri, 25 Dec 2026, 09:00"),
            ("hours until tomorrow", "13.5 hours", "Fri, 25 Dec 2026"),
            (
                "how long until friday at 5 pm",
                "1 day 6 h 30 min",
                "Fri, 25 Dec 2026, 17:00",
            ),
            ("time since 9am", "1 h 30 min", "Thu, 24 Dec 2026, 09:00"),
            ("9am to 5:30pm", "8 h 30 min", "09:00 to 17:30"),
            ("22:00 - 06:15", "8 h 15 min", "22:00 to 06:15"),
            ("hours between 9am and 5pm", "8 h", "09:00 to 17:00"),
        ]);
    }

    #[test]
    fn the_time_decides_whether_today_counts() {
        check(&[
            (
                "hours since thursday 9am",
                "1.5 hours",
                "Thu, 24 Dec 2026, 09:00",
            ),
            (
                "hours since thursday 5pm",
                "161.5 hours",
                "Thu, 17 Dec 2026, 17:00",
            ),
            (
                "hours until thursday 5pm",
                "6.5 hours",
                "Thu, 24 Dec 2026, 17:00",
            ),
            (
                "hours until thursday 9am",
                "166.5 hours",
                "Thu, 31 Dec 2026, 09:00",
            ),
            (
                "days since 24 dec 5pm",
                "364.7 days",
                "Wed, 24 Dec 2025, 17:00",
            ),
            (
                "days until christmas eve 9am",
                "364.9 days",
                "Fri, 24 Dec 2027, 09:00",
            ),
            (
                "hours since thursday 10:30",
                "0 hours",
                "Thu, 24 Dec 2026, 10:30",
            ),
            (
                "hours until thursday 10:30",
                "0 hours",
                "Thu, 24 Dec 2026, 10:30",
            ),
            (
                "hours since christmas eve 5pm",
                "8753.5 hours",
                "Wed, 24 Dec 2025, 17:00",
            ),
            (
                "hours until christmas eve 5pm",
                "6.5 hours",
                "Thu, 24 Dec 2026, 17:00",
            ),
            (
                "hours from now to thursday 5pm",
                "6.5 hours",
                "Thu, 24 Dec 2026, 10:30",
            ),
            (
                "hours between thursday 9am and thursday 5pm",
                "8 hours",
                "Thu, 31 Dec 2026, 09:00",
            ),
            ("thursday 5pm + 1h", "Thu, 24 Dec 2026, 18:00", "Today"),
            (
                "hours since monday 9am",
                "73.5 hours",
                "Mon, 21 Dec 2026, 09:00",
            ),
            (
                "hours since today 5pm",
                "-6.5 hours",
                "Thu, 24 Dec 2026, 17:00",
            ),
        ]);
    }

    #[test]
    fn an_hour_that_repeats_counts_twice() {
        for (now, query, value) in [
            (
                "2026-10-25T01:45+02:00",
                "minutes until 25 oct 2:30",
                "45 minutes",
            ),
            (
                "2026-10-25T02:45+02:00",
                "minutes until 25 oct 2:30",
                "45 minutes",
            ),
            (
                "2026-10-25T02:15+01:00",
                "minutes until sunday 2:30",
                "15 minutes",
            ),
            ("2026-10-25T02:45+02:00", "time until 2:30", "45 min"),
            (
                "2026-10-25T02:45+02:00",
                "minutes until 2026-10-25T02:30",
                "45 minutes",
            ),
            (
                "2026-10-25T02:45+02:00",
                "minutes until 2026-10-25T02:30+02:00",
                "-15 minutes",
            ),
            (
                "2026-10-25T02:45+01:00",
                "minutes since 2026-10-25T02:30",
                "15 minutes",
            ),
            (
                "2026-10-25T02:30+02:00",
                "minutes until 25 oct 2:30",
                "0 minutes",
            ),
            (
                "2026-10-25T02:45+02:00",
                "minutes since 25 oct 2:30",
                "15 minutes",
            ),
            (
                "2026-10-25T02:45+01:00",
                "minutes since 25 oct 2:30",
                "15 minutes",
            ),
            (
                "2026-10-25T02:30+01:00",
                "minutes since 25 oct 2:30",
                "0 minutes",
            ),
            ("2026-10-25T10:00+01:00", "time since 2:30", "7 h 30 min"),
            (
                "2026-03-29T01:30+01:00",
                "minutes until 29 mar 2:30",
                "60 minutes",
            ),
            (
                "2026-03-29T04:00+02:00",
                "minutes since 29 mar 2:30",
                "30 minutes",
            ),
        ] {
            let answer = at_time(query, &format!("{now}[Europe/Berlin]"));
            assert_eq!(answer.unwrap().0, value, "{query} on {now}");
        }
    }

    #[test]
    fn timestamps_keep_their_time() {
        check(&[
            (
                "hours since 2026-12-24T09:00",
                "1.5 hours",
                "Thu, 24 Dec 2026, 09:00",
            ),
            (
                "hours until 2026-12-25T09:00:00",
                "22.5 hours",
                "Fri, 25 Dec 2026, 09:00",
            ),
            (
                "hours since 2026-12-24T09:00Z",
                "0.5 hours",
                "Thu, 24 Dec 2026, 10:00",
            ),
            (
                "hours since 2026-12-24T09:00+05:30",
                "6 hours",
                "Thu, 24 Dec 2026, 04:30",
            ),
            (
                "2026-12-25T09:00 - 2026-12-24T09:00",
                "1 day",
                "Thu, 24 Dec 2026, 09:00",
            ),
            (
                "2026-12-25T17:30 - 2026-12-24T09:00",
                "1 day 8 h 30 min",
                "Thu, 24 Dec 2026, 09:00",
            ),
            (
                "what day is 2026-12-24T23:30+00:00",
                "Friday",
                "Fri, 25 Dec 2026",
            ),
            (
                "2026-12-24T09:00 + 1 day",
                "Fri, 25 Dec 2026, 09:00",
                "Tomorrow",
            ),
        ]);
    }

    #[test]
    fn finds_the_nearest_leap_day() {
        check(&[
            ("days since 29 feb", "1029 days", "Thu, 29 Feb 2024"),
            ("days until feb 29", "432 days", "Tue, 29 Feb 2028"),
        ]);
        for (now, query, value) in [
            ("2028-02-29T10:30", "days since 29 feb", "0 days"),
            ("2096-03-01T10:30", "days until 29 feb", "2920 days"),
            ("2104-02-28T10:30", "days since 29 feb", "2920 days"),
            (
                "2026-12-24T10:30",
                "days between 1 feb and 29 feb",
                "758 days",
            ),
        ] {
            let answer = at_time(query, &format!("{now}[Europe/Berlin]"));
            assert_eq!(answer.unwrap().0, value, "{query} on {now}");
        }
    }

    #[test]
    fn answers_calendar_questions() {
        check(&[
            ("when is easter 2026", "Sun, 5 Apr 2026", "263 days ago"),
            ("when is black friday", "Fri, 26 Nov 2027", "In 337 days"),
            ("what day is 25 dec", "Friday", "Fri, 25 Dec 2026"),
            ("day of the week 24 dec 2000", "Sunday", "Sun, 24 Dec 2000"),
            ("what day was 90 days ago", "Friday", "Fri, 25 Sep 2026"),
            ("what day is it", "Thu, 24 Dec 2026", "Today"),
            ("week number", "52", "Thu, 24 Dec 2026"),
            ("what week is it", "52", "Thu, 24 Dec 2026"),
            ("days in february 2028", "29 days", "February 2028"),
        ]);
    }

    #[test]
    fn reckons_easter() {
        for (year, date) in [
            (1961, "1961-04-02"),
            (2000, "2000-04-23"),
            (2024, "2024-03-31"),
            (2025, "2025-04-20"),
            (2038, "2038-04-25"),
            (2049, "2049-04-18"),
        ] {
            assert_eq!(easter(year), Some(date.parse().unwrap()), "{year}");
        }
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
            "days since 31 feb",
            "days until 30 feb",
            "from",
            "days until",
            "today - ",
            "notes - work",
            "2026-12-24",
            "99999999999 days ago",
            "docs to pdf",
            "easter",
            "christmas",
            "what",
            "when",
            "when harry met sally",
            "date",
            "time machine",
            "nice time",
            "reading time",
            "real time",
            "now playing",
            "now in",
            "time",
            "real time strategy",
            "week",
            "days gone",
            "this",
            "this war of mine",
            "last of us",
            "next friday movie",
            "end of",
            "before sunrise",
            "since",
            "sat - sun",
            "9 to 5",
            "days till",
            "days until 1/2/2027",
            "friday night",
            "from friday",
            "thursday 5pm - thursday 9am",
            "week from monday",
            "days from",
            "days from hell",
            "days from 18 oct to",
            "99999 workdays ago",
        ] {
            assert_eq!(at(query), None, "{query}");
        }
    }
}

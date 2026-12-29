//! What the user opened, to offer it again before anything is typed and to rank
//! it higher in searches.

use crate::plugins::clipboard::day_name;
use crate::plugins::file_search;
use crate::stored;
use api::{ApiError, Command, FormerUse, MetadataItem, Source, StorageApi, Uses};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

const STORAGE_KEY: &str = "usage";
/// Says that the counts of the file index are in here.
const TAKEN_OVER_KEY: &str = "usage-has-files";
const MAX_ENTRIES: usize = 1000;
const HALF_LIFE_SECONDS: f64 = 30.0 * 24.0 * 60.0 * 60.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Used {
    command: Command,
    /// Whose result it was.
    #[serde(default)]
    plugin_id: Option<String>,
    count: u32,
    /// How much it was used, as of `last_opened`. It halves every 30 days, and
    /// was not stored up to 0.9.
    #[serde(default)]
    score: f64,
    last_opened: String,
}

impl Used {
    fn last_opened(&self) -> Option<Timestamp> {
        let time: ZonedDateTime = self.last_opened.parse().ok()?;
        Some(time.timestamp())
    }

    fn score_at(&self, now: Timestamp) -> f64 {
        let age = self
            .last_opened()
            .map_or(0.0, |last| now.duration_since(last).as_secs_f64());
        self.score * 0.5_f64.powf(age.max(0.0) / HALF_LIFE_SECONDS)
    }
}

/// Most recently used first.
pub struct Usage {
    storage: Arc<dyn StorageApi>,
    entries: RefCell<Vec<Used>>,
    /// As of the last change. All of them fade alike, so their order stays.
    uses: RefCell<Rc<Uses>>,
}

impl Usage {
    pub fn open(storage: Arc<dyn StorageApi>) -> Self {
        let mut entries: Vec<Used> =
            stored::load(storage.as_ref(), STORAGE_KEY).unwrap_or_default();
        for used in &mut entries {
            if used.score == 0.0 {
                used.score = f64::from(used.count);
            }
            if used.command.source == Source::default() {
                used.command.source = source_before(&used.command.kind);
            }
        }
        Self {
            storage,
            uses: RefCell::new(uses_of(&entries)),
            entries: RefCell::new(entries),
        }
    }

    pub fn uses(&self) -> Rc<Uses> {
        self.uses.borrow().clone()
    }

    /// Works once. Files opened from the root search were counted here as well.
    pub fn take_over(&self, files: Vec<FormerUse>) {
        if files.is_empty() || self.storage.load(TAKEN_OVER_KEY).is_some() {
            return;
        }
        let mut entries = self.entries.borrow_mut();
        for file in files {
            let time = Timestamp::from_second(file.last_used as i64).unwrap_or_default();
            let former = Used {
                command: file_search::command(file.path),
                plugin_id: Some(file_search::ID.to_string()),
                count: file.count,
                score: f64::from(file.count),
                last_opened: time.to_zoned_datetime(TimeZone::system()).to_string(),
            };
            let known = entries
                .iter_mut()
                .find(|used| used.command.id == former.command.id);
            let Some(known) = known else {
                entries.push(former);
                continue;
            };
            known.count = known.count.max(former.count);
            known.score = known.score.max(former.score);
            if known.last_opened() < former.last_opened() {
                known.last_opened = former.last_opened;
            }
        }
        entries.sort_by_cached_key(|used| Reverse(used.last_opened()));
        drop_least_used(&mut entries);
        if self.save(&entries).is_ok() {
            let _ = self.storage.save(TAKEN_OVER_KEY, "true");
        }
    }

    /// Without a plugin, it stays that of the last time.
    pub fn record(&self, command: Command, plugin_id: Option<String>) {
        let mut entries = self.entries.borrow_mut();
        let previous = entries
            .iter()
            .position(|used| used.command.id == command.id);
        let previous = previous.map(|position| entries.remove(position));
        let count = previous.as_ref().map_or(0, |used| used.count);
        let now = ZonedDateTime::now();
        let score = previous
            .as_ref()
            .map_or(0.0, |used| used.score_at(now.timestamp()));
        let used = Used {
            command,
            plugin_id: plugin_id.or(previous.and_then(|used| used.plugin_id)),
            count: count.saturating_add(1),
            score: score + 1.0,
            last_opened: now.to_string(),
        };
        entries.insert(0, used);
        drop_least_used(&mut entries);
        // Not worth interrupting anyone for.
        let _ = self.save(&entries);
    }

    pub fn plugin_of(&self, id: &str) -> Option<String> {
        let entries = self.entries.borrow();
        let used = entries.iter().find(|used| used.command.id == id)?;
        used.plugin_id.clone()
    }

    pub fn forget(&self, id: &str) {
        let mut entries = self.entries.borrow_mut();
        let before = entries.len();
        entries.retain(|used| used.command.id != id);
        if entries.len() != before {
            let _ = self.save(&entries);
        }
    }

    fn save(&self, entries: &[Used]) -> Result<(), ApiError> {
        self.uses.replace(uses_of(entries));
        let text = serde_json::to_string(entries).map_err(|e| ApiError::Plugin(e.to_string()))?;
        self.storage.save(STORAGE_KEY, &text)
    }

    /// The first `max` that `choose` makes something of, from the command and
    /// the plugin it came from.
    pub fn recent(
        &self,
        max: usize,
        choose: impl Fn(&Command, Option<&str>) -> Option<Command>,
    ) -> Vec<Command> {
        let entries = self.entries.borrow();
        let chosen = entries
            .iter()
            .filter_map(|used| choose(&used.command, used.plugin_id.as_deref()));
        chosen.take(max).collect()
    }

    pub fn facts(&self, id: &str) -> Vec<MetadataItem> {
        let entries = self.entries.borrow();
        let Some(used) = entries.iter().find(|used| used.command.id == id) else {
            return Vec::new();
        };
        let item = |label: &str, value: String| MetadataItem {
            label: label.to_string(),
            value,
        };
        let times = match used.count {
            1 => "Once".to_string(),
            count => format!("{count} times"),
        };
        let mut facts = vec![item("Opened", times)];
        if let Ok(last_used) = used.last_opened.parse::<ZonedDateTime>() {
            let day = day_name(last_used.date(), ZonedDateTime::now().date());
            facts.push(item("Last used", day));
        }
        facts
    }

    pub fn last_used(&self, commands: &[Command]) -> Vec<Option<String>> {
        let entries = self.entries.borrow();
        let mut times: HashMap<&str, Option<&Used>> = commands
            .iter()
            .map(|command| (command.id.as_str(), None))
            .collect();
        for used in entries.iter() {
            if let Some(time) = times.get_mut(used.command.id.as_str()) {
                *time = Some(used);
            }
        }
        let now = Timestamp::now();
        let found = commands.iter().map(|command| times[command.id.as_str()]);
        let found = found.map(|used| Some(ago(now.duration_since(used?.last_opened()?).as_secs())));
        found.collect()
    }
}

fn ago(seconds: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    const MONTH: i64 = 30 * DAY;
    let (length, name) = match seconds {
        ..MINUTE => return "Just now".to_string(),
        MINUTE..HOUR => (MINUTE, "minute"),
        HOUR..DAY => (HOUR, "hour"),
        DAY..MONTH => (DAY, "day"),
        MONTH.. => (MONTH, "month"),
    };
    match seconds / length {
        1 => format!("1 {name} ago"),
        count => format!("{count} {name}s ago"),
    }
}

/// Up to 0.9 only the label said what something was. Nothing on the page of a
/// plugin is stored, and files have labels of many kinds.
fn source_before(kind: &str) -> Source {
    match kind {
        "App" => Source::App,
        "System" => Source::SystemTool,
        "Command" => Source::Command,
        "Setting" => Source::WindowsSetting,
        "Quicklink" => Source::Quicklink,
        "Snippet" => Source::Snippet,
        _ => Source::File,
    }
}

/// Never the one opened last, which has had no time to be used more.
fn drop_least_used(entries: &mut Vec<Used>) {
    let now = Timestamp::now();
    while entries.len() > MAX_ENTRIES {
        let scores = entries.iter().map(|used| used.score_at(now)).enumerate();
        let least = scores.skip(1).min_by(|(_, a), (_, b)| a.total_cmp(b));
        let Some((position, _)) = least else {
            return;
        };
        entries.remove(position);
    }
}

fn uses_of(entries: &[Used]) -> Rc<Uses> {
    let now = Timestamp::now();
    let uses = entries.iter();
    let uses = uses.map(|used| (used.command.id.clone(), used.score_at(now)));
    Rc::new(uses.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemoryStorage;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn counts_and_orders_by_last_use() {
        let storage = Arc::new(MemoryStorage::default());
        let usage = Usage::open(storage.clone());
        for id in ["a", "b", "a"] {
            let command = Command {
                id: id.to_string(),
                ..Command::default()
            };
            usage.record(command, (id == "b").then(|| "plugin".to_string()));
        }
        let reopened = Usage::open(storage);
        let recent = |max| -> Vec<_> {
            let name = |c: &Command, plugin: Option<&str>| Command {
                title: format!("{} {}", c.id, plugin.unwrap_or("?")),
                ..Command::default()
            };
            let found = reopened.recent(max, |command, plugin| Some(name(command, plugin)));
            found.into_iter().map(|command| command.title).collect()
        };
        assert_eq!(recent(9), ["a ?", "b plugin"]);
        assert_eq!(recent(1), ["a ?"]);
        let values = |id| -> Vec<_> { reopened.facts(id).into_iter().map(|f| f.value).collect() };
        assert_eq!(values("a"), ["2 times", "Today"]);
        assert_eq!(values("b")[0], "Once");
        assert!((reopened.uses()["a"] - 2.0).abs() < 0.01);
        reopened.forget("a");
        assert!(values("a").is_empty());
        assert!(!reopened.uses().contains_key("a"));
    }

    fn days_ago(days: i64) -> Timestamp {
        Timestamp::from_second(Timestamp::now().as_second() - days * 24 * 60 * 60).unwrap()
    }

    #[test]
    fn uses_halve_every_30_days() {
        let storage = Arc::new(MemoryStorage::default());
        let stored = |id: &str, days| {
            let time = days_ago(days).to_zoned_datetime(TimeZone::UTC).to_string();
            let command = Command {
                id: id.to_string(),
                ..Command::default()
            };
            serde_json::json!({ "command": command, "count": 8, "last_opened": time })
        };
        let entries = serde_json::json!([stored("new", 0), stored("old", 60)]);
        storage.save(STORAGE_KEY, &entries.to_string()).unwrap();
        let usage = Usage::open(storage.clone());
        let score = |usage: &Usage, id: &str| (usage.uses()[id] * 10.0).round() as u32;
        assert_eq!((score(&usage, "new"), score(&usage, "old")), (80, 20));

        let command = usage.entries.borrow()[1].command.clone();
        usage.record(command, None);
        assert_eq!(score(&usage, "old"), 30);
        assert_eq!(usage.facts("old")[0].value, "9 times");
        assert_eq!(score(&Usage::open(storage), "old"), 30);
    }

    #[test]
    fn tells_how_long_ago_something_was_used() {
        for (seconds, expected) in [
            (-5, "Just now"),
            (59, "Just now"),
            (60, "1 minute ago"),
            (59 * 60 + 59, "59 minutes ago"),
            (60 * 60, "1 hour ago"),
            (4 * 24 * 60 * 60, "4 days ago"),
            (45 * 24 * 60 * 60, "1 month ago"),
        ] {
            assert_eq!(ago(seconds), expected);
        }
        let command = |id: &str| Command {
            id: id.to_string(),
            ..Command::default()
        };
        let usage = Usage::open(Arc::new(MemoryStorage::default()));
        usage.record(command("a"), None);
        let times = usage.last_used(&[command("new"), command("a")]);
        assert_eq!(times, [None, Some("Just now".to_string())]);
    }

    #[test]
    fn entries_without_a_source_get_it_from_their_old_label() {
        let storage = Arc::new(MemoryStorage::default());
        let labels = ["App", "System", "Command", "Setting", "PDF"];
        let entries = labels.map(|label| {
            let command = Command {
                kind: label.to_string(),
                ..Command::default()
            };
            let mut command = serde_json::to_value(command).unwrap();
            command.as_object_mut().unwrap().remove("source");
            let time = ZonedDateTime::now().to_string();
            serde_json::json!({ "command": command, "count": 1, "last_opened": time })
        });
        let text = serde_json::json!(entries).to_string();
        storage.save(STORAGE_KEY, &text).unwrap();
        let usage = Usage::open(storage);
        let sources = usage.recent(9, |command, _| Some(command.clone()));
        let sources: Vec<_> = sources.into_iter().map(|command| command.source).collect();
        let expected = [
            Source::App,
            Source::SystemTool,
            Source::Command,
            Source::WindowsSetting,
            Source::File,
        ];
        assert_eq!(sources, expected);
    }

    fn former(path: &str, count: u32, days: i64) -> FormerUse {
        FormerUse {
            path: path.to_string(),
            count,
            last_used: days_ago(days).as_second() as u64,
        }
    }

    fn counts(usage: &Usage) -> Vec<(String, u32)> {
        let entries = usage.entries.borrow();
        let known = entries.iter();
        known
            .map(|used| (used.command.title.clone(), used.count))
            .collect()
    }

    #[test]
    fn what_the_file_index_counted_is_taken_over_once() {
        let storage = Arc::new(MemoryStorage::default());
        let stored = |path: &str, count: u32, days| {
            let time = days_ago(days).to_zoned_datetime(TimeZone::UTC).to_string();
            let command = file_search::command(path.to_string());
            serde_json::json!({ "command": command, "count": count, "last_opened": time })
        };
        let entries = serde_json::json!([stored("here", 2, 1), stored("page", 1, 180)]);
        storage.save(STORAGE_KEY, &entries.to_string()).unwrap();
        let files = || {
            let files = [("here", 1, 9), ("page", 2, 0), ("only", 4, 30)];
            Vec::from(files.map(|(path, count, days)| former(path, count, days)))
        };
        let usage = Usage::open(storage.clone());
        usage.take_over(Vec::new());
        usage.take_over(files());
        let expected = [("page", 2), ("here", 2), ("only", 4)].map(|(id, n)| (id.to_string(), n));
        assert_eq!(counts(&usage), expected);
        for id in ["page", "only"] {
            assert!((usage.uses()[id] - 2.0).abs() < 0.01, "{id}");
        }

        usage.forget("only");
        let reopened = Usage::open(storage);
        reopened.take_over(files());
        assert_eq!(counts(&reopened), expected[..2]);
    }

    #[test]
    fn taking_over_is_tried_again_if_it_could_not_be_saved() {
        #[derive(Default)]
        struct FullDisk(MemoryStorage, AtomicBool);
        impl StorageApi for FullDisk {
            fn load(&self, key: &str) -> Option<String> {
                self.0.load(key)
            }
            fn save(&self, key: &str, text: &str) -> Result<(), ApiError> {
                if self.1.load(Ordering::Relaxed) && key == STORAGE_KEY {
                    return Err(ApiError::Platform("full".to_string()));
                }
                self.0.save(key, text)
            }
        }
        let storage = Arc::new(FullDisk::default());
        for is_full in [true, false] {
            storage.1.store(is_full, Ordering::Relaxed);
            Usage::open(storage.clone()).take_over(vec![former("a", 3, 0)]);
            let is_known = Usage::open(storage.clone()).uses().contains_key("a");
            assert_eq!(is_known, !is_full);
        }
    }

    #[test]
    fn the_least_used_makes_room_but_never_the_newest() {
        let usage = Usage::open(Arc::new(MemoryStorage::default()));
        let mut files = vec![former("often", 9, 40)];
        files.extend((0..MAX_ENTRIES + 5).map(|i| former(&format!("twice {i}"), 2, 0)));
        usage.take_over(files);
        usage.record(file_search::command("new".to_string()), None);
        let uses = usage.uses();
        assert_eq!(uses.len(), MAX_ENTRIES);
        assert!(uses.contains_key("often") && uses.contains_key("new"));
    }
}

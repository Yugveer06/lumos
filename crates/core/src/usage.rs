//! What the user opened, to offer it again before anything is typed and to rank
//! it higher in searches.

use crate::plugins::clipboard::day_name;
use crate::plugins::file_search;
use crate::stored;
use api::{Command, FormerUse, MetadataItem, StorageApi, Uses};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::cmp::Reverse;
use std::rc::Rc;
use std::sync::Arc;

const STORAGE_KEY: &str = "usage";
const MAX_ENTRIES: usize = 200;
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

    /// Files opened from the root search were counted here as well.
    pub fn take_over(&self, files: Vec<FormerUse>) {
        if files.is_empty() {
            return;
        }
        let mut entries = self.entries.borrow_mut();
        for file in files {
            let score = f64::from(file.count);
            if let Some(used) = entries.iter_mut().find(|used| used.command.id == file.path) {
                if used.count < file.count {
                    used.count = file.count;
                    used.score = used.score.max(score);
                }
                continue;
            }
            let time = Timestamp::from_second(file.last_used as i64).unwrap_or_default();
            entries.push(Used {
                command: file_search::command(file.path),
                plugin_id: Some(file_search::ID.to_string()),
                count: file.count,
                score,
                last_opened: time.to_zoned_datetime(TimeZone::system()).to_string(),
            });
        }
        entries.sort_by_cached_key(|used| Reverse(used.last_opened()));
        entries.truncate(MAX_ENTRIES);
        self.save(&entries);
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
        entries.truncate(MAX_ENTRIES);
        self.save(&entries);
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
            self.save(&entries);
        }
    }

    fn save(&self, entries: &[Used]) {
        self.uses.replace(uses_of(entries));
        // Not worth interrupting anyone for.
        if let Ok(text) = serde_json::to_string(entries) {
            let _ = self.storage.save(STORAGE_KEY, &text);
        }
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
    fn what_the_file_index_counted_is_taken_over_once() {
        let usage = Usage::open(Arc::new(MemoryStorage::default()));
        for path in ["both", "since", "since"] {
            usage.record(file_search::command(path.to_string()), None);
        }
        let file = |path: &str, count, days| FormerUse {
            path: path.to_string(),
            count,
            last_used: days_ago(days).as_second() as u64,
        };
        for _ in 0..2 {
            usage.take_over(vec![
                file("older", 4, 30),
                file("both", 3, 9),
                file("since", 1, 9),
                file("page", 1, 0),
            ]);
            let entries = usage.entries.borrow();
            let known: Vec<_> = entries
                .iter()
                .map(|used| (used.command.title.as_str(), used.count))
                .collect();
            let expected = [("since", 2), ("both", 3), ("page", 1), ("older", 4)];
            assert_eq!(known, expected);
        }
        assert!((usage.uses()["older"] - 2.0).abs() < 0.01);
    }
}

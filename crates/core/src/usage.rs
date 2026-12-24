//! What the user opened, to offer it again before anything is typed.

use crate::plugins::clipboard::day_name;
use crate::stored;
use api::{Command, MetadataItem, StorageApi};
use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::sync::Arc;

const STORAGE_KEY: &str = "usage";
const MAX_ENTRIES: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Used {
    command: Command,
    count: u32,
    last_opened: String,
}

/// Most recently used first.
pub struct Usage {
    storage: Arc<dyn StorageApi>,
    entries: RefCell<Vec<Used>>,
}

impl Usage {
    pub fn open(storage: Arc<dyn StorageApi>) -> Self {
        let entries = stored::load(storage.as_ref(), STORAGE_KEY).unwrap_or_default();
        Self {
            storage,
            entries: RefCell::new(entries),
        }
    }

    pub fn record(&self, command: Command) {
        let mut entries = self.entries.borrow_mut();
        let previous = entries
            .iter()
            .position(|used| used.command.id == command.id);
        let count = previous.map_or(0, |position| entries.remove(position).count);
        let used = Used {
            command,
            count: count.saturating_add(1),
            last_opened: ZonedDateTime::now().to_string(),
        };
        entries.insert(0, used);
        entries.truncate(MAX_ENTRIES);
        self.save(&entries);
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
        // Not worth interrupting anyone for.
        if let Ok(text) = serde_json::to_string(entries) {
            let _ = self.storage.save(STORAGE_KEY, &text);
        }
    }

    pub fn recent(&self) -> Vec<Command> {
        let entries = self.entries.borrow();
        entries.iter().map(|used| used.command.clone()).collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemoryStorage;

    #[test]
    fn counts_and_orders_by_last_use() {
        let storage = Arc::new(MemoryStorage::default());
        let usage = Usage::open(storage.clone());
        for id in ["a", "b", "a"] {
            usage.record(Command {
                id: id.to_string(),
                ..Command::default()
            });
        }
        let reopened = Usage::open(storage);
        let ids: Vec<_> = reopened.recent().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["a", "b"]);
        let values = |id| -> Vec<_> { reopened.facts(id).into_iter().map(|f| f.value).collect() };
        assert_eq!(values("a"), ["2 times", "Today"]);
        assert_eq!(values("b")[0], "Once");
        reopened.forget("a");
        assert!(values("a").is_empty());
    }
}

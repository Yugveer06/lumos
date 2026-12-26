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
    /// Whose result it was.
    #[serde(default)]
    plugin_id: Option<String>,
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

    /// Without a plugin, it stays that of the last time.
    pub fn record(&self, command: Command, plugin_id: Option<String>) {
        let mut entries = self.entries.borrow_mut();
        let previous = entries
            .iter()
            .position(|used| used.command.id == command.id);
        let previous = previous.map(|position| entries.remove(position));
        let count = previous.as_ref().map_or(0, |used| used.count);
        let used = Used {
            command,
            plugin_id: plugin_id.or(previous.and_then(|used| used.plugin_id)),
            count: count.saturating_add(1),
            last_opened: ZonedDateTime::now().to_string(),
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
        reopened.forget("a");
        assert!(values("a").is_empty());
    }
}

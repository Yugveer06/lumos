//! Answers the user copied, newest first.

use api::StorageApi;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const STORAGE_KEY: &str = "calculator-history";
const MAX_ENTRIES: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub expression: String,
    pub value: String,
}

pub struct History {
    storage: Arc<dyn StorageApi>,
    entries: Mutex<Vec<Entry>>,
}

impl History {
    pub fn open(storage: Arc<dyn StorageApi>) -> Self {
        let entries = storage
            .load(STORAGE_KEY)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self {
            storage,
            entries: Mutex::new(entries),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn record(&self, entry: Entry) {
        let mut entries = self.lock();
        entries.retain(|existing| existing.expression != entry.expression);
        entries.insert(0, entry);
        entries.truncate(MAX_ENTRIES);
        if let Ok(text) = serde_json::to_string(&*entries) {
            let _ = self.storage.save(STORAGE_KEY, &text);
        }
    }

    pub fn matching(&self, text: &str, max_results: usize) -> Vec<Entry> {
        let text = text.trim().to_lowercase();
        self.lock()
            .iter()
            .filter(|entry| {
                entry.expression.to_lowercase().contains(&text)
                    || entry.value.to_lowercase().contains(&text)
            })
            .take(max_results)
            .cloned()
            .collect()
    }

    pub fn value_of(&self, expression: &str) -> Option<String> {
        self.lock()
            .iter()
            .find(|entry| entry.expression == expression)
            .map(|entry| entry.value.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemoryStorage;

    fn entry(expression: &str, value: &str) -> Entry {
        Entry {
            expression: expression.into(),
            value: value.into(),
        }
    }

    #[test]
    fn repeated_expressions_move_to_the_top_and_survive_reopening() {
        let storage = Arc::new(MemoryStorage::default());
        let history = History::open(storage.clone());
        history.record(entry("1 usd to eur", "0.80 EUR"));
        history.record(entry("2+2", "4"));
        history.record(entry("1 usd to eur", "0.90 EUR"));

        let reopened = History::open(storage);
        let expected = [entry("1 usd to eur", "0.90 EUR"), entry("2+2", "4")];
        assert_eq!(reopened.matching("", 10), expected);
        assert_eq!(reopened.matching("EUR", 10), expected[..1]);
        assert_eq!(reopened.value_of("2+2").as_deref(), Some("4"));
    }

    #[test]
    fn keeps_only_the_newest_entries() {
        let history = History::open(Arc::new(MemoryStorage::default()));
        for number in 0..=MAX_ENTRIES {
            history.record(entry(&format!("{number}+0"), &number.to_string()));
        }
        let all = history.matching("", usize::MAX);
        assert_eq!(all.len(), MAX_ENTRIES);
        assert_eq!(all[0].value, MAX_ENTRIES.to_string());
        assert!(history.value_of("0+0").is_none());
    }

    #[test]
    fn unreadable_storage_starts_empty() {
        let storage = Arc::new(MemoryStorage::default());
        storage.save(STORAGE_KEY, "garbage").unwrap();
        assert!(History::open(storage).matching("", 10).is_empty());
    }
}

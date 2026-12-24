//! The user's quicklinks, in the order they were made.

use api::{ApiError, StorageApi};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::sync::Arc;

const STORAGE_KEY: &str = "quicklinks";
const UNREADABLE_KEY: &str = "quicklinks-unreadable";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quicklink {
    pub id: u64,
    pub name: String,
    pub link: String,
}

impl Quicklink {
    /// Identifies it in the settings and in results.
    pub fn key(&self) -> String {
        self.id.to_string()
    }
}

pub struct Store {
    storage: Arc<dyn StorageApi>,
    quicklinks: RefCell<Vec<Quicklink>>,
}

impl Store {
    pub fn open(storage: Arc<dyn StorageApi>) -> Self {
        let text = storage.load(STORAGE_KEY);
        let quicklinks = text.and_then(|text| {
            serde_json::from_str(&text)
                .inspect_err(|e| {
                    // The next save replaces the file, and only the user can repair it.
                    eprintln!("Quicklinks are unreadable, keeping a copy: {e}");
                    let _ = storage.save(UNREADABLE_KEY, &text);
                })
                .ok()
        });
        Self {
            storage,
            quicklinks: RefCell::new(quicklinks.unwrap_or_default()),
        }
    }

    pub fn all(&self) -> Vec<Quicklink> {
        self.quicklinks.borrow().clone()
    }

    pub fn find(&self, key: &str) -> Option<Quicklink> {
        let id: u64 = key.parse().ok()?;
        let quicklinks = self.quicklinks.borrow();
        quicklinks.iter().find(|entry| entry.id == id).cloned()
    }

    /// Changes the quicklink with `id`, or adds one.
    pub fn save(&self, id: Option<u64>, name: &str, link: &str) -> Result<Quicklink, ApiError> {
        let mut quicklinks = self.all();
        let next_id = quicklinks.iter().map(|entry| entry.id).max().unwrap_or(0) + 1;
        let saved = Quicklink {
            id: id.unwrap_or(next_id),
            name: name.to_string(),
            link: link.to_string(),
        };
        match quicklinks.iter_mut().find(|entry| entry.id == saved.id) {
            Some(entry) => *entry = saved.clone(),
            None => quicklinks.push(saved.clone()),
        }
        self.replace(quicklinks)?;
        Ok(saved)
    }

    pub fn remove(&self, id: u64) -> Result<(), ApiError> {
        let mut quicklinks = self.all();
        quicklinks.retain(|entry| entry.id != id);
        self.replace(quicklinks)
    }

    fn replace(&self, quicklinks: Vec<Quicklink>) -> Result<(), ApiError> {
        let text = serde_json::to_string_pretty(&quicklinks)
            .map_err(|e| ApiError::Platform(e.to_string()))?;
        self.storage.save(STORAGE_KEY, &text)?;
        self.quicklinks.replace(quicklinks);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemoryStorage;

    #[test]
    fn changes_survive_reopening() {
        let storage = Arc::new(MemoryStorage::default());
        let store = Store::open(storage.clone());
        store.save(None, "a", "https://a.example").unwrap();
        store.save(None, "b", "https://b.example").unwrap();
        store.save(Some(1), "c", "https://c.example").unwrap();
        store.remove(2).unwrap();
        let reopened = Store::open(storage);
        assert_eq!(reopened.all(), store.all());
        assert_eq!(reopened.find("1").unwrap().name, "c");
        assert_eq!(reopened.all().len(), 1);
    }

    #[test]
    fn an_unreadable_file_is_kept() {
        let storage = Arc::new(MemoryStorage::default());
        storage.save(STORAGE_KEY, "[{oops").unwrap();
        let store = Store::open(storage.clone());
        store.save(None, "a", "https://a.example").unwrap();
        assert_eq!(storage.load(UNREADABLE_KEY).as_deref(), Some("[{oops"));
    }
}

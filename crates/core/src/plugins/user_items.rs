//! Named texts that the user makes, such as links or snippets. Each is a
//! command that is found by its name or alias.

use crate::placeholder::PlaceholderResolver;
use crate::settings::PluginSettings;
use crate::stored;
use api::{ApiError, FormError, FormField, PageAction, SettingsFieldType, StorageApi};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserItem {
    pub id: u64,
    pub name: String,
    #[serde(alias = "link")]
    pub text: String,
}

impl UserItem {
    /// Identifies it in the settings and on pages.
    pub fn key(&self) -> String {
        self.id.to_string()
    }

    pub fn has_token(&self, name: &str) -> bool {
        let tokens = PlaceholderResolver::tokens(&self.text);
        let mut names = tokens
            .iter()
            .map(|token| token.split('|').next().unwrap_or_default());
        names.any(|token| token.trim() == name)
    }
}

/// What sets one kind of item apart from another.
pub struct ItemKind {
    pub plugin_id: &'static str,
    pub storage_key: &'static str,
    /// Placeholder filled with the words typed after the name.
    pub words_token: &'static str,
}

/// The items in the order they were made.
pub struct UserItems {
    kind: ItemKind,
    storage: Arc<dyn StorageApi>,
    settings: PluginSettings,
    items: RefCell<Vec<UserItem>>,
}

impl UserItems {
    pub fn open(kind: ItemKind, storage: Arc<dyn StorageApi>, settings: PluginSettings) -> Self {
        let items: Option<Vec<UserItem>> = stored::load(storage.as_ref(), kind.storage_key);
        Self {
            kind,
            storage,
            settings,
            items: RefCell::new(items.unwrap_or_default()),
        }
    }

    pub fn all(&self) -> Vec<UserItem> {
        self.items.borrow().clone()
    }

    pub fn find(&self, key: &str) -> Option<UserItem> {
        let id: u64 = key.parse().ok()?;
        self.items
            .borrow()
            .iter()
            .find(|item| item.id == id)
            .cloned()
    }

    pub fn alias(&self, item: &UserItem) -> String {
        self.settings.alias(&item.key())
    }

    pub fn takes_words(&self, item: &UserItem) -> bool {
        item.has_token(self.kind.words_token)
    }

    pub fn matching(&self, text: &str, max_results: usize) -> Vec<UserItem> {
        let text = text.trim().to_lowercase();
        self.all()
            .into_iter()
            .filter(|item| {
                item.name.to_lowercase().contains(&text)
                    || item.text.to_lowercase().contains(&text)
                    || self.alias(item).to_lowercase() == text
            })
            .take(max_results)
            .collect()
    }

    /// Items whose name or alias starts `text`, each with a command id that
    /// carries the words that follow, and those words. Longest names first.
    pub fn addressed(&self, text: &str, max_results: usize) -> Vec<(UserItem, String, String)> {
        let text = text.trim();
        let mut found: Vec<_> = self
            .all()
            .into_iter()
            .filter(|item| self.takes_words(item) && self.settings.is_command_enabled(&item.key()))
            .filter_map(|item| {
                let alias = self.alias(&item);
                let (length, words) = words_after(text, &item.name)
                    .map(|words| (item.name.len(), words))
                    .or_else(|| Some((alias.len(), words_after(text, &alias)?)))?;
                let id = format!("{}/{}/{words}", self.kind.plugin_id, item.id);
                Some((length, (item, id, words.to_string())))
            })
            .collect();
        found.sort_by_key(|(length, _)| std::cmp::Reverse(*length));
        found.truncate(max_results);
        found.into_iter().map(|(_, found)| found).collect()
    }

    /// The item and words that a command id stands for.
    pub fn parse_id<'a>(&self, command_id: &'a str) -> Result<(UserItem, &'a str), ApiError> {
        command_id
            .strip_prefix(self.kind.plugin_id)
            .and_then(|rest| rest.strip_prefix('/'))
            .map(|item| item.split_once('/').unwrap_or((item, "")))
            .and_then(|(key, words)| Some((self.find(key)?, words)))
            .ok_or_else(|| ApiError::ItemNotFound(command_id.to_string()))
    }

    /// Changes the item with `key`, or adds one, unless the form has a mistake.
    /// Returns its name.
    pub fn save(
        &self,
        key: Option<&str>,
        values: &HashMap<String, String>,
        text: impl FnOnce() -> Result<String, FormError>,
    ) -> Result<String, FormError> {
        let value = |field: &str| values.get(field).map_or("", |value| value.trim());
        let (name, alias) = (value("name"), value("alias"));
        if name.is_empty() {
            return Err(rejected("name", "Enter a name"));
        }
        let text = text()?;
        let existing = key.and_then(|key| self.find(key)).map(|item| item.id);
        let mut items = self.all();
        for other in items.iter().filter(|item| Some(item.id) != existing) {
            if same(&other.name, name) {
                return Err(rejected("name", "This name is already taken"));
            }
            if !alias.is_empty() && same(&self.alias(other), alias) {
                let message = format!("{} already uses this alias", other.name);
                return Err(rejected("alias", &message));
            }
        }
        let next_id = items.iter().map(|item| item.id).max().unwrap_or(0) + 1;
        let saved = UserItem {
            id: existing.unwrap_or(next_id),
            name: name.to_string(),
            text,
        };
        let key = saved.key();
        match items.iter_mut().find(|item| item.id == saved.id) {
            Some(item) => *item = saved,
            None => items.push(saved),
        }
        self.replace(items)
            .map_err(|e| rejected("name", &format!("Could not save it: {e}")))?;
        self.settings.set_alias(&key, alias);
        Ok(name.to_string())
    }

    pub fn remove(&self, item: &UserItem) -> Result<(), ApiError> {
        let mut items = self.all();
        items.retain(|other| other.id != item.id);
        self.replace(items)?;
        self.settings.forget_command(&item.key());
        Ok(())
    }

    fn replace(&self, items: Vec<UserItem>) -> Result<(), ApiError> {
        let text =
            serde_json::to_string_pretty(&items).map_err(|e| ApiError::Platform(e.to_string()))?;
        self.storage.save(self.kind.storage_key, &text)?;
        self.items.replace(items);
        Ok(())
    }
}

pub fn rejected(field: &str, message: &str) -> FormError {
    FormError {
        field_id: field.to_string(),
        message: message.to_string(),
    }
}

pub fn field(
    id: &str,
    label: &str,
    placeholder: &str,
    description: &str,
    value: String,
) -> FormField {
    FormField {
        id: id.to_string(),
        label: label.to_string(),
        placeholder: Some(placeholder.to_string()),
        description: (!description.is_empty()).then(|| description.to_string()),
        value,
        is_multiline: false,
        field_type: SettingsFieldType::String,
    }
}

pub fn alias_field(placeholder: &str, value: String) -> FormField {
    let description = "Optional short word that finds it";
    field("alias", "Alias", placeholder, description, value)
}

pub fn action(id: &str, title: &str, shortcut: &str) -> PageAction {
    PageAction {
        id: id.to_string(),
        title: title.to_string(),
        shortcut: shortcut.to_string(),
    }
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The words following `name` in `text`, if there are any.
fn words_after<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let (start, rest) = text.split_at_checked(name.len())?;
    let words = rest.trim_start();
    let is_separate = words.len() < rest.len();
    (!name.is_empty() && is_separate && !words.is_empty() && same(start, name)).then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::quicklinks::manifest;
    use crate::test_support::{MemorySettings, MemoryStorage};

    fn open(storage: &Arc<MemoryStorage>) -> UserItems {
        let kind = ItemKind {
            plugin_id: "test",
            storage_key: "things",
            words_token: "query",
        };
        let settings = PluginSettings::new(Arc::new(MemorySettings::default()), &manifest());
        UserItems::open(kind, storage.clone(), settings)
    }

    fn save(items: &UserItems, key: Option<&str>, name: &str) {
        let values = HashMap::from([("name".to_string(), name.to_string())]);
        items.save(key, &values, || Ok(name.to_string())).unwrap();
    }

    #[test]
    fn changes_survive_reopening() {
        let storage = Arc::default();
        let items = open(&storage);
        for name in ["a", "b"] {
            save(&items, None, name);
        }
        save(&items, Some("1"), "c");
        items.remove(&items.find("2").unwrap()).unwrap();
        let reopened = open(&storage);
        assert_eq!(reopened.all(), items.all());
        assert_eq!(reopened.find("1").unwrap().name, "c");
        assert_eq!(reopened.all().len(), 1);
    }

    #[test]
    fn an_unreadable_file_is_kept() {
        let storage: Arc<MemoryStorage> = Arc::default();
        storage.save("things", "[{oops").unwrap();
        save(&open(&storage), None, "a");
        assert_eq!(storage.load("things-unreadable").as_deref(), Some("[{oops"));
    }

    #[test]
    fn reads_quicklinks_saved_as_links() {
        let storage: Arc<MemoryStorage> = Arc::default();
        let saved = r#"[{"id":4,"name":"a","link":"https://a.example"}]"#;
        storage.save("things", saved).unwrap();
        assert_eq!(open(&storage).find("4").unwrap().text, "https://a.example");
    }
}

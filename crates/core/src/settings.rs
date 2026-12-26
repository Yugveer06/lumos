//! A plugin's view of its own settings, with defaults from its manifest.

use api::{PluginManifest, PluginSource, SettingsApi};
use serde_json::{Map, Value, json};
use std::sync::Arc;

const ENABLED: &str = "enabled";
const DISABLED_COMMANDS: &str = "disabled_commands";
const ALIASES: &str = "aliases";
const HOTKEYS: &str = "hotkeys";
/// The filter chosen last on each page that remembers it.
const FILTERS: &str = "filters";
/// What the user let a plugin do when turning it on.
const ALLOWED: &str = "allowed";

#[derive(Clone)]
pub struct PluginSettings {
    store: Arc<dyn SettingsApi>,
    plugin_id: String,
    defaults: Arc<Map<String, Value>>,
    /// What a plugin from someone else asks for; it stays off until allowed.
    asks_for: Option<Value>,
}

impl PluginSettings {
    #[must_use]
    pub fn new(store: Arc<dyn SettingsApi>, manifest: &PluginManifest) -> Self {
        let fields = manifest.settings.iter().flat_map(|schema| &schema.fields);
        Self {
            store,
            plugin_id: manifest.id.clone(),
            asks_for: (manifest.source != PluginSource::Builtin).then(|| {
                let mut capabilities = manifest.capabilities.clone();
                capabilities.sort();
                json!(capabilities)
            }),
            defaults: Arc::new(
                fields
                    .map(|field| (field.key.clone(), field.default.clone()))
                    .collect(),
            ),
        }
    }

    /// The stored value, or the manifest's default if there is none or it has
    /// the wrong type, which a hand-edited file can cause.
    pub fn value(&self, key: &str) -> Value {
        let default = self.defaults.get(key).cloned().unwrap_or(Value::Null);
        self.store
            .value(&self.plugin_id, key)
            .filter(|value| {
                default.is_null()
                    || std::mem::discriminant(value) == std::mem::discriminant(&default)
            })
            .unwrap_or(default)
    }

    pub fn set(&self, key: &str, value: Value) {
        let is_default = self.defaults.get(key) == Some(&value);
        let value = (!is_default).then_some(value);
        self.store.set_value(&self.plugin_id, key, value);
    }

    pub fn boolean(&self, key: &str) -> bool {
        self.value(key).as_bool().unwrap_or_default()
    }

    pub fn text(&self, key: &str) -> String {
        self.value(key).as_str().unwrap_or_default().to_string()
    }

    pub fn list(&self, key: &str) -> Vec<String> {
        strings(&self.value(key))
    }

    pub fn is_enabled(&self) -> bool {
        if self.asks_for.is_some() {
            return self.store.value(&self.plugin_id, ALLOWED) == self.asks_for;
        }
        self.store.value(&self.plugin_id, ENABLED) != Some(Value::Bool(false))
    }

    pub fn set_enabled(&self, enabled: bool) {
        if let Some(asked) = &self.asks_for {
            let allowed = enabled.then(|| asked.clone());
            self.store.set_value(&self.plugin_id, ALLOWED, allowed);
            return;
        }
        let value = (!enabled).then_some(Value::Bool(false));
        self.store.set_value(&self.plugin_id, ENABLED, value);
    }

    pub fn is_command_enabled(&self, command_id: &str) -> bool {
        self.is_enabled() && !self.disabled_commands().iter().any(|id| id == command_id)
    }

    pub fn set_command_enabled(&self, command_id: &str, enabled: bool) {
        let mut disabled = self.disabled_commands();
        disabled.retain(|id| id != command_id);
        if !enabled {
            disabled.push(command_id.to_string());
        }
        let value = (!disabled.is_empty()).then(|| json!(disabled));
        self.store
            .set_value(&self.plugin_id, DISABLED_COMMANDS, value);
    }

    pub fn disabled_commands(&self) -> Vec<String> {
        let stored = self.store.value(&self.plugin_id, DISABLED_COMMANDS);
        stored.as_ref().map(strings).unwrap_or_default()
    }

    /// A short word that brings the command to the top of the results.
    pub fn alias(&self, command_id: &str) -> String {
        self.command_entry(ALIASES, command_id)
    }

    pub fn set_alias(&self, command_id: &str, alias: &str) {
        self.set_command_entry(ALIASES, command_id, alias.trim());
    }

    /// Ids of all commands with an alias, and those.
    pub fn aliases(&self) -> Vec<(String, String)> {
        self.command_entries(ALIASES)
    }

    /// Ids of all commands with a shortcut, and those.
    pub fn hotkeys(&self) -> Vec<(String, String)> {
        self.command_entries(HOTKEYS)
    }

    fn command_entries(&self, table: &str) -> Vec<(String, String)> {
        let Some(Value::Object(entries)) = self.store.value(&self.plugin_id, table) else {
            return Vec::new();
        };
        let entries = entries.into_iter();
        entries
            .filter_map(|(id, text)| Some((id, text.as_str()?.to_string())))
            .collect()
    }

    /// Global shortcut that opens the command, or empty.
    pub fn hotkey(&self, command_id: &str) -> String {
        self.command_entry(HOTKEYS, command_id)
    }

    pub fn set_hotkey(&self, command_id: &str, hotkey: &str) {
        self.set_command_entry(HOTKEYS, command_id, hotkey);
    }

    pub fn filter(&self, command_id: &str) -> String {
        self.command_entry(FILTERS, command_id)
    }

    pub fn set_filter(&self, command_id: &str, filter_id: &str) {
        self.set_command_entry(FILTERS, command_id, filter_id);
    }

    /// Restores the defaults of a command that no longer exists.
    pub fn forget_command(&self, command_id: &str) {
        self.set_command_enabled(command_id, true);
        self.set_alias(command_id, "");
        self.set_hotkey(command_id, "");
    }

    fn command_entry(&self, table: &str, command_id: &str) -> String {
        let table = self.store.value(&self.plugin_id, table);
        let entry = table.as_ref().and_then(|table| table.get(command_id));
        entry
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    fn set_command_entry(&self, table: &str, command_id: &str, text: &str) {
        let stored = self.store.value(&self.plugin_id, table);
        let mut entries = match stored {
            Some(Value::Object(entries)) => entries,
            _ => Map::new(),
        };
        if text.is_empty() {
            entries.remove(command_id);
        } else {
            entries.insert(command_id.to_string(), json!(text));
        }
        let value = (!entries.is_empty()).then_some(Value::Object(entries));
        self.store.set_value(&self.plugin_id, table, value);
    }
}

fn strings(value: &Value) -> Vec<String> {
    let items = value.as_array().map(Vec::as_slice).unwrap_or_default();
    items
        .iter()
        .filter_map(|item| item.as_str().map(String::from))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::plugin_manifest_from_toml;
    use crate::test_support::MemorySettings;

    fn settings() -> (Arc<MemorySettings>, PluginSettings) {
        let manifest = plugin_manifest_from_toml(
            r#"
            [plugin]
            id = "test.plugin"
            name = "Test"
            author = "test"
            version = "1.0.0"
            [[settings.fields]]
            key = "names"
            type = "StringList"
            label = "Names"
            default = ["a"]
            "#,
        )
        .unwrap();
        let store = Arc::new(MemorySettings::default());
        (store.clone(), PluginSettings::new(store, &manifest))
    }

    #[test]
    fn falls_back_to_defaults_for_missing_and_mistyped_values() {
        let (store, settings) = settings();
        assert_eq!(settings.list("names"), ["a"]);
        settings.set("names", json!(["b", "c"]));
        assert_eq!(settings.list("names"), ["b", "c"]);
        store.set_value("test.plugin", "names", Some(json!("oops")));
        assert_eq!(settings.list("names"), ["a"]);
    }

    #[test]
    fn defaults_are_not_stored() {
        let (store, settings) = settings();
        settings.set("names", json!(["b"]));
        settings.set("names", json!(["a"]));
        settings.set_enabled(false);
        settings.set_enabled(true);
        settings.set_command_enabled("run", false);
        settings.set_command_enabled("run", true);
        settings.set_alias("run", "r");
        settings.set_alias("run", " ");
        assert!(store.is_empty());
    }

    #[test]
    fn a_foreign_plugin_needs_consent_to_what_it_asks_for() {
        let mut manifest = plugin_manifest_from_toml(
            "[plugin]\nid = \"a.b\"\nname = \"B\"\nauthor = \"a\"\nversion = \"1\"",
        )
        .unwrap();
        manifest.source = PluginSource::Script {
            folder: String::new(),
        };
        let store = Arc::new(MemorySettings::default());
        let of = |manifest: &PluginManifest| PluginSettings::new(store.clone(), manifest);
        assert!(!of(&manifest).is_enabled());
        of(&manifest).set_enabled(true);
        assert!(of(&manifest).is_command_enabled("run"));
        manifest.capabilities = vec!["network:b".into(), "network:a".into()];
        assert!(!of(&manifest).is_enabled());
        of(&manifest).set_enabled(true);
        manifest.capabilities.reverse();
        assert!(of(&manifest).is_enabled());
        of(&manifest).set_enabled(false);
        assert!(store.is_empty());
    }

    #[test]
    fn commands_are_independent_but_follow_the_plugin() {
        let (_, settings) = settings();
        settings.set_command_enabled("run", false);
        settings.set_alias("stop", "s");
        assert!(!settings.is_command_enabled("run"));
        assert!(settings.is_command_enabled("stop"));
        assert_eq!(
            (settings.alias("run"), settings.alias("stop")),
            (String::new(), "s".into())
        );
        settings.set_enabled(false);
        assert!(!settings.is_command_enabled("stop"));
    }
}

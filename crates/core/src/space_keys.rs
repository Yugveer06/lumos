//! Letters that open a command after Space in an empty search box.

use crate::LauncherCore;
use api::Command;
use serde_json::{Map, Value, json};

pub const SECTION: &str = "space_keys";
const ENABLED: &str = "enabled";
/// Letter by command id. An empty one takes a default away.
pub const LETTERS: &str = "letters";
const DEFAULTS: [(&str, &str); 4] = [
    ("lumos.clipboard/history", "c"),
    ("lumos.emoji/search", "e"),
    ("lumos.snippets/search", "s"),
    ("lumos.windows/switch-windows", "w"),
];

#[derive(Debug, Clone)]
pub struct SpaceKey {
    /// Empty as long as none is chosen.
    pub letter: String,
    pub command: Command,
}

impl LauncherCore {
    #[must_use]
    pub fn uses_space_keys(&self) -> bool {
        self.settings.value(SECTION, ENABLED) != Some(Value::Bool(false))
    }

    pub fn use_space_keys(&self, enabled: bool) {
        let value = (!enabled).then_some(Value::Bool(false));
        self.settings.set_value(SECTION, ENABLED, value);
    }

    /// Every command that is turned on, with its letter.
    #[must_use]
    pub fn space_keys(&self) -> Vec<SpaceKey> {
        let chosen = self.chosen_letters();
        self.root_commands()
            .map(|command| SpaceKey {
                letter: letter_of(&chosen, &command.result.id),
                command: command.result,
            })
            .collect()
    }

    /// Takes the letter away from any other command. Empty removes it.
    pub fn set_space_key(&self, command_id: &str, letter: &str) -> Result<(), String> {
        let letter = letter.trim().to_lowercase();
        if letter.chars().count() > 1 || !letter.chars().all(char::is_alphanumeric) {
            return Err("Use a single letter or digit".to_string());
        }
        let mut chosen = self.chosen_letters();
        let defaults = DEFAULTS.map(|(id, _)| id.to_string());
        let known: Vec<String> = chosen.keys().cloned().chain(defaults).collect();
        for id in known {
            if !letter.is_empty() && letter_of(&chosen, &id) == letter {
                chosen.insert(id, json!(""));
            }
        }
        chosen.insert(command_id.to_string(), json!(letter));
        chosen.retain(|id, letter| letter != default_letter(id));
        let value = (!chosen.is_empty()).then_some(Value::Object(chosen));
        self.settings.set_value(SECTION, LETTERS, value);
        Ok(())
    }

    fn chosen_letters(&self) -> Map<String, Value> {
        match self.settings.value(SECTION, LETTERS) {
            Some(Value::Object(letters)) => letters,
            _ => Map::new(),
        }
    }
}

fn default_letter(command_id: &str) -> &'static str {
    DEFAULTS
        .iter()
        .find(|(id, _)| *id == command_id)
        .map_or("", |(_, letter)| letter)
}

fn letter_of(chosen: &Map<String, Value>, command_id: &str) -> String {
    let letter = chosen.get(command_id).and_then(Value::as_str);
    letter
        .unwrap_or_else(|| default_letter(command_id))
        .to_string()
}

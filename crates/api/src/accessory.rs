//! Accessory model per `docs/plugin-system.md §6`.

use serde::{Deserialize, Serialize};

/// Decorative metadata rendered right-aligned on root list rows.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum CommandAccessory {
    Alias(String),
    Hotkey(KeyboardShortcut),
    CategoryLabel(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyboardShortcut {
    pub modifiers: Vec<KeyModifier>,
    pub key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum KeyModifier {
    Win,
    Ctrl,
    Alt,
    Shift,
}

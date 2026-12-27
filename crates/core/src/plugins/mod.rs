//! Built-in plugins. Each module embeds its `plugin.toml`.

mod manifest_file;
pub(crate) use manifest_file::{builtin_manifest, plugin_manifest_from_toml};

pub mod applications;
pub mod calculator;
pub mod clipboard;
pub mod computer;
pub mod emoji;
pub mod file_search;
pub mod game_mode;
pub mod installed;
pub mod quicklinks;
pub mod snippets;
pub mod system;
mod user_items;
pub mod web_searches;
pub mod windows;
pub mod windows_settings;

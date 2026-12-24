//! Built-in plugin modules (Phase 3a).
//! Each module embeds its `plugin.toml` via `include_str!()`.

mod manifest_file;
pub(crate) use manifest_file::plugin_manifest_from_toml;

pub mod applications;
pub mod calculator;
pub mod clipboard;
pub mod emoji;
pub mod file_search;
pub mod installed;
pub mod quicklinks;
pub mod snippets;
pub mod system;
mod user_items;
pub mod web_searches;
pub mod windows;

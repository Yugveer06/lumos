//! `lumos.system` built-in plugin: commands the host carries out itself.

use crate::plugins::plugin_manifest_from_toml;
use api::{ApiError, Command, CommandProvider, PluginManifest};

pub const MANIFEST_TOML: &str = include_str!("system/plugin.toml");

/// Manifest parsed from the embedded `plugin.toml` — single source of truth.
#[must_use]
pub fn manifest() -> PluginManifest {
    plugin_manifest_from_toml(MANIFEST_TOML).expect("embedded system/plugin.toml is invalid")
}

pub struct SystemPlugin;

impl CommandProvider for SystemPlugin {
    fn id(&self) -> &'static str {
        "lumos.system"
    }

    fn name(&self) -> &'static str {
        "Lumos"
    }

    fn query(&self, _text: &str, _max_results: usize) -> Vec<Command> {
        Vec::new()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        Err(ApiError::ItemNotFound(command_id.to_string()))
    }
}

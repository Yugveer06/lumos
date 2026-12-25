//! `lumos.system` built-in plugin: commands the host carries out itself.

use crate::plugins::builtin_manifest;
use api::{CommandProvider, PluginManifest};

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("system/plugin.toml"))
}

pub struct SystemPlugin;

impl CommandProvider for SystemPlugin {
    fn id(&self) -> &'static str {
        "lumos.system"
    }

    fn name(&self) -> &'static str {
        "Lumos"
    }
}

//! `plugin.toml` on-disk layout → `PluginManifest`.
//!
//! The file format (spec §2) nests administrative metadata under `[plugin]`
//! and keeps `[capabilities]`, `[[commands]]`, `[[tools]]`, `[settings]` and
//! `[widget]` at top level, whereas `PluginManifest` is the flattened wire
//! form. Parsing the embedded toml through this type makes the manifest
//! declared in `plugin.toml` the single source of truth — the Rust code can
//! never silently drift from it.
//!
//! `source` is `Builtin` until the loader of installed plugins says otherwise.

use api::{
    Capability, CommandManifest, PluginManifest, SettingsSchema, ToolManifest, WidgetManifest,
};
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
struct CapabilitiesTable {
    #[serde(default)]
    required: Vec<Capability>,
}

#[derive(Debug, Deserialize)]
struct PluginManifestFile {
    plugin: PluginManifest,
    #[serde(default)]
    capabilities: CapabilitiesTable,
    #[serde(default)]
    commands: Vec<CommandManifest>,
    #[serde(default)]
    tools: Vec<ToolManifest>,
    settings: Option<SettingsSchema>,
    widget: Option<WidgetManifest>,
}

/// Parse an embedded/on-disk `plugin.toml` into the flattened manifest.
pub fn plugin_manifest_from_toml(src: &str) -> Result<PluginManifest, toml::de::Error> {
    let file: PluginManifestFile = toml::from_str(src)?;
    let mut manifest = file.plugin;
    manifest.capabilities = file.capabilities.required;
    manifest.commands = file.commands;
    manifest.tools = file.tools;
    manifest.settings = file.settings;
    manifest.widget = file.widget;
    Ok(manifest)
}

/// The manifest of a plugin that is part of Lumos.
pub fn builtin_manifest(src: &str) -> PluginManifest {
    plugin_manifest_from_toml(src).unwrap_or_else(|e| panic!("{e} in the built-in {src}"))
}

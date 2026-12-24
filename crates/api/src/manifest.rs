//! Manifest types per `docs/plugin-system.md §6`.
//! All paths are `String` for `wasm32-wasip1` compatibility.

use serde::{Deserialize, Serialize};

use crate::icon::IconSource;
use crate::settings::SettingsSchema;

/// How a command behaves in the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum CommandMode {
    RootSearch,
    ListView,
    DetailView,
    FormView,
    GridView,
    NoView,
    WidgetSync,
    WidgetAsync,
    Quicklink,
    WebSearch,
    WindowsSetting,
}

/// Where plugin code runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub enum PluginSource {
    #[default]
    Builtin,
    NativeProcess {
        manifest_path: String,
    },
    Wasm {
        module_path: String,
    },
    /// Luau in a process of its own, which can do only what the user allowed.
    Script {
        folder: String,
    },
}

/// Semantic capability / permission string (e.g. `files.read`, `network:api.example.com`).
pub type Capability = String;

/// Top-level plugin manifest (wire form, flattened).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub author: String,
    pub version: String,
    pub icon: Option<IconSource>,
    #[serde(default)]
    pub source: PluginSource,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    #[serde(default)]
    pub commands: Vec<CommandManifest>,
    #[serde(default)]
    pub tools: Vec<ToolManifest>,
    pub settings: Option<SettingsSchema>,
    pub widget: Option<WidgetManifest>,
}

/// A single command entry point.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandManifest {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub mode: CommandMode,
    pub icon: Option<IconSource>,
    /// In front of other words, it searches the page of this command right from
    /// the root search.
    #[serde(default)]
    pub keyword: Option<String>,
    #[serde(default)]
    pub accepts_fallback_query: bool,
    pub settings: Option<SettingsSchema>,
}

/// AI-only tool (never in root search, Phase 6+).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolManifest {
    pub id: String,
    pub title: String,
    pub description: String,
}

/// Widget declaration (inline card).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetManifest {
    pub mode: WidgetMode,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum WidgetMode {
    Sync,
    Async,
}

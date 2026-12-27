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
    /// Where its code is, and where problems can be reported.
    #[serde(default)]
    pub website: Option<String>,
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

const fn shows_details() -> bool {
    true
}

/// A single command entry point.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandManifest {
    pub id: String,
    pub title: String,
    /// What else people may call it. Only the search knows them.
    #[serde(default)]
    pub other_names: Vec<String>,
    pub description: Option<String>,
    pub mode: CommandMode,
    pub icon: Option<IconSource>,
    /// In front of other words, it searches the page of this command right from
    /// the root search.
    #[serde(default)]
    pub keyword: Option<String>,
    /// Choices beside the search box that narrow or sort the page.
    #[serde(default)]
    pub filters: Vec<PageFilter>,
    /// The page opens with the choice made last instead of the first one.
    #[serde(default)]
    pub remembers_filter: bool,
    /// Everything about an item of the page can be read on a page of its own.
    #[serde(default = "shows_details")]
    pub details: bool,
    pub settings: Option<SettingsSchema>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageFilter {
    pub id: String,
    pub title: String,
    /// Name of an icon, or an emoji.
    #[serde(default)]
    pub icon: Option<String>,
}

impl PageFilter {
    #[must_use]
    pub fn new(title: &str, icon: &str) -> Self {
        Self {
            id: title.to_string(),
            title: title.to_string(),
            icon: Some(icon.to_string()),
        }
    }
}

impl PluginManifest {
    /// Only an address that a browser opens.
    #[must_use]
    pub fn website(&self) -> Option<&str> {
        let website = self.website.as_deref();
        website.filter(|address| address.starts_with("https://"))
    }

    /// Name of the icon for this plugin or one of its commands.
    #[must_use]
    pub fn icon_name(&self, command_id: Option<&str>) -> &'static str {
        let command = self
            .commands
            .iter()
            .find(|command| Some(command.id.as_str()) == command_id);
        command
            .and_then(|command| command.icon.as_ref()?.name())
            .or_else(|| self.icon.as_ref()?.name())
            .unwrap_or("puzzle")
    }
}

/// AI-only tool (never in root search).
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

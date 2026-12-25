pub mod accessory;
pub mod clipboard;
pub mod error;
pub mod icon;
pub mod manifest;
pub mod navigation;
pub mod page;
pub mod settings;
pub mod widget;

pub use accessory::{CommandAccessory, KeyModifier, KeyboardShortcut};
pub use clipboard::{ClipboardApi, ClipboardContent, ClipboardImage};
pub use error::ApiError;
pub use icon::{Icon, IconSource, ImageFormat};
pub use manifest::{
    Capability, CommandManifest, CommandMode, PageFilter, PluginManifest, PluginSource,
    ToolManifest, WidgetManifest, WidgetMode,
};
pub use navigation::{ActionTarget, FormField, MetadataItem, ViewDescriptor};
pub use page::{AfterAction, Form, FormError, ItemDetail, PageAction, PageStatus, Preview};
pub use settings::{SelectOption, SettingsField, SettingsFieldType, SettingsSchema};
pub use widget::{WidgetAction, WidgetDescriptor, WidgetLayout, WidgetProvider};

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A discovered application, returned from the runtime API.
/// All paths are UTF-8 `String` (never `PathBuf`) so this type stays
/// `wasm32-wasip1`-compatible per the WASM-readiness rules (plan §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub exec_path: String,
    pub icon_path: Option<String>,
}

/// A command surfaced to the UI. The host renders it; the provider executes it.
/// For app-launch commands, `action` carries the `exec_path` (used for icon
/// extraction and dispatch).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    /// One or two words for what it is, such as `App`.
    #[serde(default)]
    pub kind: String,
    /// Name of an icon. On a `GridView` page, the text the tile shows.
    pub icon: Option<String>,
    pub keywords: Vec<String>,
    /// Rows of one section must be adjacent; its name heads the first.
    #[serde(default)]
    pub section: Option<String>,
    pub action: String,
}

/// The semantic application API. Both Lumos core and plugins call this —
/// one surface, no bypassing (plan §4).
///
/// `Send` today (Phase 1 is single-threaded UI); `Sync` is added when the
/// runtime is shared across threads.
pub trait ApplicationsApi: Send {
    fn list_apps(&self) -> Result<Vec<AppInfo>, ApiError>;
    fn search_apps(&self, query: &str, max_results: usize) -> Result<Vec<AppInfo>, ApiError>;
    fn launch_app(&self, app_id: &str) -> Result<(), ApiError>;
}

/// Indexed-file search surface. Implemented by the runtime over the
/// `indexer` file table; consumed by core's file-search provider.
pub trait FileSearchApi: Send {
    fn search_files(&self, query: &str, max_results: usize) -> Result<Vec<FileInfo>, ApiError>;
    fn open_file(&self, path: &str) -> Result<(), ApiError>;
    fn indexed_file_count(&self) -> usize;
}

/// A file surfaced from the file index. Wasm-safe (paths as `String`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInfo {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub modified_secs: u64,
}

/// User settings, grouped by plugin id.
pub trait SettingsApi: Send + Sync {
    fn value(&self, section: &str, key: &str) -> Option<serde_json::Value>;
    /// `None` restores the default.
    fn set_value(&self, section: &str, key: &str, value: Option<serde_json::Value>);
}

/// Small named documents that survive restarts.
pub trait StorageApi: Send + Sync {
    fn load(&self, key: &str) -> Option<String>;
    fn save(&self, key: &str, text: &str) -> Result<(), ApiError>;
}

pub trait BrowserApi {
    /// Open `url` in the default browser.
    fn open_url(&self, url: &str) -> Result<(), ApiError>;
}

/// Open top-level windows of other applications.
pub trait WindowsApi {
    /// Most recently used first.
    fn list_windows(&self) -> Result<Vec<WindowInfo>, ApiError>;
    fn activate_window(&self, id: u64) -> Result<(), ApiError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub title: String,
    pub app_name: String,
    pub exec_path: String,
}

/// A source of commands. Lumos merges results from all providers and ranks
/// them centrally (plan §5). No `Send` bound in Phase 1 (single-threaded
/// UI); the bound returns when plugin providers run on background threads.
pub trait CommandProvider {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn query(&self, text: &str, max_results: usize) -> Vec<Command>;
    fn execute(&self, command_id: &str) -> Result<(), ApiError>;

    /// Runs a command chosen in the root search or by its shortcut.
    fn run(&self, command_id: &str) -> Result<AfterAction, ApiError> {
        self.execute(command_id).map(|()| AfterAction::Close)
    }

    /// Commands the user made, each with its own switch, alias and shortcut.
    /// The host finds them by title; their ids are unique within the plugin.
    fn user_commands(&self) -> Vec<Command> {
        Vec::new()
    }

    /// Whether a user command needs words typed after its title.
    fn takes_query(&self, _command_id: &str) -> bool {
        false
    }

    /// The form of a `FormView` command, or the one that edits `item_id`.
    fn form(&self, _command_id: &str, _item_id: Option<&str>) -> Option<Form> {
        None
    }

    /// Saves what [`Self::form`] asked for, with the values by field id.
    /// Returns search text that finds the result.
    fn submit_form(
        &self,
        _command_id: &str,
        _item_id: Option<&str>,
        _values: &HashMap<String, String>,
    ) -> Result<String, FormError> {
        Ok(String::new())
    }

    /// What to offer when nothing at all matches `text`.
    fn fallbacks(&self, _text: &str) -> Vec<Command> {
        Vec::new()
    }

    /// Label and value pairs shown on the plugin's settings page.
    fn statistics(&self) -> Vec<MetadataItem> {
        Vec::new()
    }

    /// Execute a fallback command with the unmatched root-search `query`
    /// available for `{Query}` injection into URL templates (spec §9).
    /// Defaults to `execute` for providers that don't accept fallback queries.
    fn execute_query(&self, command_id: &str, _query: &str) -> Result<(), ApiError> {
        self.execute(command_id)
    }

    /// Choices that narrow the page of a `ListView` or `GridView` command. The first is the
    /// default and shows everything.
    fn page_filters(&self, _command_id: &str) -> Vec<PageFilter> {
        Vec::new()
    }

    /// Items of the page opened by such a command, narrowed by `text` and
    /// the position of the chosen [`Self::page_filters`] entry.
    fn view_items(
        &self,
        _command_id: &str,
        _text: &str,
        _filter: usize,
        _max_results: usize,
    ) -> Vec<Command> {
        Vec::new()
    }

    /// The user came to a page, so what it showed before may be outdated.
    fn page_opened(&self, _command_id: &str) {}

    fn page_status(&self, _command_id: &str) -> PageStatus {
        PageStatus::Ready
    }

    /// What became of actions that answered [`AfterAction::Wait`].
    fn take_outcomes(&self) -> Vec<Result<AfterAction, ApiError>> {
        Vec::new()
    }

    /// Content of the side pane for an item; `None` for pages without one.
    fn view_detail(&self, _command_id: &str, _item_id: &str) -> Option<ItemDetail> {
        None
    }

    /// Actions for an item. Without any, Enter runs [`Self::execute_view_item`].
    fn view_actions(&self, _command_id: &str, _item_id: &str) -> Vec<PageAction> {
        Vec::new()
    }

    fn run_view_action(
        &self,
        _command_id: &str,
        _item_id: &str,
        action_id: &str,
    ) -> Result<AfterAction, ApiError> {
        Err(ApiError::ItemNotFound(action_id.to_string()))
    }

    /// Run an item returned by [`Self::view_items`].
    fn execute_view_item(&self, _command_id: &str, item_id: &str) -> Result<(), ApiError> {
        self.execute(item_id)
    }
}

/// Host-level system actions. No-op in Phase 1; defined here so the surface
/// exists for future built-in commands (plan §4).
pub trait LauncherSystemApi: Send {
    fn hide_palette(&self);
    fn show_toast(&self, message: &str);
}

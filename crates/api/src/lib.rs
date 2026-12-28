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
pub use page::{
    AfterAction, Form, FormError, ItemDetail, NextAction, Outcome, PageAction, PageStatus, Preview,
    Progress, RunNews,
};
pub use settings::{SelectOption, SettingsField, SettingsFieldType, SettingsSchema};
pub use widget::{WidgetAction, WidgetDescriptor, WidgetLayout, WidgetProvider};

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// A discovered application, returned from the runtime API.
/// All paths are UTF-8 `String` (never `PathBuf`) so this type stays
/// `wasm32-wasip1`-compatible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub exec_path: String,
    pub icon_path: Option<String>,
}

impl AppInfo {
    /// Whether it is a part of Windows, such as Task Manager, that Lumos lists
    /// by itself.
    #[must_use]
    pub fn is_system_tool(&self) -> bool {
        self.id.starts_with("sys:")
    }
}

/// What a result is. Decides what can be done with it, unlike its label.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    App,
    SystemTool,
    File,
    Window,
    /// One of Lumos or of a plugin.
    Command,
    WindowsSetting,
    Quicklink,
    Snippet,
    Answer,
    Update,
    Emoji,
    Symbol,
    /// Anything else on the page of a plugin.
    #[default]
    PluginItem,
}

/// A command surfaced to the UI. The host renders it; the provider executes it.
/// For app-launch commands, `action` carries the `exec_path` (used for icon
/// extraction and dispatch).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    #[serde(default)]
    pub source: Source,
    /// One or two words for what it is, such as `App`. Only to be read.
    #[serde(default)]
    pub kind: String,
    /// Name of an icon. On a `GridView` page, the text the tile shows.
    pub icon: Option<String>,
    /// Rows of one section must be adjacent; its name heads the first.
    #[serde(default)]
    pub section: Option<String>,
    pub action: String,
    /// What the item is recognized by when its id changes with every search.
    /// Unique among all plugins; empty if the id stays.
    #[serde(default)]
    pub identity: String,
}

/// The semantic application API. Both Lumos core and plugins call this —
/// one surface, no bypassing.
pub trait ApplicationsApi: Send {
    fn list_apps(&self) -> Result<Vec<AppInfo>, ApiError>;
    fn app(&self, app_id: &str) -> Option<AppInfo>;
    fn search_apps(
        &self,
        query: &str,
        max_results: usize,
        uses: &Uses,
    ) -> Result<Vec<AppInfo>, ApiError>;
    fn launch_app(&self, app_id: &str) -> Result<(), ApiError>;
}

/// How much things were used lately, by their ids. One use today is 1.
pub type Uses = HashMap<String, f64>;

/// How often a file was opened, as the file index counted it up to 0.9.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormerUse {
    pub path: String,
    pub count: u32,
    /// Seconds since 1970.
    pub last_used: u64,
}

/// Indexed-file search surface. Implemented by the runtime over the
/// `indexer` file table; consumed by core's file-search provider.
pub trait FileSearchApi: Send {
    fn search_files(
        &self,
        query: &str,
        max_results: usize,
        uses: &Uses,
    ) -> Result<Vec<FileInfo>, ApiError>;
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

/// Named files that only this user of this computer can read.
pub trait SecretFilesApi: Send + Sync {
    fn names(&self) -> Vec<String>;
    /// `None` if it is not there or cannot be read.
    fn load(&self, name: &str) -> Option<Vec<u8>>;
    fn save(&self, name: &str, bytes: &[u8]) -> Result<(), ApiError>;
    /// One that is not there is no error.
    fn remove(&self, name: &str) -> Result<(), ApiError>;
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

/// Starts the id of every [`WindowsSetting`].
pub const WINDOWS_SETTING_ID: &str = "windows-setting:";

/// Something of Windows that can be opened on its own, such as a switch in Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsSetting {
    /// The same in every language of Windows.
    pub id: String,
    pub name: String,
    /// The part of Windows that it belongs to.
    pub area: String,
    /// What else Windows finds it by: in lower case, separated by `;`.
    pub words: String,
    pub target: SettingTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingTarget {
    /// Arguments that open Settings there.
    Settings(String),
    /// The id list of a task of Control Panel.
    ControlPanel(Vec<u8>),
}

pub trait WindowsSettingsApi {
    /// Empty until they were read.
    fn windows_settings(&self) -> Arc<[WindowsSetting]>;
    fn open_windows_setting(&self, target: &SettingTarget) -> Result<(), ApiError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub title: String,
    pub app_name: String,
    pub exec_path: String,
}

/// A source of commands. Lumos merges results from all providers and ranks
/// them centrally.
pub trait CommandProvider {
    fn id(&self) -> &str;
    fn name(&self) -> &str;

    /// Results for the root search, for providers that have any.
    fn query(&self, _text: &str, _max_results: usize) -> Vec<Command> {
        Vec::new()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        Err(ApiError::ItemNotFound(command_id.to_string()))
    }

    /// The question to answer before a command runs that cannot be undone.
    fn confirmation(&self, _command_id: &str) -> Option<String> {
        None
    }

    /// Runs a command chosen in the root search or by its shortcut.
    fn run(&self, command_id: &str) -> Result<AfterAction, ApiError> {
        self.execute(command_id).map(|()| AfterAction::Close)
    }

    /// Commands the user made, each with its own switch, alias and shortcut.
    /// The host finds them by title; their ids are unique within the plugin.
    fn user_commands(&self) -> Vec<Command> {
        Vec::new()
    }

    /// Everything that [`Self::query`] can find, if each of it is a command with
    /// its own switch, alias and shortcut, such as every application.
    fn listed_commands(&self) -> Vec<Command> {
        Vec::new()
    }

    /// One of [`Self::listed_commands`]. Asked for each result that gets
    /// selected, so long lists should look it up.
    fn listed_command(&self, command_id: &str) -> Option<Command> {
        let mut listed = self.listed_commands().into_iter();
        listed.find(|command| command.id == command_id)
    }

    /// The time to delete what the user no longer wants kept. While Settings is
    /// open, a choice can be one that is only passed on the way to another.
    fn settings_closed(&self) {}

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

    /// The command as it is offered for `words`, if it makes use of them.
    fn with_words(&self, _command_id: &str, _words: &str) -> Option<Command> {
        None
    }

    /// Label and value pairs shown on the plugin's settings page.
    fn statistics(&self) -> Vec<MetadataItem> {
        Vec::new()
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

    /// What happened since the last call in runs that answered [`AfterAction::Wait`].
    fn take_news(&self) -> Vec<(u64, RunNews)> {
        Vec::new()
    }

    /// Does what the [`Outcome`] of a run offers.
    fn run_next(&self, run: u64) -> Result<AfterAction, ApiError> {
        Err(ApiError::ItemNotFound(run.to_string()))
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

/// What is known about a newer version of Lumos.
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateState {
    /// Nobody has looked yet.
    Unknown,
    Checking,
    /// How many percent of this version have arrived.
    Downloading(String, u8),
    /// This version waits to be installed.
    Ready(String),
    /// There is no newer version.
    Current,
    Failed(String),
}

pub trait UpdatesApi {
    fn state(&self) -> UpdateState;
    /// Starts looking for a newer version, which is downloaded as well.
    fn check(&self);
    /// Quits, puts the version that is ready in place and starts it.
    fn install(&self);
}

/// Something the computer itself does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemAction {
    LockScreen,
    Sleep,
    Hibernate,
    ShutDown,
    Restart,
    LogOut,
    TurnOffDisplays,
    ToggleMute,
    VolumeUp,
    VolumeDown,
    /// From 0 to 100.
    SetVolume(u8),
    ToggleMicrophone,
    PlayPause,
    NextTrack,
    PreviousTrack,
    ToggleDarkMode,
    ShowDesktop,
    OpenRecycleBin,
    /// Takes a while when there is much in it.
    EmptyRecycleBin,
    ToggleHiddenFiles,
}

pub trait ComputerApi: Send + Sync {
    /// Returns what to tell the user; empty if it can be seen or heard anyway.
    fn perform(&self, action: SystemAction) -> Result<String, ApiError>;
    /// How many things the recycle bin holds, and their bytes.
    fn recycle_bin(&self) -> (u64, u64);
}

/// Host-level system actions.
pub trait LauncherSystemApi: Send {
    fn hide_palette(&self);
    fn show_toast(&self, message: &str);
}

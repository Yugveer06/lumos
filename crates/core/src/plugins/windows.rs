//! `lumos.windows` built-in plugin: lists open windows and focuses one.

use std::rc::Rc;

use crate::plugins::plugin_manifest_from_toml;
use api::{ApiError, Command, CommandProvider, PluginManifest, WindowsApi};

pub const MANIFEST_TOML: &str = include_str!("windows/plugin.toml");

/// Manifest parsed from the embedded `plugin.toml` — single source of truth.
#[must_use]
pub fn manifest() -> PluginManifest {
    plugin_manifest_from_toml(MANIFEST_TOML).expect("embedded windows/plugin.toml is invalid")
}

pub struct WindowsPlugin {
    windows: Rc<dyn WindowsApi>,
}

impl WindowsPlugin {
    #[must_use]
    pub fn new(windows: Rc<dyn WindowsApi>) -> Self {
        Self { windows }
    }
}

impl CommandProvider for WindowsPlugin {
    fn id(&self) -> &'static str {
        "lumos.windows"
    }

    fn name(&self) -> &'static str {
        "Windows"
    }

    fn query(&self, _text: &str, _max_results: usize) -> Vec<Command> {
        Vec::new()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        Err(ApiError::ItemNotFound(command_id.to_string()))
    }

    fn view_items(
        &self,
        _command_id: &str,
        text: &str,
        _filter: usize,
        max_results: usize,
    ) -> Vec<Command> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        self.windows
            .list_windows()
            .unwrap_or_default()
            .into_iter()
            .filter(|window| {
                let haystack = format!("{} {}", window.title, window.app_name).to_lowercase();
                words.iter().all(|word| haystack.contains(word))
            })
            .take(max_results)
            .map(|window| Command {
                id: window.id.to_string(),
                title: window.title,
                subtitle: window.app_name,
                kind: "Window".to_string(),
                icon: Some("window".to_string()),
                action: window.exec_path,
                ..Command::default()
            })
            .collect()
    }

    fn execute_view_item(&self, _command_id: &str, item_id: &str) -> Result<(), ApiError> {
        let id = item_id
            .parse()
            .map_err(|_| ApiError::ItemNotFound(item_id.to_string()))?;
        self.windows.activate_window(id)
    }
}

//! `lumos.file-search` built-in plugin.

use std::path::Path;
use std::rc::Rc;

use crate::file_kind;
use crate::plugins::plugin_manifest_from_toml;
use api::{ApiError, Command, FileSearchApi, MetadataItem, PluginManifest};

pub const MANIFEST_TOML: &str = include_str!("file_search/plugin.toml");

/// Manifest parsed from the embedded `plugin.toml` — single source of truth.
#[must_use]
pub fn manifest() -> PluginManifest {
    plugin_manifest_from_toml(MANIFEST_TOML).expect("embedded file_search/plugin.toml is invalid")
}

pub struct FileSearchPlugin {
    runtime: Rc<dyn FileSearchApi>,
}

impl FileSearchPlugin {
    #[must_use]
    pub fn new(runtime: Rc<dyn FileSearchApi>) -> Self {
        Self { runtime }
    }
}

impl api::CommandProvider for FileSearchPlugin {
    fn id(&self) -> &'static str {
        "lumos.file-search"
    }

    fn name(&self) -> &'static str {
        "File Search"
    }

    fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        self.runtime
            .search_files(text, max_results)
            .unwrap_or_default()
            .into_iter()
            .map(|file| {
                let (icon, kind) = file_kind::describe(&file.name);
                Command {
                    id: file.path.clone(),
                    title: file.name,
                    subtitle: file_kind::shown_folder(&file.path),
                    kind,
                    icon: Some(icon.to_string()),
                    action: file.path,
                    ..Command::default()
                }
            })
            .collect()
    }

    fn view_items(
        &self,
        _command_id: &str,
        text: &str,
        _filter: usize,
        max_results: usize,
    ) -> Vec<Command> {
        self.query(text, max_results)
    }

    fn statistics(&self) -> Vec<MetadataItem> {
        vec![MetadataItem {
            label: "Indexed Files".to_string(),
            value: self.runtime.indexed_file_count().to_string(),
        }]
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        if !Path::new(command_id).is_absolute() {
            return Err(ApiError::ItemNotFound(command_id.to_string()));
        }
        self.runtime.open_file(command_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::CommandMode;

    #[test]
    fn manifest_matches_embedded_toml() {
        let m = manifest();
        assert_eq!(m.id, "lumos.file-search");
        assert_eq!(m.name, "File Search");
        assert_eq!(m.author, "lumos");
        assert_eq!(m.version, "1.0.0");

        let icon = m.icon.expect("manifest declares an icon");
        assert_eq!(icon, api::IconSource::builtin(api::Icon::FileSearch));

        let ids: Vec<&str> = m.commands.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["search-files", "open-file-search"]);
        assert_eq!(m.commands[0].mode, CommandMode::RootSearch);
        assert_eq!(m.commands[1].mode, CommandMode::ListView);
    }
}

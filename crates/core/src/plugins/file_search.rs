//! `lumos.file-search` built-in plugin.

use std::path::Path;
use std::rc::Rc;

use crate::file_kind;
use crate::plugins::builtin_manifest;
use crate::usage::Usage;
use api::{ApiError, Command, FileSearchApi, MetadataItem, PluginManifest, Source};

pub const ID: &str = "lumos.file-search";

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("file_search/plugin.toml"))
}

pub struct FileSearchPlugin {
    runtime: Rc<dyn FileSearchApi>,
    usage: Rc<Usage>,
}

impl FileSearchPlugin {
    pub(crate) fn new(runtime: Rc<dyn FileSearchApi>, usage: Rc<Usage>) -> Self {
        Self { runtime, usage }
    }
}

pub fn command(path: String) -> Command {
    let name = path.rsplit(['\\', '/']).next();
    let name = name.unwrap_or_default().to_string();
    let (icon, kind) = file_kind::describe(&name);
    Command {
        id: path.clone(),
        title: name,
        subtitle: file_kind::shown_folder(&path),
        source: Source::File,
        kind,
        icon: Some(icon.to_string()),
        action: path,
        ..Command::default()
    }
}

impl api::CommandProvider for FileSearchPlugin {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "File Search"
    }

    fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        self.runtime
            .search_files(text, max_results, &self.usage.uses())
            .unwrap_or_default()
            .into_iter()
            .map(|file| command(file.path))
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

    fn execute_view_item(&self, _command_id: &str, item_id: &str) -> Result<(), ApiError> {
        self.execute(item_id)?;
        let command = command(item_id.to_string());
        self.usage.record(command, Some(ID.to_string()));
        Ok(())
    }
}

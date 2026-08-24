//! `lumos.file-search` built-in plugin.

use std::rc::Rc;

use api::{
    ApiError, Command, CommandManifest, CommandMode, FileSearchApi, Icon, IconSource,
    PluginManifest, PluginSource,
};

pub const MANIFEST_TOML: &str = include_str!("file_search/plugin.toml");

#[must_use]
pub fn manifest() -> PluginManifest {
    let _: toml::Value = toml::from_str(MANIFEST_TOML).expect("file_search plugin.toml invalid");
    PluginManifest {
        id: "lumos.file-search".into(),
        name: "File Search".into(),
        description: Some("Search indexed files".into()),
        author: "lumos".into(),
        version: "1.0.0".into(),
        icon: Some(Icon::File.into()),
        source: PluginSource::Builtin,
        capabilities: Vec::new(),
        commands: vec![
            CommandManifest {
                id: "search-files".into(),
                title: "Search Files".into(),
                description: Some("Search files via root palette".into()),
                mode: CommandMode::RootSearch,
                icon: Some(IconSource::Builtin(Icon::File)),
                accepts_fallback_query: false,
                settings: None,
            },
            CommandManifest {
                id: "open-file-search".into(),
                title: "Search Files".into(),
                description: Some("Open file search list view".into()),
                mode: CommandMode::ListView,
                icon: Some(IconSource::Builtin(Icon::File)),
                accepts_fallback_query: false,
                settings: None,
            },
        ],
        tools: Vec::new(),
        settings: None,
        widget: None,
    }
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
            .map(|file| Command {
                id: file.path.clone(),
                title: file.name,
                subtitle: file.path.clone(),
                icon: None,
                keywords: Vec::new(),
                action: file.path,
            })
            .collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        self.runtime.open_file(command_id)
    }
}

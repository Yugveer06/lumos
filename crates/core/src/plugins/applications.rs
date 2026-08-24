//! `lumos.applications` built-in plugin.
//! Wraps the runtime `ApplicationsApi` as a `CommandProvider` registered via
//! `PluginRegistry`. Manifest embedded via `include_str!()` per spec §1.

use std::rc::Rc;

use api::{
    ApiError, ApplicationsApi, Command, CommandManifest, CommandMode, Icon, IconSource,
    PluginManifest, PluginSource,
};

pub const MANIFEST_TOML: &str = include_str!("applications/plugin.toml");

#[must_use]
pub fn manifest() -> PluginManifest {
    // Validate embedded toml is syntactically valid (no heavy parsing).
    let _: toml::Value = toml::from_str(MANIFEST_TOML).expect("applications plugin.toml invalid");
    PluginManifest {
        id: "lumos.applications".into(),
        name: "Applications".into(),
        description: Some("Search and launch installed applications".into()),
        author: "lumos".into(),
        version: "1.0.0".into(),
        icon: Some(Icon::Package.into()),
        source: PluginSource::Builtin,
        capabilities: Vec::new(),
        commands: vec![
            CommandManifest {
                id: "search-applications".into(),
                title: "Search Applications".into(),
                description: Some("Search installed applications".into()),
                mode: CommandMode::RootSearch,
                icon: Some(IconSource::Builtin(Icon::Package)),
                accepts_fallback_query: false,
                settings: None,
            },
            CommandManifest {
                id: "reindex-applications".into(),
                title: "Reindex Applications".into(),
                description: Some("Rebuild the application index".into()),
                mode: CommandMode::NoView,
                icon: Some(IconSource::Builtin(Icon::Package)),
                accepts_fallback_query: false,
                settings: None,
            },
        ],
        tools: Vec::new(),
        settings: None,
        widget: None,
    }
}

pub struct ApplicationsPlugin {
    runtime: Rc<dyn ApplicationsApi>,
}

impl ApplicationsPlugin {
    #[must_use]
    pub fn new(runtime: Rc<dyn ApplicationsApi>) -> Self {
        Self { runtime }
    }
}

impl api::CommandProvider for ApplicationsPlugin {
    fn id(&self) -> &'static str {
        "lumos.applications"
    }

    fn name(&self) -> &'static str {
        "Applications"
    }

    fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        self.runtime
            .search_apps(text, max_results)
            .unwrap_or_default()
            .into_iter()
            .map(|app| Command {
                id: app.id,
                title: app.name,
                subtitle: app.subtitle,
                icon: None,
                keywords: Vec::new(),
                action: app.exec_path,
            })
            .collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        if command_id == "reindex-applications" {
            // Built-in "Reindex" is a host-level command; for Phase 3a it just
            // triggers a refresh via the runtime is not directly accessible
            // here (single-threaded RefCell). The caller (LauncherCore) handles
            // it via the runtime accessor. Return Ok to indicate handled.
            return Ok(());
        }
        self.runtime.launch_app(command_id)
    }
}

//! `lumos.applications` built-in plugin.
//! Wraps the runtime `ApplicationsApi` as a `CommandProvider` registered via
//! `PluginRegistry`. Manifest embedded via `include_str!()` per spec §1.

use std::rc::Rc;

use crate::plugins::builtin_manifest;
use api::{ApiError, ApplicationsApi, Command, PluginManifest};

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("applications/plugin.toml"))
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
                kind: if app.subtitle == "System Action" {
                    "System".to_string()
                } else {
                    "App".to_string()
                },
                icon: Some("app".to_string()),
                action: app.exec_path,
                ..Command::default()
            })
            .collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        self.runtime.launch_app(command_id)
    }
}

//! `lumos.applications` built-in plugin.
//! Wraps the runtime `ApplicationsApi` as a `CommandProvider` registered via
//! `PluginRegistry`.

use std::rc::Rc;

use crate::plugins::builtin_manifest;
use crate::usage::Usage;
use api::{ApiError, AppInfo, ApplicationsApi, Command, PluginManifest, Source};

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("applications/plugin.toml"))
}

pub struct ApplicationsPlugin {
    runtime: Rc<dyn ApplicationsApi>,
    usage: Rc<Usage>,
}

impl ApplicationsPlugin {
    pub(crate) fn new(runtime: Rc<dyn ApplicationsApi>, usage: Rc<Usage>) -> Self {
        Self { runtime, usage }
    }
}

fn command(app: AppInfo) -> Command {
    let (source, kind) = if app.is_system_tool() {
        (Source::SystemTool, "System")
    } else {
        (Source::App, "App")
    };
    Command {
        id: app.id,
        title: app.name,
        source,
        kind: kind.to_string(),
        icon: Some("app".to_string()),
        action: app.exec_path,
        ..Command::default()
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
            .search_apps(text, max_results, &self.usage.uses())
            .unwrap_or_default()
            .into_iter()
            .map(command)
            .collect()
    }

    fn listed_commands(&self) -> Vec<Command> {
        let apps = self.runtime.list_apps().unwrap_or_default();
        apps.into_iter().map(command).collect()
    }

    fn listed_command(&self, command_id: &str) -> Option<Command> {
        self.runtime.app(command_id).map(command)
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        self.runtime.launch_app(command_id)
    }
}

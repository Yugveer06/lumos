//! `lumos.applications` built-in plugin.
//! Wraps the runtime `ApplicationsApi` as a `CommandProvider` registered via
//! `PluginRegistry`. Manifest embedded via `include_str!()` per spec §1.

use std::rc::Rc;

use crate::plugins::plugin_manifest_from_toml;
use api::{ApiError, ApplicationsApi, Command, PluginManifest};

pub const MANIFEST_TOML: &str = include_str!("applications/plugin.toml");

/// Manifest parsed from the embedded `plugin.toml` — single source of truth.
#[must_use]
pub fn manifest() -> PluginManifest {
    plugin_manifest_from_toml(MANIFEST_TOML).expect("embedded applications/plugin.toml is invalid")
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
        if command_id == "reindex-applications" {
            // Built-in "Reindex" is a host-level command; for Phase 3a it just
            // triggers a refresh via the runtime is not directly accessible
            // here (single-threaded RefCell). Return Ok to indicate handled.
            return Ok(());
        }
        self.runtime.launch_app(command_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::CommandMode;

    #[test]
    fn manifest_matches_embedded_toml() {
        let m = manifest();
        assert_eq!(m.id, "lumos.applications");
        assert_eq!(m.name, "Applications");
        assert_eq!(m.author, "lumos");
        assert_eq!(m.version, "1.0.0");

        // [plugin] icon = "package" → builtin Lucide icon.
        let icon = m.icon.expect("manifest declares an icon");
        assert_eq!(icon, api::IconSource::builtin(api::Icon::Package));

        let ids: Vec<&str> = m.commands.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["search-applications", "reindex-applications"]);
        assert_eq!(m.commands[0].mode, CommandMode::RootSearch);
        assert_eq!(m.commands[1].mode, CommandMode::NoView);
    }
}

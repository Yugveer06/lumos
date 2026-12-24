//! Query orchestrator, plugin registry, and action dispatcher for lumos
//! (plan §2: "Core").
//!
//! The package name is `launcher` because the import name `core` collides
//! with `std::core`; the crate lives at `crates/core/` per the workspace
//! layout in the architecture plan §3.

use api::{ApiError, ApplicationsApi, Command, FileSearchApi};
use std::rc::Rc;

mod diagnostic;
mod error;
pub mod placeholder;
pub mod plugin_registry;
pub mod plugins;

pub use diagnostic::{DiagnosticProvider, DiagnosticStat};
pub use error::CoreError;
pub use placeholder::{PlaceholderContext, PlaceholderResolver};
pub use plugin_registry::{FallbackEntry, PluginRegistry, RegisteredPlugin, RegisteredWidget};

pub struct LauncherCore {
    registry: PluginRegistry,
}

impl LauncherCore {
    pub fn new(runtime: Rc<dyn ApplicationsApi>, file_search: Rc<dyn FileSearchApi>) -> Self {
        let mut registry = PluginRegistry::new();

        // Built-in plugins (Phase 3a) — manifests embedded via include_str!().
        let apps_manifest = plugins::applications::manifest();
        let apps_plugin = plugins::applications::ApplicationsPlugin::new(runtime);
        registry.register(apps_manifest, Box::new(apps_plugin));

        let file_manifest = plugins::file_search::manifest();
        let file_plugin = plugins::file_search::FileSearchPlugin::new(file_search);
        registry.register(file_manifest, Box::new(file_plugin));

        // Web searches — fallback commands; launcher currently no-ops on execute
        // (Phase 3b will wire platform BrowserApi / `launch_path`).
        let web_manifest = plugins::web_searches::manifest();
        let web_plugin = plugins::web_searches::WebSearchesPlugin::new(|url| {
            // Phase 3a stub: in real host, `platform.reveal`/`launch_path` opens URL.
            // Keep clippy clean by touching `url`.
            let _ = url;
            Ok(())
        });
        registry.register(web_manifest, Box::new(web_plugin));

        let mut core = Self { registry };
        core.register_with_widget(
            plugins::calculator::manifest(),
            Box::new(plugins::calculator::CalculatorPlugin),
            RegisteredWidget {
                mode: api::WidgetMode::Sync,
                source: api::PluginSource::Builtin,
                keywords: Vec::new(),
                timeout_ms: 0,
                provider: Box::new(plugins::calculator::CalculatorWidget),
            },
        );
        core
    }

    /// Access the underlying registry (for Settings window, diagnostics, etc.).
    #[must_use]
    pub fn registry(&self) -> &PluginRegistry {
        &self.registry
    }

    #[must_use]
    pub fn registry_mut(&mut self) -> &mut PluginRegistry {
        &mut self.registry
    }

    pub fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        let plugins = self.registry.plugins();
        if plugins.is_empty() || max_results == 0 {
            return Vec::new();
        }
        let mut commands = Vec::new();
        for plugin in plugins {
            let remaining = max_results.saturating_sub(commands.len());
            if remaining == 0 {
                break;
            }
            let mut cmds = plugin.provider.query(text, remaining);
            commands.append(&mut cmds);
        }
        commands.truncate(max_results);
        commands
    }

    pub fn execute_item(&self, id: &str) -> Result<(), CoreError> {
        for plugin in self.registry.plugins() {
            match plugin.provider.execute(id) {
                Ok(()) => return Ok(()),
                Err(ApiError::ItemNotFound(_)) => {}
                Err(e) => return Err(CoreError::Provider(e.to_string())),
            }
        }
        Err(CoreError::ItemNotFound(id.to_string()))
    }

    /// Registers a `PluginManifest` that declares a `widget`. Use this for
    /// features (Calculator, Snippets, etc.) that provide widgets via the
    /// standard registry flow. Call-site must supply the matching
    /// `crate::plugin_registry::RegisteredWidget`; the manifest's
    /// `widget.keywords`/`widget.timeout_ms` are the canonical index values.
    ///
    /// For the current Phase 3a built-ins this isn't used (they have no
    /// widgets). 3b+ native/WASM loaders should use this instead of
    /// `register() + register_widget()` so orphaned widgets are impossible.
    pub fn register_with_widget(
        &mut self,
        manifest: api::PluginManifest,
        provider: Box<dyn api::CommandProvider>,
        widget: crate::plugin_registry::RegisteredWidget,
    ) {
        assert!(
            manifest.widget.is_some(),
            "register_with_widget requires manifest.widget.is_some()"
        );
        self.registry.register(manifest, provider);
        self.registry.register_widget(widget);
    }

    /// Execute a fallback command with the unmatched root-search `query`
    /// (spec §9: the query is injected as `{Query}` into URL templates).
    ///
    /// Phase 3a foundation only: the Slint host still calls `execute_item`
    /// and does not yet render `fallback_for` results, so this path is covered
    /// by unit tests until the palette wires the "Use with..." section.
    pub fn execute_fallback(&self, fallback: &FallbackEntry, query: &str) -> Result<(), CoreError> {
        for plugin in self.registry.plugins() {
            if plugin.provider.id() == fallback.plugin_id {
                return plugin
                    .provider
                    .execute_query(&fallback.command_id, query)
                    .map_err(|e| CoreError::Provider(e.to_string()));
            }
        }
        Err(CoreError::ItemNotFound(fallback.command_id.clone()))
    }

    /// Fallback commands to show when `query` yields no results.
    #[must_use]
    pub fn fallback_for(&self, query: &str) -> Vec<FallbackEntry> {
        if query.trim().is_empty() {
            return Vec::new();
        }
        self.registry.fallback_commands().to_vec()
    }

    /// Tier 1 sync widget (UI thread, <1 ms).
    #[must_use]
    pub fn widget_sync(&self, query: &str) -> Option<api::WidgetDescriptor> {
        self.registry.evaluate_widget_sync(query)
    }

    /// Tier 2 async widget (keyword-gated, thread pool; Phase 3a synchronous stub).
    #[must_use]
    pub fn widget_async(&self, query: &str) -> Option<api::WidgetDescriptor> {
        self.registry.evaluate_widget_async(query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockApps;
    impl ApplicationsApi for MockApps {
        fn list_apps(&self) -> Result<Vec<api::AppInfo>, ApiError> {
            Ok(Vec::new())
        }
        fn search_apps(
            &self,
            query: &str,
            max_results: usize,
        ) -> Result<Vec<api::AppInfo>, ApiError> {
            if query == "only-apps" {
                let apps = (0..max_results.min(10))
                    .map(|i| api::AppInfo {
                        id: format!("app-{i}"),
                        name: format!("App {i}"),
                        subtitle: "Test".into(),
                        exec_path: format!("C:\\App{i}.exe"),
                        icon_path: None,
                    })
                    .collect();
                return Ok(apps);
            }
            Ok(Vec::new())
        }
        fn launch_app(&self, _app_id: &str) -> Result<(), ApiError> {
            Ok(())
        }
    }

    struct MockFiles;
    impl FileSearchApi for MockFiles {
        fn search_files(
            &self,
            _query: &str,
            _max_results: usize,
        ) -> Result<Vec<api::FileInfo>, ApiError> {
            Ok(Vec::new())
        }
        fn open_file(&self, _path: &str) -> Result<(), ApiError> {
            Ok(())
        }
    }

    #[test]
    fn calculator_answers_root_queries() {
        let core = LauncherCore::new(Rc::new(MockApps), Rc::new(MockFiles));
        assert!(core.widget_sync("note").is_none());
        assert!(core.widget_sync("2+2").is_some());
    }

    #[test]
    fn query_fills_remaining_quota() {
        let core = LauncherCore::new(Rc::new(MockApps), Rc::new(MockFiles));
        // Even though files and web searches return 0, apps must fill up to requested max_results (10)
        let results = core.query("only-apps", 10);
        assert_eq!(results.len(), 10);
    }

    #[test]
    fn query_respects_max_results() {
        let core = LauncherCore::new(Rc::new(MockApps), Rc::new(MockFiles));
        assert!(core.query("only-apps", 0).is_empty());
        assert_eq!(core.query("only-apps", 1).len(), 1);
        // Over-requesting clamps to what the provider returns.
        assert_eq!(core.query("only-apps", 100).len(), 10);
    }
}

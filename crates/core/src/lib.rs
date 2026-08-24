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

        Self { registry }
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
        let mut commands = Vec::new();
        for plugin in self.registry.plugins() {
            commands.extend(plugin.provider.query(text, max_results));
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

//! Query orchestrator, plugin registry, and action dispatcher for lumos
//! (plan §2: "Core").
//!
//! The package name is `launcher` because the import name `core` collides
//! with `std::core`; the crate lives at `crates/core/` per the workspace
//! layout in the architecture plan §3.

use api::{
    AfterAction, ApiError, ApplicationsApi, BrowserApi, ClipboardApi, Command, CommandMode,
    CommandProvider, FileSearchApi, ItemDetail, PageAction, StorageApi, WindowsApi,
};
use plugins::calculator::{CalculatorPlugin, CalculatorWidget, ExchangeRates, History};
use plugins::clipboard::{ClipboardHistory, ClipboardPlugin};
use std::rc::Rc;
use std::sync::Arc;

mod diagnostic;
mod error;
pub mod placeholder;
pub mod plugin_registry;
pub mod plugins;

pub use diagnostic::{DiagnosticProvider, DiagnosticStat};
pub use error::CoreError;
pub use placeholder::{PlaceholderContext, PlaceholderResolver};
pub use plugin_registry::{FallbackEntry, PluginRegistry, RegisteredPlugin, RegisteredWidget};

/// A command whose title only matches in part must not displace the best apps.
const PARTIAL_VIEW_MATCH_POSITION: usize = 3;

/// A page opened by a `ListView` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListView {
    plugin_id: String,
    command_id: String,
    pub title: String,
}

impl ListView {
    fn item_id(&self) -> String {
        format!("{}/{}", self.plugin_id, self.command_id)
    }
}

/// Everything the built-in plugins need from the host.
pub struct HostServices {
    pub applications: Rc<dyn ApplicationsApi>,
    pub file_search: Rc<dyn FileSearchApi>,
    pub windows: Rc<dyn WindowsApi>,
    pub browser: Rc<dyn BrowserApi>,
    pub clipboard: Rc<dyn ClipboardApi>,
    pub storage: Arc<dyn StorageApi>,
    pub exchange_rates: Arc<ExchangeRates>,
    pub clipboard_history: Arc<ClipboardHistory>,
}

pub struct LauncherCore {
    registry: PluginRegistry,
}

impl LauncherCore {
    pub fn new(services: HostServices) -> Self {
        let HostServices {
            applications,
            file_search,
            windows,
            browser,
            clipboard,
            storage,
            exchange_rates,
            clipboard_history,
        } = services;
        let mut registry = PluginRegistry::new();

        // Built-in plugins (Phase 3a) — manifests embedded via include_str!().
        let apps_manifest = plugins::applications::manifest();
        let apps_plugin = plugins::applications::ApplicationsPlugin::new(applications);
        registry.register(apps_manifest, Box::new(apps_plugin));

        // Results keep registration order, and fuzzy file matches are plentiful
        // enough to bury anything registered after them.
        registry.register(
            plugins::clipboard::manifest(),
            Box::new(ClipboardPlugin::new(
                clipboard_history,
                clipboard.clone(),
                browser.clone(),
            )),
        );

        let web_manifest = plugins::web_searches::manifest();
        let web_plugin =
            plugins::web_searches::WebSearchesPlugin::new(move |url| browser.open_url(url));
        registry.register(web_manifest, Box::new(web_plugin));

        let file_manifest = plugins::file_search::manifest();
        let file_plugin = plugins::file_search::FileSearchPlugin::new(file_search);
        registry.register(file_manifest, Box::new(file_plugin));

        registry.register(
            plugins::windows::manifest(),
            Box::new(plugins::windows::WindowsPlugin::new(windows)),
        );

        let history = Arc::new(History::open(storage));
        let mut core = Self { registry };
        core.register_with_widget(
            plugins::calculator::manifest(),
            Box::new(CalculatorPlugin::new(history.clone(), clipboard)),
            RegisteredWidget {
                mode: api::WidgetMode::Sync,
                source: api::PluginSource::Builtin,
                keywords: Vec::new(),
                timeout_ms: 0,
                provider: Box::new(CalculatorWidget::new(history, exchange_rates)),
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
        for view in self.list_views() {
            let position = match view_match(&view.title, text) {
                Some(ViewMatch::Title) => 0,
                Some(ViewMatch::Partial) => PARTIAL_VIEW_MATCH_POSITION.min(commands.len()),
                None => continue,
            };
            commands.insert(
                position,
                Command {
                    id: view.item_id(),
                    title: view.title,
                    subtitle: "Command".to_string(),
                    icon: None,
                    keywords: Vec::new(),
                    section: None,
                    action: String::new(),
                },
            );
        }
        commands.truncate(max_results);
        commands
    }

    fn list_views(&self) -> impl Iterator<Item = ListView> {
        self.registry.plugins().iter().flat_map(|plugin| {
            plugin
                .manifest
                .commands
                .iter()
                .filter(|command| command.mode == CommandMode::ListView)
                .map(|command| ListView {
                    plugin_id: plugin.manifest.id.clone(),
                    command_id: command.id.clone(),
                    title: command.title.clone(),
                })
        })
    }

    /// The page that a root item opens, if it opens one instead of running.
    #[must_use]
    pub fn list_view(&self, item_id: &str) -> Option<ListView> {
        self.list_views().find(|view| view.item_id() == item_id)
    }

    #[must_use]
    pub fn query_view(
        &self,
        view: &ListView,
        text: &str,
        filter: usize,
        max_results: usize,
    ) -> Vec<Command> {
        self.view_provider(view).map_or_else(Vec::new, |provider| {
            provider.view_items(&view.command_id, text, filter, max_results)
        })
    }

    pub fn execute_view_item(&self, view: &ListView, item_id: &str) -> Result<(), CoreError> {
        self.view_provider(view)
            .ok_or_else(|| CoreError::ItemNotFound(item_id.to_string()))?
            .execute_view_item(&view.command_id, item_id)
            .map_err(|e| CoreError::Provider(e.to_string()))
    }

    #[must_use]
    pub fn page_filters(&self, view: &ListView) -> Vec<String> {
        self.view_provider(view)
            .map_or_else(Vec::new, |provider| provider.page_filters(&view.command_id))
    }

    #[must_use]
    pub fn view_detail(&self, view: &ListView, item_id: &str) -> Option<ItemDetail> {
        self.view_provider(view)?
            .view_detail(&view.command_id, item_id)
    }

    #[must_use]
    pub fn view_actions(&self, view: &ListView, item_id: &str) -> Vec<PageAction> {
        self.view_provider(view).map_or_else(Vec::new, |provider| {
            provider.view_actions(&view.command_id, item_id)
        })
    }

    pub fn run_view_action(
        &self,
        view: &ListView,
        item_id: &str,
        action_id: &str,
    ) -> Result<AfterAction, CoreError> {
        self.view_provider(view)
            .ok_or_else(|| CoreError::ItemNotFound(item_id.to_string()))?
            .run_view_action(&view.command_id, item_id, action_id)
            .map_err(|e| CoreError::Provider(e.to_string()))
    }

    fn view_provider(&self, view: &ListView) -> Option<&dyn CommandProvider> {
        self.registry
            .plugins()
            .iter()
            .find(|plugin| plugin.manifest.id == view.plugin_id)
            .map(|plugin| plugin.provider.as_ref())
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

    pub fn widget_action_ran(&self, query: &str, action_id: &str) {
        self.registry.widget_action_ran(query, action_id);
    }

    /// Tier 2 async widget (keyword-gated, thread pool; Phase 3a synchronous stub).
    #[must_use]
    pub fn widget_async(&self, query: &str) -> Option<api::WidgetDescriptor> {
        self.registry.evaluate_widget_async(query)
    }
}

enum ViewMatch {
    Title,
    Partial,
}

fn view_match(title: &str, query: &str) -> Option<ViewMatch> {
    let title = title.to_lowercase();
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    if title.starts_with(&query) {
        return Some(ViewMatch::Title);
    }
    query
        .split_whitespace()
        .all(|word| title.split_whitespace().any(|part| part.starts_with(word)))
        .then_some(ViewMatch::Partial)
}

#[cfg(test)]
pub(crate) mod test_support {
    use api::{ApiError, ClipboardApi, ClipboardContent, StorageApi};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct MemoryStorage(Mutex<HashMap<String, String>>);
    impl StorageApi for MemoryStorage {
        fn load(&self, key: &str) -> Option<String> {
            self.0.lock().unwrap().get(key).cloned()
        }
        fn save(&self, key: &str, text: &str) -> Result<(), ApiError> {
            self.0.lock().unwrap().insert(key.into(), text.into());
            Ok(())
        }
    }

    #[derive(Default)]
    pub struct MemoryClipboard(pub RefCell<Vec<ClipboardContent>>);
    impl ClipboardApi for MemoryClipboard {
        fn set_content(&self, content: &ClipboardContent) -> Result<(), ApiError> {
            self.0.borrow_mut().push(content.clone());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemoryClipboard, MemoryStorage};
    use std::cell::RefCell;

    #[derive(Default)]
    struct MockWindows(RefCell<Vec<u64>>);
    impl WindowsApi for MockWindows {
        fn list_windows(&self) -> Result<Vec<api::WindowInfo>, ApiError> {
            Ok([(7, "Inbox", "mail"), (9, "Notes on Rust", "editor")]
                .map(|(id, title, app_name)| api::WindowInfo {
                    id,
                    title: title.into(),
                    app_name: app_name.into(),
                    exec_path: format!("C:\\{app_name}.exe"),
                })
                .into())
        }
        fn activate_window(&self, id: u64) -> Result<(), ApiError> {
            self.0.borrow_mut().push(id);
            Ok(())
        }
    }

    #[derive(Default)]
    struct MockBrowser(RefCell<Vec<String>>);
    impl BrowserApi for MockBrowser {
        fn open_url(&self, url: &str) -> Result<(), ApiError> {
            self.0.borrow_mut().push(url.to_string());
            Ok(())
        }
    }

    fn services() -> HostServices {
        HostServices {
            applications: Rc::new(MockApps),
            file_search: Rc::new(MockFiles),
            windows: Rc::new(MockWindows::default()),
            browser: Rc::new(MockBrowser::default()),
            clipboard: Rc::new(MemoryClipboard::default()),
            storage: Arc::new(MemoryStorage::default()),
            exchange_rates: Arc::default(),
            clipboard_history: Arc::default(),
        }
    }

    fn core() -> LauncherCore {
        LauncherCore::new(services())
    }

    fn titles(commands: &[Command]) -> Vec<&str> {
        commands.iter().map(|c| c.title.as_str()).collect()
    }

    #[test]
    fn list_view_commands_appear_only_when_they_match() {
        let core = core();
        assert_eq!(titles(&core.query("swi", 10)), ["Switch Windows"]);
        assert_eq!(titles(&core.query("windows", 10)), ["Switch Windows"]);
        assert!(core.query("indows", 10).is_empty());
        assert!(!titles(&core.query("", 10)).contains(&"Switch Windows"));
    }

    #[test]
    fn partial_command_matches_stay_below_the_best_apps() {
        let results = core().query("win", 10);
        assert_eq!(
            titles(&results)[..5],
            ["App 0", "App 1", "App 2", "Switch Windows", "App 3"]
        );
        assert_eq!(results.len(), 10);
    }

    #[test]
    fn window_page_filters_and_activates_through_its_own_plugin() {
        let windows = Rc::new(MockWindows::default());
        let core = LauncherCore::new(HostServices {
            windows: windows.clone(),
            ..services()
        });
        let id = core.query("switch", 10)[0].id.clone();
        let view = core.list_view(&id).unwrap();

        assert_eq!(
            titles(&core.query_view(&view, "", 0, 10)),
            ["Inbox", "Notes on Rust"]
        );
        assert_eq!(titles(&core.query_view(&view, "", 0, 1)), ["Inbox"]);
        let found = core.query_view(&view, "rust EDITOR", 0, 10);
        assert_eq!(titles(&found), ["Notes on Rust"]);

        core.execute_view_item(&view, &found[0].id).unwrap();
        assert_eq!(*windows.0.borrow(), [9]);
        assert!(core.execute_view_item(&view, "not a window").is_err());
    }

    #[test]
    fn web_search_results_open_in_the_browser() {
        let browser = Rc::new(MockBrowser::default());
        let core = LauncherCore::new(HostServices {
            applications: Rc::new(EmptyApps),
            browser: browser.clone(),
            ..services()
        });
        let results = core.query("google rust", 10);
        assert_eq!(titles(&results), ["Google Search", "google rust.txt"]);
        core.execute_item(&results[0].id).unwrap();
        assert_eq!(
            *browser.0.borrow(),
            ["https://www.google.com/search?q=rust"]
        );
    }

    struct EmptyApps;
    impl ApplicationsApi for EmptyApps {
        fn list_apps(&self) -> Result<Vec<api::AppInfo>, ApiError> {
            Ok(Vec::new())
        }
        fn search_apps(&self, _: &str, _: usize) -> Result<Vec<api::AppInfo>, ApiError> {
            Ok(Vec::new())
        }
        fn launch_app(&self, app_id: &str) -> Result<(), ApiError> {
            Err(ApiError::ItemNotFound(app_id.to_string()))
        }
    }

    #[test]
    fn ordinary_items_do_not_open_a_page() {
        assert!(core().list_view("app-1").is_none());
    }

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
            if query == "only-apps" || query == "win" {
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
            query: &str,
            _max_results: usize,
        ) -> Result<Vec<api::FileInfo>, ApiError> {
            if query == "google rust" {
                return Ok(vec![api::FileInfo {
                    path: "C:\\google rust.txt".into(),
                    name: "google rust.txt".into(),
                    size: 0,
                    modified_secs: 0,
                }]);
            }
            Ok(Vec::new())
        }
        fn open_file(&self, _path: &str) -> Result<(), ApiError> {
            Ok(())
        }
    }

    #[test]
    fn calculator_answers_root_queries() {
        let core = core();
        assert!(core.widget_sync("note").is_none());
        assert!(core.widget_sync("2+2").is_some());
    }

    #[test]
    fn copied_answers_appear_in_calculator_history() {
        let clipboard = Rc::new(MemoryClipboard::default());
        let core = LauncherCore::new(HostServices {
            clipboard: clipboard.clone(),
            ..services()
        });
        core.widget_action_ran("2+2", "copy-expression");
        core.widget_action_ran("1/3", "copy");
        core.widget_action_ran("note", "copy");

        let view = core.list_view("lumos.calculator/history").unwrap();
        let entries = core.query_view(&view, "", 0, 10);
        assert_eq!(titles(&entries), ["0.333333"]);
        assert_eq!(entries[0].subtitle, "1/3");
        core.execute_view_item(&view, &entries[0].id).unwrap();
        assert_eq!(
            *clipboard.0.borrow(),
            [api::ClipboardContent::Text("0.3333333333".into())]
        );
    }

    #[test]
    fn query_fills_remaining_quota() {
        let core = core();
        // Even though files and web searches return 0, apps must fill up to requested max_results (10)
        let results = core.query("only-apps", 10);
        assert_eq!(results.len(), 10);
    }

    #[test]
    fn query_respects_max_results() {
        let core = core();
        assert!(core.query("only-apps", 0).is_empty());
        assert_eq!(core.query("only-apps", 1).len(), 1);
        // Over-requesting clamps to what the provider returns.
        assert_eq!(core.query("only-apps", 100).len(), 10);
    }
}

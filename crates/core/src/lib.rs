//! Query orchestrator, plugin registry, and action dispatcher for lumos
//! (plan §2: "Core").
//!
//! The package name is `launcher` because the import name `core` collides
//! with `std::core`; the crate lives at `crates/core/` per the workspace
//! layout in the architecture plan §3.

use api::{
    AfterAction, ApiError, ApplicationsApi, BrowserApi, ClipboardApi, Command, CommandMode,
    CommandProvider, FileSearchApi, Form, FormError, ItemDetail, MetadataItem, PageAction,
    PageStatus, PluginManifest, SettingsApi, StorageApi, WindowsApi,
};
use plugins::calculator::{CalculatorPlugin, CalculatorWidget, ExchangeRates, History};
use plugins::clipboard::{ClipboardHistory, ClipboardPlugin};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use usage::Usage;

mod diagnostic;
mod error;
mod file_kind;
pub mod placeholder;
pub mod plugin_registry;
pub mod plugins;
mod settings;
mod stored;
mod usage;

pub use diagnostic::{DiagnosticProvider, DiagnosticStat};
pub use error::CoreError;
pub use placeholder::{PlaceholderContext, PlaceholderResolver};
pub use plugin_registry::{FallbackEntry, PluginRegistry, RegisteredPlugin, RegisteredWidget};
pub use settings::PluginSettings;

/// A command whose title only matches in part must not displace the best apps.
const PARTIAL_COMMAND_POSITION: usize = 3;
const MAX_RECENT: usize = 8;

/// A page opened by a `ListView`, `GridView` or `FormView` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListView {
    plugin_id: String,
    command_id: String,
    pub title: String,
    pub is_grid: bool,
}

/// Which results the root search shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    All,
    Apps,
    Files,
    /// Quicklinks and snippets.
    Yours,
}

impl Scope {
    fn includes(self, plugin_id: &str) -> bool {
        match self {
            Self::All => true,
            Self::Apps => plugin_id == "lumos.applications",
            Self::Files => plugin_id == "lumos.file-search",
            Self::Yours => ["lumos.quicklinks", "lumos.snippets"].contains(&plugin_id),
        }
    }
}

/// What choosing a root item leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activation {
    Page(ListView),
    Form(ListView),
    /// Put this in the search box, for the user to add to.
    Complete(String),
    Run,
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
    pub settings: Arc<dyn SettingsApi>,
    pub plugins_folder: PathBuf,
}

pub struct LauncherCore {
    registry: PluginRegistry,
    settings: Arc<dyn SettingsApi>,
    usage: Usage,
    /// What the root search shows, to know what an id stands for.
    shown: RefCell<Vec<Command>>,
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
            settings,
            plugins_folder,
        } = services;
        let mut registry = PluginRegistry::new();

        // First, because only the name or alias of these finds them here.
        let quicklinks_manifest = plugins::quicklinks::manifest();
        let quicklinks_plugin = plugins::quicklinks::QuicklinksPlugin::new(
            storage.clone(),
            PluginSettings::new(settings.clone(), &quicklinks_manifest),
            clipboard.clone(),
            browser.clone(),
        );
        registry.register(quicklinks_manifest, Box::new(quicklinks_plugin));

        let snippets_manifest = plugins::snippets::manifest();
        let snippets_plugin = plugins::snippets::SnippetsPlugin::new(
            storage.clone(),
            PluginSettings::new(settings.clone(), &snippets_manifest),
            clipboard.clone(),
        );
        registry.register(snippets_manifest, Box::new(snippets_plugin));

        let emoji_manifest = plugins::emoji::manifest();
        let emoji_plugin = plugins::emoji::EmojiPlugin::new(
            storage.clone(),
            PluginSettings::new(settings.clone(), &emoji_manifest),
            clipboard.clone(),
        );
        registry.register(emoji_manifest, Box::new(emoji_plugin));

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
        let opener = browser.clone();
        let web_plugin = plugins::web_searches::WebSearchesPlugin::new(
            PluginSettings::new(settings.clone(), &web_manifest),
            move |url| opener.open_url(url),
        );
        registry.register(web_manifest, Box::new(web_plugin));

        let file_manifest = plugins::file_search::manifest();
        let file_plugin = plugins::file_search::FileSearchPlugin::new(file_search);
        registry.register(file_manifest, Box::new(file_plugin));

        registry.register(
            plugins::windows::manifest(),
            Box::new(plugins::windows::WindowsPlugin::new(windows)),
        );

        registry.register(
            plugins::system::manifest(),
            Box::new(plugins::system::SystemPlugin),
        );

        registry.register(
            plugins::installed::manifest(),
            Box::new(plugins::installed::PluginsPlugin::new(
                plugins_folder,
                browser,
                settings.clone(),
            )),
        );

        let history = Arc::new(History::open(storage.clone()));
        let mut core = Self {
            registry,
            settings,
            usage: Usage::open(storage),
            shown: RefCell::default(),
        };
        core.register_with_widget(
            plugins::calculator::manifest(),
            Box::new(CalculatorPlugin::new(history.clone(), clipboard)),
            RegisteredWidget {
                plugin_id: plugins::calculator::manifest().id,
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
        self.query_in(Scope::All, text, max_results)
    }

    pub fn query_in(&self, scope: Scope, text: &str, max_results: usize) -> Vec<Command> {
        let mut found = self.find(scope, text, max_results);
        if text.trim().is_empty() && scope == Scope::All {
            found = self.recent_before(found);
            found.truncate(max_results);
        }
        self.shown.replace(found.clone());
        found
    }

    /// Puts what the user opened lately above everything else.
    fn recent_before(&self, others: Vec<Command>) -> Vec<Command> {
        let made: Vec<Command> = self.root_commands().map(|command| command.result).collect();
        let mut recent: Vec<Command> = self
            .usage
            .recent()
            .into_iter()
            .filter_map(
                |used| match made.iter().find(|command| command.id == used.id) {
                    Some(command) => Some(command.clone()),
                    None if used.id.starts_with("lumos.") => None,
                    None => Some(used),
                },
            )
            .take(MAX_RECENT)
            .collect();
        if recent.is_empty() {
            return others;
        }
        let is_recent = |command: &Command| recent.iter().any(|used| used.id == command.id);
        let others: Vec<Command> = others.into_iter().filter(|c| !is_recent(c)).collect();
        let named = |section: &str, commands: Vec<Command>| {
            let section = Some(section.to_string());
            commands.into_iter().map(move |command| Command {
                section: section.clone(),
                ..command
            })
        };
        recent = named("Recent", recent).collect();
        recent.extend(named("Everything Else", others));
        recent
    }

    /// Remembers that the user opened the shown result with this id.
    pub fn record_use(&self, id: &str) {
        let shown = self.shown.borrow();
        let mut known = self.root_commands().map(|command| command.result);
        // An id that carries what was typed is no use next time.
        let is_lasting = !id.starts_with("lumos.") || known.any(|command| command.id == id);
        if let Some(command) = shown.iter().find(|command| command.id == id)
            && is_lasting
        {
            self.usage.record(Command {
                section: None,
                ..command.clone()
            });
        }
    }

    pub fn forget_use(&self, id: &str) {
        self.usage.forget(id);
    }

    #[must_use]
    pub fn usage_facts(&self, id: &str) -> Vec<MetadataItem> {
        self.usage.facts(id)
    }

    /// The page of the plugin that made a user command, and its id there.
    #[must_use]
    pub fn page_of_user_command(&self, item_id: &str) -> Option<(ListView, String)> {
        self.registry.plugins().iter().find_map(|plugin| {
            let id = &plugin.manifest.id;
            let key = item_id.strip_prefix(id.as_str())?.strip_prefix('/')?;
            let key = key.split('/').next()?;
            let mut made = plugin.provider.user_commands().into_iter();
            made.find(|command| command.id == key)?;
            let mut pages = plugin.manifest.commands.iter();
            let page = pages.find(|command| command.mode == CommandMode::ListView)?;
            let view = ListView {
                plugin_id: id.clone(),
                command_id: page.id.clone(),
                title: page.title.clone(),
                is_grid: false,
            };
            Some((view, key.to_string()))
        })
    }

    fn find(&self, scope: Scope, text: &str, max_results: usize) -> Vec<Command> {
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
            if !self.is_enabled(&plugin.manifest.id) || !scope.includes(&plugin.manifest.id) {
                continue;
            }
            let mut cmds = plugin.provider.query(text, remaining);
            commands.append(&mut cmds);
        }
        let lists_all_made = scope == Scope::Yours && text.trim().is_empty();
        for command in self.root_commands() {
            if scope != Scope::All && !(scope == Scope::Yours && command.is_made_by_user) {
                continue;
            }
            if lists_all_made {
                commands.push(command.result);
                continue;
            }
            let position = match command_match(&command, text) {
                Some(CommandMatch::Full) => 0,
                Some(CommandMatch::Start) => commands
                    .iter()
                    .take(PARTIAL_COMMAND_POSITION)
                    .take_while(|other| starts_with(&other.title, text.trim()))
                    .count(),
                Some(CommandMatch::Partial) => PARTIAL_COMMAND_POSITION.min(commands.len()),
                None => continue,
            };
            commands.insert(position, command.result);
        }
        if commands.is_empty() && !text.trim().is_empty() && scope == Scope::All {
            let enabled = plugins.iter().filter(|p| self.is_enabled(&p.manifest.id));
            commands.extend(enabled.flat_map(|plugin| plugin.provider.fallbacks(text)));
        }
        commands.truncate(max_results);
        commands
    }

    fn is_enabled(&self, plugin_id: &str) -> bool {
        self.manifest(plugin_id)
            .is_none_or(|manifest| self.settings_of(manifest).is_enabled())
    }

    #[must_use]
    pub fn manifest(&self, plugin_id: &str) -> Option<&PluginManifest> {
        let mut plugins = self.registry.plugins().iter();
        plugins
            .find(|plugin| plugin.manifest.id == plugin_id)
            .map(|plugin| &plugin.manifest)
    }

    #[must_use]
    pub fn settings_of(&self, manifest: &PluginManifest) -> PluginSettings {
        PluginSettings::new(self.settings.clone(), manifest)
    }

    /// Commands listed by name: those that open a page, act right away or were
    /// made by the user.
    fn root_commands(&self) -> impl Iterator<Item = RootCommand> {
        self.registry.plugins().iter().flat_map(|plugin| {
            let settings = self.settings_of(&plugin.manifest);
            let declared = plugin.manifest.commands.iter().filter_map(|command| {
                let view = || ListView {
                    plugin_id: plugin.manifest.id.clone(),
                    command_id: command.id.clone(),
                    title: command.title.clone(),
                    is_grid: command.mode == CommandMode::GridView,
                };
                let activation = match command.mode {
                    CommandMode::ListView | CommandMode::GridView => Activation::Page(view()),
                    CommandMode::FormView => Activation::Form(view()),
                    CommandMode::NoView => Activation::Run,
                    _ => return None,
                };
                let result = Command {
                    id: command.id.clone(),
                    title: command.title.clone(),
                    kind: "Command".to_string(),
                    icon: Some("command".to_string()),
                    ..Command::default()
                };
                Some((result, activation, false))
            });
            let made = plugin.provider.user_commands().into_iter().map(|command| {
                let activation = if plugin.provider.takes_query(&command.id) {
                    Activation::Complete(format!("{} ", command.title))
                } else {
                    Activation::Run
                };
                (command, activation, true)
            });
            let commands: Vec<RootCommand> = declared
                .chain(made)
                .filter(|(command, ..)| settings.is_command_enabled(&command.id))
                .map(|(command, activation, is_made_by_user)| RootCommand {
                    alias: settings.alias(&command.id),
                    activation,
                    is_made_by_user,
                    result: Command {
                        id: format!("{}/{}", plugin.manifest.id, command.id),
                        ..command
                    },
                })
                .collect();
            commands
        })
    }

    #[must_use]
    pub fn activation(&self, item_id: &str) -> Activation {
        self.root_commands()
            .find(|command| command.result.id == item_id)
            .map_or(Activation::Run, |command| command.activation)
    }

    /// Commands the user made with this plugin.
    #[must_use]
    pub fn user_commands(&self, plugin_id: &str) -> Vec<Command> {
        let mut plugins = self.registry.plugins().iter();
        plugins
            .find(|plugin| plugin.manifest.id == plugin_id)
            .map_or_else(Vec::new, |plugin| plugin.provider.user_commands())
    }

    #[must_use]
    pub fn form(&self, view: &ListView, item_id: Option<&str>) -> Option<Form> {
        self.view_provider(view)?.form(&view.command_id, item_id)
    }

    /// Returns search text that finds what was saved.
    pub fn submit_form(
        &self,
        view: &ListView,
        item_id: Option<&str>,
        values: &HashMap<String, String>,
    ) -> Result<String, FormError> {
        self.view_provider(view)
            .map_or(Ok(String::new()), |provider| {
                provider.submit_form(&view.command_id, item_id, values)
            })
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

    pub fn page_opened(&self, view: &ListView) {
        if let Some(provider) = self.view_provider(view) {
            provider.page_opened(&view.command_id);
        }
    }

    #[must_use]
    pub fn page_status(&self, view: &ListView) -> PageStatus {
        self.view_provider(view)
            .map_or(PageStatus::Ready, |provider| {
                provider.page_status(&view.command_id)
            })
    }

    /// What became of actions that took a while, with the name of the plugin.
    #[must_use]
    pub fn take_outcomes(&self) -> Vec<(String, Result<AfterAction, ApiError>)> {
        let plugins = self.registry.plugins().iter();
        plugins
            .flat_map(|plugin| {
                let outcomes = plugin.provider.take_outcomes().into_iter();
                outcomes.map(|outcome| (plugin.manifest.name.clone(), outcome))
            })
            .collect()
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

    pub fn execute_item(&self, id: &str) -> Result<AfterAction, CoreError> {
        for plugin in self.registry.plugins() {
            match plugin.provider.run(id) {
                Ok(after) => return Ok(after),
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
        self.registry
            .evaluate_widget_sync_where(query, |plugin_id| self.is_enabled(plugin_id))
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

struct RootCommand {
    result: Command,
    activation: Activation,
    alias: String,
    is_made_by_user: bool,
}

enum CommandMatch {
    Full,
    /// Goes below results that start the same, such as an application.
    Start,
    Partial,
}

fn command_match(command: &RootCommand, query: &str) -> Option<CommandMatch> {
    let title = command.result.title.to_lowercase();
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    if title == query || command.alias.to_lowercase() == query {
        return Some(CommandMatch::Full);
    }
    if title.starts_with(&query) {
        return Some(if command.is_made_by_user {
            CommandMatch::Start
        } else {
            CommandMatch::Full
        });
    }
    query
        .split_whitespace()
        .all(|word| title.split_whitespace().any(|part| part.starts_with(word)))
        .then_some(CommandMatch::Partial)
}

fn starts_with(title: &str, query: &str) -> bool {
    title.to_lowercase().starts_with(&query.to_lowercase())
}

#[cfg(test)]
pub(crate) mod test_support {
    use api::{ApiError, ClipboardApi, ClipboardContent, SettingsApi, StorageApi};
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
    pub struct MemorySettings(Mutex<HashMap<(String, String), serde_json::Value>>);
    impl MemorySettings {
        pub fn is_empty(&self) -> bool {
            self.0.lock().unwrap().is_empty()
        }
    }
    impl SettingsApi for MemorySettings {
        fn value(&self, section: &str, key: &str) -> Option<serde_json::Value> {
            let key = (section.to_string(), key.to_string());
            self.0.lock().unwrap().get(&key).cloned()
        }
        fn set_value(&self, section: &str, key: &str, value: Option<serde_json::Value>) {
            let key = (section.to_string(), key.to_string());
            let mut values = self.0.lock().unwrap();
            match value {
                Some(value) => values.insert(key, value),
                None => values.remove(&key),
            };
        }
    }

    #[derive(Default)]
    pub struct MemoryClipboard(pub RefCell<Vec<ClipboardContent>>);
    impl ClipboardApi for MemoryClipboard {
        fn text(&self) -> Option<String> {
            match self.0.borrow().last() {
                Some(ClipboardContent::Text(text)) => Some(text.clone()),
                _ => None,
            }
        }
        fn set_content(&self, content: &ClipboardContent) -> Result<(), ApiError> {
            self.0.borrow_mut().push(content.clone());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemoryClipboard, MemorySettings, MemoryStorage};
    use serde_json::json;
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
            settings: Arc::new(MemorySettings::default()),
            plugins_folder: PathBuf::new(),
        }
    }

    fn core() -> LauncherCore {
        LauncherCore::new(services())
    }

    fn page(core: &LauncherCore, id: &str) -> ListView {
        match core.activation(id) {
            Activation::Page(view) => view,
            other => panic!("{id} leads to {other:?}"),
        }
    }

    fn titles(commands: &[Command]) -> Vec<&str> {
        commands.iter().map(|c| c.title.as_str()).collect()
    }

    #[test]
    fn list_view_commands_appear_only_when_they_match() {
        let core = core();
        assert_eq!(titles(&core.query("swi", 10)), ["Switch Windows"]);
        assert_eq!(titles(&core.query("windows", 10)), ["Switch Windows"]);
        assert!(!titles(&core.query("indows", 10)).contains(&"Switch Windows"));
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
        let view = page(&core, &id);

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
    fn settings_hide_plugins_and_commands_and_apply_aliases() {
        let settings = Arc::new(MemorySettings::default());
        let core = LauncherCore::new(HostServices {
            settings: settings.clone(),
            ..services()
        });
        let set = |plugin: &str, key: &str, value| settings.set_value(plugin, key, Some(value));

        set("lumos.windows", "aliases", json!({"switch-windows": "win"}));
        assert_eq!(core.query("win", 10)[0].title, "Switch Windows");
        set(
            "lumos.windows",
            "disabled_commands",
            json!(["switch-windows"]),
        );
        assert!(!titles(&core.query("win", 10)).contains(&"Switch Windows"));

        set("lumos.applications", "enabled", json!(false));
        assert!(!titles(&core.query("win", 10)).contains(&"App 0"));

        assert!(core.widget_sync("2+2").is_some());
        set("lumos.calculator", "enabled", json!(false));
        assert!(core.widget_sync("2+2").is_none());
        assert!(
            core.query("calculator history", 10)
                .iter()
                .all(|c| c.title != "Calculator History")
        );
    }

    fn form(core: &LauncherCore) -> ListView {
        match core.activation("lumos.quicklinks/create") {
            Activation::Form(view) => view,
            other => panic!("leads to {other:?}"),
        }
    }

    fn values(name: &str, link: &str) -> HashMap<String, String> {
        [("name", name), ("link", link)]
            .map(|(id, value)| (id.to_string(), value.to_string()))
            .into()
    }

    fn add_quicklink(core: &LauncherCore, name: &str, link: &str) {
        let view = form(core);
        assert!(core.form(&view, None).is_some());
        core.submit_form(&view, None, &values(name, link)).unwrap();
    }

    #[test]
    fn quicklinks_rank_below_apps_that_start_the_same() {
        let settings = Arc::new(MemorySettings::default());
        let core = LauncherCore::new(HostServices {
            settings: settings.clone(),
            ..services()
        });
        add_quicklink(&core, "Only apps", "https://a.example");
        add_quicklink(&core, "App store", "https://b.example");
        add_quicklink(&core, "Win", "https://c.example");
        add_quicklink(&core, "Windy", "https://d.example");

        assert_eq!(titles(&core.query("only", 10))[0], "Only apps");
        assert_eq!(titles(&core.query("win", 3)), ["Win", "Windy", "App 0"]);
        let results = core.query("app store", 20);
        assert_eq!(titles(&results)[0], "App store");
        core.submit_form(
            &form(&core),
            Some("2"),
            &values("App 0 notes", "https://b.example"),
        )
        .unwrap();
        let results = core.query("app 0", 20);
        assert_eq!(titles(&results)[..3], ["App 0", "App 0 notes", "App 1"]);
        settings.set_value("lumos.quicklinks", "disabled_commands", Some(json!(["3"])));
        assert_eq!(titles(&core.query("win", 2)), ["Windy", "App 0"]);
    }

    #[test]
    fn recently_opened_things_come_first_until_something_is_typed() {
        let storage = Arc::new(MemoryStorage::default());
        let services = || HostServices {
            storage: storage.clone(),
            ..services()
        };
        let core = LauncherCore::new(services());
        assert!(core.query("", 10).iter().all(|c| c.section.is_none()));
        add_quicklink(&core, "Docs", "https://docs.rs");
        add_quicklink(&core, "Wiki", "https://wiki.example/{Query}");
        for (text, id) in [
            ("app 0", "app-3"),
            ("docs", "lumos.quicklinks/1"),
            ("switch", "lumos.windows/switch-windows"),
            ("wiki rust", "lumos.quicklinks/2/rust"),
            ("docs", "not shown"),
        ] {
            core.query(text, 20);
            core.record_use(id);
        }
        let core = LauncherCore::new(services());
        let home = core.query("", 10);
        assert_eq!(titles(&home)[..3], ["Switch Windows", "Docs", "App 3"]);
        assert_eq!(home[3].section.as_deref(), Some("Everything Else"));
        assert_eq!(home[0].section.as_deref(), Some("Recent"));
        assert!(core.query("docs", 10)[0].section.is_none());

        let (page, item) = core.page_of_user_command("lumos.quicklinks/1").unwrap();
        core.run_view_action(&page, &item, "delete").unwrap();
        core.forget_use("app-3");
        assert_eq!(
            titles(&core.query("", 10))[..2],
            ["Switch Windows", "Google Search"]
        );
    }

    #[test]
    fn scopes_narrow_the_results() {
        let core = core();
        add_quicklink(&core, "Win", "https://c.example");
        let found = |scope, text| -> Vec<String> {
            let found = core.query_in(scope, text, 20).into_iter();
            found.map(|command| command.title).collect()
        };
        assert_eq!(found(Scope::Yours, "win"), ["Win"]);
        assert_eq!(found(Scope::Yours, ""), ["Win"]);
        assert_eq!(found(Scope::Apps, "win").len(), 10);
        assert_eq!(found(Scope::Files, "google rust"), ["google rust.txt"]);
        assert!(found(Scope::Files, "zzz").is_empty());
    }

    #[test]
    fn quicklinks_open_or_ask_for_words() {
        let browser = Rc::new(MockBrowser::default());
        let core = LauncherCore::new(HostServices {
            browser: browser.clone(),
            ..services()
        });
        add_quicklink(&core, "Docs", "https://docs.rs");
        add_quicklink(&core, "Wiki", "https://wiki.example/{Query}");

        assert_eq!(core.activation("lumos.quicklinks/1"), Activation::Run);
        core.execute_item("lumos.quicklinks/1").unwrap();
        let wiki = core.activation("lumos.quicklinks/2");
        assert_eq!(wiki, Activation::Complete("Wiki ".into()));
        let found = core.query("wiki rust", 10);
        assert_eq!(core.activation(&found[0].id), Activation::Run);
        core.execute_item(&found[0].id).unwrap();
        assert_eq!(
            *browser.0.borrow(),
            ["https://docs.rs", "https://wiki.example/rust"]
        );
    }

    #[test]
    fn offers_web_searches_when_nothing_matches() {
        let results = core().query("zzz unmatched", 10);
        assert_eq!(titles(&results), ["Google Search", "Bing", "DuckDuckGo"]);
        assert_eq!(
            results[0].section.as_deref(),
            Some("Use \"zzz unmatched\" with")
        );
    }

    #[test]
    fn ordinary_items_do_not_open_a_page() {
        assert_eq!(core().activation("app-1"), Activation::Run);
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
            if ["only-apps", "win", "app 0"].contains(&query) {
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
        fn indexed_file_count(&self) -> usize {
            0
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

        let view = page(&core, "lumos.calculator/history");
        let entries = core.query_view(&view, "", 0, 10);
        assert_eq!(titles(&entries), ["0.333333"]);
        assert_eq!(entries[0].subtitle, "1/3");
        core.run_view_action(&view, &entries[0].id, "copy").unwrap();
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

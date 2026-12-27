//! Query orchestrator, plugin registry, and action dispatcher for lumos.
//!
//! The library is called `launcher` because the import name `core` collides
//! with `std::core`.

use api::{
    AfterAction, ApiError, ApplicationsApi, BrowserApi, ClipboardApi, Command, CommandManifest,
    CommandMode, CommandProvider, ComputerApi, FileSearchApi, Form, FormError, ItemDetail,
    MetadataItem, PageAction, PageFilter, PageStatus, PluginManifest, PluginSource, SettingsApi,
    StorageApi, UpdatesApi, WindowsApi, WindowsSettingsApi,
};
use plugins::calculator::{CalculatorPlugin, CalculatorWidget, ExchangeRates, History};
use plugins::clipboard::{ClipboardHistory, ClipboardPlugin};
use plugins::installed::CheckPermissions;
use std::cell::{RefCell, RefMut};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use usage::Usage;

mod error;
mod fallbacks;
mod file_kind;
mod jobs;
pub mod placeholder;
pub mod plugin_registry;
pub mod plugins;
mod settings;
mod space_keys;
mod stored;
mod usage;

use jobs::Next;

pub use error::CoreError;
pub use fallbacks::Fallback;
pub use jobs::{Chosen, JOB_ID, Job, JobState, Jobs, Message, SIGN_DELAY, Session, about};
pub use placeholder::{PlaceholderContext, PlaceholderResolver};
pub use plugin_registry::{PluginRegistry, RegisteredPlugin, RegisteredWidget};
pub use settings::PluginSettings;
pub use space_keys::SpaceKey;

/// What kind of result a command is.
const COMMAND: &str = "Command";
/// In front of the words to search a page for, in the id of a result.
const WORDS: char = '?';
/// A command whose title only matches in part must not displace the best apps.
const PARTIAL_COMMAND_POSITION: usize = 3;
const MAX_RECENT: usize = 8;
/// Items of a page shown in the root search; the page itself has the rest.
const MAX_ADDRESSED: usize = 6;
/// Settings of Windows among all results. There are so many that they would
/// leave no room for files.
const MAX_SETTINGS_AMONG_ALL: usize = 5;

/// A page opened by a `ListView`, `GridView` or `FormView` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListView {
    plugin_id: String,
    command_id: String,
    pub title: String,
    pub is_grid: bool,
}

impl ListView {
    #[must_use]
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    #[must_use]
    pub fn command_id(&self) -> &str {
        &self.command_id
    }

    fn of(manifest: &PluginManifest, command: &CommandManifest) -> Self {
        Self {
            plugin_id: manifest.id.clone(),
            command_id: command.id.clone(),
            title: command.title.clone(),
            is_grid: command.mode == CommandMode::GridView,
        }
    }
}

/// Which results the root search shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    All,
    Apps,
    /// Those of Lumos and of plugins.
    Commands,
    Files,
    /// Quicklinks and snippets.
    Yours,
    /// Those of Windows.
    Settings,
}

impl Scope {
    fn includes(self, plugin_id: &str) -> bool {
        match self {
            Self::All => true,
            Self::Apps => plugin_id == "lumos.applications",
            // Its results, such as the volume that was typed, are commands.
            Self::Commands => ["lumos.computer", plugins::web_searches::ID].contains(&plugin_id),
            Self::Files => plugin_id == "lumos.file-search",
            Self::Yours => ["lumos.quicklinks", "lumos.snippets"].contains(&plugin_id),
            Self::Settings => plugin_id == plugins::windows_settings::ID,
        }
    }

    fn includes_command(self, command: &RootCommand) -> bool {
        match self {
            // Listed here too, they would rank above applications and match more.
            Self::All => !command.is_found_by_its_plugin,
            Self::Commands => !command.is_made_by_user,
            Self::Yours => command.is_made_by_user,
            Self::Apps | Self::Files | Self::Settings => false,
        }
    }
}

/// What choosing a root item leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activation {
    Page(ListView),
    /// Open the page and search it for this.
    PageWith(ListView, String),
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
    pub windows_settings: Rc<dyn WindowsSettingsApi>,
    pub browser: Rc<dyn BrowserApi>,
    pub clipboard: Rc<dyn ClipboardApi>,
    pub storage: Arc<dyn StorageApi>,
    pub exchange_rates: Arc<ExchangeRates>,
    pub clipboard_history: Arc<ClipboardHistory>,
    pub settings: Arc<dyn SettingsApi>,
    pub updates: Rc<dyn UpdatesApi>,
    pub computer: Arc<dyn ComputerApi>,
    /// Makes the host call [`LauncherCore::follow_jobs`], from any thread.
    pub wake: Arc<dyn Fn() + Send + Sync>,
    pub plugins_folder: PathBuf,
    pub check_permissions: CheckPermissions,
}

pub struct LauncherCore {
    registry: PluginRegistry,
    settings: Arc<dyn SettingsApi>,
    usage: Usage,
    /// What the root search shows, to know what an id stands for.
    shown: RefCell<Vec<Command>>,
    /// Ids of results and the plugins that found them.
    sources: RefCell<HashMap<String, String>>,
    /// Pages that the root search is searching.
    addressed: RefCell<Vec<ListView>>,
    jobs: RefCell<Jobs>,
    updates: Rc<dyn UpdatesApi>,
    /// The result that installs an update, if one was ready when Lumos was opened.
    update: RefCell<Option<Command>>,
}

impl LauncherCore {
    pub fn new(services: HostServices) -> Self {
        let HostServices {
            applications,
            file_search,
            windows,
            windows_settings,
            browser,
            clipboard,
            storage,
            exchange_rates,
            clipboard_history,
            settings,
            updates,
            computer,
            wake,
            plugins_folder,
            check_permissions,
        } = services;
        let mut registry = PluginRegistry::default();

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
        let web_plugin = plugins::web_searches::WebSearchesPlugin::new(
            PluginSettings::new(settings.clone(), &web_manifest),
            browser.clone(),
        );
        registry.register(web_manifest, Box::new(web_plugin));

        register_windows_settings(&mut registry, windows_settings);

        let file_manifest = plugins::file_search::manifest();
        let file_plugin = plugins::file_search::FileSearchPlugin::new(file_search);
        registry.register(file_manifest, Box::new(file_plugin));

        registry.register(
            plugins::windows::manifest(),
            Box::new(plugins::windows::WindowsPlugin::new(windows)),
        );

        registry.register(
            plugins::computer::manifest(),
            Box::new(plugins::computer::ComputerPlugin::new(computer, wake)),
        );

        registry.register(
            plugins::game_mode::manifest(),
            Box::new(plugins::game_mode::GameModePlugin),
        );

        registry.register(
            plugins::system::manifest(),
            Box::new(plugins::system::SystemPlugin::new(updates.clone())),
        );

        registry.register(
            plugins::installed::manifest(),
            Box::new(plugins::installed::PluginsPlugin::new(
                plugins_folder,
                browser,
                settings.clone(),
                check_permissions,
            )),
        );

        let history = Arc::new(History::open(storage.clone()));
        let mut core = Self {
            registry,
            settings,
            usage: Usage::open(storage),
            shown: RefCell::default(),
            sources: RefCell::default(),
            addressed: RefCell::default(),
            jobs: RefCell::default(),
            updates,
            update: RefCell::default(),
        };
        core.register_calculator(history, clipboard, exchange_rates);
        core
    }

    fn register_calculator(
        &mut self,
        history: Arc<History>,
        clipboard: Rc<dyn ClipboardApi>,
        exchange_rates: Arc<ExchangeRates>,
    ) {
        let calculator_manifest = plugins::calculator::manifest();
        let plugin_id = calculator_manifest.id.clone();
        self.register_with_widget(
            calculator_manifest,
            Box::new(CalculatorPlugin::new(history.clone(), clipboard)),
            RegisteredWidget {
                plugin_id,
                mode: api::WidgetMode::Sync,
                source: api::PluginSource::Builtin,
                keywords: Vec::new(),
                timeout_ms: 0,
                provider: Box::new(CalculatorWidget::new(history, exchange_rates)),
            },
        );
    }

    /// Access the underlying registry (for Settings window, diagnostics, etc.).
    #[must_use]
    pub fn registry(&self) -> &PluginRegistry {
        &self.registry
    }

    /// Puts `plugins` in place of all that are not part of Lumos.
    pub fn replace_installed(&mut self, plugins: Vec<RegisteredPlugin>) {
        let is_installed = |id: &str| {
            let manifest = self.manifest(id);
            manifest.is_none_or(|manifest| manifest.source != PluginSource::Builtin)
        };
        let now = Instant::now();
        self.jobs.borrow_mut().lose_runs(is_installed, now);
        self.registry.replace_installed(plugins);
    }

    /// Call before showing the results of a new session. An update that gets
    /// ready later waits for the next one: a new first row would take the
    /// Enter meant for another.
    pub fn begin_session(&self) {
        self.jobs.borrow_mut().palette_opened();
        let update = plugins::system::offer(self.updates.as_ref());
        self.update.replace(update.map(|update| Command {
            section: Some("Update".to_string()),
            ..update
        }));
    }

    pub fn jobs(&self) -> RefMut<'_, Jobs> {
        self.jobs.borrow_mut()
    }

    pub fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        self.query_in(Scope::All, text, max_results)
    }

    pub fn query_in(&self, scope: Scope, text: &str, max_results: usize) -> Vec<Command> {
        let mut found = self.find(scope, text, max_results);
        if text.trim().is_empty() && scope == Scope::All {
            found = self.happening_before(self.recent_before(found));
            if let Some(update) = self.update.borrow().clone() {
                in_sections(&mut found);
                found.insert(0, update);
            }
            found.truncate(max_results);
        }
        let addressed = if scope == Scope::All {
            self.search_addressed(text)
        } else {
            self.addressed.take();
            Vec::new()
        };
        if !addressed.is_empty() {
            found = addressed
                .into_iter()
                .chain(in_section("Everything Else", found))
                .collect();
        }
        if scope == Scope::All {
            found.extend(self.fallbacks_for(text, &found));
        }
        self.shown.replace(found.clone());
        found
    }

    fn happening_before(&self, others: Vec<Command>) -> Vec<Command> {
        let now = self.jobs.borrow().results();
        if now.is_empty() {
            return others;
        }
        let is_listed = |other: &Command| {
            let about = about(None, other);
            now.iter().any(|job| job.identity == about)
        };
        let mut others: Vec<Command> = others.into_iter().filter(|c| !is_listed(c)).collect();
        in_sections(&mut others);
        in_section("Happening Now", now).chain(others).collect()
    }

    /// Puts what the user opened lately above everything else.
    fn recent_before(&self, others: Vec<Command>) -> Vec<Command> {
        let made: Vec<Command> = self.root_commands().map(|command| command.result).collect();
        let mut recent = self.usage.recent(MAX_RECENT, |used, plugin_id| {
            if let Some(command) = made.iter().find(|command| command.id == used.id) {
                return Some(command.clone());
            }
            let is_gone = used.id.starts_with("lumos.")
                || used.kind == COMMAND
                || plugin_id.is_some_and(|id| !self.is_command_on(id, &used.id));
            (!is_gone).then(|| used.clone())
        });
        if recent.is_empty() {
            return others;
        }
        let is_recent = |command: &Command| recent.iter().any(|used| used.id == command.id);
        let others: Vec<Command> = others.into_iter().filter(|c| !is_recent(c)).collect();
        recent = in_section("Recent", recent).collect();
        recent.extend(in_section("Everything Else", others));
        recent
    }

    fn is_command_on(&self, plugin_id: &str, command_id: &str) -> bool {
        self.manifest(plugin_id).is_some_and(|manifest| {
            let settings = self.settings_of(manifest);
            settings.is_command_enabled(command_id)
        })
    }

    /// Runs a result of the root search, and remembers that if it worked. What is
    /// not there any more is forgotten.
    pub fn run_item(&self, id: &str) -> Result<AfterAction, CoreError> {
        let ran = self.execute_item(id);
        match &ran {
            Ok(_) => self.record_use(id),
            Err(CoreError::ItemNotFound(_)) => self.forget_use(id),
            Err(CoreError::Provider(_)) => {}
        }
        ran
    }

    /// Remembers that the user opened the result with this id, which a shortcut
    /// does without showing it.
    pub fn record_use(&self, id: &str) {
        let shown = self.shown.borrow();
        let mut known = self.root_commands().map(|command| command.result);
        // An id that carries what was typed is no use next time.
        let is_of_plugin = id.starts_with("lumos.") || self.command_of(id).is_some();
        let is_lasting = !is_of_plugin || known.any(|command| command.id == id);
        if !is_lasting {
            return;
        }
        let source = self.sources.borrow().get(id).cloned();
        let shown = shown.iter().find(|command| command.id == id).cloned();
        let found = shown
            .or_else(|| self.root_command(id))
            .map(|command| (command, source))
            .or_else(|| {
                let (command, plugin_id) = self.listed(id)?;
                Some((command, Some(plugin_id)))
            });
        if let Some((command, source)) = found {
            let command = Command {
                section: None,
                ..command
            };
            self.usage.record(command, source);
        }
    }

    /// A command that a plugin lists, such as an application, and that plugin.
    fn listed(&self, id: &str) -> Option<(Command, String)> {
        self.registry.plugins().iter().find_map(|plugin| {
            let command = plugin.provider.listed_command(id)?;
            Some((command, plugin.manifest.id.clone()))
        })
    }

    pub fn forget_use(&self, id: &str) {
        if let Some((owner, command_id)) = self.command_behind(id)
            && let Some(plugin) = self.plugin(&owner.id)
        {
            plugin.provider.forget_use(&command_id);
        }
        self.usage.forget(id);
    }

    #[must_use]
    pub fn usage_facts(&self, id: &str) -> Vec<MetadataItem> {
        self.usage.facts(id)
    }

    /// The page of the plugin that made a user command, and its id there,
    /// with the words typed after its name.
    #[must_use]
    pub fn page_of_user_command(&self, item_id: &str) -> Option<(ListView, String)> {
        self.registry.plugins().iter().find_map(|plugin| {
            let id = &plugin.manifest.id;
            let item = item_id.strip_prefix(id.as_str())?.strip_prefix('/')?;
            let key = item.split('/').next()?;
            let mut made = plugin.provider.user_commands().into_iter();
            made.find(|command| command.id == key)?;
            let mut pages = plugin.manifest.commands.iter();
            let page = pages.find(|command| command.mode == CommandMode::ListView)?;
            Some((ListView::of(&plugin.manifest, page), item.to_string()))
        })
    }

    /// Respects what the user chose for single results that are commands: some
    /// are turned off, others have an alias.
    fn query_plugin(
        &self,
        plugin: &RegisteredPlugin,
        text: &str,
        max_results: usize,
    ) -> Vec<Command> {
        let settings = self.settings_of(&plugin.manifest);
        let (disabled, aliases) = (settings.disabled_commands(), settings.aliases());
        // Those turned off must not take the place of others.
        let wanted = max_results.saturating_add(disabled.len());
        let mut found = plugin.provider.query(text, wanted);
        found.retain(|command| !disabled.contains(&command.id));
        let query = text.trim().to_lowercase();
        let named = aliases.iter();
        let named = named.filter(|(id, alias)| {
            !query.is_empty() && alias.to_lowercase() == query && !disabled.contains(id)
        });
        for (id, _) in named {
            if let Some(command) = plugin.provider.listed_command(id) {
                found.retain(|other| other.id != *id);
                found.insert(0, command);
            }
        }
        found.truncate(max_results);
        found
    }

    fn find(&self, scope: Scope, text: &str, max_results: usize) -> Vec<Command> {
        let plugins = self.registry.plugins();
        if plugins.is_empty() || max_results == 0 {
            return Vec::new();
        }
        let mut commands = Vec::new();
        let mut settings = Vec::new();
        let mut sources = HashMap::new();
        for plugin in plugins {
            let mut remaining = max_results.saturating_sub(commands.len());
            if remaining == 0 {
                break;
            }
            if !self.is_enabled(&plugin.manifest.id) || !scope.includes(&plugin.manifest.id) {
                continue;
            }
            let is_settings = plugin.manifest.id == plugins::windows_settings::ID;
            if is_settings && scope == Scope::All {
                if text.trim().is_empty() {
                    continue;
                }
                remaining = remaining.min(MAX_SETTINGS_AMONG_ALL);
            }
            let found = self.query_plugin(plugin, text, remaining);
            let ids = found.iter().map(|command| command.id.clone());
            sources.extend(ids.map(|id| (id, plugin.manifest.id.clone())));
            if is_settings {
                settings = found;
            } else {
                commands.extend(found);
            }
        }
        self.sources.replace(sources);
        let query = text.trim().to_lowercase();
        let lists_all = scope != Scope::All && query.is_empty();
        for command in self.root_commands() {
            if !scope.includes_command(&command) {
                continue;
            }
            let is_same = |other: &Command| other.title == command.result.title;
            if command.is_found_by_its_plugin && commands.iter().any(is_same) {
                continue;
            }
            if lists_all {
                commands.push(command.result);
                continue;
            }
            let position = match command_match(&command, &query) {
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
        if lists_all && scope == Scope::Commands {
            commands.sort_by_cached_key(|command| command.title.to_lowercase());
        }
        // Only now, as the places of commands depend on what comes before them.
        let files = {
            let sources = self.sources.borrow();
            commands.iter().position(|command| {
                let source = sources.get(&command.id);
                source.is_some_and(|source| source == "lumos.file-search")
            })
        };
        let files = files.unwrap_or(commands.len());
        commands.splice(files..files, settings);
        commands.truncate(max_results);
        commands
    }

    /// The page and words that `text` stands for, such as `zed notes`.
    fn addressed_by<'a>(&self, text: &'a str) -> Vec<(ListView, &'a str)> {
        let Some((name, words)) = text.trim_start().split_once(char::is_whitespace) else {
            return Vec::new();
        };
        let words = words.trim();
        if words.is_empty() {
            return Vec::new();
        }
        let is_name =
            |other: &str| !other.is_empty() && other.to_lowercase() == name.to_lowercase();
        let plugins = self.registry.plugins().iter();
        plugins
            .flat_map(|plugin| {
                let settings = self.settings_of(&plugin.manifest);
                let is_script = matches!(plugin.manifest.source, PluginSource::Script { .. });
                let commands = plugin.manifest.commands.iter();
                commands.filter_map(move |command| {
                    let is_addressed = command.mode == CommandMode::ListView
                        && (command.keyword.as_deref().is_some_and(is_name)
                            || is_script && is_name(&settings.alias(&command.id)))
                        && settings.is_command_enabled(&command.id);
                    is_addressed.then(|| (ListView::of(&plugin.manifest, command), words))
                })
            })
            .collect()
    }

    /// Whether the root search waits for a page, or shows some of its items.
    #[must_use]
    pub fn is_searching_pages(&self) -> bool {
        !self.addressed.borrow().is_empty()
    }

    fn search_addressed(&self, text: &str) -> Vec<Command> {
        let addressed = self.addressed_by(text);
        let views: Vec<ListView> = addressed.iter().map(|(view, _)| view.clone()).collect();
        let before = self.addressed.replace(views);
        let found = addressed.into_iter().flat_map(|(view, words)| {
            if !before.contains(&view) {
                self.page_opened(&view);
            }
            let filter = self.first_filter(&view);
            let mut items = self.query_view(&view, words, filter, MAX_ADDRESSED + 1);
            let has_more = items.len() > MAX_ADDRESSED;
            items.truncate(MAX_ADDRESSED);
            let hint = match self.page_status(&view) {
                PageStatus::Loading if items.is_empty() => Some("Searching…".to_string()),
                PageStatus::Failed(e) => Some(e),
                _ => has_more.then(|| "Show All Results".to_string()),
            };
            let page = format!("{}/{}", view.plugin_id, view.command_id);
            let mut commands: Vec<Command> = items
                .into_iter()
                .map(|item| Command {
                    id: format!("{page}/{}", item.id),
                    ..item
                })
                .collect();
            commands.extend(hint.map(|hint| Command {
                id: format!("{page}/{WORDS}{words}"),
                title: hint,
                subtitle: view.title.clone(),
                kind: COMMAND.to_string(),
                icon: Some(self.icon_of(&view)),
                ..Command::default()
            }));
            in_section(&view.title, commands).collect::<Vec<_>>()
        });
        found.collect()
    }

    /// The command that an id such as `author.name/command/rest` belongs to,
    /// and the rest.
    fn command_of<'a>(&self, item_id: &'a str) -> Option<(ListView, &'a str)> {
        self.registry.plugins().iter().find_map(|plugin| {
            let id = &plugin.manifest.id;
            let rest = item_id.strip_prefix(id.as_str())?.strip_prefix('/')?;
            let (command_id, rest) = rest.split_once('/').unwrap_or((rest, ""));
            let mut commands = plugin.manifest.commands.iter();
            let command = commands.find(|command| command.id == command_id)?;
            Some((ListView::of(&plugin.manifest, command), rest))
        })
    }

    /// The page an item of the root search was taken from, and its id there.
    #[must_use]
    pub fn page_of_item(&self, item_id: &str) -> Option<(ListView, String)> {
        let (view, rest) = self.command_of(item_id)?;
        let is_item = !rest.is_empty() && !rest.starts_with(WORDS);
        is_item.then(|| (view, rest.to_string()))
    }

    fn icon_of(&self, view: &ListView) -> String {
        self.manifest(&view.plugin_id)
            .map_or("command", |manifest| {
                manifest.icon_name(Some(&view.command_id))
            })
            .to_string()
    }

    fn is_enabled(&self, plugin_id: &str) -> bool {
        self.manifest(plugin_id)
            .is_none_or(|manifest| self.settings_of(manifest).is_enabled())
    }

    #[must_use]
    pub fn manifest(&self, plugin_id: &str) -> Option<&PluginManifest> {
        self.plugin(plugin_id).map(|plugin| &plugin.manifest)
    }

    fn plugin(&self, id: &str) -> Option<&RegisteredPlugin> {
        let mut plugins = self.registry.plugins().iter();
        plugins.find(|plugin| plugin.manifest.id == id)
    }

    #[must_use]
    pub fn settings_of(&self, manifest: &PluginManifest) -> PluginSettings {
        PluginSettings::new(self.settings.clone(), manifest)
    }

    /// Commands listed by name: those that open a page, act right away or were
    /// made by the user.
    fn root_commands(&self) -> impl Iterator<Item = RootCommand> {
        let plugins = self.registry.plugins().iter();
        let commands = plugins.flat_map(|plugin| self.commands_in(plugin));
        commands.filter(|command| command.is_on)
    }

    /// Those of one plugin, with the ones that are turned off.
    fn commands_in(&self, plugin: &RegisteredPlugin) -> Vec<RootCommand> {
        let settings = self.settings_of(&plugin.manifest);
        let is_found_by_its_plugin = plugin.manifest.id == plugins::web_searches::ID;
        let declared = plugin.manifest.commands.iter().filter_map(|command| {
            let view = || ListView::of(&plugin.manifest, command);
            let activation = match command.mode {
                CommandMode::ListView | CommandMode::GridView => Activation::Page(view()),
                CommandMode::FormView => Activation::Form(view()),
                CommandMode::NoView => Activation::Run,
                _ => return None,
            };
            let result = Command {
                id: command.id.clone(),
                title: command.title.clone(),
                kind: COMMAND.to_string(),
                icon: Some(plugin.manifest.icon_name(Some(&command.id)).to_string()),
                ..Command::default()
            };
            Some((result, activation, Some(command.other_names.clone())))
        });
        let made = plugin.provider.user_commands().into_iter().map(|command| {
            let activation = if plugin.provider.takes_query(&command.id) {
                Activation::Complete(format!("{} ", command.title))
            } else {
                Activation::Run
            };
            (command, activation, None)
        });
        declared
            .chain(made)
            .map(|(command, activation, other_names)| RootCommand {
                is_found_by_its_plugin,
                is_on: settings.is_command_enabled(&command.id),
                alias: settings.alias(&command.id),
                activation,
                is_made_by_user: other_names.is_none(),
                other_names: other_names.unwrap_or_default(),
                result: Command {
                    id: format!("{}/{}", plugin.manifest.id, command.id),
                    ..command
                },
            })
            .collect()
    }

    #[must_use]
    pub fn activation(&self, item_id: &str) -> Activation {
        if let Some((view, rest)) = self.command_of(item_id)
            && let Some(words) = rest.strip_prefix(WORDS)
        {
            return Activation::PageWith(view, words.to_string());
        }
        self.root_commands()
            .find(|command| command.result.id == item_id)
            .map_or(Activation::Run, |command| command.activation)
    }

    /// Commands the user made with this plugin.
    #[must_use]
    pub fn user_commands(&self, plugin_id: &str) -> Vec<Command> {
        self.plugin(plugin_id)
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

    /// Takes in what plugins report about actions that take a while, and
    /// returns what is left to do now.
    #[must_use]
    pub fn follow_jobs(&self, session: Session) -> Vec<AfterAction> {
        let mut jobs = self.jobs.borrow_mut();
        let now = Instant::now();
        let plugins = self.registry.plugins().iter();
        let news = plugins.flat_map(|plugin| {
            let news = plugin.provider.take_news().into_iter();
            news.map(|(run, news)| (plugin.manifest.id.as_str(), run, news))
        });
        news.filter_map(|(plugin, run, news)| jobs.hear(plugin, run, news, session, now))
            .collect()
    }

    /// Does what an ended job offers, such as trying again.
    pub fn run_next(&self, about: &str, session: Session) -> Result<AfterAction, CoreError> {
        let not_found = || CoreError::ItemNotFound(about.to_string());
        let next = self.jobs.borrow_mut().take_next(about);
        let (chosen, run) = match next.ok_or_else(not_found)? {
            Next::Held(held) => return Ok(held),
            Next::Run(chosen, run) => (*chosen, run),
        };
        let plugin = self.plugin(&chosen.plugin_id).ok_or_else(not_found)?;
        let after = plugin.provider.run_next(run);
        let mut jobs = self.jobs.borrow_mut();
        let now = Instant::now();
        match after {
            Ok(AfterAction::Wait(run)) => jobs.begin(chosen, run, session, now),
            Ok(after) => return Ok(after),
            Err(e) => jobs.fail(chosen, e.to_string(), session, now),
        }
        Ok(AfterAction::Stay)
    }

    /// A command as the root search shows it.
    #[must_use]
    pub fn root_command(&self, id: &str) -> Option<Command> {
        let mut commands = self.root_commands();
        commands
            .find(|command| command.result.id == id)
            .map(|command| command.result)
    }

    /// The plugin that a result is from.
    #[must_use]
    pub fn owner_of(&self, item_id: &str) -> Option<&PluginManifest> {
        let owner = self.plugin_of(item_id).map(String::from);
        let owner = owner.or_else(|| self.sources.borrow().get(item_id).cloned());
        let owner = owner.or_else(|| self.usage.plugin_of(item_id));
        self.manifest(&owner.or_else(|| Some(self.listed(item_id)?.1))?)
    }

    /// The plugin of a result that is a command, and its id there. Those that a
    /// plugin lists, such as applications, have ids without the plugin.
    #[must_use]
    pub fn command_behind(&self, item_id: &str) -> Option<(&PluginManifest, String)> {
        let owner = self.owner_of(item_id)?;
        if let Some(id) = item_id
            .strip_prefix(owner.id.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
        {
            self.root_command(item_id)?;
            return Some((owner, id.to_string()));
        }
        self.plugin(&owner.id)?.provider.listed_command(item_id)?;
        Some((owner, item_id.to_string()))
    }

    /// The id that a command of a plugin has among all results.
    #[must_use]
    pub fn item_id(&self, plugin_id: &str, command_id: &str) -> String {
        let plugin = self.plugin(plugin_id);
        if plugin.is_some_and(|plugin| plugin.provider.listed_command(command_id).is_some()) {
            command_id.to_string()
        } else {
            format!("{plugin_id}/{command_id}")
        }
    }

    /// Results of a plugin that are commands of their own.
    #[must_use]
    pub fn listed_commands(&self, plugin_id: &str) -> Vec<Command> {
        self.plugin(plugin_id)
            .map_or_else(Vec::new, |plugin| plugin.provider.listed_commands())
    }

    /// The commands of a plugin that can be opened by name.
    #[must_use]
    pub fn commands_of(&self, plugin_id: &str) -> Vec<Command> {
        let commands = self.root_commands();
        commands
            .filter(|command| !command.is_made_by_user)
            .map(|command| command.result)
            .filter(|command| self.plugin_of(&command.id) == Some(plugin_id))
            .collect()
    }

    /// The plugin that a result with this id belongs to, if its id says so.
    #[must_use]
    pub fn plugin_of(&self, item_id: &str) -> Option<&str> {
        let ids = self
            .registry
            .plugins()
            .iter()
            .map(|p| p.manifest.id.as_str());
        ids.into_iter().find(|id| {
            let rest = item_id.strip_prefix(id);
            rest.is_some_and(|rest| rest.starts_with('/'))
        })
    }

    pub fn execute_view_item(&self, view: &ListView, item_id: &str) -> Result<(), CoreError> {
        let not_found = || CoreError::ItemNotFound(item_id.to_string());
        let provider = self.view_provider(view).ok_or_else(not_found)?;
        provider
            .execute_view_item(&view.command_id, item_id)
            .map_err(|e| match e {
                ApiError::ItemNotFound(_) => {
                    self.forget_use(item_id);
                    not_found()
                }
                e => CoreError::Provider(e.to_string()),
            })
    }

    #[must_use]
    pub fn page_filters(&self, view: &ListView) -> Vec<PageFilter> {
        self.view_provider(view)
            .map_or_else(Vec::new, |provider| provider.page_filters(&view.command_id))
    }

    fn command_manifest(&self, view: &ListView) -> Option<(&PluginManifest, &CommandManifest)> {
        let manifest = self.manifest(&view.plugin_id)?;
        let mut commands = manifest.commands.iter();
        let command = commands.find(|command| command.id == view.command_id)?;
        Some((manifest, command))
    }

    /// Whether the plugin lets the details of its items open on a page.
    #[must_use]
    pub fn shows_details(&self, view: &ListView) -> bool {
        self.command_manifest(view)
            .is_some_and(|(_, command)| command.details)
    }

    /// Settings of a page that opens with the choice made last.
    fn remembering(&self, view: &ListView) -> Option<PluginSettings> {
        let (manifest, command) = self.command_manifest(view)?;
        command.remembers_filter.then(|| self.settings_of(manifest))
    }

    /// Position of the filter a page opens with.
    #[must_use]
    pub fn first_filter(&self, view: &ListView) -> usize {
        self.remembering(view)
            .and_then(|settings| {
                let chosen = settings.filter(&view.command_id);
                let filters = self.page_filters(view);
                filters.iter().position(|filter| filter.id == chosen)
            })
            .unwrap_or(0)
    }

    pub fn remember_filter(&self, view: &ListView, filter: usize) {
        if let Some(settings) = self.remembering(view)
            && let Some(filter) = self.page_filters(view).get(filter)
        {
            settings.set_filter(&view.command_id, &filter.id);
        }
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
        let key = item_id.split('/').next().unwrap_or_default();
        let is_made = || {
            let mut made = self.user_commands(&view.plugin_id).into_iter();
            made.any(|command| command.id == key)
        };
        let was_made = is_made();
        let after = self
            .view_provider(view)
            .ok_or_else(|| CoreError::ItemNotFound(item_id.to_string()))?
            .run_view_action(&view.command_id, item_id, action_id)
            .map_err(|e| CoreError::Provider(e.to_string()))?;
        if was_made && !is_made() {
            // The next one that the user makes can get the same id.
            let id = format!("{}/{key}", view.plugin_id);
            self.usage.forget(&id);
            let _ = self.set_space_key(&id, "");
            self.remove_fallback(&id);
        }
        Ok(after)
    }

    fn view_provider(&self, view: &ListView) -> Option<&dyn CommandProvider> {
        self.plugin(&view.plugin_id)
            .map(|plugin| plugin.provider.as_ref())
    }

    /// The question to answer before a command of the root search runs.
    #[must_use]
    pub fn confirmation(&self, id: &str) -> Option<String> {
        self.plugin(self.plugin_of(id)?)?.provider.confirmation(id)
    }

    pub fn execute_item(&self, id: &str) -> Result<AfterAction, CoreError> {
        // Some take any id for their own, such as that of a program.
        let owner = self.plugin_of(id);
        let plugins = self.registry.plugins().iter();
        let asked = plugins.filter(|plugin| owner.is_none_or(|owner| owner == plugin.manifest.id));
        for plugin in asked {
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

    /// Tier 1 sync widget (UI thread, <1 ms).
    #[must_use]
    pub fn widget_sync(&self, query: &str) -> Option<api::WidgetDescriptor> {
        self.registry
            .evaluate_widget_sync(query, |plugin_id| self.is_enabled(plugin_id))
    }

    pub fn widget_action_ran(&self, query: &str, action: &api::WidgetAction) {
        self.registry.widget_action_ran(query, action);
    }

    /// Tier 2 async widget (keyword-gated).
    #[must_use]
    pub fn widget_async(&self, query: &str) -> Option<api::WidgetDescriptor> {
        self.registry.evaluate_widget_async(query)
    }
}

fn register_windows_settings(registry: &mut PluginRegistry, settings: Rc<dyn WindowsSettingsApi>) {
    let plugin = plugins::windows_settings::WindowsSettingsPlugin::new(settings);
    registry.register(plugins::windows_settings::manifest(), Box::new(plugin));
}

/// Gives those without a section one, for when others get one above them.
fn in_sections(commands: &mut [Command]) {
    for command in commands {
        let section = command.section.take();
        command.section = section.or_else(|| Some("Everything Else".to_string()));
    }
}

fn in_section(name: &str, commands: Vec<Command>) -> impl Iterator<Item = Command> + use<> {
    let section = Some(name.to_string());
    commands.into_iter().map(move |command| Command {
        section: section.clone(),
        ..command
    })
}

struct RootCommand {
    result: Command,
    activation: Activation,
    alias: String,
    other_names: Vec<String>,
    is_made_by_user: bool,
    is_on: bool,
    is_found_by_its_plugin: bool,
}

enum CommandMatch {
    Full,
    /// Goes below results that start the same, such as an application.
    Start,
    Partial,
}

/// `query` is in small letters.
fn command_match(command: &RootCommand, query: &str) -> Option<CommandMatch> {
    if query.is_empty() {
        return None;
    }
    if command.alias.to_lowercase() == query {
        return Some(CommandMatch::Full);
    }
    let title = command.result.title.to_lowercase();
    let other_names = command.other_names.iter().map(|name| name.to_lowercase());
    let names: Vec<String> = std::iter::once(title).chain(other_names).collect();
    let letters = without_spaces(query);
    let mut best = None;
    for (index, name) in names.iter().enumerate() {
        let name = without_spaces(name);
        if name == letters {
            return Some(CommandMatch::Full);
        }
        if name.starts_with(&letters) {
            let is_shown = index == 0 && !command.is_made_by_user;
            best = Some(match best {
                Some(CommandMatch::Full) => CommandMatch::Full,
                _ if is_shown => CommandMatch::Full,
                _ => CommandMatch::Start,
            });
        }
    }
    best.or_else(|| {
        // Nobody can see why a word inside of another name would match.
        let mut words = query.split_whitespace();
        words
            .all(|word| {
                names[0]
                    .split_whitespace()
                    .any(|part| part.starts_with(word))
            })
            .then_some(CommandMatch::Partial)
    })
}

/// Many people write `shutdown` for `Shut Down`.
fn without_spaces(text: &str) -> String {
    text.split_whitespace().collect()
}

fn starts_with(title: &str, query: &str) -> bool {
    title.to_lowercase().starts_with(&query.to_lowercase())
}

#[cfg(test)]
pub(crate) mod test_support {
    use crate::{Command, LauncherCore};
    use api::{
        ApiError, BrowserApi, ClipboardApi, ClipboardContent, SettingTarget, SettingsApi,
        StorageApi, WindowsSetting, WindowsSettingsApi,
    };
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// What the search finds, without the fallback commands below it.
    pub fn results(core: &LauncherCore, text: &str, max_results: usize) -> Vec<Command> {
        let mut found = core.query(text, max_results);
        let is_fallback = |command: &Command| {
            let section = command.section.as_deref().unwrap_or_default();
            section.starts_with("Use \"")
        };
        found.retain(|command| !is_fallback(command));
        found
    }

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
    pub struct MemorySettings(
        Mutex<HashMap<(String, String), serde_json::Value>>,
        AtomicUsize,
    );
    impl MemorySettings {
        pub fn is_empty(&self) -> bool {
            self.0.lock().unwrap().is_empty()
        }

        pub fn reads(&self) -> usize {
            self.1.load(Ordering::Relaxed)
        }
    }
    impl SettingsApi for MemorySettings {
        fn value(&self, section: &str, key: &str) -> Option<serde_json::Value> {
            self.1.fetch_add(1, Ordering::Relaxed);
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
    pub struct MemoryBrowser(pub RefCell<Vec<String>>);
    impl BrowserApi for MemoryBrowser {
        fn open_url(&self, url: &str) -> Result<(), ApiError> {
            self.0.borrow_mut().push(url.to_string());
            Ok(())
        }
    }

    #[derive(Default)]
    pub struct MockWindowsSettings {
        pub settings: RefCell<Arc<[WindowsSetting]>>,
        pub opened: RefCell<Vec<SettingTarget>>,
    }
    impl WindowsSettingsApi for MockWindowsSettings {
        fn windows_settings(&self) -> Arc<[WindowsSetting]> {
            self.settings.borrow().clone()
        }
        fn open_windows_setting(&self, target: &SettingTarget) -> Result<(), ApiError> {
            self.opened.borrow_mut().push(target.clone());
            Ok(())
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
pub(crate) mod tests {
    use super::*;
    use crate::test_support::{
        MemoryBrowser, MemoryClipboard, MemorySettings, MemoryStorage, MockWindowsSettings, results,
    };
    use api::UpdateState;
    use serde_json::json;
    use std::cell::RefCell;
    use std::sync::Mutex;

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

    struct FakeUpdates {
        state: RefCell<UpdateState>,
        did: RefCell<Vec<&'static str>>,
    }
    impl Default for FakeUpdates {
        fn default() -> Self {
            Self {
                state: RefCell::new(UpdateState::Unknown),
                did: RefCell::default(),
            }
        }
    }
    impl UpdatesApi for FakeUpdates {
        fn state(&self) -> UpdateState {
            self.state.borrow().clone()
        }
        fn check(&self) {
            self.did.borrow_mut().push("check");
        }
        fn install(&self) {
            self.did.borrow_mut().push("install");
        }
    }

    struct NoComputer;
    impl ComputerApi for NoComputer {
        fn perform(&self, _action: api::SystemAction) -> Result<String, ApiError> {
            Ok(String::new())
        }
        fn recycle_bin(&self) -> (u64, u64) {
            (0, 0)
        }
    }

    pub(crate) fn services() -> HostServices {
        HostServices {
            applications: Rc::new(MockApps::default()),
            file_search: Rc::new(MockFiles::default()),
            windows: Rc::new(MockWindows::default()),
            windows_settings: Rc::new(MockWindowsSettings::default()),
            browser: Rc::new(MemoryBrowser::default()),
            clipboard: Rc::new(MemoryClipboard::default()),
            storage: Arc::new(MemoryStorage::default()),
            exchange_rates: Arc::default(),
            clipboard_history: Arc::default(),
            settings: Arc::new(MemorySettings::default()),
            updates: Rc::new(FakeUpdates::default()),
            computer: Arc::new(NoComputer),
            wake: Arc::new(|| {}),
            plugins_folder: PathBuf::new(),
            check_permissions: |_| Ok(()),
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

    /// Finds as many notes as the search has letters.
    #[derive(Default)]
    struct Notes {
        opened: Rc<RefCell<usize>>,
        status: Rc<RefCell<Option<PageStatus>>>,
    }
    impl CommandProvider for Notes {
        fn id(&self) -> &'static str {
            "me.notes"
        }
        fn name(&self) -> &'static str {
            "Notes"
        }
        fn page_opened(&self, _command_id: &str) {
            *self.opened.borrow_mut() += 1;
        }
        fn page_status(&self, _command_id: &str) -> PageStatus {
            self.status.borrow().clone().unwrap_or(PageStatus::Ready)
        }
        fn view_items(&self, _: &str, text: &str, _: usize, max: usize) -> Vec<Command> {
            let count = if self.status.borrow().is_some() || text == "none" {
                0
            } else {
                text.len()
            };
            (0..count.min(max))
                .map(|index| Command {
                    id: format!("7/{index}"),
                    title: format!("{text} {index}"),
                    section: Some("Own".into()),
                    ..Command::default()
                })
                .collect()
        }
    }

    fn core_with(notes: Notes) -> LauncherCore {
        let mut manifest = plugins::plugin_manifest_from_toml(
            "[plugin]\nid = \"me.notes\"\nname = \"Notes\"\nauthor = \"me\"\nversion = \"1\"\n\
             [[commands]]\nid = \"search\"\ntitle = \"Search Notes\"\nmode = \"ListView\"\n\
             keyword = \"note\"",
        )
        .unwrap();
        manifest.source = PluginSource::Script {
            folder: String::new(),
        };
        let mut core = core();
        core.settings_of(&manifest).set_enabled(true);
        core.registry.replace_installed(vec![RegisteredPlugin {
            manifest,
            provider: Box::new(notes),
        }]);
        core
    }

    #[test]
    fn a_plugin_can_leave_out_details() {
        for (options, expected) in [("", true), ("details = false", false)] {
            let mut manifest = plugins::plugin_manifest_from_toml(&format!(
                "[plugin]\nid = \"me.notes\"\nname = \"Notes\"\nauthor = \"me\"\nversion = \"1\"\n\
                 [[commands]]\nid = \"search\"\ntitle = \"Search\"\nmode = \"ListView\"\n{options}"
            ))
            .unwrap();
            manifest.source = PluginSource::Script {
                folder: String::new(),
            };
            let mut core = core();
            core.registry.replace_installed(vec![RegisteredPlugin {
                manifest,
                provider: Box::new(Notes::default()),
            }]);
            let (view, _) = core.page_of_item("me.notes/search/7").unwrap();
            assert_eq!(core.shows_details(&view), expected, "{options}");
        }
    }

    #[test]
    fn a_plugin_is_searched_only_when_it_is_named() {
        let notes = Notes::default();
        let opened = notes.opened.clone();
        let core = core_with(notes);
        for text in ["", "note", "note ", "notes abc", "app note abc"] {
            let found = core.query(text, 50);
            assert!(!found.iter().any(|c| c.id.contains("/7/")), "{text}");
            assert!(!core.is_searching_pages(), "{text}");
        }
        assert_eq!(*opened.borrow(), 0);

        let found = core.query("Note abc", 50);
        assert_eq!(titles(&found)[..3], ["abc 0", "abc 1", "abc 2"]);
        assert_eq!(found[0].section.as_deref(), Some("Search Notes"));
        let (view, id) = core.page_of_item(&found[0].id).unwrap();
        assert_eq!((view.title.as_str(), id.as_str()), ("Search Notes", "7/0"));
        core.query("note abcd", 50);
        assert_eq!(*opened.borrow(), 1);
        core.query("", 50);
        let found = core.query("note abcd", 50);
        assert_eq!(*opened.borrow(), 2);
        core.record_use(&found[0].id);
        let home = core.query("", 50);
        assert!(!home.iter().any(|c| c.id == found[0].id));

        let settings = core.settings_of(core.manifest("me.notes").unwrap());
        settings.set_alias("search", "n");
        assert_eq!(titles(&core.query("n abc", 50))[0], "abc 0");
        settings.set_alias("search", "app");
        let found = core.query("app 0", 50);
        assert_eq!(titles(&found)[..2], ["0 0", "App 0"]);
        assert_eq!(found[1].section.as_deref(), Some("Everything Else"));
        core.record_use("app-0");
        assert_eq!(core.query("", 50)[0].id, "app-0");
        settings.set_alias("search", "n");
        settings.set_enabled(false);
        assert!(!core.query("n abc", 50).iter().any(|c| c.title == "abc 0"));
    }

    #[test]
    fn a_named_plugin_offers_its_page_for_the_rest() {
        let notes = Notes::default();
        let status = notes.status.clone();
        let core = core_with(notes);
        let found = core.query("note abcdefgh", 50);
        assert_eq!(found[MAX_ADDRESSED].title, "Show All Results");
        let words = "abcdefgh".to_string();
        let leads_to = core.activation(&found[MAX_ADDRESSED].id);
        assert!(matches!(leads_to, Activation::PageWith(_, text) if text == words));
        for (now, hint) in [
            (PageStatus::Loading, "Searching…"),
            (PageStatus::Failed("no luck".into()), "no luck"),
        ] {
            status.replace(Some(now));
            assert_eq!(core.query("note x", 50)[0].title, hint);
        }
        status.replace(None);
        let nothing = core.query("note none", 50);
        assert!(!nothing.iter().any(|c| c.id.starts_with("me.notes")));
    }

    #[test]
    fn commands_show_the_icon_of_their_plugin() {
        let found = core().query("switch windows", 10);
        assert_eq!(found[0].icon.as_deref(), Some("window"));
    }

    #[test]
    fn a_letter_belongs_to_one_command() {
        let core = core();
        let letter = |id: &str| {
            let mut keys = core.space_keys().into_iter();
            keys.find(|key| key.command.id == id).unwrap().letter
        };
        let (windows, reindex) = (
            "lumos.windows/switch-windows",
            "lumos.applications/reindex-applications",
        );
        assert_eq!(
            (letter(windows), letter(reindex)),
            ("w".into(), String::new())
        );
        core.set_space_key(reindex, "W").unwrap();
        assert_eq!(
            (letter(windows), letter(reindex)),
            (String::new(), "w".into())
        );
        core.set_space_key(windows, "w").unwrap();
        assert_eq!(
            (letter(windows), letter(reindex)),
            ("w".into(), String::new())
        );
        assert!(core.set_space_key(windows, "ab").is_err());
        assert!(core.set_space_key(windows, "/").is_err());
        assert!(core.uses_space_keys());
        core.use_space_keys(false);
        assert!(!core.uses_space_keys());
    }

    #[test]
    fn list_view_commands_appear_only_when_they_match() {
        let core = core();
        assert_eq!(titles(&results(&core, "swi", 10)), ["Switch Windows"]);
        assert_eq!(titles(&results(&core, "windows", 10)), ["Switch Windows"]);
        assert!(!titles(&core.query("indows", 10)).contains(&"Switch Windows"));
        assert!(!titles(&core.query("", 10)).contains(&"Switch Windows"));
    }

    #[test]
    fn partial_command_matches_stay_below_the_best_apps() {
        let results = results(&core(), "win", 10);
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
        let browser = Rc::new(MemoryBrowser::default());
        let core = LauncherCore::new(HostServices {
            applications: Rc::new(EmptyApps),
            browser: browser.clone(),
            ..services()
        });
        let results = results(&core, "google rust", 10);
        assert_eq!(titles(&results), ["Google Search", "google rust.txt"]);
        core.execute_item(&results[0].id).unwrap();
        assert_eq!(
            *browser.0.borrow(),
            ["https://www.google.com/search?q=rust"]
        );
    }

    #[test]
    fn web_searches_are_commands_like_all_others() {
        const PLUGIN: &str = plugins::web_searches::ID;
        const GOOGLE: &str = "lumos.web-searches/google";
        let browser = Rc::new(MemoryBrowser::default());
        let settings = Arc::new(MemorySettings::default());
        let core = LauncherCore::new(HostServices {
            browser: browser.clone(),
            settings: settings.clone(),
            ..services()
        });
        let found = |scope, text: &str| -> Vec<String> {
            let found = match scope {
                Scope::All => results(&core, text, 100),
                _ => core.query_in(scope, text, 100),
            };
            let ids = found.into_iter().map(|command| command.id);
            ids.filter(|id| id.starts_with("lumos.web-searches"))
                .collect()
        };
        let engines = [
            "lumos.web-searches/bing",
            "lumos.web-searches/duckduckgo",
            GOOGLE,
        ];

        assert_eq!(found(Scope::Commands, ""), engines);
        assert_eq!(found(Scope::Commands, "goo"), [GOOGLE]);
        assert_eq!(found(Scope::All, "google"), [GOOGLE]);
        assert!(found(Scope::All, "search").is_empty());
        let by_name = results(&core, "goo", 100);
        assert_eq!(titles(&by_name)[9..], ["App 9", "Google Search"]);

        let (owner, command) = core.command_behind(GOOGLE).unwrap();
        assert_eq!((owner.id.as_str(), command.as_str()), (PLUGIN, "google"));
        core.run_item(GOOGLE).unwrap();
        assert_eq!(*browser.0.borrow(), ["https://www.google.com"]);
        assert_eq!(core.query("", 10)[0].id, GOOGLE);

        for text in ["google rust", "google sea"] {
            let searched = found(Scope::Commands, text);
            assert_eq!(searched, found(Scope::All, text));
            assert!(searched.len() == 1 && searched[0].contains("?q="), "{text}");
        }

        settings.set_value(PLUGIN, "aliases", Some(json!({"google": "gg"})));
        assert_eq!(found(Scope::Commands, "gg"), [GOOGLE]);
        assert_eq!(found(Scope::All, "gg"), [GOOGLE]);
        assert_eq!(
            core.query("gg rust", 10)[0].id,
            "lumos.web-searches/google:https://www.google.com/search?q=rust"
        );

        let off = Some(json!(["google"]));
        settings.set_value(PLUGIN, "disabled_commands", off);
        for text in ["", "google", "gg", "google rust"] {
            for scope in [Scope::All, Scope::Commands] {
                let found = found(scope, text);
                let is_google = |id: &String| id == GOOGLE || id.contains("google.com");
                assert!(!found.iter().any(is_google), "{text}");
            }
        }
        assert!(core.root_command(GOOGLE).is_none());
    }

    struct EmptyApps;
    impl ApplicationsApi for EmptyApps {
        fn list_apps(&self) -> Result<Vec<api::AppInfo>, ApiError> {
            Ok(Vec::new())
        }
        fn search_apps(&self, _: &str, _: usize) -> Result<Vec<api::AppInfo>, ApiError> {
            Ok(Vec::new())
        }
        fn app(&self, _: &str) -> Option<api::AppInfo> {
            None
        }
        fn launch_app(&self, app_id: &str) -> Result<(), ApiError> {
            Err(ApiError::ItemNotFound(app_id.to_string()))
        }
        fn forget_app_usage(&self, _: &str) {}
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

    pub fn add_quicklink(core: &LauncherCore, name: &str, link: &str) {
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
        assert_eq!(titles(&results(&core, "win", 3)), ["Win", "Windy", "App 0"]);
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
        assert_eq!(
            titles(&crate::test_support::results(&core, "win", 2)),
            ["Windy", "App 0"]
        );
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
    fn a_new_quicklink_inherits_nothing_from_a_deleted_one() {
        let core = core();
        add_quicklink(&core, "Work", "https://work.example");
        let id = "lumos.quicklinks/1";
        core.query("work", 10);
        core.record_use(id);
        core.set_space_key(id, "q").unwrap();
        let (page, item) = core.page_of_user_command(id).unwrap();
        core.run_view_action(&page, &item, "delete").unwrap();

        add_quicklink(&core, "Bank", "https://bank.example");
        assert_ne!(titles(&core.query("", 10))[0], "Bank");
        assert!(core.usage_facts(id).is_empty());
        let keys = core.space_keys();
        let bank = keys.iter().find(|key| key.command.id == id).unwrap();
        assert_eq!(bank.letter, "");
    }

    #[test]
    fn every_application_is_a_command_of_its_plugin() {
        let core = core();
        let owner = |id: &str| core.owner_of(id).map(|plugin| plugin.name.clone());
        assert_eq!(owner("app-99"), None);
        assert_eq!(owner("app-3").as_deref(), Some("Applications"));
        let (plugin, command) = core.command_behind("app-3").unwrap();
        assert_eq!(
            (plugin.id.as_str(), &*command),
            ("lumos.applications", "app-3")
        );
        assert_eq!(core.item_id("lumos.applications", "app-3"), "app-3");
        assert_eq!(core.item_id("lumos.windows", "x"), "lumos.windows/x");

        let apps = core.settings_of(plugin);
        apps.set_alias("app-3", "Third");
        assert_eq!(core.query("third", 20)[0].title, "App 3");
        core.record_use("app-3");
        assert_eq!(core.query("", 20)[0].title, "App 3");
        apps.set_command_enabled("app-3", false);
        for text in ["third", "app 0", ""] {
            let found = core.query(text, 20);
            assert!(!titles(&found).contains(&"App 3"), "{text}");
        }
        assert!(titles(&core.query("app 0", 20)).contains(&"App 4"));

        core.query("google rust", 20);
        assert!(core.owner_of("C:\\google rust.txt").is_some());
        assert!(core.command_behind("C:\\google rust.txt").is_none());
    }

    #[test]
    fn applications_that_are_off_leave_no_gap() {
        let core = core();
        let apps = core.settings_of(core.manifest("lumos.applications").unwrap());
        apps.set_command_enabled("app-0", false);
        assert_eq!(titles(&core.query_in(Scope::Apps, "app 0", 1)), ["App 1"]);
        let two = core.query_in(Scope::Apps, "app 0", 2);
        assert_eq!(titles(&two), ["App 1", "App 2"]);
        apps.set_alias("app-3", "app 0");
        let two = core.query_in(Scope::Apps, "app 0", 2);
        assert_eq!(titles(&two), ["App 3", "App 1"]);
    }

    #[test]
    fn forgetting_an_application_resets_its_ranking_too() {
        let forgotten = Arc::<Mutex<Vec<String>>>::default();
        let core = LauncherCore::new(HostServices {
            applications: Rc::new(MockApps {
                forgotten: forgotten.clone(),
                ..MockApps::default()
            }),
            ..services()
        });
        core.query("app 0", 20);
        core.record_use("app-3");
        core.record_use("app-4");
        core.forget_use("app-3");
        assert_eq!(*forgotten.lock().unwrap(), ["app-3"]);
        assert!(core.usage_facts("app-3").is_empty());
        assert!(!core.usage_facts("app-4").is_empty());
    }

    #[test]
    fn results_of_plugins_that_are_off_are_not_offered_again() {
        let core = core();
        for (text, id) in [("google rust", "C:\\google rust.txt"), ("app 0", "app-3")] {
            core.query(text, 20);
            core.record_use(id);
        }
        // Opening it from the home view must not lose where it came from.
        assert_eq!(
            titles(&core.query("", 10))[..2],
            ["App 3", "google rust.txt"]
        );
        core.record_use("app-3");
        let apps = core.settings_of(core.manifest("lumos.applications").unwrap());
        apps.set_enabled(false);
        assert_eq!(titles(&core.query("", 10))[0], "google rust.txt");
        apps.set_enabled(true);
        assert_eq!(titles(&core.query("", 10))[0], "App 3");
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
        assert_eq!(found(Scope::Commands, "win"), ["Switch Windows"]);
        assert_eq!(found(Scope::Commands, "volume 40"), ["Set Volume to 40 %"]);
        assert!(found(Scope::Commands, "zzz").is_empty());
        assert_eq!(found(Scope::Apps, "win").len(), 10);
        assert_eq!(found(Scope::Files, "google rust"), ["google rust.txt"]);
        assert!(found(Scope::Files, "zzz").is_empty());
    }

    #[test]
    fn commands_are_listed_by_name_without_those_turned_off() {
        let core = core();
        add_quicklink(&core, "Win", "https://c.example");
        let listed = || titles(&core.query_in(Scope::Commands, "", 200)).join("|");
        let before = listed();
        let mut sorted: Vec<&str> = before.split('|').collect();
        sorted.sort_by_key(|title| title.to_lowercase());
        assert_eq!(sorted.join("|"), before);
        assert!(sorted.contains(&"Toggle Mute") && sorted.contains(&"Switch Windows"));
        assert!(!sorted.contains(&"Win") && !sorted.contains(&"App 0"));
        let computer = core.settings_of(core.manifest("lumos.computer").unwrap());
        computer.set_command_enabled("toggle-mute", false);
        assert_eq!(listed(), before.replace("Toggle Mute|", ""));
    }

    #[test]
    fn quicklinks_open_or_ask_for_words() {
        let browser = Rc::new(MemoryBrowser::default());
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
    fn a_deleted_file_is_forgotten_from_its_page_too() {
        let core = LauncherCore::new(HostServices {
            file_search: Rc::new(MockFiles { is_deleted: true }),
            ..services()
        });
        let path = "C:\\google rust.txt";
        core.query("google rust", 20);
        core.record_use(path);
        assert!(!core.usage_facts(path).is_empty());
        let manifest = core.manifest("lumos.file-search").unwrap();
        let mut commands = manifest.commands.iter();
        let page = commands.find(|it| it.mode == CommandMode::ListView);
        let view = ListView::of(manifest, page.unwrap());
        assert!(core.execute_view_item(&view, path).is_err());
        assert!(core.usage_facts(path).is_empty());
    }

    #[test]
    fn only_what_worked_counts_as_used() {
        let refusal = Arc::<Mutex<Option<ApiError>>>::default();
        let refuse = |error| *refusal.lock().unwrap() = error;
        let core = LauncherCore::new(HostServices {
            applications: Rc::new(MockApps {
                refusal: refusal.clone(),
                ..MockApps::default()
            }),
            ..services()
        });
        let opened = || core.usage_facts("app-3").first().map(|it| it.value.clone());

        refuse(Some(ApiError::Platform("busy".into())));
        assert!(core.run_item("app-3").is_err());
        assert_eq!(opened(), None);

        // As by a shortcut: nothing was searched for.
        refuse(None);
        core.run_item("app-3").unwrap();
        core.run_item("app-3").unwrap();
        assert_eq!(opened().as_deref(), Some("2 times"));
        let apps = core.settings_of(core.manifest("lumos.applications").unwrap());
        apps.set_enabled(false);
        assert!(!titles(&core.query("", 20)).contains(&"App 3"));
        apps.set_enabled(true);
        assert_eq!(titles(&core.query("", 20))[0], "App 3");

        refuse(Some(ApiError::Platform("busy".into())));
        assert!(core.run_item("app-3").is_err());
        assert_eq!(opened().as_deref(), Some("2 times"));

        refuse(Some(ApiError::ItemNotFound("app-3".into())));
        assert!(core.run_item("app-3").is_err());
        assert_eq!(opened(), None);
    }

    #[derive(Default)]
    struct MockApps {
        forgotten: Arc<Mutex<Vec<String>>>,
        refusal: Arc<Mutex<Option<ApiError>>>,
    }
    impl ApplicationsApi for MockApps {
        fn list_apps(&self) -> Result<Vec<api::AppInfo>, ApiError> {
            self.search_apps("only-apps", 10)
        }
        fn search_apps(
            &self,
            query: &str,
            max_results: usize,
        ) -> Result<Vec<api::AppInfo>, ApiError> {
            if ["only-apps", "win", "app 0", "goo"].contains(&query) {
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
        fn app(&self, app_id: &str) -> Option<api::AppInfo> {
            let apps = self.list_apps().unwrap_or_default();
            apps.into_iter().find(|app| app.id == app_id)
        }
        fn launch_app(&self, _app_id: &str) -> Result<(), ApiError> {
            match &*self.refusal.lock().unwrap() {
                Some(ApiError::ItemNotFound(id)) => Err(ApiError::ItemNotFound(id.clone())),
                Some(refusal) => Err(ApiError::Platform(refusal.to_string())),
                None => Ok(()),
            }
        }
        fn forget_app_usage(&self, app_id: &str) {
            self.forgotten.lock().unwrap().push(app_id.to_string());
        }
    }

    #[derive(Default)]
    struct MockFiles {
        is_deleted: bool,
    }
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
        fn open_file(&self, path: &str) -> Result<(), ApiError> {
            if self.is_deleted {
                return Err(ApiError::ItemNotFound(path.to_string()));
            }
            Ok(())
        }
        fn indexed_file_count(&self) -> usize {
            0
        }
    }

    #[test]
    fn copied_answers_appear_in_calculator_history() {
        let clipboard = Rc::new(MemoryClipboard::default());
        let core = LauncherCore::new(HostServices {
            clipboard: clipboard.clone(),
            ..services()
        });
        let run = |query: &str, action_id: &str| {
            let card = core.widget_sync(query).unwrap();
            let mut actions = card.actions.iter().chain([&card.primary_action]);
            let action = actions.find(|action| action.id == action_id).unwrap();
            core.widget_action_ran(query, action);
        };
        run("2+2", "copy-expression");
        run("1/3", "copy");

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
    fn query_respects_max_results() {
        let core = core();
        assert!(results(&core, "only-apps", 0).is_empty());
        assert_eq!(results(&core, "only-apps", 1).len(), 1);
        assert_eq!(results(&core, "only-apps", 100).len(), 10);
    }

    #[test]
    fn an_update_is_offered_first_but_never_slips_in() {
        let updates = Rc::new(FakeUpdates::default());
        let core = LauncherCore::new(HostServices {
            updates: updates.clone(),
            ..services()
        });
        core.begin_session();
        let before = core.query("", 50);
        updates.state.replace(UpdateState::Ready("9.0.0".into()));
        assert_eq!(core.query("", 50), before);

        core.begin_session();
        let found = core.query("", 50);
        assert_eq!(found[0].title, "Update to Lumos 9.0.0");
        assert_eq!(titles(&found)[1..], titles(&before));
        assert!(found[1..].iter().all(|it| it.section != found[0].section));
        assert!(!titles(&core.query("switch", 50)).contains(&"Update to Lumos 9.0.0"));
        assert_eq!(core.execute_item(&found[0].id).unwrap(), AfterAction::Close);
        assert_eq!(*updates.did.borrow(), ["install"]);
    }

    #[test]
    fn checking_for_updates_leads_to_the_next_step() {
        let updates = Rc::new(FakeUpdates::default());
        let core = LauncherCore::new(HostServices {
            updates: updates.clone(),
            ..services()
        });
        let item = core.root_command("lumos.system/check-for-updates").unwrap();
        let session = Session {
            number: 1,
            is_open: true,
        };
        let AfterAction::Wait(run) = core.execute_item(&item.id).unwrap() else {
            panic!("the check is no run");
        };
        let chosen = Chosen {
            about: item.id.clone(),
            plugin_id: "lumos.system".into(),
            action_id: "open".into(),
            action_title: "Check".into(),
            item: item.clone(),
        };
        core.jobs().begin(chosen, run, session, Instant::now());
        for (state, words) in [
            (UpdateState::Checking, "Checking"),
            (
                UpdateState::Downloading("9.0.0".into(), 50),
                "Downloading 9.0.0",
            ),
            (UpdateState::Failed("no luck".into()), "no luck"),
        ] {
            updates.state.replace(state);
            assert!(core.follow_jobs(session).is_empty());
            assert_eq!(core.jobs().of(&item.id).unwrap().words(), words);
        }
        assert_eq!(core.run_next(&item.id, session).unwrap(), AfterAction::Stay);
        updates.state.replace(UpdateState::Ready("9.0.0".into()));
        assert!(core.follow_jobs(session).is_empty());
        assert_eq!(core.jobs().of(&item.id).unwrap().words(), "9.0.0 is ready");
        let after = core.run_next(&item.id, session).unwrap();
        assert_eq!(after, AfterAction::Close);
        assert_eq!(*updates.did.borrow(), ["check", "check", "install"]);
    }

    #[test]
    fn commands_are_found_by_what_people_call_them() {
        let core = core();
        for (text, title) in [
            ("shutdown", "Shut Down"),
            ("shutd", "Shut Down"),
            ("shut down", "Shut Down"),
            ("lockscreen", "Lock Screen"),
            ("reboot", "Restart"),
            ("sign out", "Log Out"),
            ("logoff", "Log Out"),
            ("empty trash", "Empty Recycle Bin"),
            ("exit lumos", "Quit Lumos"),
        ] {
            assert_eq!(core.query(text, 10)[0].title, title, "{text}");
        }
        for text in ["hutdown", "shutdownx", "eboot"] {
            let found = core.query(text, 10);
            let titles = titles(&found);
            assert!(
                !titles.contains(&"Shut Down") && !titles.contains(&"Restart"),
                "{text}"
            );
        }
    }
}

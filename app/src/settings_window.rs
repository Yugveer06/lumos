//! The settings window: a list of all settings, and the chosen one to change.
//! Those of plugins follow from their manifests.

use crate::home_row::{self, Place as HomeRowPlace};
use crate::hotkeys::{self, Hotkeys};
use crate::icons;
use crate::palette::{self, action, held_digit, place_rows, shown_action, split_at_match};
use crate::skin;
use crate::theme;
use crate::{
    Action, ChoiceCard, Choosing, Controls, ListPlace, LumosTheme, Place as Area, Recording,
    ResultItem, Results, SettingKind, SettingRow, SettingsWindow,
};
use api::{
    CommandManifest, CommandMode, PluginManifest, PluginSource, SettingsApi, SettingsField,
    SettingsFieldType, UpdateState, UpdatesApi,
};
use launcher::{LauncherCore, PluginSettings};
use platform::PlatformServices;
use plugin_host::Permissions;
use raw_window_handle::HasWindowHandle;
use runtime::LumosRuntime;
use runtime::theme::{DEFAULT_THEME, Mode, Rgba, Theme};
use serde_json::{Value, json};
use slint::platform::Key;
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const GENERAL: &str = "general";
const SPACE_KEYS: &str = "space-keys";
const FALLBACKS: &str = "fallbacks";
/// Page of the settings of Lumos itself.
const LUMOS: &str = "lumos";
const TRAY_ICON: &str = "tray_icon";
const FILE_SEARCH: &str = "lumos.file-search";
const FOLDERS: &str = "folders";
/// Longer values would leave no room for the name.
const MAX_VALUE_CHARS: usize = 22;
/// Its commands would only hide the way back into this window.
const SYSTEM: &str = "lumos.system";
const PLUGINS: &str = "lumos.plugins";
/// Between a combobox and its list, and between the list and the window.
const LIST_GAP: f32 = 4.0;
const LIST_MARGIN: f32 = 8.0;
const NARROWEST_LIST: f32 = 180.0;
const WIDEST_LIST: f32 = 340.0;
/// What a line of the list takes besides the name: padding, tick and scrollbar.
const BESIDE_NAME: f32 = 64.0;

/// What the window needs, and how the host applies changes.
pub struct Host {
    pub core: Rc<RefCell<LauncherCore>>,
    pub runtime: Rc<LumosRuntime>,
    pub settings: Arc<dyn SettingsApi>,
    pub updates: Rc<dyn UpdatesApi>,
    pub hotkeys: Rc<Hotkeys>,
    pub set_tray_icon: Box<dyn Fn(bool)>,
    pub refresh_files: Box<dyn Fn()>,
    /// Brings the launcher in line with the chosen theme.
    pub apply_theme: Box<dyn Fn()>,
}

pub fn shows_tray_icon(settings: &dyn SettingsApi) -> bool {
    settings.value(GENERAL, TRAY_ICON) != Some(Value::Bool(false))
}

/// The setting behind a row.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    None,
    PaletteHotkey,
    LaunchAtLogin,
    TrayIcon,
    Screen,
    SuperKey,
    SuperKeyTap,
    Field(SettingsField),
    Command(String),
    CommandHotkey(String),
    CommandAlias(String),
    CheckForUpdates,
    OpenDataFolder,
    Themes,
    Mode,
    Motion,
    Progress,
    OpenThemesFolder,
    UseSpaceKeys,
    SpaceKey(String),
    Fallbacks,
    AddFallback,
    Fallback(String),
}

/// What a line of the list opens.
#[derive(Debug, Clone, PartialEq)]
struct Place {
    /// A plugin, or one of the pages of Lumos itself.
    page: String,
    /// The whole page if `None`.
    only: Option<Target>,
}

struct Item {
    place: Place,
    title: String,
    description: String,
    value: String,
    icon: String,
    /// What the item belongs to, by name.
    owner: String,
    is_builtin: bool,
}

struct Row {
    target: Target,
    view: SettingRow,
}

impl Row {
    fn new(target: Target, kind: SettingKind, title: &str, description: &str) -> Self {
        Self {
            target,
            view: SettingRow {
                kind,
                title: title.into(),
                description: description.into(),
                ..SettingRow::default()
            },
        }
    }

    fn heading(title: &str) -> Self {
        Self::new(Target::None, SettingKind::Heading, title, "")
    }

    fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.view.value = value.into();
        self
    }

    fn checked(mut self, checked: bool) -> Self {
        self.view.checked = checked;
        self
    }
}

struct State {
    host: Host,
    window: SettingsWindow,
    /// Every setting there is.
    items: Vec<Item>,
    /// Places of the listed ones.
    listed: Vec<Place>,
    /// The page whose settings are listed, if not all.
    filter: Option<String>,
    /// All that the open menu offers.
    menu: Vec<Action>,
    /// The setting that the menu offers choices for, if not filters.
    choosing: Option<Target>,
    place: Place,
    targets: Vec<Target>,
    rows: Rc<VecModel<SettingRow>>,
    /// Row index and message of the last rejected input.
    error: Option<(usize, String)>,
    /// Without the shortcut that opens it, Lumos seems to be gone.
    asks_before_reset: bool,
}

thread_local! {
    static OPEN: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with_state<R>(action: impl FnOnce(&mut State) -> R) -> Option<R> {
    OPEN.with_borrow_mut(|open| open.as_mut().map(action))
}

/// Shows the window, or brings the open one to the front.
pub fn open(host: impl FnOnce() -> Host) -> Result<(), slint::PlatformError> {
    if let Some(window) = with_state(|state| state.window.as_weak()).and_then(|w| w.upgrade()) {
        window.window().set_minimized(false);
        bring_to_front(&window);
        return Ok(());
    }
    let window = SettingsWindow::new()?;
    icons::provide(&window.global());
    // Windows drops the frame drawn before the window appears, and with partial
    // rendering whatever never changes would stay blank. Slint draws everything
    // each time for a window with a notifier.
    let _ = window.window().set_rendering_notifier(|_, _| {});
    let rows = Rc::new(VecModel::default());
    window.set_rows(ModelRc::from(rows.clone()));
    connect_frame(&window);
    connect(&window);
    connect_rows(&window);
    let mut state = State {
        host: host(),
        window,
        items: Vec::new(),
        listed: Vec::new(),
        filter: None,
        menu: Vec::new(),
        choosing: None,
        place: Place {
            page: String::new(),
            only: None,
        },
        targets: Vec::new(),
        rows,
        error: None,
        asks_before_reset: false,
    };
    state.set_filter(None);
    state.window.show()?;
    let weak = state.window.as_weak();
    OPEN.set(Some(state));
    let _ = weak.upgrade_in_event_loop(|window| {
        with_state(State::apply_theme);
        finish_window(&window);
    });
    Ok(())
}

/// Goes to a plugin in the open window, or to one of its commands.
/// `records` waits for a shortcut of it.
pub fn show_plugin(page: &str, command: Option<String>, records: bool) {
    let only = command.map(Target::Command);
    let shown = with_state(|state| {
        state.go_to(page, only);
        state.window.as_weak()
    });
    if let Some(window) = shown.filter(|_| records) {
        // What takes the focus is only there once the window was drawn.
        const DRAWN: Duration = Duration::from_millis(150);
        slint::Timer::single_shot(DRAWN, move || {
            if let Some(window) = window.upgrade() {
                move_focus(&window, 1);
                home_row::send(&window, Key::Return);
            }
        });
    }
}

pub fn show_updates() {
    with_state(|state| state.go_to(LUMOS, Some(Target::CheckForUpdates)));
}

pub fn show_fallbacks() {
    with_state(|state| state.show_place(LUMOS, own_page(FALLBACKS)));
}

/// Whether a command of a plugin can be opened or run from anywhere.
pub fn can_have_shortcut(plugin: &PluginManifest, command: &str) -> bool {
    let mut commands = plugin.commands.iter();
    let declared = commands.find(|declared| declared.id == command);
    declared.is_none_or(has_shortcut)
}

fn has_shortcut(command: &CommandManifest) -> bool {
    matches!(
        command.mode,
        CommandMode::ListView | CommandMode::GridView | CommandMode::FormView | CommandMode::NoView
    )
}

/// What Windows has to know the window for, which is some time after it is shown.
fn finish_window(window: &SettingsWindow) {
    const RETRY: Duration = Duration::from_millis(5);
    let handle = window.window().window_handle();
    let Ok(handle) = handle.window_handle() else {
        let weak = window.as_weak();
        slint::Timer::single_shot(RETRY, move || {
            if let Some(window) = weak.upgrade() {
                finish_window(&window);
            }
        });
        return;
    };
    #[cfg(target_os = "windows")]
    {
        use platform::windows::window::{replace_title_bar, use_program_icon};
        let handle = handle.as_raw();
        let height = window.get_title_height() as u16;
        replace_title_bar(handle, height, window.get_title_buttons_width() as u16);
        use_program_icon(handle);
        window.set_has_title_bar(true);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = handle;
    with_state(|state| {
        theme::apply_to_settings(&state.window, &state.look(), state.platform().as_ref());
    });
    bring_to_front(window);
}

/// Show values that changed outside the window, if it is open.
pub fn refresh() {
    with_state(State::refresh);
}

fn bring_to_front(window: &SettingsWindow) {
    #[cfg(target_os = "windows")]
    if let Ok(handle) = window.window().window_handle().window_handle() {
        platform::windows::window::bring_to_front(handle.as_raw());
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

fn connect_frame(window: &SettingsWindow) {
    window.window().on_close_requested(|| {
        // Dropped later: the window is still running this callback.
        let _ = slint::invoke_from_event_loop(|| {
            if let Some(state) = OPEN.take() {
                state.host.hotkeys.stop_recording();
                state.host.core.borrow().settings_closed();
            }
        });
        CloseRequestResponse::HideWindow
    });
    let weak = window.as_weak();
    window.on_minimize_clicked(move || {
        if let Some(window) = weak.upgrade() {
            window.window().set_minimized(true);
        }
    });
    let weak = window.as_weak();
    window.on_maximize_clicked(move || {
        if let Some(window) = weak.upgrade() {
            let window = window.window();
            window.set_maximized(!window.is_maximized());
        }
    });
    let weak = window.as_weak();
    window.on_closed(move || {
        if let Some(window) = weak.upgrade() {
            window
                .window()
                .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        }
    });
}

fn connect(window: &SettingsWindow) {
    window.on_search_changed(|_| {
        with_state(|state| {
            if std::mem::take(&mut state.asks_before_reset) {
                state.refresh();
            }
            state.show_items();
            state.select_best();
        });
    });
    // Leaving a field stores its text, which must reach the setting that is
    // still shown.
    window.on_selection_changed(|| {
        let _ = slint::invoke_from_event_loop(|| {
            with_state(State::show_selected);
        });
    });
    window.on_accepted(|| {
        with_state(State::accept);
    });
    window.global::<Results>().on_activate(|_| {
        with_state(State::accept);
    });
    let weak = window.as_weak();
    window.global::<Controls>().on_moved(move |delta| {
        if let Some(window) = weak.upgrade() {
            move_focus(&window, delta);
        }
    });
    let weak = window.as_weak();
    window.global::<Controls>().on_used(move || {
        if let Some(window) = weak.upgrade() {
            home_row::send(&window, Key::Return);
        }
    });
    let weak = window.as_weak();
    window.on_home_row_pressed(move |text| {
        weak.upgrade().is_some_and(|window| {
            let is_menu_open = window.get_is_menu_open();
            let place = if is_menu_open || window.get_is_in_list() {
                HomeRowPlace::List {
                    can_leave: is_menu_open || !window.get_filter_name().is_empty(),
                }
            } else {
                HomeRowPlace::Controls
            };
            home_row::press(&window, &text, place)
        })
    });
    window.on_control_key(|text, shift| {
        with_state(|state| state.press_control(&text, shift)).unwrap_or(false)
    });
    window.on_reset(|| {
        with_state(State::reset);
    });
    window.on_reset_confirmed(|| {
        with_state(|state| state.store_hotkey(0, None));
    });
    window.on_filters_clicked(|| {
        with_state(State::open_filters);
    });
    window.on_choices_clicked(|row| {
        with_state(|state| state.open_choices(index(row)));
    });
    window.on_menu_search_changed(|text| {
        with_state(|state| state.search_menu(&text));
    });
    window.on_menu_chosen(|id| {
        with_state(|state| state.choose_from_menu(&id));
    });
    window.global::<Choosing>().on_place(
        |button, window_width, window_height, longest, full_height| {
            let window = (window_width, window_height);
            list_place(&button, window, longest, full_height)
        },
    );
    window.on_filter_left(|| {
        with_state(State::leave_filter);
    });
}

fn connect_rows(window: &SettingsWindow) {
    window.on_switched(|| {
        with_state(State::switch);
    });
    window.on_toggled(|row| {
        with_state(|state| state.toggle(index(row)));
    });
    window.on_chosen(|row, option| {
        with_state(|state| state.choose(index(row), index(option)));
    });
    window.on_committed(|row, text| {
        with_state(|state| state.commit(index(row), &text));
    });
    window.on_entry_added(|row, text| {
        with_state(|state| state.add_entry(index(row), &text));
    });
    window.on_entry_removed(|row, entry| {
        with_state(|state| state.remove_entry(index(row), index(entry)));
    });
    window.on_row_moved(|row, is_up| {
        with_state(|state| state.move_row(index(row), is_up));
    });
    window.on_row_removed(|row| {
        with_state(|state| state.remove_row(index(row)));
    });
    window.on_folder_requested(|row| {
        with_state(|state| state.pick_folder(index(row)));
    });
    // Focus moves while the state is borrowed, so this one must wait.
    window.on_recording(|row, active| {
        let _ = slint::invoke_from_event_loop(move || {
            with_state(|state| {
                if active {
                    state.record(index(row));
                } else {
                    state.host.hotkeys.stop_recording();
                }
            });
        });
    });
    window.on_key_pressed(|row, text| {
        let (held, key) = held_keys();
        hotkeys::describe(&text, key, &held)
            .and_then(|hotkey| with_state(|state| state.record_hotkey(index(row), hotkey)))
            .unwrap_or(false)
    });
    window.on_hotkey_cleared(|row| {
        with_state(|state| state.store_hotkey(index(row), None));
    });
    window.on_card_chosen(|row, card| {
        with_state(|state| state.choose_card(index(row), index(card)));
    });
    window.on_button_clicked(|row| {
        with_state(|state| state.press(index(row)));
    });
}

#[cfg(target_os = "windows")]
use platform::windows::hotkey::held_keys;

#[cfg(not(target_os = "windows"))]
fn held_keys() -> (Vec<&'static str>, Option<String>) {
    (Vec::new(), None)
}

/// Goes to the next or previous control.
fn move_focus(window: &SettingsWindow, delta: i32) {
    home_row::send(window, if delta > 0 { Key::Tab } else { Key::Backtab });
}

fn index(value: i32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

impl State {
    fn platform(&self) -> &Arc<dyn PlatformServices> {
        self.host.runtime.platform_services()
    }

    fn plugin(&self) -> Option<(PluginManifest, PluginSettings)> {
        let core = self.host.core.borrow();
        let manifest = core.manifest(&self.place.page)?;
        Some((manifest.clone(), core.settings_of(manifest)))
    }

    /// Works out every setting anew, with its present value.
    fn collect_items(&self) -> Vec<Item> {
        let mut items: Vec<Item> = Vec::new();
        for row in self.own_rows() {
            let place = Place {
                page: LUMOS.to_string(),
                only: Some(row.target.clone()),
            };
            let place = match row.target {
                // Comes with the themes.
                Target::OpenThemesFolder => continue,
                Target::UseSpaceKeys => own_page(SPACE_KEYS),
                Target::Fallbacks => own_page(FALLBACKS),
                _ => place,
            };
            let icon = own_icon(&row.target);
            let mut item = item(place, icon, &row.view, "Lumos", true);
            if row.target == Target::CheckForUpdates {
                // What the row says changes while the user looks at it.
                item.description = "Look for a newer version of Lumos".to_string();
            }
            items.push(item);
        }
        let core = self.host.core.borrow();
        let plugins = core.registry().plugins().iter();
        let mut plugins: Vec<&PluginManifest> = plugins
            .map(|plugin| &plugin.manifest)
            .filter(|manifest| manifest.id != SYSTEM)
            .collect();
        let is_builtin = |manifest: &PluginManifest| manifest.source == PluginSource::Builtin;
        plugins.sort_by_key(|manifest| (!is_builtin(manifest), &manifest.name));
        for manifest in plugins {
            let settings = core.settings_of(manifest);
            let place = |only| Place {
                page: manifest.id.clone(),
                only,
            };
            items.push(Item {
                place: place(None),
                title: manifest.name.clone(),
                description: manifest.description.clone().unwrap_or_default(),
                value: on_or_off(settings.is_enabled()),
                icon: manifest.icon_name(None).to_string(),
                owner: manifest.name.clone(),
                is_builtin: is_builtin(manifest),
            });
            for row in self.plugin_rows(manifest, &settings) {
                if row.target == Target::None {
                    continue;
                }
                let command = match &row.target {
                    Target::Command(id) => Some(id.as_str()),
                    _ => None,
                };
                let icon = manifest.icon_name(command);
                let (owner, is_builtin) = (&manifest.name, is_builtin(manifest));
                items.push(item(
                    place(Some(row.target)),
                    icon,
                    &row.view,
                    owner,
                    is_builtin,
                ));
            }
        }
        items
    }

    /// Lists what the search and the filter leave, best matches first.
    fn show_items(&mut self) {
        let search = self.window.get_search_text().trim().to_lowercase();
        let is_overview = search.is_empty() && self.filter.is_none();
        let mut found: Vec<&Item> = self
            .items
            .iter()
            .filter(|item| match &self.filter {
                Some(page) => belongs_to(item, page),
                None => !is_overview || item.place.only.is_none() || item.place.page == LUMOS,
            })
            .filter(|item| matches(item, &search))
            .collect();
        if !search.is_empty() {
            let owner_rank = |owner: &str| {
                let of_owner = self.items.iter().filter(|item| item.owner == owner);
                of_owner
                    .filter(|item| matches(item, &search))
                    .map(|item| rank(item, &search))
                    .min()
            };
            found.sort_by_cached_key(|item| (owner_rank(&item.owner), rank(item, &search)));
        }
        let mut shown: Vec<ResultItem> = found
            .iter()
            .map(|item| {
                let (before, matching, after) = split_at_match(&item.title, &search);
                let section = match (is_overview, item.owner == "Lumos", item.is_builtin) {
                    (false, ..) | (_, true, _) => item.owner.as_str(),
                    (_, _, true) => "Built-in",
                    _ => "Installed",
                };
                ResultItem {
                    id: item.title.as_str().into(),
                    title: item.title.as_str().into(),
                    before: before.into(),
                    matching: matching.into(),
                    after: after.into(),
                    kind: shortened(&item.value).into(),
                    icon_name: item.icon.as_str().into(),
                    section: section.into(),
                    ..ResultItem::default()
                }
            })
            .collect();
        let listed: Vec<Place> = found.iter().map(|item| item.place.clone()).collect();
        let results = self.window.global::<Results>();
        let tokens = self.window.global::<LumosTheme>();
        let (row_height, section_height) = (tokens.get_row_height(), tokens.get_section_height());
        results.set_height(place_rows(&mut shown, row_height, section_height, 1));
        let is_same_list = listed == self.listed;
        self.listed = listed;
        if is_same_list {
            // Keeps the list where it was scrolled to.
            let items = results.get_items();
            for (position, item) in shown.into_iter().enumerate() {
                if items.row_data(position).as_ref() != Some(&item) {
                    items.set_row_data(position, item);
                }
            }
            return;
        }
        results.set_items(ModelRc::new(VecModel::from(shown)));
        let place = self.listed.iter().position(|place| *place == self.place);
        results.set_selected(place.unwrap_or(0) as i32);
        self.show_selected();
    }

    fn select_best(&mut self) {
        self.window.global::<Results>().set_selected(0);
        self.show_selected();
    }

    fn show_selected(&mut self) {
        let selected = index(self.window.global::<Results>().get_selected());
        let Some(place) = self.listed.get(selected).cloned() else {
            return;
        };
        if place != self.place {
            // Its combobox goes away.
            if self.window.get_is_choosing() {
                self.window.invoke_close_menu();
            }
            self.place = place;
            self.error = None;
            self.asks_before_reset = false;
            self.rows.set_vec(Vec::new());
            self.refresh();
        }
    }

    fn page_filters(&self) -> Vec<Action> {
        let page = |id: &str, title: &str, icon: &str| Action {
            icon_name: icon.into(),
            is_chosen: self.filter.as_deref().unwrap_or_default() == id,
            ..shown_action(&action(id, title, ""))
        };
        let mut pages = vec![
            page("", "All Settings", "settings"),
            page(LUMOS, "Lumos", "lumos"),
        ];
        let plugins = self.items.iter();
        let plugins =
            plugins.filter(|item| item.place.only.is_none() && !is_own_page(&item.place.page));
        pages.extend(plugins.map(|item| page(&item.place.page, &item.title, &item.icon)));
        pages
    }

    fn set_filter(&mut self, filter: Option<String>) {
        self.filter = filter;
        if self.items.is_empty() {
            self.items = self.collect_items();
        }
        let mut pages = self.page_filters().into_iter();
        let chosen = pages.find(|page| page.is_chosen).unwrap_or_default();
        let name = if self.filter.is_some() {
            chosen.title.clone()
        } else {
            SharedString::default()
        };
        self.window.set_filter(chosen);
        self.window.set_filter_name(name);
        self.window.set_search_text(SharedString::default());
        self.show_items();
    }

    fn go_to(&mut self, page: &str, only: Option<Target>) {
        let place = Place {
            page: page.to_string(),
            only,
        };
        self.show_place(page, place);
    }

    fn show_place(&mut self, filter: &str, place: Place) {
        self.window.invoke_close_menu();
        self.items.clear();
        self.place = place;
        self.error = None;
        self.asks_before_reset = false;
        self.rows.set_vec(Vec::new());
        self.listed.clear();
        self.set_filter(Some(filter.to_string()));
        self.refresh();
    }

    /// Goes back to all settings, at the plugin that was looked at.
    fn leave_filter(&mut self) {
        let Some(page) = self.filter.take() else {
            return;
        };
        if page != LUMOS {
            self.place = Place { page, only: None };
            self.error = None;
        }
        self.set_filter(None);
        self.rows.set_vec(Vec::new());
        self.refresh();
    }

    fn open_filters(&mut self) {
        let filters = self.page_filters();
        self.open_menu(filters, None);
    }

    fn open_choices(&mut self, row: usize) {
        let target = self.target(row);
        let choices = match self.rows.row_data(row) {
            _ if target == Target::AddFallback => self.fallback_choices(),
            Some(shown) => choices(shown.options.iter(), index(shown.option)),
            None => return,
        };
        self.open_menu(choices, Some(target));
    }

    fn open_menu(&mut self, entries: Vec<Action>, choosing: Option<Target>) {
        let chosen = entries.iter().position(|entry| entry.is_chosen);
        self.window.set_is_choosing(choosing.is_some());
        self.choosing = choosing;
        self.menu = entries;
        let all = VecModel::from(self.menu.clone());
        self.window.set_menu_all(ModelRc::new(all));
        self.window.set_menu_search(SharedString::default());
        self.search_menu("");
        self.window.set_menu_selected(chosen.unwrap_or(0) as i32);
        self.window.set_is_menu_open(true);
    }

    fn search_menu(&self, search: &str) {
        let found = VecModel::from(narrowed(&self.menu, search));
        self.window.set_menu_actions(ModelRc::new(found));
        self.window.set_menu_selected(0);
    }

    fn choose_from_menu(&mut self, id: &str) {
        // A menu that is on its way out can still be clicked.
        if !self.window.get_is_menu_open() {
            return;
        }
        self.window.invoke_close_menu();
        let Some(target) = self.choosing.take() else {
            self.set_filter((!id.is_empty()).then(|| id.to_string()));
            return;
        };
        if target == Target::AddFallback {
            self.host.core.borrow().add_fallback(id);
            return self.refresh();
        }
        // The rows can have changed while the list was open.
        let row = self.targets.iter().position(|shown| *shown == target);
        if let (Some(row), Ok(option)) = (row, id.parse()) {
            self.choose(row, option);
        }
    }

    /// What Enter does with the chosen setting.
    fn enter_title(&self) -> &'static str {
        let is_plugin = self.place.only.is_none() && !is_own_page(&self.place.page);
        if is_plugin && self.filter.is_none() {
            return "Show Settings";
        }
        match self.rows.row_data(0) {
            _ if self.asks_before_reset => "Cancel",
            Some(row) if row.is_fixed => "",
            Some(row) if row.kind == SettingKind::Cards => "Next",
            Some(row) if row.is_alone && row.kind == SettingKind::Choice => "Next",
            Some(row) if row.is_alone && row.kind == SettingKind::Button => "Open",
            Some(row) if row.is_alone && row.kind == SettingKind::Hotkey => "Record",
            Some(_) => "Edit",
            None => "",
        }
    }

    fn accept(&mut self) {
        if std::mem::take(&mut self.asks_before_reset) {
            self.refresh();
            return;
        }
        if self.enter_title() == "Show Settings" {
            self.set_filter(Some(self.place.page.clone()));
            return;
        }
        let Some(row) = self.rows.row_data(0) else {
            return;
        };
        match row.kind {
            SettingKind::Cards => {
                let chosen = row.cards.iter().position(|card| card.is_chosen);
                let next = chosen.map_or(0, |chosen| chosen + 1) % row.cards.row_count().max(1);
                self.choose_card(0, next);
            }
            SettingKind::Choice if row.is_alone => {
                let count = row.options.row_count().max(1);
                self.choose(0, (index(row.option) + 1) % count);
            }
            SettingKind::Button if row.is_alone => self.press(0),
            SettingKind::Hotkey if row.is_alone => {
                move_focus(&self.window, 1);
                home_row::send(&self.window, Key::Return);
            }
            _ => move_focus(&self.window, 1),
        }
    }

    fn press_control(&mut self, text: &str, shift: bool) -> bool {
        if shift {
            return false;
        }
        match text {
            "r" => self.reset(),
            "\n" if self.asks_before_reset => self.store_hotkey(0, None),
            "\n" => self.switch(),
            _ => return self.choose_digit(text),
        }
        true
    }

    fn choose_digit(&mut self, text: &str) -> bool {
        let (Some(digit @ 1..=9), Some(row)) = (held_digit(text), self.rows.row_data(0)) else {
            return false;
        };
        let position = digit as usize - 1;
        if row.kind == SettingKind::Cards && position < row.cards.row_count() {
            self.choose_card(0, position);
        } else if row.is_alone && position < row.options.row_count() {
            self.choose(0, position);
        }
        true
    }

    fn can_reset(&self) -> bool {
        let settings = self.host.settings.as_ref();
        match &self.place.only {
            Some(Target::PaletteHotkey) => settings.value(GENERAL, "hotkey").is_some(),
            Some(Target::TrayIcon) => !shows_tray_icon(settings),
            Some(Target::Screen) => screen(settings) != 0,
            Some(Target::SuperKey) => self.host.hotkeys.super_key_choice() != 0,
            Some(Target::SuperKeyTap) => self.host.hotkeys.super_key_tap() != 0,
            Some(Target::Themes) => self.look().theme.name != DEFAULT_THEME,
            Some(Target::Mode) => self.look().theme.only.is_none() && theme::mode(settings) != 0,
            Some(Target::Motion) => theme::motion(settings) != 0,
            Some(Target::Progress) => theme::progress(settings) != 0,
            Some(Target::Field(field)) => self
                .plugin()
                .is_some_and(|(_, settings)| settings.value(&field.key) != field.default),
            _ => false,
        }
    }

    fn reset(&mut self) {
        if !self.can_reset() {
            return;
        }
        let settings = self.host.settings.clone();
        match self.place.only.clone() {
            Some(Target::PaletteHotkey) => {
                self.asks_before_reset = true;
                return self.refresh();
            }
            Some(Target::TrayIcon) => return self.toggle(0),
            Some(Target::Screen | Target::SuperKey | Target::SuperKeyTap) => {
                return self.choose(0, 0);
            }
            Some(Target::Field(field)) => {
                if let Some((_, settings)) = self.plugin() {
                    settings.set(&field.key, field.default);
                    self.plugin_changed();
                }
                return;
            }
            Some(Target::Themes) => theme::choose_theme(settings.as_ref(), DEFAULT_THEME),
            Some(Target::Mode) => theme::choose_mode(settings.as_ref(), 0),
            Some(Target::Motion) => theme::choose_motion(settings.as_ref(), 0),
            Some(Target::Progress) => theme::choose_progress(settings.as_ref(), 0),
            _ => return,
        }
        self.apply_theme();
    }

    /// The rows of the chosen place.
    fn place_rows(&self) -> Vec<Row> {
        let plugin = self.plugin();
        match (&plugin, &self.place.only) {
            (Some((manifest, settings)), None) => {
                let mut rows = self.plugin_rows(manifest, settings);
                let listed = self.host.core.borrow().listed_commands(&manifest.id);
                // There can be hundreds, and each is in the list on the left.
                let is_usual = |id: &str| {
                    listed.iter().any(|command| command.id == id)
                        && settings.is_command_enabled(id)
                        && settings.alias(id).is_empty()
                        && settings.hotkey(id).is_empty()
                };
                rows.retain(|row| match &row.target {
                    Target::Command(id) => !is_usual(id),
                    _ => true,
                });
                rows
            }
            (Some((manifest, settings)), Some(Target::Command(id))) => {
                self.command_rows(manifest, settings, id)
            }
            (Some((manifest, settings)), Some(only)) => {
                let mut rows = self.plugin_rows(manifest, settings);
                rows.retain(|row| row.target == *only);
                rows
            }
            (None, Some(only)) => {
                let mut rows = self.own_rows();
                rows.retain(|row| {
                    let is_part = *only == Target::Themes && row.target == Target::OpenThemesFolder;
                    row.target == *only || is_part
                });
                rows
            }
            (None, None) if self.place.page == FALLBACKS => self.fallback_rows(),
            (None, None) => self.space_key_rows(),
        }
    }

    fn own_rows(&self) -> Vec<Row> {
        let mut rows = self.general_rows();
        rows.extend(self.appearance_rows());
        let core = self.host.core.borrow();
        rows.push(space_keys_row(core.uses_space_keys()));
        rows.push(fallbacks_row(core.fallbacks().len()));
        rows.extend(self.about_rows());
        rows
    }

    /// How to get to one command, a row each.
    fn command_rows(
        &self,
        manifest: &PluginManifest,
        settings: &PluginSettings,
        id: &str,
    ) -> Vec<Row> {
        let listed = self.plugin_rows(manifest, settings);
        let has_hotkey = listed
            .iter()
            .any(|row| row.target == Target::Command(id.to_string()) && row.view.has_hotkey);
        let mut rows = Vec::new();
        if has_hotkey {
            rows.push(
                Row::new(
                    Target::CommandHotkey(id.to_string()),
                    SettingKind::Hotkey,
                    "Shortcut",
                    "Works from anywhere",
                )
                .value(shown_hotkey(&settings.hotkey(id))),
            );
        }
        let full_id = format!("{}/{id}", manifest.id);
        let mut keys = self.host.core.borrow().space_keys().into_iter();
        if let Some(key) = keys.find(|key| key.command.id == full_id) {
            rows.push(
                Row::new(
                    Target::SpaceKey(full_id),
                    SettingKind::Letter,
                    "Space Key",
                    "Opens it after Space in the empty search box",
                )
                .value(key.letter.to_uppercase()),
            );
        }
        rows.push(
            Row::new(
                Target::CommandAlias(id.to_string()),
                SettingKind::Text,
                "Alias",
                "A short name to search for",
            )
            .value(settings.alias(id)),
        );
        rows
    }

    /// Updates rows in place, so that the control being used keeps its focus.
    fn refresh(&mut self) {
        self.items = self.collect_items();
        self.show_items();
        let mut rows = self.place_rows();
        let is_alone = self.place.only.is_some() && rows.len() == 1;
        if is_alone && rows[0].view.kind == SettingKind::Toggle {
            let view = &mut rows[0].view;
            view.kind = SettingKind::Choice;
            view.options = strings(&["On", "Off"].map(String::from));
            view.option = i32::from(!view.checked);
        }
        if is_alone {
            rows[0].view.is_alone = true;
        }
        self.show_heading(&mut rows);
        if let Some((row, message)) = &self.error
            && let Some(row) = rows.get_mut(*row)
        {
            row.view.error = message.as_str().into();
        }
        for position in 0..rows.len() {
            let is_heading =
                |row: Option<&Row>| row.is_none_or(|row| row.view.kind == SettingKind::Heading);
            let is_first = position == 0 || is_heading(rows.get(position - 1));
            let is_last = is_heading(rows.get(position + 1));
            rows[position].view.is_first = is_first;
            rows[position].view.is_last = is_last;
        }
        let (targets, views): (Vec<Target>, Vec<SettingRow>) =
            rows.into_iter().map(|row| (row.target, row.view)).unzip();
        self.targets = targets;
        for position in (views.len()..self.rows.row_count()).rev() {
            self.rows.remove(position);
        }
        for (position, mut view) in views.into_iter().enumerate() {
            let Some(shown) = self.rows.row_data(position) else {
                self.rows.push(view);
                continue;
            };
            keep_cards(&shown, &mut view);
            keep_texts(&shown.options, &mut view.options);
            keep_texts(&shown.entries, &mut view.entries);
            if self.rows.row_data(position).as_ref() != Some(&view) {
                self.rows.set_row_data(position, view);
            }
        }
        self.show_hints();
    }

    /// Names the chosen setting above its rows, so these need not do it again.
    fn show_heading(&self, rows: &mut [Row]) {
        let mut items = self.items.iter();
        if let Some(item) = items.find(|item| item.place == self.place) {
            self.window.set_pane_title(item.title.as_str().into());
            let description = if self.asks_before_reset {
                "Reset it? Alt Space or Ctrl Space opens Lumos then"
            } else {
                &item.description
            };
            self.window.set_pane_description(description.into());
            self.window.set_pane_icon(item.icon.as_str().into());
        }
        if let Some(row) = rows.iter_mut().find(|row| row.view.is_alone) {
            let description = std::mem::take(&mut row.view.description);
            row.view.title = match row.view.kind {
                SettingKind::Hotkey => "Shortcut".into(),
                SettingKind::List => "Add".into(),
                SettingKind::Text if matches!(row.target, Target::CommandAlias(_)) => {
                    "Alias".into()
                }
                SettingKind::Text => "Value".into(),
                _ if row.target == Target::CheckForUpdates => description,
                _ => SharedString::default(),
            };
        }
        let switch = self.switched_on();
        self.window.set_pane_has_switch(switch.is_some());
        self.window.set_pane_is_on(switch.unwrap_or_default());
    }

    fn show_hints(&self) {
        self.window.set_enter_title(self.enter_title().into());
        self.window
            .set_can_reset(self.can_reset() && !self.asks_before_reset);
        self.window.set_asks_before_reset(self.asks_before_reset);
    }

    fn general_rows(&self) -> Vec<Row> {
        vec![
            Row::new(
                Target::PaletteHotkey,
                SettingKind::Hotkey,
                "Open Lumos",
                "Works from anywhere. Click it, then press the new keys",
            )
            .value(shown_hotkey(&self.host.hotkeys.palette_hotkey())),
            choice_row(
                Target::Screen,
                "Open Lumos On",
                "Which screen, if you have more than one",
                &palette::SCREENS,
                screen(self.host.settings.as_ref()),
            ),
            choice_row(
                Target::SuperKey,
                "Super Key",
                "Held down, it makes every other key a shortcut of its own. Other programs get Ctrl + Alt + Shift + Win",
                &hotkeys::SUPER_KEYS,
                self.host.hotkeys.super_key_choice(),
            ),
            choice_row(
                Target::SuperKeyTap,
                "Super Key Pressed Alone",
                "What it does when you let go of it without another key",
                &hotkeys::SUPER_KEY_TAPS,
                self.host.hotkeys.super_key_tap(),
            ),
            Row::new(
                Target::LaunchAtLogin,
                SettingKind::Toggle,
                "Open at Login",
                "",
            )
            .checked(self.platform().launches_at_login()),
            Row::new(
                Target::TrayIcon,
                SettingKind::Toggle,
                "Show in System Tray",
                "",
            )
            .checked(shows_tray_icon(self.host.settings.as_ref())),
        ]
    }

    fn space_key_rows(&self) -> Vec<Row> {
        let core = self.host.core.borrow();
        let mut rows = vec![
            Row::new(Target::UseSpaceKeys, SettingKind::Toggle, "Turned On", "")
                .checked(core.uses_space_keys()),
            Row::heading("Letters"),
        ];
        rows.extend(core.space_keys().into_iter().map(|key| {
            let command = key.command;
            let owner = command.id.split_once('/').map_or("", |(plugin, _)| plugin);
            let owner = core.manifest(owner).map_or("", |plugin| &plugin.name);
            let mut row = Row::new(
                Target::SpaceKey(command.id.clone()),
                SettingKind::Letter,
                &command.title,
                owner,
            )
            .value(key.letter.to_uppercase());
            row.view.icon_name = command.icon.unwrap_or_default().into();
            row
        }));
        rows
    }

    fn fallback_rows(&self) -> Vec<Row> {
        let core = self.host.core.borrow();
        let mut rows = vec![
            Row::new(
                Target::AddFallback,
                SettingKind::Choice,
                "Add a Command",
                "Those that use what you typed are at the top",
            )
            .value("Choose"),
        ];
        let fallbacks = core.fallbacks();
        if !fallbacks.is_empty() {
            rows.push(Row::heading("In This Order"));
        }
        rows.extend(fallbacks.into_iter().map(|fallback| {
            let command = fallback.command;
            let owner = core.owner_of(&command.id);
            let owner = owner.map_or("", |plugin| &plugin.name);
            let (description, button) = if fallback.is_on {
                (owner.to_string(), "")
            } else {
                (format!("{owner}, turned off"), "Turn On")
            };
            let mut row = Row::new(
                Target::Fallback(command.id),
                SettingKind::Movable,
                &command.title,
                &description,
            )
            .value(button);
            row.view.icon_name = command.icon.unwrap_or_default().into();
            row
        }));
        rows
    }

    fn fallback_choices(&self) -> Vec<Action> {
        let possible = self.host.core.borrow().possible_fallbacks().into_iter();
        let entries = possible.map(|command| Action {
            icon_name: command.icon.unwrap_or_default().into(),
            ..shown_action(&action(&command.id, &command.title, ""))
        });
        entries.collect()
    }

    fn move_row(&mut self, row: usize, is_up: bool) {
        if let Target::Fallback(id) = self.target(row) {
            self.host.core.borrow().move_fallback(&id, is_up);
            self.refresh();
        }
    }

    fn remove_row(&mut self, row: usize) {
        if let Target::Fallback(id) = self.target(row) {
            self.host.core.borrow().remove_fallback(&id);
            self.refresh();
        }
    }

    fn look(&self) -> theme::Look {
        theme::look(self.host.settings.as_ref(), self.platform().as_ref())
    }

    fn apply_theme(&mut self) {
        theme::apply_to_settings(&self.window, &self.look(), self.platform().as_ref());
        (self.host.apply_theme)();
        self.refresh();
    }

    fn appearance_rows(&self) -> Vec<Row> {
        let look = self.look();
        let (themes, problems) = Theme::all(&theme::folder());
        let theme_cards = themes.iter().map(|theme| {
            let palette = look.palette_of(theme);
            ChoiceCard {
                title: theme.name.as_str().into(),
                is_chosen: theme.name == look.theme.name,
                background: theme::color(Rgba {
                    alpha: 0xFF,
                    ..palette.background
                }),
                text: theme::color(palette.text),
                accent: theme::color(look.accent_of(theme)),
                edge: theme::edge(&palette.selection_edge),
                miniature: skin::miniature(&look.with(theme)),
            }
        });
        let cards = |target, title, description, cards: Vec<ChoiceCard>| {
            let mut row = Row::new(target, SettingKind::Cards, title, description);
            row.view.cards = ModelRc::new(VecModel::from(cards));
            row
        };
        let settings = self.host.settings.as_ref();
        let mut own = Row::new(
            Target::OpenThemesFolder,
            SettingKind::Button,
            "Your Own Themes",
            "A theme is a small text file. The folder explains how to write one",
        )
        .value("Open Folder");
        own.view.error = problems.join("\n").into();
        let missing = theme::missing(settings, &themes);
        vec![
            cards(
                Target::Themes,
                "Theme",
                missing
                    .as_deref()
                    .unwrap_or("How Lumos looks, and how it is arranged"),
                theme_cards.collect(),
            ),
            mode_row(&look.theme, settings),
            choice_row(
                Target::Motion,
                "Animations",
                "Windows turns them off with Animation Effects in its Accessibility settings",
                &theme::MOTIONS,
                theme::motion(settings),
            ),
            choice_row(
                Target::Progress,
                "Progress",
                "What shows how far something is",
                &theme::PROGRESS_SIGNS,
                theme::progress(settings),
            ),
            own,
        ]
    }

    fn choose_card(&mut self, row: usize, card: usize) {
        let settings = self.host.settings.as_ref();
        match self.target(row) {
            Target::Themes => {
                // The folder can hold other themes by now than those shown.
                let shown = self.rows.row_data(row);
                if let Some(card) = shown.and_then(|row| row.cards.row_data(card)) {
                    theme::choose_theme(settings, &card.title);
                }
            }
            _ => return,
        }
        self.apply_theme();
    }

    fn about_rows(&self) -> Vec<Row> {
        let (status, button) = update_words(self.host.updates.state());
        vec![
            Row::new(
                Target::CheckForUpdates,
                SettingKind::Button,
                "Updates",
                &format!("You have {}. {status}", env!("CARGO_PKG_VERSION")),
            )
            .value(button),
            Row::new(
                Target::OpenDataFolder,
                SettingKind::Button,
                "Lumos Data",
                "Settings, calculator history and the search index",
            )
            .value("Show in Explorer"),
        ]
    }

    fn plugin_rows(&self, manifest: &PluginManifest, settings: &PluginSettings) -> Vec<Row> {
        let mut rows = Vec::new();
        if manifest.source != PluginSource::Builtin {
            rows.extend(permission_rows(manifest));
        }
        let fields = manifest.settings.iter().flat_map(|schema| &schema.fields);
        rows.extend(fields.map(|field| self.field_row(&manifest.id, field, settings)));

        let command_row = |id: &str, title: &str, description: &str, has_hotkey: bool| {
            let target = Target::Command(id.to_string());
            let mut row = Row::new(target, SettingKind::Command, title, description)
                .value(shown_hotkey(&settings.hotkey(id)))
                .checked(settings.is_command_enabled(id));
            row.view.alias = settings.alias(id).into();
            row.view.has_hotkey = has_hotkey;
            row
        };

        let commands: Vec<&CommandManifest> = manifest
            .commands
            .iter()
            .filter(|c| is_configurable(c))
            .collect();
        if !commands.is_empty() {
            rows.push(Row::heading("Commands"));
        }
        for command in commands {
            let description = command.description.as_deref().unwrap_or_default();
            rows.push(command_row(
                &command.id,
                &command.title,
                description,
                has_shortcut(command),
            ));
        }

        let core = self.host.core.borrow();
        let made = core.user_commands(&manifest.id);
        if !made.is_empty() {
            rows.push(Row::heading(&format!("Your {}", manifest.name)));
        }
        for command in made {
            rows.push(command_row(
                &command.id,
                &command.title,
                &command.action,
                true,
            ));
        }

        for command in core.listed_commands(&manifest.id) {
            rows.push(command_row(&command.id, &command.title, "", true));
        }

        let mut plugins = core.registry().plugins().iter();
        let plugin = plugins.find(|plugin| plugin.manifest.id == manifest.id);
        let statistics = plugin.map_or_else(Vec::new, |plugin| plugin.provider.statistics());
        if !statistics.is_empty() {
            let title = if manifest.id == PLUGINS {
                "Folders With Problems"
            } else {
                "Statistics"
            };
            rows.push(Row::heading(title));
        }
        for item in statistics {
            rows.push(Row::new(Target::None, SettingKind::Info, &item.label, "").value(item.value));
        }
        rows
    }

    fn field_row(&self, plugin: &str, field: &SettingsField, settings: &PluginSettings) -> Row {
        let description = field.description.as_deref().unwrap_or_default();
        let row = |kind| {
            Row::new(
                Target::Field(field.clone()),
                kind,
                &field.label,
                description,
            )
        };
        match &field.field_type {
            SettingsFieldType::Boolean => {
                row(SettingKind::Toggle).checked(settings.boolean(&field.key))
            }
            SettingsFieldType::Select { options } => {
                let value = settings.text(&field.key);
                let position = options.iter().position(|option| option.value == value);
                let chosen = position.and_then(|position| options.get(position));
                let label = chosen
                    .map(|option| option.label.as_str())
                    .unwrap_or_default();
                let mut row = row(SettingKind::Choice).value(label);
                row.view.option = position.unwrap_or(0) as i32;
                row.view.options = strings(options.iter().map(|option| &option.label));
                row
            }
            SettingsFieldType::PathList | SettingsFieldType::StringList => {
                let mut row = row(SettingKind::List);
                row.view.entries = strings(&self.entries(plugin, field, settings));
                row.view.picks_folders = field.field_type == SettingsFieldType::PathList;
                row
            }
            SettingsFieldType::Password => {
                let is_stored = !settings.text(&field.key).is_empty();
                let mut row = row(SettingKind::Text).value(if is_stored { "Saved" } else { "" });
                row.view.is_secret = true;
                row
            }
            _ => {
                let value = match settings.value(&field.key) {
                    Value::String(text) => text,
                    Value::Null => String::new(),
                    value => value.to_string(),
                };
                row(SettingKind::Text).value(value)
            }
        }
    }

    /// What is in effect, which for folders includes the usual ones.
    fn entries(
        &self,
        plugin: &str,
        field: &SettingsField,
        settings: &PluginSettings,
    ) -> Vec<String> {
        let entries = settings.list(&field.key);
        if plugin != FILE_SEARCH || field.key != FOLDERS {
            return entries;
        }
        let chosen = entries.into_iter().map(PathBuf::from).collect();
        let folders = self.host.runtime.searched_folders(chosen);
        folders
            .iter()
            .map(|folder| folder.to_string_lossy().into_owned())
            .collect()
    }

    fn target(&self, row: usize) -> Target {
        self.targets.get(row).cloned().unwrap_or(Target::None)
    }

    fn fail(&mut self, row: usize, message: String) {
        self.error = Some((row, message));
        self.refresh();
    }

    /// Lets the host act on a change to the open plugin page.
    fn plugin_changed(&mut self) {
        self.error = None;
        if self.place.page == FILE_SEARCH {
            (self.host.refresh_files)();
        }
        self.host.hotkeys.reload();
        self.refresh();
    }

    /// Whether the chosen plugin or command is on. `None` for other settings.
    fn switched_on(&self) -> Option<bool> {
        let (_, settings) = self.plugin()?;
        match &self.place.only {
            None => Some(settings.is_enabled()),
            Some(Target::Command(id)) => Some(settings.is_command_enabled(id)),
            _ => None,
        }
    }

    fn switch(&mut self) {
        let (Some(is_on), Some((_, settings))) = (self.switched_on(), self.plugin()) else {
            return;
        };
        match &self.place.only {
            Some(Target::Command(id)) => settings.set_command_enabled(id, !is_on),
            _ => settings.set_enabled(!is_on),
        }
        self.plugin_changed();
    }

    fn toggle(&mut self, row: usize) {
        match self.target(row) {
            Target::UseSpaceKeys => {
                let core = self.host.core.borrow();
                core.use_space_keys(!core.uses_space_keys());
                drop(core);
                self.refresh();
            }
            Target::LaunchAtLogin => {
                let enabled = !self.platform().launches_at_login();
                if let Err(e) = self.platform().set_launch_at_login(enabled) {
                    self.fail(row, e.to_string());
                    return;
                }
                self.refresh();
            }
            Target::TrayIcon => {
                let shown = !shows_tray_icon(self.host.settings.as_ref());
                let value = (!shown).then_some(Value::Bool(false));
                self.host.settings.set_value(GENERAL, TRAY_ICON, value);
                (self.host.set_tray_icon)(shown);
                self.refresh();
            }
            Target::Field(field) => {
                if let Some((_, settings)) = self.plugin() {
                    settings.set(&field.key, json!(!settings.boolean(&field.key)));
                    self.plugin_changed();
                }
            }
            Target::Command(id) => {
                if let Some((_, settings)) = self.plugin() {
                    settings.set_command_enabled(&id, !settings.is_command_enabled(&id));
                    self.plugin_changed();
                }
            }
            _ => {}
        }
    }

    fn choose(&mut self, row: usize, option: usize) {
        let settings = self.host.settings.as_ref();
        let target = self.target(row);
        let is_switch = match &target {
            Target::LaunchAtLogin | Target::TrayIcon => true,
            Target::Field(field) => field.field_type == SettingsFieldType::Boolean,
            _ => false,
        };
        if is_switch {
            let shown = self.rows.row_data(row).map(|row| index(row.option));
            if shown != Some(option) {
                self.toggle(row);
            }
            return;
        }
        match target {
            Target::Screen => {
                let (section, key) = palette::SCREEN;
                theme::choose(settings, section, key, &palette::SCREENS, option);
                return self.refresh();
            }
            Target::SuperKey => {
                self.host.hotkeys.choose_super_key(option);
                return self.refresh();
            }
            Target::SuperKeyTap => {
                self.host.hotkeys.choose_super_key_tap(option);
                return self.refresh();
            }
            Target::Mode if self.look().theme.only.is_some() => return,
            Target::Mode => theme::choose_mode(settings, option),
            Target::Motion => theme::choose_motion(settings, option),
            Target::Progress => theme::choose_progress(settings, option),
            target => return self.choose_field(target, option),
        }
        self.apply_theme();
    }

    fn choose_field(&mut self, target: Target, option: usize) {
        if let Target::Field(field) = target
            && let SettingsFieldType::Select { options } = &field.field_type
            && let Some(option) = options.get(option)
            && let Some((_, settings)) = self.plugin()
        {
            settings.set(&field.key, json!(option.value));
            self.plugin_changed();
        }
    }

    fn commit(&mut self, row: usize, text: &str) {
        if let Target::SpaceKey(id) = self.target(row) {
            let stored = self.host.core.borrow().set_space_key(&id, text);
            self.error = stored.err().map(|message| (row, message));
            self.refresh();
            return;
        }
        let Some((_, settings)) = self.plugin() else {
            return;
        };
        match self.target(row) {
            Target::Command(id) | Target::CommandAlias(id) => settings.set_alias(&id, text),
            Target::Field(field) if field.field_type == SettingsFieldType::Password => {
                let Some(encrypted) = self.platform().encrypt(text.trim()) else {
                    self.fail(row, "It could not be stored safely".to_string());
                    return;
                };
                settings.set(&field.key, json!(encrypted));
            }
            Target::Field(field) => match parse(&field.field_type, text) {
                Ok(value) => settings.set(&field.key, value),
                Err(message) => {
                    self.fail(row, message);
                    return;
                }
            },
            _ => return,
        }
        self.plugin_changed();
    }

    fn add_entry(&mut self, row: usize, text: &str) {
        let text = text.trim();
        self.change_entries(row, |entries| {
            let is_known = entries.iter().any(|entry| entry.eq_ignore_ascii_case(text));
            if !text.is_empty() && !is_known {
                entries.push(text.to_string());
            }
        });
    }

    fn remove_entry(&mut self, row: usize, position: usize) {
        self.change_entries(row, |entries| {
            if position < entries.len() {
                entries.remove(position);
            }
        });
        // Its control went with it. Another may be about to be removed.
        move_focus(&self.window, 1);
    }

    fn change_entries(&mut self, row: usize, change: impl FnOnce(&mut Vec<String>)) {
        if let Target::Field(field) = self.target(row)
            && let Some((_, settings)) = self.plugin()
        {
            let mut entries = self.entries(&self.place.page, &field, &settings);
            let before = entries.clone();
            change(&mut entries);
            if entries != before {
                settings.set(&field.key, json!(entries));
                self.plugin_changed();
            }
        }
    }

    fn pick_folder(&self, row: usize) {
        let platform = self.platform().clone();
        let (page, target) = (self.place.page.clone(), self.target(row));
        std::thread::spawn(move || {
            let Some(folder) = platform.pick_folder("Choose a folder to search") else {
                return;
            };
            let _ = slint::invoke_from_event_loop(move || {
                with_state(|state| {
                    // The window stays usable, so the row can be another one by now.
                    if state.place.page == page && state.target(row) == target {
                        state.add_entry(row, &folder.to_string_lossy());
                    }
                });
            });
        });
    }

    /// The window itself hears of all shortcuts but some.
    fn record(&self, row: usize) {
        self.host.hotkeys.record(Box::new(move |hotkey| {
            let hotkey = hotkey.ok_or_else(|| "This key cannot be used".to_string());
            let _ = slint::invoke_from_event_loop(move || {
                with_state(|state| {
                    if state.record_hotkey(row, hotkey) {
                        let recording = state.window.global::<Recording>();
                        recording.set_taken(recording.get_taken() + 1);
                    }
                });
            });
        }));
    }

    fn record_hotkey(&mut self, row: usize, hotkey: Result<String, String>) -> bool {
        let owner = match self.target(row) {
            Target::Command(id) | Target::CommandHotkey(id) => {
                Some(self.host.core.borrow().item_id(&self.place.page, &id))
            }
            _ => None,
        };
        let hotkey = hotkey.and_then(|hotkey| {
            let available = self.host.hotkeys.check_available(&hotkey, owner.as_deref());
            available.map(|()| hotkey)
        });
        match hotkey {
            Ok(hotkey) => {
                self.store_hotkey(row, Some(&hotkey));
                true
            }
            Err(message) => {
                self.fail(row, message);
                false
            }
        }
    }

    /// `None` removes a command's shortcut and restores the default one for Lumos.
    fn store_hotkey(&mut self, row: usize, hotkey: Option<&str>) {
        match self.target(row) {
            Target::PaletteHotkey => self.host.hotkeys.set_palette_hotkey(hotkey),
            Target::Command(id) | Target::CommandHotkey(id) => {
                if let Some((_, settings)) = self.plugin() {
                    settings.set_hotkey(&id, hotkey.unwrap_or_default());
                }
            }
            _ => return,
        }
        self.error = None;
        self.asks_before_reset = false;
        self.host.hotkeys.stop_recording();
        self.host.hotkeys.reload();
        self.refresh();
    }

    fn press(&mut self, row: usize) {
        match self.target(row) {
            Target::CheckForUpdates => match self.host.updates.state() {
                UpdateState::Ready(_) => self.host.updates.install(),
                _ => self.host.updates.check(),
            },
            Target::OpenThemesFolder => {
                let opened = theme::prepare_folder().map_err(|e| e.to_string());
                let opened = opened.and_then(|folder| {
                    let launched = self.platform().launch_path(&folder);
                    launched.map_err(|e| e.to_string())
                });
                if let Err(e) = opened {
                    self.fail(row, e);
                }
            }
            Target::OpenDataFolder => {
                let folder = runtime::data_folder();
                if let Err(e) = self.platform().launch_path(&folder) {
                    self.fail(row, e.to_string());
                }
            }
            Target::Fallback(id) => self.turn_on(&id),
            _ => {}
        }
    }

    /// Turns on a command and, if need be, its plugin. One that asks for
    /// permissions is shown instead, as they are listed there.
    fn turn_on(&mut self, item_id: &str) {
        let core = self.host.core.borrow();
        let Some(plugin) = core.owner_of(item_id) else {
            return;
        };
        let page = plugin.id.clone();
        let settings = core.settings_of(plugin);
        let is_allowed = settings.is_enabled() || plugin.source == PluginSource::Builtin;
        drop(core);
        if !is_allowed {
            return self.show_place(&page, own_page(&page));
        }
        let command = item_id.strip_prefix(&page);
        let command = command.and_then(|rest| rest.strip_prefix('/'));
        settings.set_command_enabled(command.unwrap_or(item_id), true);
        if !settings.is_enabled() {
            settings.set_enabled(true);
        }
        if page == FILE_SEARCH {
            (self.host.refresh_files)();
        }
        self.plugin_changed();
    }
}

fn parse(field_type: &SettingsFieldType, text: &str) -> Result<Value, String> {
    let text = text.trim();
    match field_type {
        SettingsFieldType::Integer { min, max } => {
            let number: i64 = text
                .parse()
                .map_err(|_| "Enter a whole number".to_string())?;
            if min.is_some_and(|min| number < min) || max.is_some_and(|max| number > max) {
                let bound =
                    |bound: &Option<i64>| bound.map_or("any".to_string(), |b| b.to_string());
                return Err(format!(
                    "Enter a number from {} to {}",
                    bound(min),
                    bound(max)
                ));
            }
            Ok(json!(number))
        }
        SettingsFieldType::Float => {
            let number = text.parse().ok().filter(|number: &f64| number.is_finite());
            Ok(json!(number.ok_or("Enter a number")?))
        }
        _ => Ok(json!(text)),
    }
}

/// Root search is the plugin's own switch; everything else can be tuned.
fn is_configurable(command: &CommandManifest) -> bool {
    matches!(
        command.mode,
        CommandMode::ListView | CommandMode::GridView | CommandMode::FormView | CommandMode::NoView
    )
}

/// What turning this plugin on lets it do.
fn permission_rows(manifest: &PluginManifest) -> Vec<Row> {
    let mut rows = vec![Row::heading("Turning This On Lets It")];
    let permissions = Permissions::parse(&manifest.capabilities).unwrap_or_default();
    let mut descriptions = permissions.descriptions();
    if descriptions.is_empty() {
        descriptions.push("Only show results and do what you choose".to_string());
    }
    let info = |text: &String| Row::new(Target::None, SettingKind::Info, text, "");
    rows.extend(descriptions.iter().map(info));
    if manifest.settings.is_some() {
        rows.push(Row::heading("Settings"));
    }
    rows
}

fn shown_hotkey(hotkey: &str) -> String {
    hotkey.replace('+', " + ")
}

fn on_or_off(is_on: bool) -> String {
    if is_on { "On" } else { "Off" }.to_string()
}

fn space_keys_row(is_on: bool) -> Row {
    Row::new(
        Target::UseSpaceKeys,
        SettingKind::Toggle,
        "Space Keys",
        "In the empty search box, press Space and then a letter",
    )
    .checked(is_on)
}

fn fallbacks_row(count: usize) -> Row {
    Row::new(
        Target::Fallbacks,
        SettingKind::Info,
        "Fallback Commands",
        "What you can do with the words you typed, below all results",
    )
    .value(count.to_string())
}

fn own_page(page: &str) -> Place {
    Place {
        page: page.to_string(),
        only: None,
    }
}

fn is_own_page(page: &str) -> bool {
    [SPACE_KEYS, FALLBACKS].contains(&page)
}

fn item(place: Place, icon: &str, view: &SettingRow, owner: &str, is_builtin: bool) -> Item {
    Item {
        place,
        title: view.title.to_string(),
        description: view.description.to_string(),
        value: value_of(view),
        icon: icon.to_string(),
        owner: owner.to_string(),
        is_builtin,
    }
}

/// The present value in a word or two.
fn value_of(view: &SettingRow) -> String {
    let or_none = |text: &str| if text.is_empty() { "None" } else { text }.to_string();
    match view.kind {
        SettingKind::Command if view.checked && !view.value.is_empty() => view.value.to_string(),
        SettingKind::Command if view.checked && !view.alias.is_empty() => view.alias.to_string(),
        SettingKind::Toggle | SettingKind::Command => on_or_off(view.checked),
        SettingKind::Choice | SettingKind::Hotkey | SettingKind::Text | SettingKind::Info => {
            or_none(&view.value)
        }
        SettingKind::Cards => {
            let mut cards = view.cards.iter();
            let chosen = cards.find(|card| card.is_chosen);
            chosen.map_or_else(String::new, |card| card.title.to_string())
        }
        SettingKind::List => match view.entries.row_count() {
            0 => "None".to_string(),
            count => count.to_string(),
        },
        _ => String::new(),
    }
}

fn choice_row(
    target: Target,
    title: &str,
    description: &str,
    choices: &[(&str, &str)],
    chosen: usize,
) -> Row {
    let mut row = Row::new(target, SettingKind::Choice, title, description);
    let names: Vec<String> = choices.iter().map(|(_, name)| name.to_string()).collect();
    row.view.options = strings(&names);
    row.view.option = chosen as i32;
    row.value(choices[chosen].1)
}

fn screen(settings: &dyn SettingsApi) -> usize {
    let (section, key) = palette::SCREEN;
    theme::choice(settings, section, key, &palette::SCREENS)
}

fn mode_row(theme: &Theme, settings: &dyn SettingsApi) -> Row {
    const TITLE: &str = "Light or Dark";
    let Some(only) = theme.only else {
        let description = "Which colors of the theme to use";
        let chosen = theme::mode(settings);
        return choice_row(Target::Mode, TITLE, description, &theme::MODES, chosen);
    };
    let (id, version) = match only {
        Mode::Dark => ("dark", "a dark"),
        Mode::Light => ("light", "a light"),
    };
    let chosen = theme::MODES.iter().position(|(known, _)| *known == id);
    let description = format!("{} only has {version} version", theme.name);
    let chosen = chosen.unwrap_or_default();
    let mut row = choice_row(Target::Mode, TITLE, &description, &theme::MODES, chosen);
    row.view.is_fixed = true;
    row
}

/// What to say about updates, and what the button beside it does.
fn update_words(state: UpdateState) -> (String, String) {
    let check = "Check for Updates".to_string();
    match state {
        UpdateState::Unknown => (String::new(), check),
        UpdateState::Checking => (
            "Looking for a newer one".to_string(),
            "Checking".to_string(),
        ),
        UpdateState::Downloading(version, percent) => (
            format!("Version {version} is being downloaded"),
            format!("Downloading {percent} %"),
        ),
        UpdateState::Ready(version) => (
            format!("Version {version} is ready"),
            "Restart to Update".to_string(),
        ),
        UpdateState::Current => ("This is the latest one".to_string(), check),
        UpdateState::Failed(reason) => (reason, check),
    }
}

fn own_icon(target: &Target) -> &'static str {
    match target {
        Target::PaletteHotkey | Target::SuperKey | Target::SuperKeyTap => "keyboard",
        Target::LaunchAtLogin => "play",
        Target::TrayIcon | Target::Screen => "monitor",
        Target::Themes => "color",
        Target::Mode => "eye",
        Target::Motion => "video",
        Target::Progress => "clock",
        Target::UseSpaceKeys => "zap",
        Target::Fallbacks => "arrow-down",
        Target::CheckForUpdates => "download",
        Target::OpenDataFolder => "folder",
        _ => "settings",
    }
}

/// The choices of a combobox as entries of a menu.
fn choices(options: impl Iterator<Item = SharedString>, chosen: usize) -> Vec<Action> {
    let entries = options.enumerate().map(|(position, title)| Action {
        is_chosen: position == chosen,
        ..shown_action(&action(&position.to_string(), &title, ""))
    });
    entries.collect()
}

/// The entries of a menu that have the typed text in their name.
fn narrowed(entries: &[Action], search: &str) -> Vec<Action> {
    let search = search.trim().to_lowercase();
    let found = entries.iter();
    let found = found.filter(|entry| entry.title.to_lowercase().contains(&search));
    found.cloned().collect()
}

/// Below the button, or above it if the list does not fit below and there is
/// more room above. It ends where the button does, as far as the window allows.
fn list_place(
    button: &Area,
    (window_width, window_height): (f32, f32),
    longest: f32,
    full_height: f32,
) -> ListPlace {
    let below = window_height - button.y - button.height - LIST_GAP - LIST_MARGIN;
    let above = button.y - LIST_GAP - LIST_MARGIN;
    let opens_upward = full_height > below && above > below;
    let width = (longest + BESIDE_NAME).clamp(NARROWEST_LIST, WIDEST_LIST);
    let end = button.x + button.width;
    ListPlace {
        x: (end - width)
            .min(window_width - width - LIST_MARGIN)
            .max(LIST_MARGIN),
        width,
        edge: if opens_upward {
            button.y - LIST_GAP
        } else {
            button.y + button.height + LIST_GAP
        },
        room: if opens_upward { above } else { below },
        opens_upward,
    }
}

fn belongs_to(item: &Item, page: &str) -> bool {
    item.place.page == page || (page == LUMOS && is_own_page(&item.place.page))
}

/// A name can be found by any part of it, everything else only by the start of
/// its words: nobody who types `test` looks for `latest`.
fn matches(item: &Item, search: &str) -> bool {
    let name = item.title.to_lowercase();
    let text = format!("{} {}", item.owner, item.description).to_lowercase();
    let starts_word = |(position, _): (usize, &str)| {
        let before = text[..position].chars().next_back();
        !before.is_some_and(char::is_alphanumeric)
    };
    let mut words = search.split_whitespace();
    words.all(|word| name.contains(word) || text.match_indices(word).any(starts_word))
}

/// Names count more than what is said about a setting.
fn rank(item: &Item, search: &str) -> usize {
    let title = item.title.to_lowercase();
    if title.starts_with(search) {
        0
    } else if title.contains(search) {
        1
    } else {
        2
    }
}

fn shortened(value: &str) -> String {
    if value.chars().count() <= MAX_VALUE_CHARS {
        return value.to_string();
    }
    let start: String = value.chars().take(MAX_VALUE_CHARS - 1).collect();
    format!("{start}…")
}

/// Changes the cards that are shown instead of replacing them, which would take
/// the focus from the one just chosen.
fn keep_cards(shown: &SettingRow, view: &mut SettingRow) {
    let count = view.cards.row_count();
    if count == 0 || shown.cards.row_count() != count {
        return;
    }
    for (position, card) in view.cards.iter().enumerate() {
        shown.cards.set_row_data(position, card);
    }
    view.cards = shown.cards.clone();
}

/// Texts that stay the same keep their model, and so the focus stays too.
fn keep_texts(shown: &ModelRc<SharedString>, new: &mut ModelRc<SharedString>) {
    if shown.iter().eq(new.iter()) {
        *new = shown.clone();
    }
}

fn strings<'a>(items: impl IntoIterator<Item = &'a String>) -> ModelRc<SharedString> {
    let items: Vec<SharedString> = items.into_iter().map(SharedString::from).collect();
    ModelRc::new(VecModel::from(items))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_checked_against_their_bounds() {
        let field = SettingsFieldType::Integer {
            min: Some(1),
            max: Some(9),
        };
        assert_eq!(parse(&field, " 5 "), Ok(json!(5)));
        assert!(parse(&field, "0").is_err());
        assert!(parse(&field, "10").is_err());
        assert!(parse(&field, "x").is_err());
        assert_eq!(parse(&SettingsFieldType::Float, "1.5"), Ok(json!(1.5)));
        for text in ["nan", "inf", "x"] {
            assert!(parse(&SettingsFieldType::Float, text).is_err(), "{text}");
        }
        assert_eq!(parse(&SettingsFieldType::String, " a "), Ok(json!("a")));
    }

    #[test]
    fn search_prefers_names_and_needs_every_word() {
        let setting = |title: &str, description: &str| Item {
            place: Place {
                page: "lumos.clipboard".into(),
                only: None,
            },
            title: title.into(),
            description: description.into(),
            value: String::new(),
            icon: String::new(),
            owner: "Clipboard".into(),
            is_builtin: true,
        };
        let size = setting("History Size", "The oldest entries are removed first");
        for search in ["", "history", "clip size", "oldest clip"] {
            assert!(matches(&size, search), "{search}");
        }
        for search in ["size folders", "ldest", "board"] {
            assert!(!matches(&size, search), "{search}");
        }
        let ranks = ["history", "size", "oldest"].map(|search| rank(&size, search));
        assert_eq!(ranks, [0, 1, 2]);
    }

    #[test]
    fn commands_that_are_listed_by_name_can_have_shortcuts() {
        let computer = launcher::plugins::computer::manifest();
        assert!(can_have_shortcut(&computer, "toggle-mute"));
        let windows = launcher::plugins::windows::manifest();
        assert!(can_have_shortcut(&windows, "switch-windows"));
    }

    #[test]
    fn choices_are_found_by_any_part_of_their_name() {
        let names = ["Match Windows", "Dark", "The One It Was Last Opened In"];
        let entries = choices(names.iter().map(|&name| name.into()), 1);
        let ticked: Vec<bool> = entries.iter().map(|entry| entry.is_chosen).collect();
        assert_eq!(ticked, [false, true, false]);
        let found = |search| {
            let found = narrowed(&entries, search).into_iter();
            found.map(|entry| entry.id.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(found(""), ["0", "1", "2"]);
        assert_eq!(found(" LAST open "), ["2"]);
        assert_eq!(found("w"), ["0", "2"]);
        assert!(found("light").is_empty());
    }

    fn button(x: f32, y: f32) -> Area {
        Area {
            x,
            y,
            width: 100.0,
            height: 26.0,
        }
    }

    #[test]
    fn a_list_opens_upward_only_if_that_is_where_it_fits_better() {
        let place = |y, height| list_place(&button(600.0, y), (840.0, 560.0), 100.0, height);
        let below = place(100.0, 200.0);
        assert!(!below.opens_upward);
        assert_eq!((below.edge, below.room), (130.0, 422.0));
        let above = place(400.0, 200.0);
        assert!(above.opens_upward);
        assert_eq!((above.edge, above.room), (396.0, 388.0));
        // Low in the window, but short enough to fit below.
        assert!(!place(400.0, 80.0).opens_upward);
        // Fits on neither side, and there is more room below.
        assert!(!place(100.0, 500.0).opens_upward);
    }

    #[test]
    fn a_list_is_as_wide_as_its_longest_name_within_limits() {
        let place = |x, longest| {
            let place = list_place(&button(x, 100.0), (840.0, 560.0), longest, 200.0);
            (place.x, place.width)
        };
        assert_eq!(place(600.0, 200.0), (436.0, 264.0));
        assert_eq!(place(600.0, 40.0), (520.0, NARROWEST_LIST));
        assert_eq!(place(600.0, 900.0), (360.0, WIDEST_LIST));
        // Neither side of the window cuts it off.
        assert_eq!(place(20.0, 200.0), (LIST_MARGIN, 264.0));
        assert_eq!(place(760.0, 200.0), (568.0, 264.0));
    }

    #[test]
    fn long_values_are_cut() {
        assert_eq!(shortened("Match Windows"), "Match Windows");
        let cut = shortened("https://example.org/ä/very/long");
        assert_eq!(cut.chars().count(), MAX_VALUE_CHARS);
    }
}

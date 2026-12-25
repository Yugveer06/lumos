//! The settings window. Plugin pages follow from the plugins' manifests.

use crate::hotkeys::{self, Hotkeys};
use crate::icons;
use crate::theme;
use crate::{ChoiceCard, SettingKind, SettingRow, SettingsPage, SettingsWindow};
use api::{
    CommandManifest, CommandMode, PluginManifest, PluginSource, SettingsApi, SettingsField,
    SettingsFieldType,
};
use launcher::{LauncherCore, PluginSettings};
use platform::PlatformServices;
use plugin_host::Permissions;
use raw_window_handle::HasWindowHandle;
use runtime::LumosRuntime;
use runtime::theme::{Rgba, Theme};
use serde_json::{Value, json};
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const GENERAL: &str = "general";
const SPACE_KEYS: &str = "space-keys";
const ABOUT: &str = "about";
const APPEARANCE: &str = "appearance";
const TRAY_ICON: &str = "tray_icon";
const FILE_SEARCH: &str = "lumos.file-search";
const FOLDERS: &str = "folders";
/// Its commands would only hide the way back into this window.
const SYSTEM: &str = "lumos.system";
const PLUGINS: &str = "lumos.plugins";

/// What the window needs, and how the host applies changes.
pub struct Host {
    pub core: Rc<RefCell<LauncherCore>>,
    pub runtime: Rc<LumosRuntime>,
    pub settings: Arc<dyn SettingsApi>,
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
    Field(SettingsField),
    Command(String),
    CheckForUpdates,
    OpenDataFolder,
    Themes,
    Layouts,
    Mode,
    Motion,
    OpenThemesFolder,
    UseSpaceKeys,
    SpaceKey(String),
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
    page_id: String,
    targets: Vec<Target>,
    rows: Rc<VecModel<SettingRow>>,
    /// Row index and message of the last rejected input.
    error: Option<(usize, String)>,
    update_status: String,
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
    connect(&window);
    let mut state = State {
        host: host(),
        window,
        page_id: String::new(),
        targets: Vec::new(),
        rows,
        error: None,
        update_status: String::new(),
    };
    state.show_pages("");
    state.show_page(GENERAL);
    state.window.show()?;
    let weak = state.window.as_weak();
    OPEN.set(Some(state));
    let _ = weak.upgrade_in_event_loop(|window| {
        with_state(State::apply_theme);
        finish_window(&window);
    });
    Ok(())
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

/// The list of plugins is another one than before.
pub fn plugins_changed() {
    with_state(|state| {
        let search = state.window.get_search_text();
        state.show_pages(&search);
        let page = state.page_id.clone();
        state.show_page(&page);
    });
}

fn bring_to_front(window: &SettingsWindow) {
    #[cfg(target_os = "windows")]
    if let Ok(handle) = window.window().window_handle().window_handle() {
        platform::windows::window::bring_to_front(handle.as_raw());
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

fn connect(window: &SettingsWindow) {
    window.window().on_close_requested(|| {
        // Dropped later: the window is still running this callback.
        let _ = slint::invoke_from_event_loop(|| {
            if let Some(state) = OPEN.take() {
                state.host.hotkeys.set_paused(false);
            }
        });
        CloseRequestResponse::HideWindow
    });
    window.on_search_changed(|text| {
        with_state(|state| state.show_pages(&text));
    });
    window.on_page_chosen(|id| {
        with_state(|state| {
            state.window.invoke_release_focus();
            state.show_page(&id);
        });
    });
    window.on_page_moved(|delta| {
        with_state(|state| state.move_page(delta));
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
    window.on_page_toggled(|| {
        with_state(State::toggle_page);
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
    window.on_folder_requested(|row| {
        with_state(|state| state.pick_folder(index(row)));
    });
    // Focus moves while the state is borrowed, so this one must wait.
    window.on_recording(|active| {
        let _ = slint::invoke_from_event_loop(move || {
            with_state(|state| state.host.hotkeys.set_paused(active));
        });
    });
    window.on_key_pressed(|row, text| {
        let (held, character) = held_keys();
        let text = character.map_or(text, |character| character.to_string().into());
        if let Some(hotkey) = hotkeys::describe(&text, &held) {
            with_state(|state| state.record_hotkey(index(row), hotkey));
        }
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
fn held_keys() -> (Vec<&'static str>, Option<char>) {
    (Vec::new(), None)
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
        let manifest = core.manifest(&self.page_id)?;
        Some((manifest.clone(), core.settings_of(manifest)))
    }

    fn show_pages(&self, search: &str) {
        let search = search.trim().to_lowercase();
        let page = |id: &str, title: &str, icon: &str| SettingsPage {
            id: id.into(),
            title: title.into(),
            icon_name: icon.into(),
            group: SharedString::default(),
        };
        let core = self.host.core.borrow();
        let plugins = core
            .registry()
            .plugins()
            .iter()
            .map(|plugin| &plugin.manifest);
        let mut plugins: Vec<&PluginManifest> = plugins
            .filter(|manifest| manifest.id != SYSTEM && mentions(manifest, &search))
            .collect();
        let is_installed = |manifest: &PluginManifest| manifest.source != PluginSource::Builtin;
        plugins.sort_by_key(|manifest| (is_installed(manifest), &manifest.name));

        let own = [
            (
                page(GENERAL, "General", "settings"),
                "general open at login tray icon shortcut hotkey",
            ),
            (
                page(APPEARANCE, "Appearance", "color"),
                "appearance theme layout dark light mode colours design",
            ),
            (
                page(SPACE_KEYS, "Space Keys", "keyboard"),
                "space keys letters shortcuts keyboard navigation",
            ),
            (
                page(ABOUT, "About", "lumos"),
                "about version update data folder",
            ),
        ];
        let mut pages: Vec<SettingsPage> = own
            .into_iter()
            .filter(|(_, words)| words.contains(&search))
            .map(|(page, _)| page)
            .collect();
        let mut previous = None;
        for manifest in plugins {
            let mut page = page(&manifest.id, &manifest.name, manifest.icon_name(None));
            if previous != Some(is_installed(manifest)) {
                previous = Some(is_installed(manifest));
                page.group = if is_installed(manifest) {
                    "Installed".into()
                } else {
                    "Built-in".into()
                };
            }
            pages.push(page);
        }
        self.window.set_pages(ModelRc::new(VecModel::from(pages)));
    }

    fn show_page(&mut self, id: &str) {
        self.page_id = id.to_string();
        self.error = None;
        let plugin = self.plugin();
        let (title, description, icon) = match &plugin {
            Some((manifest, _)) => (
                manifest.name.clone(),
                manifest.description.clone().unwrap_or_default(),
                manifest.icon_name(None),
            ),
            None if id == ABOUT => (
                "Lumos".to_string(),
                "Command palette for Windows".to_string(),
                "lumos",
            ),
            None => Default::default(),
        };
        self.window
            .set_page_has_header(plugin.is_some() || id == ABOUT);
        self.window.set_page_id(id.into());
        self.window.set_page_title(title.into());
        self.window.set_page_description(description.into());
        self.window.set_page_icon(icon.into());
        self.window.set_page_has_switch(plugin.is_some());
        self.rows.set_vec(Vec::new());
        self.refresh();
    }

    fn move_page(&mut self, delta: i32) {
        let pages = self.window.get_pages();
        let current = pages
            .iter()
            .position(|page| page.id == self.page_id.as_str());
        let target = current.map_or(0, |current| current as i32 + delta);
        let page = usize::try_from(target)
            .ok()
            .and_then(|row| pages.row_data(row));
        if let Some(page) = page {
            self.show_page(&page.id);
        }
    }

    /// Updates rows in place, so that the control being used keeps its focus.
    fn refresh(&mut self) {
        let mut rows = match self.plugin() {
            Some((manifest, settings)) => {
                self.window.set_page_enabled(settings.is_enabled());
                self.plugin_rows(&manifest, &settings)
            }
            None if self.page_id == ABOUT => self.about_rows(),
            None if self.page_id == APPEARANCE => self.appearance_rows(),
            None if self.page_id == SPACE_KEYS => self.space_key_rows(),
            None => self.general_rows(),
        };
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
        if views.len() != self.rows.row_count() {
            self.rows.set_vec(views);
            return;
        }
        for (position, mut view) in views.into_iter().enumerate() {
            if let Some(shown) = self.rows.row_data(position) {
                keep_cards(&shown, &mut view);
            }
            if self.rows.row_data(position).as_ref() != Some(&view) {
                self.rows.set_row_data(position, view);
            }
        }
    }

    fn general_rows(&self) -> Vec<Row> {
        vec![
            Row::heading("Shortcut"),
            Row::new(
                Target::PaletteHotkey,
                SettingKind::Hotkey,
                "Open Lumos",
                "Works from anywhere. Click it, then press the new keys",
            )
            .value(shown_hotkey(&self.host.hotkeys.palette_hotkey())),
            Row::heading("Windows"),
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
            Row::heading("Space Keys"),
            Row::new(
                Target::UseSpaceKeys,
                SettingKind::Toggle,
                "Open Things With Space",
                "In the empty search box, press Space and then a letter",
            )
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
                ..ChoiceCard::default()
            }
        });
        let layout_cards = theme::LAYOUTS.iter().map(|(layout, _, title)| ChoiceCard {
            title: (*title).into(),
            is_chosen: *layout == look.layout,
            is_layout: true,
            layout: theme::layout_kind(*layout),
            ..ChoiceCard::default()
        });
        let cards = |target, cards: Vec<ChoiceCard>| {
            let mut row = Row::new(target, SettingKind::Cards, "", "");
            row.view.cards = ModelRc::new(VecModel::from(cards));
            row
        };
        let settings = self.host.settings.as_ref();
        let choice = |target, title, description, choices: [(&str, &str); 3], chosen: usize| {
            let mut row = Row::new(target, SettingKind::Choice, title, description);
            row.view.options = strings(&choices.map(|(_, name)| name.to_string()));
            row.view.option = chosen as i32;
            row.value(choices[chosen].1)
        };
        let mut own = Row::new(
            Target::OpenThemesFolder,
            SettingKind::Button,
            "Your Own Themes",
            "A theme is a small text file. The folder explains how to write one",
        )
        .value("Open Folder");
        own.view.error = problems.join("\n").into();
        vec![
            Row::heading("Theme"),
            cards(Target::Themes, theme_cards.collect()),
            Row::heading("Layout"),
            cards(Target::Layouts, layout_cards.collect()),
            Row::heading("More"),
            choice(
                Target::Mode,
                "Light or Dark",
                "",
                theme::MODES,
                theme::mode(settings),
            ),
            choice(
                Target::Motion,
                "Animations",
                "Windows turns them off with Animation Effects in its Accessibility settings",
                theme::MOTIONS,
                theme::motion(settings),
            ),
            own,
        ]
    }

    fn choose_card(&mut self, row: usize, card: usize) {
        let settings = self.host.settings.as_ref();
        match self.target(row) {
            Target::Themes => {
                let (themes, _) = Theme::all(&theme::folder());
                if let Some(theme) = themes.get(card) {
                    theme::choose_theme(settings, &theme.name);
                }
            }
            Target::Layouts => {
                if let Some((_, id, _)) = theme::LAYOUTS.get(card) {
                    theme::choose_layout(settings, id);
                }
            }
            _ => return,
        }
        self.apply_theme();
    }

    fn about_rows(&self) -> Vec<Row> {
        vec![
            Row::new(
                Target::CheckForUpdates,
                SettingKind::Button,
                concat!("Version ", env!("CARGO_PKG_VERSION")),
                &self.update_status,
            )
            .value("Check for Updates"),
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
        rows.extend(fields.map(|field| self.field_row(field, settings)));

        let commands: Vec<&CommandManifest> = manifest
            .commands
            .iter()
            .filter(|c| is_configurable(c))
            .collect();
        if !commands.is_empty() {
            rows.push(Row::heading("Commands"));
        }
        for command in commands {
            let mut row = Row::new(
                Target::Command(command.id.clone()),
                SettingKind::Command,
                &command.title,
                command.description.as_deref().unwrap_or_default(),
            )
            .value(shown_hotkey(&settings.hotkey(&command.id)))
            .checked(settings.is_command_enabled(&command.id));
            row.view.alias = settings.alias(&command.id).into();
            row.view.has_hotkey = matches!(
                command.mode,
                CommandMode::ListView | CommandMode::GridView | CommandMode::FormView
            );
            rows.push(row);
        }

        let core = self.host.core.borrow();
        let made = core.user_commands(&manifest.id);
        if !made.is_empty() {
            rows.push(Row::heading(&format!("Your {}", manifest.name)));
        }
        for command in made {
            let mut row = Row::new(
                Target::Command(command.id.clone()),
                SettingKind::Command,
                &command.title,
                &command.action,
            )
            .value(shown_hotkey(&settings.hotkey(&command.id)))
            .checked(settings.is_command_enabled(&command.id));
            row.view.alias = settings.alias(&command.id).into();
            row.view.has_hotkey = true;
            rows.push(row);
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

    fn field_row(&self, field: &SettingsField, settings: &PluginSettings) -> Row {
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
                row.view.entries = strings(&self.entries(field, settings));
                row.view.picks_folders = field.field_type == SettingsFieldType::PathList;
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
    fn entries(&self, field: &SettingsField, settings: &PluginSettings) -> Vec<String> {
        let entries = settings.list(&field.key);
        if self.page_id != FILE_SEARCH || field.key != FOLDERS {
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
        if self.page_id == FILE_SEARCH {
            (self.host.refresh_files)();
        }
        self.host.hotkeys.reload();
        self.refresh();
    }

    fn toggle_page(&mut self) {
        if let Some((_, settings)) = self.plugin() {
            settings.set_enabled(!settings.is_enabled());
            self.plugin_changed();
        }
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
        match self.target(row) {
            Target::Mode => theme::choose_mode(settings, option),
            Target::Motion => theme::choose_motion(settings, option),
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
            Target::Command(id) => settings.set_alias(&id, text),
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
    }

    fn change_entries(&mut self, row: usize, change: impl FnOnce(&mut Vec<String>)) {
        if let Target::Field(field) = self.target(row)
            && let Some((_, settings)) = self.plugin()
        {
            let mut entries = self.entries(&field, &settings);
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
        let page_id = self.page_id.clone();
        std::thread::spawn(move || {
            let Some(folder) = platform.pick_folder("Choose a folder to search") else {
                return;
            };
            let _ = slint::invoke_from_event_loop(move || {
                with_state(|state| {
                    if state.page_id == page_id {
                        state.add_entry(row, &folder.to_string_lossy());
                    }
                });
            });
        });
    }

    fn record_hotkey(&mut self, row: usize, hotkey: Result<String, String>) {
        let owner = match self.target(row) {
            Target::Command(id) => Some(format!("{}/{id}", self.page_id)),
            _ => None,
        };
        let hotkey = hotkey.and_then(|hotkey| {
            let available = self.host.hotkeys.check_available(&hotkey, owner.as_deref());
            available.map(|()| hotkey)
        });
        match hotkey {
            Ok(hotkey) => self.store_hotkey(row, Some(&hotkey)),
            Err(message) => self.fail(row, message),
        }
    }

    /// `None` removes a command's shortcut and restores the default one for Lumos.
    fn store_hotkey(&mut self, row: usize, hotkey: Option<&str>) {
        match self.target(row) {
            Target::PaletteHotkey => self.host.hotkeys.set_palette_hotkey(hotkey),
            Target::Command(id) => {
                if let Some((_, settings)) = self.plugin() {
                    settings.set_hotkey(&id, hotkey.unwrap_or_default());
                }
            }
            _ => return,
        }
        self.error = None;
        self.host.hotkeys.set_paused(false);
        self.host.hotkeys.reload();
        self.window.invoke_release_focus();
        self.refresh();
    }

    fn press(&mut self, row: usize) {
        match self.target(row) {
            Target::CheckForUpdates => {
                self.update_status = "Checking...".to_string();
                self.refresh();
                crate::check_for_updates(|status| {
                    with_state(|state| {
                        state.update_status = status;
                        if state.page_id == ABOUT {
                            state.refresh();
                        }
                    });
                });
            }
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
            _ => {}
        }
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
            let number: f64 = text.parse().map_err(|_| "Enter a number".to_string())?;
            Ok(json!(number))
        }
        _ => Ok(json!(text)),
    }
}

/// Root search is the plugin's own switch; everything else can be tuned.
fn is_configurable(command: &CommandManifest) -> bool {
    matches!(
        command.mode,
        CommandMode::ListView
            | CommandMode::GridView
            | CommandMode::FormView
            | CommandMode::NoView
            | CommandMode::WebSearch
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

fn mentions(manifest: &PluginManifest, search: &str) -> bool {
    let fields = manifest.settings.iter().flat_map(|schema| &schema.fields);
    let labels = fields.map(|field| field.label.as_str());
    let commands = manifest
        .commands
        .iter()
        .map(|command| command.title.as_str());
    std::iter::once(manifest.name.as_str())
        .chain(labels)
        .chain(commands)
        .any(|text| text.to_lowercase().contains(search))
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
        assert_eq!(parse(&SettingsFieldType::String, " a "), Ok(json!("a")));
    }

    #[test]
    fn search_finds_plugins_by_their_settings_and_commands() {
        let clipboard = launcher::plugins::clipboard::manifest();
        for search in ["", "clip", "ignored", "history size"] {
            assert!(mentions(&clipboard, search), "{search}");
        }
        assert!(!mentions(&clipboard, "folders"));
    }
}

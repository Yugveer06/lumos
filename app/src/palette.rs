//! The root search and the pages opened from it: what they show, and what
//! happens to the selected item.

use crate::grid;
use crate::home_row;
#[cfg(target_os = "windows")]
use crate::messages;
use crate::page::{self, FormTarget};
use crate::place::{self, Group};
use crate::plugins;
use crate::progress;
use crate::skin;
use crate::{
    Action, CORE_STATE, Calculation, Detail, Drawing, Fact, HeroKind, ICON_CACHE, ICON_TX,
    IconRequest, LARGE_ICON_SIZE, LauncherWindow, Location, LumosTheme, MenuKind, RUNTIME_STATE,
    ResultItem, ResultSource, Results, SETTINGS, SMALL_ICON_SIZE, Skin, open_settings,
    rediscover_applications, settings_window, theme,
};
use api::{
    ActionTarget, AfterAction, Command, PageAction, PageFilter, PageStatus, Preview, Source,
    WidgetAction, WidgetDescriptor, WidgetLayout,
};
use launcher::{Activation, Chosen, CoreError, LauncherCore, ListView, SIGN_DELAY, Scope, about};
use platform::image::RgbaImage;
use platform::{Content, PlatformServices};
#[cfg(target_os = "windows")]
use raw_window_handle::HasWindowHandle;
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel,
};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "windows")]
use std::time::Duration;
use std::time::Instant;

const MAX_RESULTS: usize = 50;
const MAX_PAGE_ITEMS: usize = 200;
/// How long after another a click can still belong to it.
#[cfg(target_os = "windows")]
const CLICK_TIME: Duration = Duration::from_millis(500);
/// Id of the row that shows what a widget such as the calculator answers.
pub const ANSWER: &str = "answer";
/// Id of the action that shows everything about an item, and its key.
pub const DETAILS: &str = "item:details";
const DETAILS_KEY: &str = "Alt Enter";
/// Prefix of actions carried out by the page an item comes from.
const ON_PAGE: &str = "page:";
const SCOPES: [(&str, &str, Scope); 6] = [
    ("Everything", "search", Scope::All),
    ("Apps", "app", Scope::Apps),
    ("Commands", "command", Scope::Commands),
    ("Files", "file", Scope::Files),
    ("Links & Snippets", "link", Scope::Yours),
    ("Settings", "settings", Scope::Settings),
];

/// Where the screen to open on is stored.
pub const SCREEN: (&str, &str) = ("general", "screen");
/// Stored value and name; the first is the default.
pub const SCREENS: [(&str, &str); 3] = [
    ("pointer", "Screen with Mouse"),
    ("active-window", "Screen with Active App"),
    ("main", "Main Screen"),
];

#[cfg(target_os = "windows")]
fn chosen_screen() -> platform::windows::window::Screen {
    use platform::windows::window::Screen;
    let settings = SETTINGS.with_borrow(Clone::clone);
    let (section, key) = SCREEN;
    let chosen = settings.and_then(|settings| settings.value(section, key));
    match chosen.as_ref().and_then(|chosen| chosen.as_str()) {
        Some("active-window") => Screen::WithActiveWindow,
        Some("main") => Screen::Main,
        _ => Screen::WithPointer,
    }
}

pub struct OpenPage {
    pub view: ListView,
    pub parent_query: SharedString,
    pub filter: usize,
    pub form: Option<FormTarget>,
}

thread_local! {
    pub static OPEN_PAGES: RefCell<Vec<OpenPage>> = const { RefCell::new(Vec::new()) };
    static WIDGET: RefCell<Option<WidgetDescriptor>> = const { RefCell::new(None) };
    static SCOPE: Cell<usize> = const { Cell::new(0) };
    static SHOWN_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// When another window took the focus from a palette that had been open for a while.
    #[cfg(target_os = "windows")]
    static LEFT_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// What the open menu offers, before searching in it.
    static MENU: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
}

pub type Core = Rc<RefCell<LauncherCore>>;

/// What every callback works with.
#[derive(Clone)]
pub struct Palette {
    pub window: slint::Weak<LauncherWindow>,
    pub core: Core,
    pub platform: Arc<dyn PlatformServices>,
    pub is_visible: Arc<AtomicBool>,
}

pub fn setup_callbacks(window: &LauncherWindow, palette: &Palette) {
    let results = window.global::<Results>();
    let on = |action: fn(&Palette, &LauncherWindow)| {
        let palette = palette.clone();
        move || {
            if let Some(window) = palette.window.upgrade() {
                action(&palette, &window);
            }
        }
    };

    let on_query = palette.clone();
    window.on_query_changed(move |query| {
        if let Some(window) = on_query.window.upgrade() {
            update_results(&window, &on_query.core, &query);
        }
    });
    let on_activate = palette.clone();
    results.on_activate(move |index| {
        if let Some(window) = on_activate.window.upgrade() {
            on_activate.activate_row(&window, index);
        }
    });
    let on_action = palette.clone();
    results.on_run_action(move |id| {
        if let Some(window) = on_action.window.upgrade() {
            on_action.run_action(&window, &id);
        }
    });
    results.on_open_actions(on(Palette::open_actions_menu));
    results.on_neighbor(grid::neighbor);
    results.on_page(grid::page);
    window
        .global::<Skin>()
        .on_mixed(|from, to, amount| skin::mixed(&from, &to, amount));
    connect_glass(window, palette);
    window.on_dismissed(on(Palette::hide));
    place::connect(window, palette);
    window.on_open_lumos_menu(on(|_, window| place::open_lumos_menu(window)));
    window.on_selection_changed(on(Palette::follow_selection));
    window.on_escape_pressed(on(Palette::escape));
    window.on_leave_page(on(|palette, window| {
        if !leave_details(window) {
            leave_page(window, &palette.core);
        }
    }));
    window.on_open_settings(on(|palette, window| {
        palette.hide(window);
        open_settings(window);
    }));
    window.on_form_submitted(on(|palette, window| {
        page::submit_form(window, &palette.core);
    }));
    window.on_drag_window(on(|_, window| {
        #[cfg(target_os = "windows")]
        if let Ok(handle) = window.window().window_handle().window_handle() {
            let _ = platform::windows::window::begin_drag_move(handle.as_raw());
        }
        #[cfg(not(target_os = "windows"))]
        let _ = window;
    }));
    window.on_details_pressed(on(Palette::toggle_details));
    connect_filters(window, palette);
    let on_space = palette.clone();
    window.on_space_pressed(move || {
        let window = on_space.window.upgrade();
        window.is_some_and(|window| on_space.await_letter(&window))
    });
    let on_letter = palette.clone();
    window.on_letter_pressed(move |text| {
        let window = on_letter.window.upgrade();
        window.is_some_and(|window| on_letter.follow_letter(&window, &text))
    });
    let on_space_key = palette.clone();
    window.on_space_key_chosen(move |id| {
        if let Some(window) = on_space_key.window.upgrade() {
            on_space_key.open_space_key(&window, &id);
        }
    });
    let on_key = palette.clone();
    window.on_control_key(move |text, shift| {
        let window = on_key.window.upgrade();
        window.is_some_and(|window| on_key.run_shortcut(&window, &text, shift))
    });
    let weak = window.as_weak();
    window.on_home_row_pressed(move |text| {
        weak.upgrade()
            .is_some_and(|window| home_row::press(&window, &text, moved_place(&window)))
    });
    let weak = window.as_weak();
    window.on_menu_search_changed(move |text| {
        if let Some(window) = weak.upgrade() {
            show_menu_matches(&window, &text);
        }
    });
    let on_menu = palette.clone();
    window.on_menu_chosen(move |id| {
        if let Some(window) = on_menu.window.upgrade() {
            on_menu.choose_from_menu(&window, &id);
        }
    });
}

fn connect_glass(window: &LauncherWindow, palette: &Palette) {
    let platform = palette.platform.clone();
    window.on_content_changed(move |page, found| platform.show_glass_of(content(page, found)));
    let platform = palette.platform.clone();
    window.on_spare_changed(move |spare| platform.shrink_glass(spare));
}

/// What the home row moves in.
fn moved_place(window: &LauncherWindow) -> home_row::Place {
    if window.get_menu() != MenuKind::Closed {
        home_row::Place::List { can_leave: true }
    } else if page::is_form_open() {
        home_row::Place::Form
    } else if window.get_details_open() {
        home_row::Place::List { can_leave: true }
    } else if window.global::<Results>().get_is_grid() {
        home_row::Place::Tiles
    } else {
        home_row::Place::List {
            can_leave: current_page().is_some(),
        }
    }
}

/// Returns from the details of an item to its row. `false` if they are closed.
fn leave_details(window: &LauncherWindow) -> bool {
    let was_open = window.get_details_open();
    window.set_details_open(false);
    was_open
}

pub fn current_page() -> Option<ListView> {
    OPEN_PAGES.with_borrow(|pages| pages.last().map(|page| page.view.clone()))
}

fn current_filter() -> usize {
    OPEN_PAGES.with_borrow(|pages| pages.last().map_or_else(|| SCOPE.get(), |page| page.filter))
}

fn filters(core: &LauncherCore) -> Vec<PageFilter> {
    current_page().map_or_else(
        || {
            SCOPES
                .map(|(title, icon, _)| PageFilter::new(title, icon))
                .into()
        },
        |view| core.page_filters(&view),
    )
}

fn shown_filter((index, filter): (usize, &PageFilter)) -> Action {
    let icon = filter.icon.as_deref().unwrap_or_default();
    let (icon, glyph) = if icon.is_ascii() {
        (icon, "")
    } else {
        ("", icon)
    };
    Action {
        id: slint::format!("{index}"),
        title: filter.title.as_str().into(),
        icon_name: icon.into(),
        glyph: glyph.into(),
        ..Action::default()
    }
}

fn connect_filters(window: &LauncherWindow, palette: &Palette) {
    let on_open = palette.clone();
    window.on_open_filters(move || {
        if let Some(window) = on_open.window.upgrade() {
            open_filters(&window, &on_open.core);
        }
    });
    let on_choose = palette.clone();
    window.on_filter_chosen(move |index| {
        if let Some(window) = on_choose.window.upgrade() {
            choose_filter(&window, &on_choose.core, index as usize);
        }
    });
}

/// Leaves the list as it is while it says the same, as this follows every key.
fn show_filters(window: &LauncherWindow, filters: &[PageFilter]) {
    let skin = window.global::<Skin>();
    let shown = skin.get_filters();
    let is_same = shown.row_count() == filters.len()
        && shown
            .iter()
            .zip(filters)
            .all(|(shown, filter)| shown == filter.title.as_str());
    if !is_same {
        let titles = filters.iter().map(|filter| filter.title.as_str().into());
        skin.set_filters(ModelRc::new(VecModel::from(titles.collect::<Vec<_>>())));
    }
    skin.set_filter_index(current_filter() as i32);
}

fn open_filters(window: &LauncherWindow, core: &Core) {
    let mut filters: Vec<Action> = filters(&core.borrow())
        .iter()
        .enumerate()
        .map(shown_filter)
        .collect();
    let chosen = current_filter();
    if let Some(filter) = filters.get_mut(chosen) {
        filter.is_chosen = true;
    }
    open_menu(window, MenuKind::Filters, filters);
    window.set_menu_selected(chosen as i32);
}

fn choose_filter(window: &LauncherWindow, core: &Core, index: usize) {
    if let Some(view) = current_page() {
        core.borrow().remember_filter(&view, index);
    }
    OPEN_PAGES.with_borrow_mut(|pages| match pages.last_mut() {
        Some(page) => page.filter = index,
        None => SCOPE.set(index),
    });
    update_results(window, core, &window.get_search_text());
}

fn open_page(window: &LauncherWindow, core: &Core, view: ListView, text: &str) {
    window.set_page_title(view.title.as_str().into());
    core.borrow().page_opened(&view);
    let filter = core.borrow().first_filter(&view);
    OPEN_PAGES.with_borrow_mut(|pages| {
        pages.push(OpenPage {
            view,
            parent_query: window.get_search_text(),
            filter,
            form: None,
        });
    });
    search_for(window, core, text);
}

/// Returns to the previous page and its query. `false` at the root.
pub fn leave_page(window: &LauncherWindow, core: &Core) -> bool {
    let Some(left) = OPEN_PAGES.with_borrow_mut(Vec::pop) else {
        return false;
    };
    let title = current_page().map(|view| view.title).unwrap_or_default();
    window.set_page_title(title.into());
    window.set_form_open(false);
    update_results(window, core, left.parent_query.as_str());
    window.set_search_text(left.parent_query);
    window.invoke_move_cursor_to_end();
    true
}

pub fn close_pages(window: &LauncherWindow) {
    OPEN_PAGES.take();
    SCOPE.set(0);
    window.set_page_title(SharedString::default());
    window.set_form_open(false);
}

/// Replaces the text of the search box, as if the user had typed it.
pub fn search_for(window: &LauncherWindow, core: &Core, text: &str) {
    window.set_search_text(text.into());
    update_results(window, core, text);
    window.invoke_move_cursor_to_end();
}

pub fn update_results(window: &LauncherWindow, core: &Core, query: &str) {
    progress::take_question();
    leave_details(window);
    if page::is_form_open() {
        place::refresh(window, &core.borrow());
        let results = window.global::<Results>();
        results.set_items(ModelRc::default());
        return;
    }
    let items = found(window, core, query);
    show_results(window, core, items, 0);
}

/// Searches, and shows what belongs to the search beside its results.
fn found(window: &LauncherWindow, core: &Core, query: &str) -> Vec<ResultItem> {
    let filter = current_filter();
    let (commands, filters) = {
        let core = core.borrow();
        if let Some(view) = current_page() {
            let max_items = if view.is_grid {
                usize::MAX
            } else {
                MAX_PAGE_ITEMS
            };
            let commands = core.query_view(&view, query, filter, max_items);
            WIDGET.set(None);
            (commands, filters(&core))
        } else {
            let (_, _, scope) = SCOPES[filter];
            let widget = (scope == Scope::All)
                .then(|| core.widget_sync(query))
                .flatten();
            let max_results = match scope {
                Scope::Commands | Scope::Settings => MAX_PAGE_ITEMS,
                _ => MAX_RESULTS,
            };
            let mut commands = core.query_in(scope, query, max_results);
            if let Some(answer) = widget.as_ref().and_then(answer) {
                commands.insert(0, answer);
                show_calculation(window, widget.as_ref());
                WIDGET.set(widget);
            } else {
                WIDGET.set(None);
            }
            (commands, filters(&core))
        }
    };
    show_filters(window, &filters);
    window.set_has_filters(!filters.is_empty());
    if let Some(chosen) = filters.get(filter) {
        window.set_filter(shown_filter((filter, chosen)));
    }

    if commands.is_empty() {
        show_empty(window, &core.borrow(), query);
    }

    let query = query.trim().to_lowercase();
    let page = current_page();
    let used = if page.is_none() && window.global::<Skin>().get_shows_use() {
        core.borrow().last_used(&commands)
    } else {
        Vec::new()
    };
    let mut used = used.into_iter();
    let items = commands.into_iter().map(|command| {
        let plugin = plugin_beside(&core.borrow(), &command);
        let mut item = result_item(command, page.as_ref(), plugin, &query);
        item.used = used.next().flatten().unwrap_or_default().into();
        progress::mark(core, &mut item);
        item
    });
    items.collect()
}

fn show_results(window: &LauncherWindow, core: &Core, mut items: Vec<ResultItem>, selected: usize) {
    let results = window.global::<Results>();
    let is_grid = is_grid_open();
    results.set_is_grid(is_grid);
    if is_grid {
        grid::lay_out(window, &items);
    } else {
        grid::clear(window);
        lay_out(window, &mut items);
    }
    results.set_moves(false);
    results.set_items(ModelRc::new(VecModel::from(items)));
    results.set_selected(selected as i32);
    // Slint reports no change if it is the same row number as before.
    refresh_selected(window, core);
}

/// Searches again. The same result stays selected, or its place if it is gone.
/// `is_new` is for results that were awaited: the first row, which nobody
/// chose, then only said that a search is on.
pub fn update_in_place(window: &LauncherWindow, core: &Core, is_new: bool) {
    if page::is_form_open() {
        return;
    }
    let results = window.global::<Results>();
    let before = usize::try_from(results.get_selected()).unwrap_or(0);
    let about = selected_item(window).map(|item| item.about);
    let found = found(window, core, &window.get_search_text());
    if patch_results(window, &found) {
        refresh_selected(window, core);
        return;
    }
    let same = about.and_then(|about| {
        let rows = found.iter().map(|item| item.about.as_str());
        row_of(rows, &about, before)
    });
    let has_actions_open = window.get_menu() == MenuKind::Actions;
    let is_unchosen = is_new && before == 0 && !window.get_details_open() && !has_actions_open;
    if same.is_none() {
        // They would be about another item now.
        leave_details(window);
        if has_actions_open {
            window.set_menu(MenuKind::Closed);
        }
    }
    let selected = if is_unchosen {
        0
    } else {
        same.unwrap_or_else(|| before.min(found.len().saturating_sub(1)))
    };
    show_results(window, core, found, selected);
}

/// Where an item is now that was at `before`. Ids change with every search, and
/// two items that say the same are told apart only by their place.
fn row_of<'a>(
    rows: impl Iterator<Item = &'a str> + Clone,
    about: &str,
    before: usize,
) -> Option<usize> {
    let is_there = rows.clone().nth(before) == Some(about);
    if is_there {
        return Some(before);
    }
    rows.into_iter().position(|row| row == about)
}

/// Changes only what is different, if the results are still the same ones. A
/// new list would scroll back to the selected row.
fn patch_results(window: &LauncherWindow, found: &[ResultItem]) -> bool {
    let results = window.global::<Results>();
    let shown = results.get_items();
    let is_same = shown.row_count() == found.len()
        && shown.iter().zip(found).all(|(old, new)| old.id == new.id);
    if !is_same {
        return false;
    }
    let mut found = found.to_vec();
    if !is_grid_open() {
        lay_out(window, &mut found);
    }
    for (row, item) in found.into_iter().enumerate() {
        if shown.row_data(row).as_ref() != Some(&item) {
            shown.set_row_data(row, item);
        }
    }
    true
}

fn content(is_page: bool, has_results: bool) -> Content {
    match (is_page, has_results) {
        (true, _) => Content::Page,
        (false, true) => Content::Results,
        (false, false) => Content::Nothing,
    }
}

fn is_grid_open() -> bool {
    current_page().is_some_and(|view| view.is_grid)
}

const CREATE_QUICKLINK: &str = "lumos.quicklinks/create";

/// What Enter does when there are no results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmptyAction {
    AddFallback,
    TurnOnFallback,
    SearchEverything,
    CreateQuicklink,
    ClearSearch,
    TryAgain,
}

impl EmptyAction {
    fn title(self) -> &'static str {
        match self {
            Self::AddFallback => "Add a Fallback Command",
            Self::TurnOnFallback => "Turn On a Fallback Command",
            Self::SearchEverything => "Search Everything",
            Self::CreateQuicklink => "Create Quicklink",
            Self::ClearSearch => "Clear the Search",
            Self::TryAgain => "Try Again",
        }
    }
}

#[derive(Debug, Default)]
struct Empty {
    title: String,
    hint: String,
    action: Option<EmptyAction>,
}

/// What to say when a page has nothing to show, or without one, the search in
/// the part of Lumos with this name.
fn empty(
    status: Option<PageStatus>,
    (name, scope): (&str, Scope),
    query: &str,
    can_create: bool,
    has_fallbacks: bool,
) -> Empty {
    let words = shortened(query.trim());
    let say = |title: String, action| Empty {
        title,
        action,
        ..Empty::default()
    };
    match (status, words.is_empty()) {
        (Some(PageStatus::Failed(reason)), _) => Empty {
            title: "This plugin has a problem".to_string(),
            hint: reason,
            action: Some(EmptyAction::TryAgain),
        },
        (Some(PageStatus::Loading), _) => say("Searching…".to_string(), None),
        (Some(PageStatus::Ready), false) => {
            let title = format!("Nothing matches “{words}”");
            say(title, Some(EmptyAction::ClearSearch))
        }
        (None, false) if scope == Scope::All => {
            let title = format!("Nothing matches “{words}”");
            let action = if has_fallbacks {
                EmptyAction::TurnOnFallback
            } else {
                EmptyAction::AddFallback
            };
            say(title, Some(action))
        }
        (None, false) => {
            let title = format!("No {} match “{words}”", name.to_lowercase());
            say(title, Some(EmptyAction::SearchEverything))
        }
        (status, true) => {
            let is_yours = status.is_none() && scope == Scope::Yours;
            let action = (is_yours && can_create).then_some(EmptyAction::CreateQuicklink);
            say("Nothing here yet".to_string(), action)
        }
    }
}

fn shortened(words: &str) -> String {
    const MAX_CHARS: usize = 30;
    if words.chars().count() <= MAX_CHARS {
        return words.to_string();
    }
    let start: String = words.chars().take(MAX_CHARS - 1).collect();
    format!("{}…", start.trim_end())
}

fn empty_now(core: &LauncherCore, query: &str) -> Empty {
    let (name, _, scope) = SCOPES[SCOPE.get()];
    let status = current_page().map(|view| core.page_status(&view));
    let can_create = core.root_command(CREATE_QUICKLINK).is_some();
    empty(
        status,
        (name, scope),
        query,
        can_create,
        !core.fallbacks().is_empty(),
    )
}

fn show_empty(window: &LauncherWindow, core: &LauncherCore, query: &str) {
    let results = window.global::<Results>();
    let empty = empty_now(core, query);
    let page = current_page();
    let icon = page.as_ref().and_then(|view| {
        let plugin = core.manifest(view.plugin_id())?;
        Some(plugin.icon_name(Some(view.command_id())))
    });
    results.set_empty_title(empty.title.into());
    results.set_empty_hint(empty.hint.into());
    results.set_empty_icon(icon.unwrap_or(SCOPES[SCOPE.get()].1).into());
    let action = empty.action.map(EmptyAction::title).unwrap_or_default();
    results.set_empty_action(action.into());
}

fn result_item(
    command: Command,
    page: Option<&ListView>,
    plugin: Option<String>,
    query: &str,
) -> ResultItem {
    let (before, matching, after) = split_at_match(&command.title, query);
    let (icon, has_icon) = small_icon(&command);
    let folder = if page.is_none() {
        plugin.unwrap_or_else(|| folder_of(&command))
    } else {
        folder_of(&command)
    };
    ResultItem {
        about: about(page, &command).into(),
        id: command.id.into(),
        before: before.into(),
        matching: matching.into(),
        after: after.into(),
        title: command.title.as_str().into(),
        folder: folder.into(),
        subtitle: command.subtitle.into(),
        source: shown_source(command.source),
        kind: command.kind.into(),
        icon_key: command.action.into(),
        icon,
        has_icon,
        icon_name: command.icon.unwrap_or_default().into(),
        section: command.section.unwrap_or_default().into(),
        top: 0.0,
        ..ResultItem::default()
    }
}

macro_rules! same_sources {
    ($($name:ident)*) => {
        fn shown_source(source: Source) -> ResultSource {
            match source { $(Source::$name => ResultSource::$name,)* }
        }

        fn source_of(shown: ResultSource) -> Source {
            match shown { $(ResultSource::$name => Source::$name,)* }
        }
    };
}
same_sources!(
    App SystemTool File Window Command WindowsSetting Quicklink Snippet Answer Update Emoji Symbol
    PluginItem
);

/// For results that say nothing else about themselves.
/// The name of the plugin that a command is from, unless it says the same.
fn plugin_beside(core: &LauncherCore, command: &Command) -> Option<String> {
    if command.source != Source::Command || !command.subtitle.is_empty() {
        return None;
    }
    let plugin = core.manifest(core.plugin_of(&command.id)?)?;
    (plugin.name != command.title).then(|| plugin.name.clone())
}

fn folder_of(command: &Command) -> String {
    if !command.subtitle.is_empty() {
        return String::new();
    }
    if command.action.starts_with("shell:") {
        return String::new();
    }
    let folder = Path::new(&command.action).parent();
    folder.map_or_else(String::new, |folder| folder.to_string_lossy().into_owned())
}

/// `title` around the first place where it contains `query`, in lower case.
/// Spaces make no difference.
pub fn split_at_match<'a>(title: &'a str, query: &str) -> (&'a str, &'a str, &'a str) {
    let found = title.char_indices().find_map(|(start, first)| {
        let length = matching_length(&title[start..], query).filter(|_| !first.is_whitespace())?;
        Some((start, start + length))
    });
    match found {
        Some((start, end)) if start < end => (&title[..start], &title[start..end], &title[end..]),
        _ => (title, "", ""),
    }
}

/// How many bytes at the start of `text` are the letters of `query`.
fn matching_length(text: &str, query: &str) -> Option<usize> {
    let mut wanted = query
        .chars()
        .filter(|letter| !letter.is_whitespace())
        .peekable();
    for (position, letter) in text.char_indices() {
        if wanted.peek().is_none() {
            return Some(position);
        }
        let is_wanted = letter.is_whitespace()
            || letter
                .to_lowercase()
                .all(|letter| wanted.next() == Some(letter));
        if !is_wanted {
            return None;
        }
    }
    wanted.peek().is_none().then_some(text.len())
}

fn has_own_icon(command: &Command) -> bool {
    let extension = Path::new(&command.action).extension();
    let is_program = extension.is_some_and(|extension| {
        ["exe", "lnk", "ico"]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    });
    let is_app = matches!(command.icon.as_deref(), Some("app" | "window"));
    !command.action.is_empty() && (is_app || is_program)
}

fn small_icon(command: &Command) -> (Image, bool) {
    if !has_own_icon(command) {
        return (Image::default(), false);
    }
    let icon = icon(&command.action, SMALL_ICON_SIZE);
    let has_icon = icon.is_some();
    (icon.unwrap_or_default(), has_icon)
}

/// The icon of its own that an item has, if it was shown before.
#[cfg(target_os = "windows")]
pub fn known_icon(item: &Command) -> Option<Image> {
    let (icon, has_icon) = small_icon(item);
    has_icon.then_some(icon)
}

/// The icon if it was extracted before; otherwise it is requested.
fn icon(path: &str, size: i32) -> Option<Image> {
    let request = IconRequest {
        path: PathBuf::from(path),
        size,
    };
    ICON_CACHE.with_borrow_mut(|cache| {
        if let Some(known) = cache.get(&request) {
            return known.clone();
        }
        if size == LARGE_ICON_SIZE {
            // Only the selected item shows one, so there is no use for many.
            cache.retain(|other, _| other.size != LARGE_ICON_SIZE);
        }
        cache.insert(request.clone(), None);
        ICON_TX.with_borrow(|sender| {
            if let Some(sender) = sender {
                let _ = sender.send(request);
            }
        });
        None
    })
}

/// Shows an icon that was extracted in the background.
pub fn icon_arrived(window: &LauncherWindow, request: &IconRequest, image: &Image) {
    let results = window.global::<Results>();
    let items = results.get_items();
    if request.size == LARGE_ICON_SIZE {
        let selected = selected_item(window);
        if selected.is_some_and(|item| Path::new(item.icon_key.as_str()) == request.path) {
            let mut detail = results.get_detail();
            detail.image = image.clone();
            detail.has_image = true;
            results.set_detail(detail);
        }
        return;
    }
    for (row, mut item) in items.iter().enumerate() {
        if !item.has_icon && Path::new(item.icon_key.as_str()) == request.path {
            item.icon = image.clone();
            item.has_icon = true;
            items.set_row_data(row, item);
        }
    }
}

/// Section names arrive on every row; keep them on the first of each and work
/// out where rows start, since headings make their heights uneven.
pub fn lay_out(window: &LauncherWindow, items: &mut [ResultItem]) {
    let (tokens, skin) = (window.global::<LumosTheme>(), window.global::<Skin>());
    let (row_height, columns) = if skin.get_is_custom() {
        (skin.get_row_height(), skin.get_columns().max(1) as usize)
    } else {
        (tokens.get_row_height(), 1)
    };
    if skin.get_is_custom() && skin.get_places().row_count() > 0 {
        for item in items {
            item.section = SharedString::default();
        }
        window.global::<Results>().set_height(0.0);
        window.global::<Results>().set_calculation_room(0.0);
        return;
    }
    let has_calculation = skin.get_is_custom()
        && skin.get_lists_calculations()
        && items.first().is_some_and(|item| item.id == ANSWER);
    let calculation = if has_calculation {
        calculation_room(&skin)
    } else {
        0.0
    };
    let (_, rows) = items.split_at_mut(usize::from(has_calculation));
    let height = place_rows(rows, row_height, tokens.get_section_height(), columns);
    for row in rows {
        row.top += calculation;
    }
    let results = window.global::<Results>();
    results.set_calculation_room(calculation);
    results.set_height(calculation + height);
}

fn calculation_room(skin: &Skin<'_>) -> f32 {
    const GAP: f32 = 8.0;
    let actions = if skin.get_actions_in_result() {
        skin.get_actions().height + GAP
    } else {
        0.0
    };
    skin.get_calculation_height() + actions + GAP
}

/// Returns the height of all of them.
pub fn place_rows(
    items: &mut [ResultItem],
    row_height: f32,
    section_height: f32,
    columns: usize,
) -> f32 {
    let mut previous = SharedString::default();
    let mut top = 0.0;
    for (index, item) in items.iter_mut().enumerate() {
        item.top = top;
        // Between columns, there is no room for a heading.
        if item.section == previous || columns > 1 {
            item.section = SharedString::default();
        } else {
            previous = item.section.clone();
            top += section_height;
        }
        if (index + 1).is_multiple_of(columns) {
            top += row_height;
        }
    }
    if items.len().is_multiple_of(columns) {
        top
    } else {
        top + row_height
    }
}

pub fn selected_item(window: &LauncherWindow) -> Option<ResultItem> {
    let results = window.global::<Results>();
    let index = usize::try_from(results.get_selected()).ok()?;
    results.get_items().row_data(index)
}

/// Brings everything that depends on the selected item up to date.
pub fn refresh_selected(window: &LauncherWindow, core: &Core) {
    let results = window.global::<Results>();
    let selected = usize::try_from(results.get_selected()).unwrap_or(0);
    results.set_selected_row(grid::row_of(selected) as i32);
    place::refresh(window, &core.borrow());
    let Some(item) = selected_item(window) else {
        results.set_actions(ModelRc::default());
        results.set_message(SharedString::default());
        let location = window.global::<Location>();
        location.set_message(SharedString::default());
        location.set_detail(SharedString::default());
        return;
    };
    let core = core.borrow();
    let is_pending = results.get_detail().about == item.about
        && current_page().is_some_and(|view| core.page_status(&view) == PageStatus::Loading);
    // A plugin that searches again knows no details until it is done.
    if !is_pending {
        results.set_detail(detail(&core, &item));
    }
    let has_details = results.get_detail().has_more;
    if !allows_details(&core, &item) || shows_all_of(window, &item) {
        leave_details(window);
    }
    let part = {
        let jobs = core.jobs();
        let job = jobs.of(&item.about);
        let (message, is_failure) = progress::message(&item.about, job);
        let location = window.global::<Location>();
        location.set_message(progress::state(job, &message).into());
        location.set_detail(if is_grid_open() {
            item.title.clone()
        } else {
            SharedString::default()
        });
        results.set_message(message.into());
        results.set_is_failure(is_failure);
        job.map(progress::part)
    };

    let mut actions = actions(&core, &item);
    let is_asked = progress::is_asked(&item.about);
    let has_more = !is_asked
        && (current_page().is_none() && !place::command_groups(&core, &item.id).is_empty()
            || has_details);
    // Both answers to a question can be seen, whatever the theme leaves out.
    let most = if is_asked {
        2
    } else {
        skin::most_actions().min(2)
    };
    if actions.len() > most || has_more {
        actions.truncate(most);
        actions.push(action("more", "Actions", "Ctrl K"));
    }
    let actions: Vec<Action> = actions
        .iter()
        .map(|action| Action {
            is_running: action.id == progress::RUNNING,
            part: part.unwrap_or_default(),
            label: skin::label(action),
            ..shown_action(action)
        })
        .collect();
    results.set_actions(ModelRc::new(VecModel::from(actions)));
}

pub fn action(id: &str, title: &str, shortcut: &str) -> PageAction {
    PageAction {
        id: id.to_string(),
        title: title.to_string(),
        shortcut: shortcut.to_string(),
        ..PageAction::default()
    }
}

pub fn shown_action(action: &PageAction) -> Action {
    let keys: Vec<SharedString> = action
        .shortcut
        .split_whitespace()
        .map(SharedString::from)
        .collect();
    Action {
        id: action.id.as_str().into(),
        title: action.title.as_str().into(),
        short: skin::short(&action.shortcut).into(),
        keys: ModelRc::new(VecModel::from(keys)),
        ..Action::default()
    }
}

/// The page that knows an item, and its id there.
fn page_of(core: &LauncherCore, item: &ResultItem) -> Option<(ListView, String)> {
    if let Some(view) = current_page() {
        return Some((view, item.id.to_string()));
    }
    core.page_of_item(&item.id).or_else(|| {
        let (view, id) = core.page_of_user_command(&item.id)?;
        // The rest are words typed after the name.
        let key = id.split('/').next()?.to_string();
        Some((view, key))
    })
}

/// Whether the plugin of an item lets its details open as a page.
fn allows_details(core: &LauncherCore, item: &ResultItem) -> bool {
    page_of(core, item).is_none_or(|(view, _)| core.shows_details(&view))
}

/// An answer has no room for details inside of it, but tells everything anyway.
fn shows_all_of(window: &LauncherWindow, item: &ResultItem) -> bool {
    item.id == ANSWER && unfolds_details(window)
}

/// Whether details open inside of a result instead of as a page.
fn unfolds_details(window: &LauncherWindow) -> bool {
    window.global::<Skin>().get_details_height() > 0.0 && !is_grid_open()
}

fn detail(core: &LauncherCore, item: &ResultItem) -> Detail {
    let from_page = page_of(core, item).and_then(|(view, id)| core.view_detail(&view, &id));
    let usage = || {
        let is_root = current_page().is_none();
        let usage = is_root.then(|| core.usage_facts(&item.id));
        let usage = usage.unwrap_or_default().into_iter();
        usage.map(|used| fact(&used.label, used.value))
    };
    let (detail, facts, has_more) = if item.id == ANSWER {
        let facts = answer_facts();
        let has_more = facts.len() > 1;
        (answer_detail(item), facts, has_more)
    } else if let Some(known) = from_page {
        let mut facts: Vec<Fact> = known
            .metadata
            .iter()
            .map(|row| fact(&row.label, row.value.as_str()))
            .collect();
        facts.extend(usage());
        let has_more = known.preview != Preview::Icon || !facts.is_empty();
        (page_detail(known.preview, item, &facts), facts, has_more)
    } else {
        let mut facts = facts(core, item);
        facts.extend(usage());
        // The type stands in the row already.
        let has_more = facts.len() > usize::from(!item.kind.is_empty());
        (icon_detail(item), facts, has_more)
    };
    Detail {
        about: item.about.clone(),
        title: item.title.clone(),
        icon_name: item.icon_name.clone(),
        has_more: has_more && allows_details(core, item),
        facts: ModelRc::new(VecModel::from(facts)),
        ..detail
    }
}

fn icon_detail(item: &ResultItem) -> Detail {
    let large = item
        .has_icon
        .then(|| icon(&item.icon_key, LARGE_ICON_SIZE))
        .flatten();
    Detail {
        hero: HeroKind::Icon,
        has_image: item.has_icon,
        image: large.unwrap_or_else(|| item.icon.clone()),
        ..Detail::default()
    }
}

/// What is known about a result without a page.
fn facts(core: &LauncherCore, item: &ResultItem) -> Vec<Fact> {
    let mut facts: Vec<Fact> = Vec::new();
    if !item.kind.is_empty() {
        facts.push(fact("Type", item.kind.clone()));
    }
    let is_path = Path::new(item.icon_key.as_str()).is_absolute();
    if !item.subtitle.is_empty() {
        let label = match item.source {
            _ if core.waits_for_words(&item.id) => "Use",
            ResultSource::Quicklink => "Link",
            ResultSource::Snippet => "Text",
            ResultSource::Window => "App",
            ResultSource::Answer => "Calculation",
            ResultSource::Update => "Details",
            _ if is_of_job(item) => "Details",
            _ => "Where",
        };
        facts.push(fact(label, item.subtitle.clone()));
    } else if is_path {
        facts.push(fact("Where", item.icon_key.clone()));
    }
    facts
}

fn fact(label: &str, value: impl Into<SharedString>) -> Fact {
    Fact {
        label: label.into(),
        value: value.into(),
    }
}

fn answer_facts() -> Vec<Fact> {
    let label = WIDGET.with_borrow(|widget| match widget.as_ref().map(|w| &w.layout) {
        Some(WidgetLayout::SplitPanel { right_label, .. }) => right_label.clone(),
        _ => String::new(),
    });
    let mut facts = vec![fact("Type", "Calculation")];
    if !["", "Result"].contains(&label.as_str()) {
        facts.push(fact("Details", label));
    }
    facts
}

fn answer_detail(item: &ResultItem) -> Detail {
    Detail {
        hero: HeroKind::Answer,
        text: slint::format!("{} =", item.subtitle),
        ..Detail::default()
    }
}

fn page_detail(preview: Preview, item: &ResultItem, facts: &[Fact]) -> Detail {
    let is_told = facts.iter().any(|fact| fact.value == item.subtitle)
        || matches!(&preview, Preview::Text(text) if text.starts_with(item.subtitle.as_str()));
    let mut shown = Detail {
        subtitle: if is_told {
            SharedString::default()
        } else {
            item.subtitle.clone()
        },
        ..Detail::default()
    };
    match preview {
        Preview::Icon => shown.hero = HeroKind::Icon,
        Preview::Text(text) => {
            shown.hero = HeroKind::Text;
            shown.text = text.into();
        }
        Preview::Png(png) => {
            if let Some(image) = RgbaImage::from_png(&png) {
                shown.hero = HeroKind::Image;
                shown.has_image = true;
                shown.image = Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &image.pixels,
                    image.width,
                    image.height,
                ));
            }
        }
        Preview::Color(rgb) => {
            shown.hero = HeroKind::Color;
            shown.color = Color::from_argb_encoded(0xFF00_0000 | rgb);
        }
    }
    shown
}

fn show_calculation(window: &LauncherWindow, widget: Option<&WidgetDescriptor>) {
    if let Some(WidgetLayout::SplitPanel {
        left_value,
        right_value,
        right_label,
        ..
    }) = widget.map(|widget| &widget.layout)
    {
        window.global::<Results>().set_calculation(Calculation {
            expression: left_value.into(),
            answer: right_value.into(),
            about: if right_label == "Result" {
                SharedString::default()
            } else {
                right_label.into()
            },
        });
    }
}

/// The row for what a widget found out.
fn answer(widget: &WidgetDescriptor) -> Option<Command> {
    let WidgetLayout::SplitPanel {
        left_value,
        right_value,
        ..
    } = &widget.layout
    else {
        return None;
    };
    Some(Command {
        id: ANSWER.to_string(),
        title: right_value.clone(),
        subtitle: left_value.clone(),
        source: Source::Answer,
        kind: "Answer".to_string(),
        icon: Some("calculator".to_string()),
        ..Command::default()
    })
}

fn widget_actions() -> Vec<WidgetAction> {
    WIDGET.with_borrow(|widget| {
        let Some(widget) = widget else {
            return Vec::new();
        };
        let mut actions = vec![widget.primary_action.clone()];
        actions.extend(widget.actions.iter().cloned());
        actions
    })
}

/// A row that is only there because its action goes on or has just ended.
fn is_of_job(item: &ResultItem) -> bool {
    item.id.starts_with(launcher::JOB_ID)
}

/// Everything that can be done with an item now. Enter runs the first.
fn actions(core: &LauncherCore, item: &ResultItem) -> Vec<PageAction> {
    let usual = if is_of_job(item) {
        Vec::new()
    } else {
        usual_actions(core, item)
    };
    progress::offered(&item.about, usual, core.jobs().of(&item.about))
}

/// Everything that can be done with an item, as its menu shows it.
fn action_groups(core: &LauncherCore, item: &ResultItem) -> Vec<Group> {
    let mut groups = vec![Group::new(&item.title, actions(core, item))];
    if current_page().is_none() && !is_of_job(item) && !progress::is_asked(&item.about) {
        groups.extend(place::command_groups(core, &item.id));
    }
    groups
}

fn usual_actions(core: &LauncherCore, item: &ResultItem) -> Vec<PageAction> {
    if let Some(view) = current_page() {
        let actions = core.view_actions(&view, &item.id);
        if !actions.is_empty() {
            return actions;
        }
        let title = if item.source == ResultSource::Window {
            "Switch to Window"
        } else {
            "Open"
        };
        let mut actions = vec![action("open", title, "Enter")];
        actions.extend(path_actions(item));
        return actions;
    }
    if item.id == ANSWER {
        let widget = widget_actions();
        let shortcuts = widget.iter().enumerate().map(|(position, widget)| {
            let shortcut = match position {
                0 => "Enter",
                1 => "Ctrl Enter",
                _ => widget.shortcut.as_deref().unwrap_or_default(),
            };
            action(&widget.id, &widget.title, shortcut)
        });
        return shortcuts.collect();
    }
    if let Some((view, key)) = core.page_of_item(&item.id) {
        let offered = core.view_actions(&view, &key).into_iter();
        return offered
            .map(|offered| PageAction {
                id: format!("{ON_PAGE}{}", offered.id),
                ..offered
            })
            .collect();
    }
    if let Some((view, key)) = core.page_of_user_command(&item.id) {
        let offered = core.view_actions(&view, &key).into_iter().enumerate();
        // The first one also knows the words typed after the name.
        return offered
            .map(|(position, offered)| PageAction {
                id: if position == 0 {
                    "open".to_string()
                } else {
                    format!("{ON_PAGE}{}", offered.id)
                },
                ..offered
            })
            .collect();
    }
    let title = match item.source {
        ResultSource::SystemTool => "Run",
        ResultSource::Command if core.activation(&item.id) == Activation::Run => "Run",
        ResultSource::Update => "Restart to Update",
        _ => "Open",
    };
    let mut actions = vec![action("open", title, "Enter")];
    actions.extend(path_actions(item));
    actions
}

fn path_actions(item: &ResultItem) -> Vec<PageAction> {
    let is_path = Path::new(item.icon_key.as_str()).is_absolute();
    if !is_path || item.source == ResultSource::SystemTool {
        return Vec::new();
    }
    let copy = action("copy-path", "Copy Path", "Ctrl Shift C");
    if item.source == ResultSource::App {
        vec![
            action("run-as-administrator", "Run as Administrator", "Ctrl Enter"),
            action("show-in-folder", "Show in Folder", "Ctrl O"),
            copy,
        ]
    } else {
        vec![
            action("show-in-folder", "Show in Folder", "Ctrl Enter"),
            copy,
        ]
    }
}

/// Remembers which action of an item was chosen, for when it ends.
fn chosen(item: &ResultItem, plugin_id: &str, action: &PageAction) -> Chosen {
    Chosen {
        about: item.about.to_string(),
        item: Command {
            id: item.id.to_string(),
            title: item.title.to_string(),
            subtitle: item.subtitle.to_string(),
            source: source_of(item.source),
            kind: item.kind.to_string(),
            icon: Some(item.icon_name.to_string()),
            action: item.icon_key.to_string(),
            ..Command::default()
        },
        plugin_id: plugin_id.to_string(),
        action_id: action.id.clone(),
        action_title: action.title.clone(),
    }
}

impl Palette {
    /// The core stays on the thread of the event loop, so events from other
    /// threads bring only the rest.
    pub fn on_event_loop(
        window: &LauncherWindow,
        platform: Arc<dyn PlatformServices>,
        is_visible: Arc<AtomicBool>,
    ) -> Option<Self> {
        Some(Self {
            window: window.as_weak(),
            core: CORE_STATE.with_borrow(Clone::clone)?,
            platform,
            is_visible,
        })
    }

    fn follow_selection(&self, window: &LauncherWindow) {
        if selected_item(window).is_some_and(|item| !progress::is_asked(&item.about)) {
            progress::take_question();
        }
        refresh_selected(window, &self.core);
    }

    fn escape(&self, window: &LauncherWindow) {
        if progress::take_question().is_some() {
            refresh_selected(window, &self.core);
        } else if !leave_details(window) && !leave_page(window, &self.core) {
            self.hide(window);
        }
    }

    /// Opens or closes the page with everything about the selected item.
    fn toggle_details(&self, window: &LauncherWindow) {
        if leave_details(window) {
            return;
        }
        let Some(item) = selected_item(window) else {
            return;
        };
        window.set_details_open(self.offers_details(window, &item));
    }

    fn offers_details(&self, window: &LauncherWindow, item: &ResultItem) -> bool {
        !progress::is_asked(&item.about)
            && !shows_all_of(window, item)
            && detail(&self.core.borrow(), item).has_more
    }

    fn activate_row(&self, window: &LauncherWindow, row: i32) {
        let results = window.global::<Results>();
        if results.get_items().row_count() == 0 {
            self.run_empty_action(window);
        } else {
            results.invoke_select(row);
            self.run_nth_action(window, 0);
        }
    }

    fn run_empty_action(&self, window: &LauncherWindow) {
        if page::is_form_open() {
            return;
        }
        let empty = empty_now(&self.core.borrow(), &window.get_search_text());
        match empty.action {
            Some(EmptyAction::AddFallback | EmptyAction::TurnOnFallback) => {
                self.hide(window);
                open_settings(window);
                settings_window::show_fallbacks();
            }
            Some(EmptyAction::SearchEverything) => choose_filter(window, &self.core, 0),
            Some(EmptyAction::CreateQuicklink) => {
                self.activate(window, CREATE_QUICKLINK, "");
            }
            Some(EmptyAction::ClearSearch) => search_for(window, &self.core, ""),
            Some(EmptyAction::TryAgain) => {
                if let Some(view) = current_page() {
                    self.core.borrow().page_opened(&view);
                }
                update_results(window, &self.core, &window.get_search_text());
            }
            None => {}
        }
    }

    fn run_nth_action(&self, window: &LauncherWindow, index: usize) {
        let Some(item) = selected_item(window) else {
            return;
        };
        let actions = actions(&self.core.borrow(), &item);
        if let Some(action) = actions.get(index) {
            self.run_action(window, &action.id);
        }
    }

    fn run_action(&self, window: &LauncherWindow, id: &str) {
        let Some(item) = selected_item(window) else {
            return;
        };
        if id == "more" {
            self.open_actions_menu(window);
            return;
        }
        if id == DETAILS {
            self.toggle_details(window);
            return;
        }
        if self.answer_job(window, &item, id) || self.is_busy_with(&item.about, id) {
            return;
        }
        let offered = action_groups(&self.core.borrow(), &item).into_iter();
        let mut offered = offered.flat_map(|group| group.actions);
        let Some(mut action) = offered.find(|action| action.id == id) else {
            return;
        };
        if action.id == "open" && current_page().is_none() {
            action.confirm = self.core.borrow().confirmation(&item.id);
            if action.confirm.is_some() {
                action.title = item.title.to_string();
            }
        }
        if action.confirm.is_some() {
            progress::ask(&item.about, action);
            refresh_selected(window, &self.core);
            return;
        }
        self.run_now(window, &item, &action);
    }

    /// Whether `id` was about an action from before, which is dealt with then.
    fn answer_job(&self, window: &LauncherWindow, item: &ResultItem, id: &str) -> bool {
        match id {
            progress::RUNNING => {}
            progress::NEXT => {
                let core = self.core.borrow();
                let question = match core.jobs().of(&item.about) {
                    Some(job) if job.takes_presses(Instant::now()) => progress::next_question(job),
                    _ => return true,
                };
                drop(core);
                if let Some(question) = question {
                    progress::ask(&item.about, question);
                    refresh_selected(window, &self.core);
                } else {
                    self.run_next(window, &item.about);
                }
            }
            progress::CLEAR => {
                self.core.borrow().jobs().dismiss(&item.about);
                update_results(window, &self.core, &window.get_search_text());
            }
            progress::CANCEL => {
                progress::take_question();
                refresh_selected(window, &self.core);
            }
            progress::CONFIRM => {
                if let Some(action) = progress::take_question() {
                    if action.id == progress::NEXT {
                        let core = self.core.borrow();
                        let offered = core
                            .jobs()
                            .of(&item.about)
                            .and_then(progress::next_question);
                        drop(core);
                        // Another action can have ended since the question was asked.
                        if offered == Some(action) {
                            self.run_next(window, &item.about);
                        }
                    } else {
                        self.run_now(window, item, &action);
                    }
                    refresh_selected(window, &self.core);
                }
            }
            _ => return false,
        }
        true
    }

    fn run_next(&self, window: &LauncherWindow, about: &str) {
        let after = self.core.borrow().run_next(about, self.session());
        match after {
            Ok(after) => self.finish(window, &after),
            Err(e) => eprintln!("{} failed: {e}", progress::NEXT),
        }
        self.follow_jobs(window);
    }

    /// Whether the action runs already, or ended while the user pressed the key.
    fn is_busy_with(&self, about: &str, id: &str) -> bool {
        let core = self.core.borrow();
        let jobs = core.jobs();
        let id = id.strip_prefix(ON_PAGE).unwrap_or(id);
        jobs.of(about).is_some_and(|job| {
            let chosen = &job.chosen.action_id;
            chosen.strip_prefix(ON_PAGE).unwrap_or(chosen) == id
                && !job.takes_presses(Instant::now())
        })
    }

    pub fn session(&self) -> launcher::Session {
        progress::session(self.is_visible.load(Ordering::SeqCst))
    }

    /// Follows `run`, which began with `chosen`.
    fn begin(&self, window: &LauncherWindow, chosen: Chosen, run: u64) {
        let session = self.session();
        let now = Instant::now();
        self.core.borrow().jobs().begin(chosen, run, session, now);
        self.follow_jobs(window);
    }

    /// Says at the item why its action did nothing.
    fn fail(&self, window: &LauncherWindow, chosen: Chosen, reason: &str) {
        let (session, now) = (self.session(), Instant::now());
        let reason = reason.to_string();
        self.core.borrow().jobs().fail(chosen, reason, session, now);
        self.follow_jobs(window);
    }

    /// Shows how the running actions are doing, wherever the user can see it.
    fn follow_jobs(&self, window: &LauncherWindow) {
        self.refresh_jobs(window);
        // Quick ones show no sign, so this is when a new one would.
        let palette = self.clone();
        slint::Timer::single_shot(SIGN_DELAY, move || {
            if let Some(window) = palette.window.upgrade() {
                palette.refresh_jobs(&window);
            }
        });
    }

    fn refresh_jobs(&self, window: &LauncherWindow) {
        let is_visible = self.is_visible.load(Ordering::SeqCst);
        progress::refresh(window, &self.core, is_visible);
        #[cfg(target_os = "windows")]
        messages::refresh(self);
    }

    fn run_now(&self, window: &LauncherWindow, item: &ResultItem, action: &PageAction) {
        let id = action.id.as_str();
        if place::run(self, window, id, Some(&item.id)) {
            return;
        }
        if let Some(view) = current_page() {
            let has_own_actions = !self.core.borrow().view_actions(&view, &item.id).is_empty();
            if has_own_actions {
                self.run_page_action(window, &view, &item.id, item, action);
                return;
            }
        } else if item.id == ANSWER {
            self.run_widget_action(window, item, action);
            return;
        } else if id.starts_with(ON_PAGE) {
            let core = self.core.borrow();
            let page = core
                .page_of_item(&item.id)
                .or_else(|| core.page_of_user_command(&item.id));
            drop(core);
            if let Some((view, key)) = page {
                self.run_page_action(window, &view, &key, item, action);
            }
            return;
        }
        let path = Path::new(item.icon_key.as_str());
        let done = match id {
            "open" => {
                self.activate(window, &item.id, &item.title);
                return;
            }
            "run-as-administrator" => {
                let target = platform::launch_target(&item.id, &item.icon_key);
                self.platform.launch_as_administrator(target)
            }
            "show-in-folder" => self.platform.reveal_in_file_manager(path),
            "copy-path" => self.platform.set_clipboard_text(&item.icon_key),
            _ => return,
        };
        match done {
            Ok(()) => self.hide(window),
            Err(e) => {
                eprintln!("{id} failed: {e}");
                self.fail(window, chosen(item, "", action), "It was not started");
            }
        }
    }

    fn run_widget_action(&self, window: &LauncherWindow, item: &ResultItem, run: &PageAction) {
        let mut actions = widget_actions().into_iter();
        let Some(action) = actions.find(|action| action.id == run.id) else {
            return;
        };
        let done = match &action.target {
            ActionTarget::CopyToClipboard(text) => self
                .platform
                .set_clipboard_text(text)
                .map_err(|e| e.to_string()),
            ActionTarget::OpenUrl(url) => self
                .platform
                .launch_path(Path::new(url))
                .map_err(|e| e.to_string()),
            ActionTarget::RunCommand(id) => {
                let ran = self.core.borrow().execute_item(id);
                ran.map(drop).map_err(|e| e.to_string())
            }
            other => Err(format!("unsupported action {other:?}")),
        };
        if let Err(e) = done {
            self.fail(window, chosen(item, "", run), &e);
            return;
        }
        let core = self.core.borrow();
        core.widget_action_ran(&window.get_search_text(), &action);
        self.hide(window);
    }

    /// `key` is the id that `item` has on the page.
    fn run_page_action(
        &self,
        window: &LauncherWindow,
        view: &ListView,
        key: &str,
        item: &ResultItem,
        action: &PageAction,
    ) {
        let id = action.id.strip_prefix(ON_PAGE).unwrap_or(&action.id);
        let outcome = self.core.borrow().run_view_action(view, key, id);
        match outcome {
            Ok(AfterAction::Reload) => {
                update_in_place(window, &self.core, false);
                page::user_commands_changed();
            }
            Ok(AfterAction::Edit) => {
                page::open_form(window, &self.core, view.clone(), Some(key.to_string()));
            }
            Ok(AfterAction::Create) => page::open_form(window, &self.core, view.clone(), None),
            Ok(AfterAction::Search(text)) => {
                close_pages(window);
                search_for(window, &self.core, &text);
            }
            Ok(AfterAction::Wait(run)) => {
                self.begin(window, chosen(item, view.plugin_id(), action), run);
            }
            Ok(after) => self.finish(window, &after),
            Err(e) => {
                let chosen = chosen(item, view.plugin_id(), action);
                self.fail(window, chosen, &e.to_string());
            }
        }
    }

    /// Opens what an item stands for, or runs it and closes the palette.
    pub fn activate(&self, window: &LauncherWindow, id: &str, title: &str) {
        let page = current_page();
        if page.is_none() && self.run_host_command(window, id) {
            self.core.borrow().record_use(id);
            return;
        }
        let activation = match page {
            Some(_) => Activation::Run,
            None => self.core.borrow().activation(id),
        };
        if activation != Activation::Run {
            self.core.borrow().record_use(id);
        }
        let result = match activation {
            Activation::Page(view) => return open_page(window, &self.core, view, ""),
            Activation::PageWith(view, words) => {
                return open_page(window, &self.core, view, &words);
            }
            Activation::Form(view) => return page::open_form(window, &self.core, view, None),
            Activation::Complete(text) => return search_for(window, &self.core, &text),
            Activation::Run => match page {
                Some(view) => {
                    let ran = self.core.borrow().execute_view_item(&view, id);
                    ran.map(|()| AfterAction::Close)
                }
                None => self.core.borrow().run_item(id),
            },
        };
        let item = selected_item(window).filter(|item| item.id == id);
        let chosen = match item {
            Some(item) => {
                let plugin = self.core.borrow().plugin_of(id).map(String::from);
                chosen(
                    &item,
                    &plugin.unwrap_or_default(),
                    &action("open", title, ""),
                )
            }
            None => self.chosen_by_id(id, title),
        };
        self.after_run(window, chosen, result);
    }

    /// Runs a command without a page that was not chosen from the results.
    pub fn run_by_id(&self, window: &LauncherWindow, id: &str) {
        if self.run_host_command(window, id) || self.ask_first(window, id) {
            return;
        }
        let ran = self.core.borrow().run_item(id);
        let has_failed = ran.is_err();
        self.after_run(window, self.chosen_by_id(id, "This command"), ran);
        if has_failed {
            self.show(window);
        }
    }

    /// For a command that was not chosen from the results.
    fn chosen_by_id(&self, id: &str, title: &str) -> Chosen {
        let core = self.core.borrow();
        let item = core.root_command(id).unwrap_or_else(|| Command {
            id: id.to_string(),
            title: title.to_string(),
            ..Command::default()
        });
        Chosen {
            about: about(None, &item),
            plugin_id: core.plugin_of(id).unwrap_or_default().to_string(),
            action_id: "open".to_string(),
            action_title: "Running".to_string(),
            item,
        }
    }

    pub fn after_run(
        &self,
        window: &LauncherWindow,
        chosen: Chosen,
        result: Result<AfterAction, CoreError>,
    ) {
        // It can have changed a setting, as a pause does.
        settings_window::refresh();
        match result {
            Ok(AfterAction::Wait(run)) => self.begin(window, chosen, run),
            Ok(AfterAction::Say(outcome)) => {
                self.hide(window);
                let (session, now) = (self.session(), Instant::now());
                self.core
                    .borrow()
                    .jobs()
                    .tell(chosen, outcome, session, now);
                self.refresh_jobs(window);
            }
            Ok(after) => self.finish(window, &after),
            Err(e) => {
                eprintln!("{} was not opened: {e}", chosen.item.title);
                let reason = if chosen.item.source == Source::Command {
                    e.to_string()
                } else {
                    "It could not be opened. It may have been moved or deleted".to_string()
                };
                self.fail(window, chosen, &reason);
            }
        }
    }

    /// Commands that concern the application itself rather than a plugin.
    pub fn run_host_command(&self, window: &LauncherWindow, id: &str) -> bool {
        match id {
            "lumos.system/settings" => {
                self.hide(window);
                open_settings(window);
            }
            "lumos.system/quit" => {
                self.hide(window);
                let _ = slint::quit_event_loop();
            }
            "lumos.applications/reindex-applications" => {
                self.hide(window);
                if let Some(runtime) = RUNTIME_STATE.with_borrow(Clone::clone) {
                    rediscover_applications(&runtime, window);
                }
            }
            _ => return false,
        }
        true
    }

    /// Closes the palette, then pastes if that is what was asked for.
    pub fn finish(&self, window: &LauncherWindow, after: &AfterAction) {
        if matches!(after, AfterAction::Stay | AfterAction::Wait(_)) {
            return;
        }
        if self.is_visible.load(Ordering::SeqCst) {
            self.hide(window);
        }
        match after {
            AfterAction::Paste => self.platform.paste_into_active_app(),
            AfterAction::PasteText(text) => self.platform.paste_text(text),
            _ => {}
        }
    }

    /// A plugin found something, or an action of it has ended.
    pub fn show_news(&self, window: &LauncherWindow) {
        let left_to_do = self.core.borrow().follow_jobs(self.session());
        for after in left_to_do {
            self.finish(window, &after);
        }
        let lists_jobs = window.get_search_text().is_empty();
        let is_awaited =
            lists_jobs || current_page().is_some() || self.core.borrow().is_searching_pages();
        if is_awaited && !page::is_form_open() {
            update_in_place(window, &self.core, true);
        }
        self.refresh_jobs(window);
    }

    /// Runs what this combination stands for, if anything.
    fn run_shortcut(&self, window: &LauncherWindow, text: &str, shift: bool) -> bool {
        let results = window.global::<Results>();
        let digit = if shift { None } else { held_digit(text) };
        if let Some(number @ 1..=9) = digit {
            // The rows with these numbers cannot be seen behind the details.
            let are_hidden = window.get_details_open() && !unfolds_details(window);
            if !are_hidden && number as usize <= results.get_items().row_count() {
                results.invoke_activate(number - 1);
            }
            return true;
        }
        let Some(item) = selected_item(window) else {
            return false;
        };
        let key = match text {
            "\n" => "Enter".to_string(),
            _ => text.to_uppercase(),
        };
        let shortcut = format!("Ctrl {}{key}", if shift { "Shift " } else { "" });
        let groups = action_groups(&self.core.borrow(), &item).into_iter();
        let mut actions = groups.flat_map(|group| group.actions);
        let Some(action) = actions.find(|action| action.shortcut == shortcut) else {
            return false;
        };
        self.run_action(window, &action.id);
        true
    }

    fn open_actions_menu(&self, window: &LauncherWindow) {
        if let Some(item) = selected_item(window) {
            let mut groups = action_groups(&self.core.borrow(), &item);
            if self.offers_details(window, &item) {
                let title = if window.get_details_open() {
                    "Hide Details"
                } else {
                    "Show Details"
                };
                groups[0].actions.push(action(DETAILS, title, DETAILS_KEY));
            }
            open_menu(window, MenuKind::Actions, place::shown_groups(groups));
        }
    }

    fn choose_from_menu(&self, window: &LauncherWindow, id: &str) {
        let menu = window.get_menu();
        window.set_menu(MenuKind::Closed);
        if menu == MenuKind::Actions {
            self.run_action(window, id);
            return;
        }
        if menu == MenuKind::Filters {
            choose_filter(window, &self.core, id.parse().unwrap_or(0));
            return;
        }
        if !place::run(self, window, id, None) && !self.run_host_command(window, id) {
            let command = self.core.borrow().root_command(id);
            if let Some(command) = command {
                close_pages(window);
                search_for(window, &self.core, "");
                if !self.ask_first(window, id) {
                    self.activate(window, id, &command.title);
                }
            }
        }
    }

    /// Space in the empty search box: a letter may follow.
    fn await_letter(&self, window: &LauncherWindow) -> bool {
        let core = self.core.borrow();
        if current_page().is_some() || !core.uses_space_keys() {
            return false;
        }
        let mut keys = core.space_keys();
        keys.retain(|key| !key.letter.is_empty());
        if keys.is_empty() {
            return false;
        }
        keys.sort_by(|a, b| a.letter.cmp(&b.letter));
        let targets: Vec<Action> = keys
            .into_iter()
            .map(|key| Action {
                icon_name: key.command.icon.unwrap_or_default().into(),
                ..shown_action(&action(
                    &key.command.id,
                    &key.command.title,
                    &key.letter.to_uppercase(),
                ))
            })
            .collect();
        window.set_space_keys(ModelRc::new(VecModel::from(targets)));
        window.set_awaits_letter(true);
        true
    }

    /// Whether the key was for the list of letters. Others go on as usual, so
    /// that a search which starts with a space still works.
    fn follow_letter(&self, window: &LauncherWindow, text: &str) -> bool {
        use slint::platform::Key;
        let is = |key: Key| text == SharedString::from(key).as_str();
        if [Key::Shift, Key::ShiftR, Key::Control, Key::ControlR]
            .into_iter()
            .any(is)
        {
            return true;
        }
        window.set_awaits_letter(false);
        if text == " " || is(Key::Escape) || is(Key::Backspace) {
            return true;
        }
        let pressed = text.to_uppercase();
        let target = window
            .get_space_keys()
            .iter()
            .find(|target| target.keys.row_data(0).is_some_and(|key| key == pressed));
        if let Some(target) = &target {
            self.open_space_key(window, &target.id);
        }
        target.is_some()
    }

    fn open_space_key(&self, window: &LauncherWindow, id: &str) {
        window.set_awaits_letter(false);
        let keys = window.get_space_keys();
        let title = keys
            .iter()
            .find(|key| key.id == id)
            .map_or_else(SharedString::default, |key| key.title);
        if !self.ask_first(window, id) {
            self.activate(window, id, &title);
        }
    }

    /// For a command that was not chosen from the results: shows it there with
    /// the question to answer before it runs, if there is one.
    pub fn ask_first(&self, window: &LauncherWindow, id: &str) -> bool {
        let core = self.core.borrow();
        let (Some(question), Some(command)) = (core.confirmation(id), core.root_command(id)) else {
            return false;
        };
        drop(core);
        if !self.is_visible.load(Ordering::SeqCst) {
            self.show(window);
        }
        if page::is_form_open() {
            // The question would take the place of what is not saved yet.
            return true;
        }
        close_pages(window);
        search_for(window, &self.core, &command.title);
        let results = window.global::<Results>();
        let row = results.get_items().iter().position(|item| item.id == id);
        let Some(row) = row else {
            return true;
        };
        results.set_selected(row as i32);
        let action = PageAction {
            confirm: Some(question),
            ..action("open", &command.title, "Enter")
        };
        progress::ask(&about(None, &command), action);
        refresh_selected(window, &self.core);
        true
    }

    /// Another window has the focus now.
    #[cfg(target_os = "windows")]
    pub fn leave(&self, window: &LauncherWindow) {
        let was_open = self.is_visible.load(Ordering::SeqCst)
            && SHOWN_AT.get().is_some_and(|at| at.elapsed() > CLICK_TIME);
        LEFT_AT.set(was_open.then(Instant::now));
        self.hide(window);
    }

    /// Pressing the button takes the focus from the palette, so by the time of
    /// the click it is closed already. The second click of two comes after a
    /// palette that was open only for a moment.
    #[cfg(target_os = "windows")]
    pub fn toggle_from_tray(&self, window: &LauncherWindow) {
        let has_closed = LEFT_AT.take().is_some_and(|at| at.elapsed() < CLICK_TIME);
        if self.is_visible.load(Ordering::SeqCst) {
            self.hide(window);
        } else if !has_closed {
            self.show(window);
        }
    }

    pub fn hide(&self, window: &LauncherWindow) {
        window.set_menu(MenuKind::Closed);
        window.set_awaits_letter(false);
        window.global::<Drawing>().set_is_visible(false);
        progress::take_question();
        #[cfg(target_os = "windows")]
        if let Ok(handle) = window.window().window_handle().window_handle() {
            let _ = platform::windows::window::hide_window(handle.as_raw());
        } else {
            let _ = window.hide();
        }
        #[cfg(not(target_os = "windows"))]
        let _ = window.hide();
        if self.is_visible.swap(false, Ordering::SeqCst) {
            self.core.borrow().jobs().palette_closed();
            #[cfg(target_os = "windows")]
            messages::refresh(self);
        }
    }

    pub fn show(&self, window: &LauncherWindow) {
        window.set_menu(MenuKind::Closed);
        if let Some(settings) = SETTINGS.with_borrow(Clone::clone) {
            theme::refresh(window, settings.as_ref(), self.platform.as_ref());
        }
        // Filling in a form often means going to another window to copy something.
        if !page::is_form_open() {
            close_pages(window);
            window.set_search_text(SharedString::default());
            self.core.borrow().begin_session();
            update_results(window, &self.core, "");
        }
        window.global::<Drawing>().set_is_visible(true);
        window.window().request_redraw();
        window.invoke_enter();

        #[cfg(target_os = "windows")]
        if let Ok(handle) = window.window().window_handle().window_handle() {
            let _ =
                platform::windows::window::show_and_focus_window(handle.as_raw(), chosen_screen());
        } else {
            let _ = window.show();
        }
        #[cfg(not(target_os = "windows"))]
        let _ = window.show();
        self.is_visible.store(true, Ordering::SeqCst);
        progress::start_session();
        if !self.core.borrow().jobs().is_empty() {
            self.refresh_jobs(window);
        }
        SHOWN_AT.set(Some(Instant::now()));
        // Afterwards, so that nobody waits for the disk.
        let _ = slint::invoke_from_event_loop(plugins::rescan);
    }
}

/// Some keyboards, such as French ones, have digits only with Shift.
pub fn held_digit(text: &str) -> Option<i32> {
    #[cfg(target_os = "windows")]
    if !text.starts_with(|c: char| c.is_ascii_alphanumeric() || c.is_control()) {
        let (_, held) = platform::windows::hotkey::held_keys();
        return held?.parse().ok();
    }
    text.parse().ok()
}

pub fn open_menu(window: &LauncherWindow, kind: MenuKind, actions: Vec<Action>) {
    MENU.set(actions);
    window.set_menu_search(SharedString::default());
    show_menu_matches(window, "");
    window.set_menu(kind);
}

fn show_menu_matches(window: &LauncherWindow, text: &str) {
    let text = text.trim().to_lowercase();
    let mut matches: Vec<Action> = MENU.with_borrow(|actions| {
        let matching = actions
            .iter()
            .filter(|a| a.title.to_lowercase().contains(&text));
        matching.cloned().collect()
    });
    if !text.is_empty() {
        for entry in &mut matches {
            entry.section = SharedString::default();
            entry.has_line = false;
        }
    }
    place::lay_out(&mut matches);
    window.set_menu_actions(ModelRc::new(VecModel::from(matches)));
    window.set_menu_selected(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_item_is_found_after_another_search() {
        let row = |rows: &[&str], before| row_of(rows.iter().copied(), "b", before);
        assert_eq!(row(&["a", "b"], 1), Some(1));
        assert_eq!(row(&["new", "a", "b"], 1), Some(2));
        assert_eq!(row(&["b", "a", "b"], 2), Some(2));
        assert_eq!(row(&["a", "c"], 1), None);
    }

    #[test]
    fn a_label_does_not_decide_what_can_be_done() {
        let offers = |source, kind: &str| {
            let item = ResultItem {
                source,
                kind: kind.into(),
                icon_key: std::env::temp_dir().to_string_lossy().as_ref().into(),
                ..ResultItem::default()
            };
            let ids = path_actions(&item).into_iter().map(|action| action.id);
            ids.collect::<Vec<_>>().join(" ")
        };
        let of_app = "run-as-administrator show-in-folder copy-path";
        assert_eq!(offers(ResultSource::App, "Program"), of_app);
        for source in [ResultSource::File, ResultSource::PluginItem] {
            assert_eq!(offers(source, "App"), "show-in-folder copy-path");
        }
        assert_eq!(offers(ResultSource::SystemTool, "App"), "");
    }

    #[test]
    fn splits_titles_at_the_match() {
        for (title, query, parts) in [
            ("Microsoft Edge", "ed", ("Microsoft ", "Ed", "ge")),
            ("Zed", "zed", ("", "Zed", "")),
            ("Größe ändern", "ä", ("Größe ", "ä", "ndern")),
            ("Zed", "x", ("Zed", "", "")),
            ("Zed", "", ("Zed", "", "")),
            ("İstanbul", "i", ("İstanbul", "", "")),
            ("Shut Down", "shutdown", ("", "Shut Down", "")),
            ("Shut Down", "shutd", ("", "Shut D", "own")),
            ("Shut Down", "shut", ("", "Shut", " Down")),
            ("A Shut Down", "shut down", ("A ", "Shut Down", "")),
        ] {
            assert_eq!(split_at_match(title, query), parts, "{title} {query}");
        }
    }

    const APPS: (&str, Scope) = ("Apps", Scope::Apps);
    const ALL: (&str, Scope) = ("Everything", Scope::All);

    fn said(status: Option<PageStatus>, place: (&str, Scope), query: &str) -> String {
        let empty = empty(status, place, query, true, false);
        let action = empty.action.map(EmptyAction::title).unwrap_or_default();
        format!("{} {} > {action}", empty.title, empty.hint)
    }

    #[test]
    fn an_empty_view_offers_what_helps_there() {
        let ready = Some(PageStatus::Ready);
        let loading = Some(PageStatus::Loading);
        let failed = Some(PageStatus::Failed("no luck".to_string()));
        let links = ("Links & Snippets", Scope::Yours);
        for (status, place, query, expected) in [
            (
                None,
                ALL,
                " abc ",
                "Nothing matches “abc”  > Add a Fallback Command",
            ),
            (
                None,
                APPS,
                "abc",
                "No apps match “abc”  > Search Everything",
            ),
            (None, links, "", "Nothing here yet  > Create Quicklink"),
            (ready.clone(), links, "", "Nothing here yet  > "),
            (
                ready,
                APPS,
                "abc",
                "Nothing matches “abc”  > Clear the Search",
            ),
            (loading.clone(), ALL, "abc", "Searching…  > "),
            (loading, ALL, "", "Searching…  > "),
            (
                failed,
                ALL,
                "abc",
                "This plugin has a problem no luck > Try Again",
            ),
        ] {
            assert_eq!(said(status, place, query), expected);
        }
        assert_eq!(empty(None, links, "", false, false).action, None);
        assert_eq!(
            empty(None, ALL, "abc", true, true).action,
            Some(EmptyAction::TurnOnFallback)
        );
    }

    #[test]
    fn long_words_are_shortened_in_an_empty_view() {
        let title = empty(None, APPS, &"word ".repeat(30), true, false).title;
        assert!(
            title.ends_with("word…”") && title.chars().count() < 50,
            "{title}"
        );
    }
}

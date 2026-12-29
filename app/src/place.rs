//! Where the user is, shown at the bottom left, and the menu that belongs to
//! it. What can be done with the selected item is in `palette.rs`.

use crate::palette::{
    ANSWER, DETAILS, Palette, action, current_page, open_menu, selected_item, shown_action,
    update_results,
};
use crate::{
    Action, LauncherWindow, Location, MenuKind, UPDATES, open_settings, plugins, settings_window,
};
use api::{PageAction, PluginManifest, PluginSource, UpdatesApi as _};
use launcher::{LauncherCore, ListView};
use slint::{ComponentHandle, SharedString};
use std::path::{Path, PathBuf};

const COMMAND_SETTINGS: &str = "place:command-settings";
const PLUGIN_SETTINGS: &str = "place:plugin-settings";
const SHORTCUT: &str = "place:shortcut";
const RESET_RANKING: &str = "place:reset-ranking";
pub const TURN_OFF: &str = "place:turn-off";
const LUMOS_SETTINGS: &str = "lumos.system/settings";
const CHECK_FOR_UPDATES: &str = "place:updates";
const NEWS: &str = "place:news";
const FEEDBACK: &str = "place:feedback";
const COPY_VERSION: &str = "place:copy-version";
const README: &str = "place:readme";
const FOLDER: &str = "place:folder";
const SOURCE: &str = "place:source";
const REPORT: &str = "place:report";
/// Has no settings of its own.
const SYSTEM: &str = "lumos.system";

/// Actions that belong together, perhaps with a name above them.
pub struct Group {
    pub title: String,
    pub actions: Vec<PageAction>,
}

impl Group {
    pub fn new(title: &str, actions: Vec<PageAction>) -> Self {
        Self {
            title: title.to_string(),
            actions,
        }
    }
}

pub fn shown_groups(groups: Vec<Group>) -> Vec<Action> {
    let mut shown = Vec::new();
    for group in groups {
        for (position, action) in group.actions.iter().enumerate() {
            let is_first = position == 0;
            shown.push(Action {
                icon_name: icon_of(action).into(),
                is_dangerous: action.id == TURN_OFF || icon_of(action) == "trash",
                section: if is_first {
                    group.title.as_str().into()
                } else {
                    SharedString::default()
                },
                has_line: is_first && !shown.is_empty(),
                ..shown_action(action)
            });
        }
    }
    shown
}

/// Leaves room for names and lines above the entries that have them.
pub fn lay_out(entries: &mut [Action]) {
    const NAME: f32 = 24.0;
    const LINE: f32 = 9.0;
    let mut room = 0.0;
    for entry in entries {
        if entry.has_line {
            room += LINE;
        }
        if !entry.section.is_empty() {
            room += NAME;
        }
        entry.room_above = room;
    }
}

/// Plugins name their actions as they like, so the words decide.
fn icon_of(action: &PageAction) -> &'static str {
    const BY_ID: [(&str, &str); 14] = [
        (DETAILS, "eye"),
        (COMMAND_SETTINGS, "settings"),
        (PLUGIN_SETTINGS, "settings"),
        (SHORTCUT, "keyboard"),
        (RESET_RANKING, "restart"),
        (TURN_OFF, "x"),
        (LUMOS_SETTINGS, "settings"),
        (CHECK_FOR_UPDATES, "download"),
        (NEWS, "star"),
        (FEEDBACK, "mail"),
        (README, "text-file"),
        (SOURCE, "code"),
        (REPORT, "mail"),
        ("run-as-administrator", "shield"),
    ];
    const BY_WORD: [(&str, &str); 22] = [
        ("copy", "clipboard"),
        ("paste", "clipboard"),
        ("delete", "trash"),
        ("remove", "trash"),
        ("clear", "trash"),
        ("folder", "folder"),
        ("explorer", "folder"),
        ("edit", "pencil"),
        ("rename", "pencil"),
        ("new", "plus"),
        ("create", "plus"),
        ("add", "plus"),
        ("search", "search"),
        ("download", "download"),
        ("install", "download"),
        ("quit", "power"),
        ("close", "x"),
        ("cancel", "x"),
        ("window", "window"),
        ("github", "github"),
        ("settings", "settings"),
        ("again", "restart"),
    ];
    if let Some((_, icon)) = BY_ID.iter().find(|(id, _)| *id == action.id) {
        return icon;
    }
    let title = action.title.to_lowercase();
    let has = |word: &str| title.split_whitespace().any(|other| other == word);
    let named = BY_WORD.iter().find(|(word, _)| has(word));
    named.map_or("arrow-right", |(_, icon)| icon)
}

pub fn connect(window: &LauncherWindow, palette: &Palette) {
    let location = window.global::<Location>();
    let on_open = palette.clone();
    location.on_open(move || {
        if let Some(window) = on_open.window.upgrade() {
            open_place_menu(&on_open, &window);
        }
    });
    let on_configure = palette.clone();
    location.on_configure(move || {
        if let Some(window) = on_configure.window.upgrade() {
            let item = selected_item(&window).map(|item| item.id);
            run(&on_configure, &window, COMMAND_SETTINGS, item.as_deref());
        }
    });
}

/// The plugin of the open page, or of the selected result.
fn plugin_here<'a>(core: &'a LauncherCore, window: &LauncherWindow) -> Option<&'a PluginManifest> {
    if let Some(view) = current_page() {
        return core.manifest(view.plugin_id());
    }
    let item = selected_item(window)?;
    if item.id == ANSWER {
        return core.manifest("lumos.calculator");
    }
    core.owner_of(&item.id)
}

/// Shows the open page, or which plugin the selected result is from.
pub fn refresh(window: &LauncherWindow, core: &LauncherCore) {
    let location = window.global::<Location>();
    let page = current_page();
    let command = page.as_ref().map(ListView::command_id);
    let Some(plugin) = plugin_here(core, window) else {
        location.set_icon_name(SharedString::default());
        location.set_title(SharedString::default());
        return;
    };
    let title = page.as_ref().map_or(&plugin.name, |view| &view.title);
    location.set_icon_name(plugin.icon_name(command).into());
    location.set_title(title.as_str().into());
}

/// What anyone can do with a result, most of it only if it is a command.
pub fn command_groups(core: &LauncherCore, item_id: &str) -> Vec<Group> {
    let is_used = !core.usage_facts(item_id).is_empty();
    let reset = is_used.then(|| action(RESET_RANKING, "Reset Ranking", ""));
    let Some((plugin, command)) = core.command_behind(item_id) else {
        let reset = reset.map(|reset| Group::new("", vec![reset]));
        return reset.into_iter().collect();
    };
    if plugin.id == SYSTEM {
        return Vec::new();
    }
    let mut set_up = Vec::new();
    if settings_window::can_have_shortcut(plugin, &command) {
        set_up.push(action(SHORTCUT, "Set Shortcut…", ""));
    }
    set_up.push(action(COMMAND_SETTINGS, "Configure…", "Ctrl Shift ,"));
    set_up.extend(reset);
    let turn_off = PageAction {
        confirm: Some("Turn it off? Settings can turn it on again".to_string()),
        ..action(TURN_OFF, "Turn Off", "")
    };
    vec![Group::new("", set_up), Group::new("", vec![turn_off])]
}

fn lumos_groups() -> Vec<Group> {
    let about = vec![
        action(LUMOS_SETTINGS, "Settings", "Ctrl ,"),
        action(CHECK_FOR_UPDATES, "Check for Updates", ""),
        action(NEWS, "What's New", ""),
        action(COPY_VERSION, "Copy Version", ""),
    ];
    vec![
        Group::new(concat!("Lumos ", env!("CARGO_PKG_VERSION")), about),
        Group::new("", vec![action(FEEDBACK, "Report a Problem", "")]),
        Group::new("", vec![action("lumos.system/quit", "Quit Lumos", "")]),
    ]
}

/// What else the plugin can do, how to set it up, and where it is from.
/// `here` is the id of the command that is open or selected.
fn plugin_groups(core: &LauncherCore, plugin: &PluginManifest, here: Option<&str>) -> Vec<Group> {
    let commands = core.commands_of(&plugin.id).into_iter();
    let commands = commands.filter(|command| Some(command.id.as_str()) != here);
    let commands: Vec<PageAction> = commands
        .map(|command| action(&command.id, &command.title, ""))
        .collect();
    let mut groups = Vec::new();
    if !commands.is_empty() {
        groups.push(Group::new(&plugin.name, commands));
    }
    if plugin.id != SYSTEM {
        let title = if groups.is_empty() { &plugin.name } else { "" };
        let configure = action(PLUGIN_SETTINGS, &format!("Configure {}…", plugin.name), "");
        groups.push(Group::new(title, vec![configure]));
    }
    let mut about = Vec::new();
    if let Some(folder) = folder_of(plugin) {
        if readme(&folder).is_some() {
            about.push(action(README, "Read Me", ""));
        }
        about.push(action(FOLDER, "Show in Folder", ""));
    }
    if plugin.website().is_some() {
        about.push(action(SOURCE, "View Source", ""));
        about.push(action(REPORT, "Report a Problem", ""));
    }
    if !about.is_empty() {
        groups.push(Group::new("", about));
    }
    groups
}

fn folder_of(plugin: &PluginManifest) -> Option<PathBuf> {
    if plugin.source == PluginSource::Builtin {
        return None;
    }
    plugins::folder_of(&plugin.id)
}

fn readme(folder: &Path) -> Option<PathBuf> {
    let file = folder.join("README.md");
    file.is_file().then_some(file)
}

/// Opens a menu, or closes it again.
fn toggle_menu(window: &LauncherWindow, kind: MenuKind, groups: Vec<Group>) {
    if window.get_menu() == kind {
        window.set_menu(MenuKind::Closed);
    } else if !groups.is_empty() {
        open_menu(window, kind, shown_groups(groups));
    }
}

pub fn open_lumos_menu(window: &LauncherWindow) {
    toggle_menu(window, MenuKind::Lumos, lumos_groups());
}

fn open_place_menu(palette: &Palette, window: &LauncherWindow) {
    let core = palette.core.borrow();
    let here = current_page().map_or_else(
        || selected_item(window).map(|item| item.id.to_string()),
        |view| Some(format!("{}/{}", view.plugin_id(), view.command_id())),
    );
    let plugin = plugin_here(&core, window);
    let groups = plugin.map_or_else(Vec::new, |plugin| {
        plugin_groups(&core, plugin, here.as_deref())
    });
    drop(core);
    toggle_menu(window, MenuKind::Place, groups);
}

/// The plugin and command of the open page, or of the selected item.
fn command_at(palette: &Palette, item_id: Option<&str>) -> Option<(String, String)> {
    if let Some(view) = current_page() {
        return Some((view.plugin_id().to_string(), view.command_id().to_string()));
    }
    let core = palette.core.borrow();
    let (plugin, command) = core.command_behind(item_id?)?;
    Some((plugin.id.clone(), command))
}

/// Does what a place or a command offers. `false` if `id` is none of that.
pub fn run(palette: &Palette, window: &LauncherWindow, id: &str, item_id: Option<&str>) -> bool {
    match id {
        COMMAND_SETTINGS | SHORTCUT | PLUGIN_SETTINGS => {
            let command = command_at(palette, item_id).filter(|_| id != PLUGIN_SETTINGS);
            let target = command.map_or_else(
                || {
                    let core = palette.core.borrow();
                    let plugin = plugin_here(&core, window)?;
                    Some((plugin.id.clone(), None))
                },
                |(plugin, command)| Some((plugin, Some(command))),
            );
            palette.hide(window);
            open_settings(window);
            if let Some((plugin, command)) = target.filter(|(plugin, _)| plugin != SYSTEM) {
                settings_window::show_plugin(&plugin, command, id == SHORTCUT);
            }
        }
        RESET_RANKING | TURN_OFF => {
            let command = command_at(palette, item_id);
            let core = palette.core.borrow();
            if id == RESET_RANKING {
                core.forget_use(item_id.unwrap_or_default());
            } else if let Some((plugin, command)) = command
                && let Some(manifest) = core.manifest(&plugin)
            {
                core.settings_of(manifest)
                    .set_command_enabled(&command, false);
            }
            drop(core);
            if let Some(hotkeys) = crate::HOTKEYS.with_borrow(Clone::clone) {
                hotkeys.follow_commands();
            }
            update_results(window, &palette.core, &window.get_search_text());
            settings_window::refresh();
        }
        CHECK_FOR_UPDATES => {
            if let Some(updates) = UPDATES.with_borrow(Clone::clone) {
                updates.check();
            }
            palette.hide(window);
            open_settings(window);
            settings_window::show_updates();
        }
        NEWS => visit(palette, window, &news()),
        FEEDBACK => visit(palette, window, &own_page("issues/new")),
        COPY_VERSION => {
            let version = concat!("Lumos ", env!("CARGO_PKG_VERSION"));
            if let Err(e) = palette.platform.set_clipboard_text(version) {
                eprintln!("Failed to copy the version: {e}");
            }
            palette.hide(window);
        }
        README | FOLDER | SOURCE | REPORT => about_plugin(palette, window, id),
        _ => return false,
    }
    true
}

fn about_plugin(palette: &Palette, window: &LauncherWindow, id: &str) {
    let core = palette.core.borrow();
    let plugin = plugin_here(&core, window).cloned();
    drop(core);
    let Some(plugin) = plugin else {
        return;
    };
    let website = plugin.website().unwrap_or_default().trim_end_matches('/');
    match id {
        REPORT if website.starts_with("https://github.com/") => {
            visit(palette, window, &format!("{website}/issues/new"));
        }
        SOURCE | REPORT => visit(palette, window, website),
        _ => {
            let Some(folder) = folder_of(&plugin) else {
                return;
            };
            let shown = match readme(&folder).filter(|_| id == README) {
                Some(file) => palette.platform.launch_path(&file),
                None => palette
                    .platform
                    .reveal_in_file_manager(&folder.join("plugin.toml")),
            };
            if let Err(e) = shown {
                eprintln!("Failed to open {}: {e}", folder.display());
            }
            palette.hide(window);
        }
    }
}

/// A page of the repository of Lumos.
pub fn own_page(page: &str) -> String {
    format!("https://github.com/{}/{page}", updater::REPOSITORY)
}

pub fn news() -> String {
    own_page(concat!("releases/tag/lumos-v", env!("CARGO_PKG_VERSION")))
}

fn visit(palette: &Palette, window: &LauncherWindow, address: &str) {
    if let Err(e) = palette.platform.launch_path(Path::new(address)) {
        eprintln!("Failed to open {address}: {e}");
    }
    palette.hide(window);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_lines_push_down_what_follows() {
        let one = |id: &str| action(id, "Copy Link", "");
        let mut shown = shown_groups(vec![
            Group::new("First", vec![one("a"), one("b")]),
            Group::new("", vec![one("c")]),
            Group::new("Last", vec![one("d")]),
        ]);
        lay_out(&mut shown);
        let rooms: Vec<i32> = shown.iter().map(|entry| entry.room_above as i32).collect();
        assert_eq!(rooms, [24, 24, 33, 66]);
        let lines: Vec<bool> = shown.iter().map(|entry| entry.has_line).collect();
        assert_eq!(lines, [false, false, true, true]);
    }

    #[test]
    fn icons_follow_whole_words() {
        let icon = |id: &str, title: &str| icon_of(&action(id, title, ""));
        assert_eq!(icon("x", "Copy Address"), "clipboard");
        assert_eq!(icon("x", "Delete All"), "trash");
        assert_eq!(
            icon("run-as-administrator", "Run as Administrator"),
            "shield"
        );
        assert_eq!(icon("x", "Address"), "arrow-right");
    }
}

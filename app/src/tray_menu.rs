//! What a right click on the tray icon offers.

use crate::home_row::{self, Place};
use crate::palette::Palette;
use crate::{HOTKEYS, LauncherWindow, MenuRow, TrayMenu, UPDATES, little_window, skin, theme};
use api::{UpdateState, UpdatesApi};
use platform::Corners;
use platform::windows::window as native;
use raw_window_handle::HasWindowHandle;
use slint::{ComponentHandle, ModelRc, SharedString, Timer, VecModel};
use std::cell::RefCell;
use std::error::Error;
use std::path::Path;
use std::time::Duration;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const OPEN: &str = "open";
const SETTINGS: &str = "lumos.system/settings";
const CHECK: &str = "lumos.system/check-for-updates";
const INSTALL: &str = "install";
const NEWS: &str = "news";
const PROBLEM: &str = "problem";
const QUIT: &str = "lumos.system/quit";

thread_local! {
    static SHOWN: RefCell<Option<(TrayMenu, Corners)>> = const { RefCell::new(None) };
}

fn rows(update: &UpdateState, hotkey: &str) -> Vec<MenuRow> {
    let row = |id: &str, title: &str, icon: &str| MenuRow {
        id: id.into(),
        title: title.into(),
        icon_name: icon.into(),
        ..MenuRow::default()
    };
    let keys: Vec<SharedString> = hotkey
        .split('+')
        .filter(|key| !key.is_empty())
        .map(SharedString::from)
        .collect();
    let update = match update {
        UpdateState::Ready(version) => {
            row(INSTALL, &format!("Update to Lumos {version}"), "download")
        }
        UpdateState::Checking => MenuRow {
            is_label: true,
            ..row("", "Looking for Updates", "download")
        },
        UpdateState::Downloading(version, percent) => MenuRow {
            is_label: true,
            note: slint::format!("{percent} %"),
            ..row("", &format!("Downloading {version}"), "download")
        },
        _ => MenuRow {
            note: VERSION.into(),
            ..row(CHECK, "Check for Updates", "download")
        },
    };
    let groups = [
        vec![
            MenuRow {
                short: hotkey.into(),
                keys: ModelRc::new(VecModel::from(keys)),
                ..row(OPEN, "Open Lumos", "lumos")
            },
            row(SETTINGS, "Settings", "settings"),
        ],
        vec![
            update,
            row(NEWS, "What's New", "star"),
            row(PROBLEM, "Report a Problem", "mail"),
        ],
        vec![row(QUIT, "Quit Lumos", "power")],
    ];
    let numbered = groups.into_iter().enumerate();
    numbered
        .flat_map(|(group, rows)| {
            rows.into_iter()
                .enumerate()
                .map(move |(index, row)| MenuRow {
                    starts_group: group > 0 && index == 0,
                    groups_before: group as i32,
                    ..row
                })
        })
        .collect()
}

pub fn open(palette: &Palette, _window: &LauncherWindow) {
    close();
    if let Err(e) = create(palette) {
        eprintln!("Failed to make the menu: {e}");
        return;
    }
    show();
}

fn create(palette: &Palette) -> Result<(), slint::PlatformError> {
    let menu = TrayMenu::new()?;
    let corners = little_window::dress(&menu, palette.platform.as_ref());
    if let Some(settings) = crate::SETTINGS.with_borrow(Clone::clone) {
        let look = theme::look(settings.as_ref(), palette.platform.as_ref());
        skin::apply_to_menu(&menu.global(), &look, &theme::folder());
    }
    let update = UPDATES
        .with_borrow(|updates| updates.as_ref().map(|updates| updates.state()))
        .unwrap_or(UpdateState::Unknown);
    let hotkey = HOTKEYS.with_borrow(|hotkeys| hotkeys.as_ref().map(|it| it.palette_hotkey()));
    let rows = rows(&update, &hotkey.unwrap_or_default());
    menu.set_groups(rows.last().map_or(0, |row| row.groups_before));
    menu.set_rows(ModelRc::new(VecModel::from(rows)));

    let chooser = palette.clone();
    menu.on_chosen(move |id| {
        let chooser = chooser.clone();
        // The menu cannot go away while it handles the press.
        Timer::single_shot(Duration::ZERO, move || {
            close();
            if let Some(window) = chooser.window.upgrade() {
                choose(&chooser, &window, &id);
            }
        });
    });
    menu.on_closed(|| Timer::single_shot(Duration::ZERO, close));
    let weak = menu.as_weak();
    menu.on_home_row_pressed(move |text| {
        let place = Place::List { can_leave: true };
        weak.upgrade()
            .is_some_and(|menu| home_row::press(&menu, &text, place))
    });
    SHOWN.set(Some((menu, corners)));
    Ok(())
}

fn close() {
    if let Some((menu, _)) = SHOWN.take() {
        let _ = menu.hide();
    }
}

/// Windows learns of the window some time after it is made.
fn show() {
    const RETRY: Duration = Duration::from_millis(5);
    let is_shown = SHOWN.with_borrow(|shown| {
        let Some((menu, corners)) = shown else {
            return true;
        };
        if menu.window().window_handle().window_handle().is_err() {
            return false;
        }
        if let Err(e) = show_at_pointer(menu, *corners) {
            eprintln!("Failed to show the menu: {e}");
        }
        true
    });
    if !is_shown {
        Timer::single_shot(RETRY, show);
    }
}

fn show_at_pointer(menu: &TrayMenu, corners: Corners) -> Result<(), Box<dyn Error>> {
    let handle = menu.window().window_handle();
    let handle = handle.window_handle()?.as_raw();
    little_window::prepare(menu, handle, corners)?;
    let leave = || {
        let _ = slint::invoke_from_event_loop(close);
    };
    native::setup_focus_loss_handler(handle, Box::new(leave))?;
    let (width, height) = (menu.get_wanted_width(), menu.get_wanted_height());
    native::show_at_pointer(handle, little_window::pixels(menu, width, height))?;
    menu.invoke_enter();
    Ok(())
}

fn choose(palette: &Palette, window: &LauncherWindow, id: &str) {
    match id {
        OPEN => palette.show(window),
        INSTALL => {
            if let Some(updates) = UPDATES.with_borrow(Clone::clone) {
                updates.install();
            }
        }
        NEWS => visit(palette, &format!("releases/tag/lumos-v{VERSION}")),
        PROBLEM => visit(palette, "issues/new"),
        command => palette.run_by_id(window, command),
    }
}

fn visit(palette: &Palette, page: &str) {
    let address = format!("https://github.com/{}/{page}", updater::REPOSITORY);
    if let Err(e) = palette.platform.launch_path(Path::new(&address)) {
        eprintln!("Failed to open {address}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_offers_the_next_step_of_an_update() {
        for (state, id, title, note) in [
            (UpdateState::Current, CHECK, "Check for Updates", VERSION),
            (
                UpdateState::Ready("9.0.0".into()),
                INSTALL,
                "Update to Lumos 9.0.0",
                "",
            ),
            (
                UpdateState::Downloading("9.0.0".into(), 5),
                "",
                "Downloading 9.0.0",
                "5 %",
            ),
        ] {
            let rows = rows(&state, "Alt+Space");
            let update = rows.iter().find(|row| row.icon_name == "download").unwrap();
            let shown = (
                update.id.as_str(),
                update.title.as_str(),
                update.note.as_str(),
            );
            assert_eq!(shown, (id, title, note));
            assert_eq!(update.is_label, id.is_empty());
            let groups: Vec<i32> = rows.iter().map(|row| row.groups_before).collect();
            assert_eq!(groups, [0, 0, 1, 1, 1, 2]);
        }
    }
}

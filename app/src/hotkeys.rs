//! Global shortcuts: one opens the palette, others open a command's page.

use crate::LauncherWindow;
use crate::palette::{Palette, close_pages, current_page};
use crate::theme::{choice, choose};
use api::SettingsApi;
use launcher::Activation;
use launcher::plugins::game_mode;
use platform::{
    Foreground, HotkeyHandle, OnRecorded, PlatformServices, SuperKey, SuperKeyChoice, SuperKeyTap,
};
use serde_json::{Value, json};
use slint::Weak;
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::Ordering;

const SECTION: &str = "general";
const KEY: &str = "hotkey";
const SUPER_KEY: &str = "super_key";
const SUPER_KEY_TAP: &str = "super_key_tap";
/// Tried in order until the user picks one; other launchers often hold the first.
const DEFAULTS: [&str; 2] = ["Alt+Space", "Ctrl+Space"];

/// Stored value and name; the first is the default.
pub const SUPER_KEYS: [(&str, &str); 4] = [
    ("off", "Off"),
    ("caps-lock", "Caps Lock"),
    ("right-ctrl", "Right Ctrl"),
    ("right-shift", "Right Shift"),
];

/// Like [`SUPER_KEYS`], for what it does when it is pressed alone.
pub const SUPER_KEY_TAPS: [(&str, &str); 3] = [
    ("escape", "Escape"),
    ("caps-lock", "Caps Lock"),
    ("nothing", "Nothing"),
];

pub struct Hotkeys {
    platform: Arc<dyn PlatformServices>,
    settings: Arc<dyn SettingsApi>,
    palette: Palette,
    registered: RefCell<Vec<HotkeyHandle>>,
    palette_hotkey: RefCell<String>,
    /// Shortcut and item id of the commands registered last.
    followed: RefCell<Vec<(String, String)>>,
    is_paused: Cell<bool>,
    foreground: RefCell<Option<Foreground>>,
    /// Nothing is registered as long as the user plays.
    is_in_game: Cell<bool>,
}

impl Hotkeys {
    pub fn new(
        platform: Arc<dyn PlatformServices>,
        settings: Arc<dyn SettingsApi>,
        palette: Palette,
    ) -> Self {
        Self {
            platform,
            settings,
            palette,
            registered: RefCell::default(),
            palette_hotkey: RefCell::default(),
            followed: RefCell::default(),
            is_paused: Cell::new(false),
            foreground: RefCell::default(),
            is_in_game: Cell::new(false),
        }
    }

    /// The shortcut that opens the palette right now; empty if none could be registered.
    pub fn palette_hotkey(&self) -> String {
        self.palette_hotkey.borrow().clone()
    }

    /// Waits for the threads behind the shortcuts. Windows ends them without a
    /// word when the program does, and waiting then would fail.
    pub fn release(&self) {
        self.platform.set_super_key(None);
        self.registered.borrow_mut().clear();
    }

    pub fn follow_foreground(&self, foreground: Foreground) {
        self.foreground.replace(Some(foreground));
        if self.plays() != self.is_in_game.get() {
            self.reload();
        }
    }

    /// Whether the user is in a game, and does not want Lumos there.
    fn plays(&self) -> bool {
        let core = self.palette.core.borrow();
        let foreground = self.foreground.borrow();
        let (Some(foreground), Some(manifest)) =
            (foreground.as_ref(), core.manifest(game_mode::ID))
        else {
            return false;
        };
        let foreground = game_mode::Foreground {
            program: &foreground.program,
            covers_screen: foreground.covers_screen,
            owns_screen: foreground.owns_screen,
            is_known_game: foreground.is_known_game,
        };
        game_mode::applies(&core.settings_of(manifest), foreground)
    }

    /// While recording, shortcuts must reach the recorder. Those that the window
    /// cannot see itself go to `on_press`.
    pub fn record(&self, on_press: OnRecorded) {
        self.set_paused(true);
        self.platform
            .record_hotkeys(self.super_key(), Some(on_press));
    }

    pub fn stop_recording(&self) {
        self.platform.record_hotkeys(None, None);
        self.set_paused(false);
    }

    fn set_paused(&self, paused: bool) {
        if self.is_paused.replace(paused) != paused {
            self.reload();
        }
    }

    /// Register everything anew from the settings.
    pub fn reload(&self) {
        self.registered.borrow_mut().clear();
        self.is_in_game.set(self.plays());
        let is_silent = self.is_paused.get() || self.is_in_game.get();
        let super_key = self.super_key().filter(|_| !is_silent);
        self.platform.set_super_key(super_key);
        if is_silent {
            return;
        }
        let chosen = self.settings.value(SECTION, KEY);
        let candidates = match chosen.as_ref().and_then(Value::as_str) {
            Some(hotkey) => vec![hotkey],
            None => DEFAULTS.to_vec(),
        };
        let active = candidates
            .into_iter()
            .find(|hotkey| self.register(hotkey, None));
        if active.is_none() {
            eprintln!("No shortcut opens Lumos; use the tray icon to choose one");
        }
        *self.palette_hotkey.borrow_mut() = active.unwrap_or_default().to_string();
        let commands = self.command_hotkeys();
        for (hotkey, item_id) in &commands {
            self.register(hotkey, Some(item_id.clone()));
        }
        self.followed.replace(commands);
    }

    pub fn super_key_choice(&self) -> usize {
        choice(self.settings.as_ref(), SECTION, SUPER_KEY, &SUPER_KEYS)
    }

    pub fn choose_super_key(&self, index: usize) {
        choose(
            self.settings.as_ref(),
            SECTION,
            SUPER_KEY,
            &SUPER_KEYS,
            index,
        );
        self.reload();
    }

    pub fn super_key_tap(&self) -> usize {
        choice(
            self.settings.as_ref(),
            SECTION,
            SUPER_KEY_TAP,
            &SUPER_KEY_TAPS,
        )
    }

    pub fn choose_super_key_tap(&self, index: usize) {
        choose(
            self.settings.as_ref(),
            SECTION,
            SUPER_KEY_TAP,
            &SUPER_KEY_TAPS,
            index,
        );
        self.reload();
    }

    fn super_key(&self) -> Option<SuperKey> {
        let text = |key| {
            let value = self.settings.value(SECTION, key);
            value.and_then(|value| value.as_str().map(String::from))
        };
        let key = match text(SUPER_KEY)?.as_str() {
            "caps-lock" => SuperKeyChoice::CapsLock,
            "right-ctrl" => SuperKeyChoice::RightCtrl,
            "right-shift" => SuperKeyChoice::RightShift,
            _ => return None,
        };
        let tap = match text(SUPER_KEY_TAP).as_deref() {
            Some("nothing") => SuperKeyTap::Nothing,
            Some("caps-lock") => SuperKeyTap::CapsLock,
            _ => SuperKeyTap::Escape,
        };
        Some(SuperKey { key, tap })
    }

    /// Register anew only if a command with a shortcut came or went.
    pub fn follow_commands(&self) {
        if *self.followed.borrow() != self.command_hotkeys() {
            self.reload();
        }
    }

    fn register(&self, hotkey: &str, item_id: Option<String>) -> bool {
        let window: Weak<LauncherWindow> = self.palette.window.clone();
        let is_visible = self.palette.is_visible.clone();
        let platform = self.platform.clone();
        let on_press = Box::new(move || {
            let (is_visible, platform) = (is_visible.clone(), platform.clone());
            let item_id = item_id.clone();
            let _ = window.upgrade_in_event_loop(move |window| {
                if let Some(palette) = Palette::on_event_loop(&window, platform, is_visible) {
                    open(&palette, &window, item_id.as_deref());
                }
            });
        });
        match self.platform.register_global_hotkey(hotkey, on_press) {
            Ok(handle) => {
                self.registered.borrow_mut().push(handle);
                true
            }
            Err(e) => {
                eprintln!("{hotkey} is unavailable: {e}");
                false
            }
        }
    }

    /// Shortcut and item id of every enabled command that has one.
    fn command_hotkeys(&self) -> Vec<(String, String)> {
        let core = self.palette.core.borrow();
        let plugins = core.registry().plugins().iter();
        plugins
            .flat_map(|plugin| {
                let settings = core.settings_of(&plugin.manifest);
                let declared = plugin.manifest.commands.iter();
                let made = plugin.provider.user_commands().into_iter();
                let listed = settings.hotkeys().into_iter().filter(|(id, _)| {
                    let mut listed = plugin.provider.listed_commands().into_iter();
                    listed.any(|command| command.id == *id)
                });
                let listed: Vec<(String, String)> = listed
                    .filter(|(id, _)| settings.is_command_enabled(id))
                    .map(|(id, hotkey)| (hotkey, id))
                    .collect();
                declared
                    .map(|command| command.id.clone())
                    .chain(made.map(|command| command.id))
                    .filter_map(move |id| {
                        let hotkey = settings.hotkey(&id);
                        let is_active = !hotkey.is_empty() && settings.is_command_enabled(&id);
                        is_active.then(|| (hotkey, format!("{}/{id}", plugin.manifest.id)))
                    })
                    .chain(listed)
            })
            .collect()
    }

    /// Checks that nobody else holds `hotkey`. Call while paused.
    pub fn check_available(&self, hotkey: &str, owner: Option<&str>) -> Result<(), String> {
        let taken_by_palette =
            owner.is_some() && self.palette_hotkey().eq_ignore_ascii_case(hotkey);
        let taken_by_command = self
            .command_hotkeys()
            .iter()
            .any(|(other, id)| other.eq_ignore_ascii_case(hotkey) && Some(id.as_str()) != owner);
        if taken_by_palette || taken_by_command {
            return Err(format!("{hotkey} is already used in Lumos"));
        }
        self.platform
            .register_global_hotkey(hotkey, Box::new(|| {}))
            .map(drop)
            .map_err(|_| format!("{hotkey} is used by another program"))
    }

    pub fn set_palette_hotkey(&self, hotkey: Option<&str>) {
        let value = hotkey.map(|hotkey| json!(hotkey));
        self.settings.set_value(SECTION, KEY, value);
    }
}

fn open(palette: &Palette, window: &LauncherWindow, item_id: Option<&str>) {
    let was_visible = palette.is_visible.load(Ordering::SeqCst);
    let activation = item_id.map(|id| (id, palette.core.borrow().activation(id)));
    let is_repeated = match &activation {
        None => true,
        Some((_, Activation::Page(view) | Activation::Form(view))) => {
            current_page().as_ref() == Some(view)
        }
        Some(_) => false,
    };
    if was_visible && is_repeated {
        palette.hide(window);
        return;
    }
    if let Some((id, Activation::Run)) = &activation {
        palette.run_by_id(window, id);
        return;
    }
    if activation.is_some() {
        close_pages(window);
    }
    palette.show(window);
    if let Some(id) = item_id {
        palette.activate(window, id, id);
    }
}

/// Name of a pressed combination, or why it cannot be a global shortcut.
///
/// `key` is its name if the system knows it, which text cannot always tell.
/// `modifiers` are the names of those held, in the order to show them.
pub fn describe(
    text: &str,
    key: Option<String>,
    modifiers: &[&str],
) -> Option<Result<String, String>> {
    use slint::platform::Key;
    const FUNCTION_KEYS: [Key; 12] = [
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
    ];
    const MODIFIERS: [Key; 8] = [
        Key::Control,
        Key::ControlR,
        Key::Alt,
        Key::AltGr,
        Key::Shift,
        Key::ShiftR,
        Key::Meta,
        Key::MetaR,
    ];
    let is = |key: &Key| text == slint::SharedString::from(*key).as_str();
    if MODIFIERS.iter().any(is) {
        return None;
    }
    let function_key = FUNCTION_KEYS.iter().position(is);
    let is_function_key = function_key.is_some()
        || key.as_ref().is_some_and(|key| {
            let number = key.strip_prefix('F');
            number.is_some_and(|number| number.parse::<u8>().is_ok())
        });
    let key = if let Some(key) = key {
        key
    } else if let Some(index) = function_key {
        format!("F{}", index + 1)
    } else if text == " " {
        "Space".to_string()
    } else if text.len() == 1 && text.chars().all(|c| c.is_ascii_alphanumeric()) {
        text.to_uppercase()
    } else {
        return Some(Err("This key cannot be part of a shortcut".to_string()));
    };
    if !is_function_key && modifiers.iter().all(|name| *name == "Shift") {
        return Some(Err("Add Ctrl, Alt or Win to the shortcut".to_string()));
    }
    let mut parts = modifiers.to_vec();
    parts.push(&key);
    Some(Ok(parts.join("+")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_combinations() {
        let f5 = slint::SharedString::from(slint::platform::Key::F5);
        let shift = slint::SharedString::from(slint::platform::Key::Shift);
        assert_eq!(
            describe("v", None, &["Ctrl", "Shift"]),
            Some(Ok("Ctrl+Shift+V".into()))
        );
        assert_eq!(describe(" ", None, &["Alt"]), Some(Ok("Alt+Space".into())));
        assert_eq!(describe(&f5, None, &[]), Some(Ok("F5".into())));
        let period = Some(".".to_string());
        assert_eq!(
            describe(".", period.clone(), &["Ctrl", "Shift"]),
            Some(Ok("Ctrl+Shift+.".into()))
        );
        assert!(matches!(describe(".", period, &[]), Some(Err(_))));
        assert_eq!(
            describe("", Some("F13".into()), &[]),
            Some(Ok("F13".into()))
        );
        assert_eq!(describe(&shift, None, &["Ctrl", "Shift"]), None);
        assert!(matches!(describe("v", None, &["Shift"]), Some(Err(_))));
        assert!(matches!(describe("ü", None, &["Ctrl"]), Some(Err(_))));
    }
}

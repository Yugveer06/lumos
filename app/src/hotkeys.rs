//! Global shortcuts: one opens the palette, others open a command's page.

use crate::{
    CORE_STATE, LauncherWindow, activate_item, close_pages, current_page, hide_window, page,
    show_window,
};
use api::SettingsApi;
use launcher::{Activation, LauncherCore};
use platform::{HotkeyHandle, PlatformServices};
use serde_json::{Value, json};
use slint::Weak;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const SECTION: &str = "general";
const KEY: &str = "hotkey";
/// Tried in order until the user picks one; other launchers often hold the first.
const DEFAULTS: [&str; 2] = ["Alt+Space", "Ctrl+Space"];

pub struct Hotkeys {
    platform: Arc<dyn PlatformServices>,
    settings: Arc<dyn SettingsApi>,
    core: Rc<RefCell<LauncherCore>>,
    window: Weak<LauncherWindow>,
    is_visible: Arc<AtomicBool>,
    registered: RefCell<Vec<HotkeyHandle>>,
    palette_hotkey: RefCell<String>,
    /// Shortcut and item id of the commands registered last.
    followed: RefCell<Vec<(String, String)>>,
    is_paused: Cell<bool>,
}

impl Hotkeys {
    pub fn new(
        platform: Arc<dyn PlatformServices>,
        settings: Arc<dyn SettingsApi>,
        core: Rc<RefCell<LauncherCore>>,
        window: Weak<LauncherWindow>,
        is_visible: Arc<AtomicBool>,
    ) -> Self {
        Self {
            platform,
            settings,
            core,
            window,
            is_visible,
            registered: RefCell::default(),
            palette_hotkey: RefCell::default(),
            followed: RefCell::default(),
            is_paused: Cell::new(false),
        }
    }

    /// The shortcut that opens the palette right now; empty if none could be registered.
    pub fn palette_hotkey(&self) -> String {
        self.palette_hotkey.borrow().clone()
    }

    /// While recording, pressing a registered shortcut must reach the recorder.
    pub fn set_paused(&self, paused: bool) {
        if self.is_paused.replace(paused) != paused {
            self.reload();
        }
    }

    /// Register everything anew from the settings.
    pub fn reload(&self) {
        self.registered.borrow_mut().clear();
        if self.is_paused.get() {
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

    /// Register anew only if a command with a shortcut came or went.
    pub fn follow_commands(&self) {
        if *self.followed.borrow() != self.command_hotkeys() {
            self.reload();
        }
    }

    fn register(&self, hotkey: &str, item_id: Option<String>) -> bool {
        let (window, is_visible) = (self.window.clone(), self.is_visible.clone());
        let platform = self.platform.clone();
        let on_press = Box::new(move || {
            let (is_visible, platform) = (is_visible.clone(), platform.clone());
            let item_id = item_id.clone();
            let _ = window.upgrade_in_event_loop(move |window| {
                let Some(core) = CORE_STATE.with_borrow(Clone::clone) else {
                    return;
                };
                open(&window, &core, &platform, &is_visible, item_id.as_deref());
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
        let core = self.core.borrow();
        let plugins = core.registry().plugins().iter();
        plugins
            .flat_map(|plugin| {
                let settings = core.settings_of(&plugin.manifest);
                let declared = plugin.manifest.commands.iter();
                let made = plugin.provider.user_commands().into_iter();
                declared
                    .map(|command| command.id.clone())
                    .chain(made.map(|command| command.id))
                    .filter_map(move |id| {
                        let hotkey = settings.hotkey(&id);
                        let is_active = !hotkey.is_empty() && settings.is_command_enabled(&id);
                        is_active.then(|| (hotkey, format!("{}/{id}", plugin.manifest.id)))
                    })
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

fn open(
    window: &LauncherWindow,
    core: &Rc<RefCell<LauncherCore>>,
    platform: &Arc<dyn PlatformServices>,
    is_visible: &Arc<AtomicBool>,
    item_id: Option<&str>,
) {
    let was_visible = is_visible.load(Ordering::SeqCst);
    let activation = item_id.map(|id| (id, core.borrow().activation(id)));
    let is_repeated = match &activation {
        None => true,
        Some((_, Activation::Page(view) | Activation::Form(view))) => {
            current_page().as_ref() == Some(view)
        }
        Some(_) => false,
    };
    if was_visible && is_repeated {
        hide_window(window, is_visible);
        return;
    }
    if let Some((id, Activation::Run)) = &activation {
        let ran = core.borrow().execute_item(id);
        match ran {
            Ok(after) => page::close_and_paste(window, platform, is_visible, &after),
            Err(e) => eprintln!("Failed to run {id}: {e}"),
        }
        return;
    }
    if activation.is_some() {
        close_pages(window);
    }
    show_window(window, core, is_visible);
    if let Some(id) = item_id {
        activate_item(window, core, platform, is_visible, id, id);
    }
}

/// Name of a pressed combination, or why it cannot be a global shortcut.
///
/// `modifiers` are the names of those held, in the order to show them.
pub fn describe(text: &str, modifiers: &[&str]) -> Option<Result<String, String>> {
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
    let key = if let Some(index) = function_key {
        format!("F{}", index + 1)
    } else if text == " " {
        "Space".to_string()
    } else if text.len() == 1 && text.chars().all(|c| c.is_ascii_alphanumeric()) {
        text.to_uppercase()
    } else {
        return Some(Err(
            "Use a letter, a number, Space or F1 to F12 with your modifier keys".to_string(),
        ));
    };
    if function_key.is_none() && modifiers.iter().all(|name| *name == "Shift") {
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
            describe("v", &["Ctrl", "Shift"]),
            Some(Ok("Ctrl+Shift+V".into()))
        );
        assert_eq!(describe(" ", &["Alt"]), Some(Ok("Alt+Space".into())));
        assert_eq!(describe(&f5, &[]), Some(Ok("F5".into())));
        assert_eq!(describe(&shift, &["Ctrl", "Shift"]), None);
        assert!(matches!(describe("v", &["Shift"]), Some(Err(_))));
        assert!(matches!(describe("ü", &["Ctrl"]), Some(Err(_))));
    }
}

//! Win32 Global Hotkey listener using `RegisterHotKey` & message loop thread.

use super::chords::{self, Chord, Modifiers};
use super::hook;
use crate::{HotkeyHandle, SuperKey, SuperKeyChoice, SuperKeyTap};
use std::sync::Arc;
use std::thread::JoinHandle;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
    VK_ADD, VK_BACK, VK_CAPITAL, VK_DECIMAL, VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_ESCAPE,
    VK_F1, VK_F24, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MULTIPLY, VK_NEXT, VK_NUMPAD0,
    VK_NUMPAD1, VK_NUMPAD2, VK_NUMPAD3, VK_NUMPAD4, VK_NUMPAD5, VK_NUMPAD6, VK_NUMPAD7, VK_NUMPAD8,
    VK_NUMPAD9, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_8,
    VK_OEM_102, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PAUSE, VK_PRIOR,
    VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RSHIFT, VK_SNAPSHOT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    TranslateMessage, WM_HOTKEY, WM_QUIT,
};

/// Unique per thread is enough, and every shortcut has its own.
const HOTKEY_ID: i32 = 1;

const NAMED: [(u16, &str); 32] = [
    (VK_SPACE, "Space"),
    (VK_TAB, "Tab"),
    (VK_ESCAPE, "Esc"),
    (VK_RETURN, "Enter"),
    (VK_BACK, "Backspace"),
    (VK_DELETE, "Delete"),
    (VK_INSERT, "Insert"),
    (VK_LEFT, "Left"),
    (VK_RIGHT, "Right"),
    (VK_UP, "Up"),
    (VK_DOWN, "Down"),
    (VK_HOME, "Home"),
    (VK_END, "End"),
    (VK_PRIOR, "PageUp"),
    (VK_NEXT, "PageDown"),
    (VK_SNAPSHOT, "PrintScreen"),
    (VK_PAUSE, "Pause"),
    (VK_NUMPAD0, "Num0"),
    (VK_NUMPAD1, "Num1"),
    (VK_NUMPAD2, "Num2"),
    (VK_NUMPAD3, "Num3"),
    (VK_NUMPAD4, "Num4"),
    (VK_NUMPAD5, "Num5"),
    (VK_NUMPAD6, "Num6"),
    (VK_NUMPAD7, "Num7"),
    (VK_NUMPAD8, "Num8"),
    (VK_NUMPAD9, "Num9"),
    (VK_MULTIPLY, "NumTimes"),
    (VK_ADD, "NumPlus"),
    (VK_SUBTRACT, "NumMinus"),
    (VK_DIVIDE, "NumDivide"),
    (VK_DECIMAL, "NumDecimal"),
];
/// What is on these depends on the keyboard layout.
const SYMBOL_KEYS: [u16; 13] = [
    VK_OEM_1,
    VK_OEM_PLUS,
    VK_OEM_COMMA,
    VK_OEM_MINUS,
    VK_OEM_PERIOD,
    VK_OEM_2,
    VK_OEM_3,
    VK_OEM_4,
    VK_OEM_5,
    VK_OEM_6,
    VK_OEM_7,
    VK_OEM_8,
    VK_OEM_102,
];

/// A shortcut that works until this is dropped.
#[derive(Debug)]
pub(crate) enum Registration {
    /// Windows tells this thread about it.
    Thread(u32, Option<JoinHandle<()>>),
    Hook(u64),
}

impl Drop for Registration {
    fn drop(&mut self) {
        match self {
            Self::Hook(id) => hook::remove(*id),
            Self::Thread(thread_id, thread) => {
                // SAFETY: Posts plain numbers; the thread lives until it gets this.
                unsafe { PostThreadMessageW(*thread_id, WM_QUIT, 0, 0) };
                if let Some(thread) = thread.take() {
                    let _ = thread.join();
                }
            }
        }
    }
}

/// winit asks for the raw input of keyboards and mice, which nobody here reads.
/// While a window of a program that did so has the focus, Windows does not tell
/// the program's own keyboard hook about any key. Call once the event loop runs.
pub fn stop_raw_input() {
    use windows_sys::Win32::Devices::HumanInterfaceDevice::{
        HID_USAGE_GENERIC_KEYBOARD, HID_USAGE_GENERIC_MOUSE, HID_USAGE_PAGE_GENERIC,
    };
    use windows_sys::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_REMOVE, RegisterRawInputDevices};
    let devices =
        [HID_USAGE_GENERIC_KEYBOARD, HID_USAGE_GENERIC_MOUSE].map(|usage| RAWINPUTDEVICE {
            usUsagePage: HID_USAGE_PAGE_GENERIC,
            usUsage: usage,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: std::ptr::null_mut(),
        });
    let size = size_of::<RAWINPUTDEVICE>() as u32;
    // SAFETY: The number of devices and their size match the array.
    if unsafe { RegisterRawInputDevices(devices.as_ptr(), devices.len() as u32, size) } == 0 {
        eprintln!("Shortcuts with the super key do not work while Lumos is open");
    }
}

/// Leaves to Windows what it offers, and listens to all keys only for the rest.
pub fn register(
    hotkey: &str,
    callback: Arc<dyn Fn() + Send + Sync>,
) -> Result<HotkeyHandle, String> {
    let chord = parse(hotkey)?;
    let is_own = chord.modifiers.has(Modifiers::SUPER) || chord.key == VK_LWIN;
    if !is_own {
        let registered = register_with_windows(hotkey, chord, callback.clone());
        if registered.is_ok() || !chord.modifiers.has(Modifiers::WIN) {
            return registered.map(HotkeyHandle::new);
        }
    }
    let id = hook::add(chord, callback).ok_or_else(|| format!("{hotkey} is used already"))?;
    Ok(HotkeyHandle::new(Registration::Hook(id)))
}

fn register_with_windows(
    hotkey: &str,
    chord: Chord,
    callback: Arc<dyn Fn() + Send + Sync>,
) -> Result<Registration, String> {
    let hotkey_name = hotkey.to_string();
    let (modifiers, vk) = (flags(chord.modifiers), u32::from(chord.key));

    let (tx, rx) = std::sync::mpsc::channel();

    let thread = std::thread::spawn(move || unsafe {
        // Ensure a message queue exists before the handle can be dropped
        // (PostThreadMessageW requires the target queue to exist).
        let mut msg: MSG = std::mem::zeroed();
        let _ = PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let thread_id = GetCurrentThreadId();

        let ret = RegisterHotKey(std::ptr::null_mut(), HOTKEY_ID, modifiers, vk);
        if ret == 0 {
            let err_msg = format!("Failed to register Win32 hotkey: {hotkey_name}");
            let _ = tx.send(Err(err_msg));
            return;
        }

        let _ = tx.send(Ok(thread_id));

        while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_HOTKEY && msg.wParam as i32 == HOTKEY_ID {
                // A panicking callback must not kill the hotkey thread: the
                // thread owns the registration and the clean-up below. Catch,
                // log, and keep the message loop alive.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    callback();
                }));
                if result.is_err() {
                    eprintln!(
                        "{hotkey_name}: hotkey callback panicked; keeping registration alive"
                    );
                }
            }
            TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }

        UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID);
    });

    rx.recv()
        .map_err(|_| "Hotkey registration thread terminated unexpectedly".to_string())?
        .map(|thread_id| Registration::Thread(thread_id, Some(thread)))
}

/// Keys held down as of the message being handled: the modifiers in the order
/// shortcuts name them, and the name of the other key.
///
/// Text input cannot tell: Ctrl+Alt doubles as `AltGr`, which hides both and
/// types another character, and Shift turns digits into symbols.
pub fn held_keys() -> (Vec<&'static str>, Option<String>) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    // SAFETY: Plain query of this thread's keyboard state.
    let is_held = |key: u16| unsafe { GetKeyState(i32::from(key)) } < 0;
    let modifiers = [
        ("Ctrl", is_held(VK_CONTROL)),
        ("Alt", is_held(VK_MENU)),
        ("Shift", is_held(VK_SHIFT)),
        ("Win", is_held(VK_LWIN) || is_held(VK_RWIN)),
    ];
    let codes = (b'0'..=b'9').chain(b'A'..=b'Z').map(u16::from);
    let named = NAMED.iter().map(|(code, _)| *code);
    let numbered = VK_F1..=VK_F24;
    let key = codes
        .chain(numbered)
        .chain(named)
        .chain(SYMBOL_KEYS)
        .find(|code| is_held(*code));
    let held = modifiers.into_iter().filter(|(_, is_held)| *is_held);
    (held.map(|(name, _)| name).collect(), key.and_then(key_name))
}

fn flags(modifiers: Modifiers) -> u32 {
    [
        (Modifiers::CTRL, MOD_CONTROL),
        (Modifiers::ALT, MOD_ALT),
        (Modifiers::SHIFT, MOD_SHIFT),
        (Modifiers::WIN, MOD_WIN),
    ]
    .into_iter()
    .filter(|(modifier, _)| modifiers.has(*modifier))
    .fold(MOD_NOREPEAT, |flags, (_, flag)| flags | flag)
}

/// `Win` on its own is the Windows key pressed alone.
fn parse(hotkey: &str) -> Result<Chord, String> {
    if hotkey.trim().eq_ignore_ascii_case("win") {
        return Ok(Chord {
            modifiers: Modifiers::NONE,
            key: VK_LWIN,
        });
    }
    let mut modifiers = Modifiers::NONE;
    let mut key = None;
    for part in hotkey.split('+') {
        let part = part.trim().to_uppercase();
        let code = match part.as_str() {
            "ALT" => {
                modifiers = modifiers.with(Modifiers::ALT);
                continue;
            }
            "CTRL" | "CONTROL" => {
                modifiers = modifiers.with(Modifiers::CTRL);
                continue;
            }
            "SHIFT" => {
                modifiers = modifiers.with(Modifiers::SHIFT);
                continue;
            }
            "WIN" => {
                modifiers = modifiers.with(Modifiers::WIN);
                continue;
            }
            "SUPER" => {
                modifiers = modifiers.with(Modifiers::SUPER);
                continue;
            }
            other => key_code(other).ok_or_else(|| format!("{part} cannot be used"))?,
        };
        key = Some(code);
    }
    let key = key.ok_or("a shortcut needs a key besides its modifiers")?;
    Ok(Chord { modifiers, key })
}

/// What [`parse`] reads as this chord, if there is a name for its key.
pub(super) fn name(chord: Chord) -> Option<String> {
    if chord.modifiers == Modifiers::NONE && chord.key == VK_LWIN {
        return Some("Win".to_string());
    }
    let key = key_name(chord.key)?;
    let names = [
        (Modifiers::SUPER, "Super+"),
        (Modifiers::CTRL, "Ctrl+"),
        (Modifiers::ALT, "Alt+"),
        (Modifiers::SHIFT, "Shift+"),
        (Modifiers::WIN, "Win+"),
    ];
    let held = names
        .into_iter()
        .filter(|(modifier, _)| chord.modifiers.has(*modifier));
    Some(held.map(|(_, name)| name).collect::<String>() + &key)
}

/// Codes of letters and digits equal their ASCII characters.
fn key_name(code: u16) -> Option<String> {
    if let Some((_, name)) = NAMED.iter().find(|(named, _)| *named == code) {
        return Some((*name).to_string());
    }
    if (VK_F1..=VK_F24).contains(&code) {
        return Some(format!("F{}", code - VK_F1 + 1));
    }
    if SYMBOL_KEYS.contains(&code) {
        return Some(
            match symbol(code).filter(|found| is_only_on(*found, code)) {
                // Between the names of a shortcut.
                Some('+') => "Plus".to_string(),
                Some(symbol) => symbol.to_string(),
                None => format!("Key{code}"),
            },
        );
    }
    let character = char::from(u8::try_from(code).ok()?);
    let is_plain = character.is_ascii_uppercase() || character.is_ascii_digit();
    is_plain.then(|| character.to_string())
}

/// `name` is in capital letters.
fn key_code(name: &str) -> Option<u16> {
    let is = |other: &str| other.to_uppercase() == name;
    if let Some((code, _)) = NAMED.iter().find(|(_, known)| is(known)) {
        return Some(*code);
    }
    match name {
        "ESCAPE" => return Some(VK_ESCAPE),
        "RETURN" => return Some(VK_RETURN),
        _ => {}
    }
    if let [key] = name.as_bytes()
        && key.is_ascii_alphanumeric()
    {
        return Some(u16::from(*key));
    }
    if let Some(number) = name
        .strip_prefix('F')
        .and_then(|text| text.parse::<u16>().ok())
        && (1..=24).contains(&number)
    {
        return Some(VK_F1 + number - 1);
    }
    let mut symbols = SYMBOL_KEYS.into_iter();
    symbols.find(|code| key_name(*code).is_some_and(|known| is(&known)))
}

/// Some layouts have the same symbol on two keys, such as `\` on the one beside
/// the left Shift; the first then has the name.
fn is_only_on(found: char, code: u16) -> bool {
    let mut earlier = SYMBOL_KEYS.into_iter().take_while(|other| *other != code);
    !found.is_ascii_alphanumeric() && !earlier.any(|other| symbol(other) == Some(found))
}

/// What the keyboard layout of the user has on this key.
fn symbol(code: u16) -> Option<char> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW};
    // SAFETY: Plain query.
    let found = unsafe { MapVirtualKeyW(u32::from(code), MAPVK_VK_TO_CHAR) };
    // The highest bit marks accents that wait for a letter.
    let symbol = char::from_u32(found & 0xFFFF)?;
    (!symbol.is_control() && !symbol.is_whitespace()).then_some(symbol)
}

impl From<SuperKey> for chords::SuperKey {
    fn from(super_key: SuperKey) -> Self {
        Self {
            key: match super_key.key {
                SuperKeyChoice::CapsLock => VK_CAPITAL,
                SuperKeyChoice::RightCtrl => VK_RCONTROL,
                SuperKeyChoice::RightShift => VK_RSHIFT,
            },
            tap: match super_key.tap {
                SuperKeyTap::Nothing => None,
                SuperKeyTap::Escape => Some(VK_ESCAPE),
                SuperKeyTap::CapsLock => Some(VK_CAPITAL),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_shortcuts() {
        let read = |text: &str| parse(text).map(|chord| (flags(chord.modifiers), chord.key));
        let space = (MOD_NOREPEAT | MOD_ALT, VK_SPACE);
        assert_eq!(read("Alt+Space"), Ok(space));
        let f12 = (MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT | MOD_WIN, 0x7B);
        assert_eq!(read("Ctrl+Shift+Win+F12"), Ok(f12));
        let c = parse("Super+c").unwrap();
        assert!(c.modifiers == Modifiers::SUPER);
        assert_eq!(c.key, u16::from(b'C'));
        assert_eq!(parse("Win").unwrap().key, VK_LWIN);
        for text in [
            "Win",
            "Super+C",
            "Ctrl+Alt+Shift+Win+F12",
            "Alt+Space",
            "Win+Left",
            "Win+.",
            "Ctrl+,",
            "Alt+PageUp",
            "Ctrl+F13",
            "Ctrl+NumPlus",
        ] {
            assert_eq!(name(parse(text).unwrap()).as_deref(), Some(text));
        }
        for code in SYMBOL_KEYS.into_iter().chain(NAMED.map(|(code, _)| code)) {
            let name = key_name(code).unwrap();
            assert_eq!(parse(&format!("Win+{name}")).unwrap().key, code, "{name}");
        }
        for text in ["Ctrl", "Ctrl+Alt", "Alt+F25", "Alt+F0", "Alt+€", ""] {
            assert!(parse(text).is_err(), "{text}");
        }
    }
}

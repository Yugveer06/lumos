//! Moving without leaving the home row: Alt held by the thumb, with H, J, K
//! and L under the other hand, as in Vim.

use slint::ComponentHandle;
use slint::platform::{Key, WindowEvent};

/// What there is to move in right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Entries below each other. Leaving may be the end of the way back.
    List {
        can_leave: bool,
    },
    Tiles,
    /// Controls beside a list, some of which offer choices side by side.
    Controls,
    Form,
}

/// The key that this letter stands for with Alt.
fn key(text: &str, place: Place) -> Option<Key> {
    Some(match (text.to_lowercase().as_str(), place) {
        ("j", Place::Form) => Key::Tab,
        ("k", Place::Form) => Key::Backtab,
        ("j", _) => Key::DownArrow,
        ("k", _) => Key::UpArrow,
        ("l", Place::Tiles | Place::Controls) => Key::RightArrow,
        ("h", Place::Tiles) => Key::LeftArrow,
        ("l", _) => Key::Return,
        ("h", _) => Key::Escape,
        _ => return None,
    })
}

/// Presses the key that the letter stands for. `false` if it stands for none.
pub fn press(window: &(impl ComponentHandle + 'static), text: &str, place: Place) -> bool {
    let Some(key) = key(text, place) else {
        return false;
    };
    let is_at_the_end = key == Key::Escape && place == Place::List { can_leave: false };
    if !is_at_the_end {
        send(window, key);
    }
    true
}

/// As if the user pressed `key`, once the present event is over.
pub fn send(window: &(impl ComponentHandle + 'static), key: Key) {
    let _ = window.as_weak().upgrade_in_event_loop(move |window| {
        let window = window.window();
        let press = |key: Key| window.dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        let release =
            |key: Key| window.dispatch_event(WindowEvent::KeyReleased { text: key.into() });
        // Alt is still held. Slint moves the focus only without it, and Alt with
        // Enter shows details.
        let hides_alt = matches!(key, Key::Tab | Key::Backtab | Key::Return) && is_alt_held();
        if hides_alt {
            release(Key::Alt);
        }
        press(key);
        release(key);
        if hides_alt {
            press(Key::Alt);
        }
    });
}

#[cfg(target_os = "windows")]
fn is_alt_held() -> bool {
    let (modifiers, _) = platform::windows::hotkey::held_keys();
    modifiers.contains(&"Alt")
}

#[cfg(not(target_os = "windows"))]
fn is_alt_held() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_stand_for_what_fits_the_place() {
        let list = Place::List { can_leave: true };
        for (text, place, expected) in [
            ("j", list, Key::DownArrow),
            ("K", list, Key::UpArrow),
            ("l", list, Key::Return),
            ("h", list, Key::Escape),
            ("l", Place::Tiles, Key::RightArrow),
            ("l", Place::Controls, Key::RightArrow),
            ("h", Place::Controls, Key::Escape),
            ("h", Place::Tiles, Key::LeftArrow),
            ("j", Place::Form, Key::Tab),
            ("h", Place::Form, Key::Escape),
        ] {
            assert_eq!(key(text, place), Some(expected), "{text} {place:?}");
        }
        assert_eq!(key("x", list), None);
    }
}

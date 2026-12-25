//! Moving without leaving the home row: Alt held by the thumb, with H, J, K
//! and L under the other hand, as in Vim.

use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, SharedString};

/// What there is to move in right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Entries below each other. Leaving may be the end of the way back.
    List {
        can_leave: bool,
    },
    /// Tiles, or controls that change sideways.
    Sideways,
    Form,
}

/// The key that this letter stands for with Alt, and nothing for others.
pub fn key(text: &str, place: Place) -> Option<Option<Key>> {
    let key = match (text.to_lowercase().as_str(), place) {
        ("j", Place::Form) => Key::Tab,
        ("k", Place::Form) => Key::Backtab,
        ("j", _) => Key::DownArrow,
        ("k", _) => Key::UpArrow,
        ("l", Place::Sideways) => Key::RightArrow,
        ("h", Place::Sideways) => Key::LeftArrow,
        ("l", _) => Key::Return,
        ("h", Place::List { can_leave: false }) => return Some(None),
        ("h", _) => Key::Escape,
        _ => return None,
    };
    Some(Some(key))
}

/// Presses the key that the letter stands for. `false` if it stands for none.
pub fn press(window: &(impl ComponentHandle + 'static), text: &str, place: Place) -> bool {
    let Some(key) = key(text, place) else {
        return false;
    };
    if let Some(key) = key {
        send(window, key);
    }
    true
}

/// As if the user pressed `key`, once the present event is over.
pub fn send(window: &(impl ComponentHandle + 'static), key: Key) {
    let _ = window.as_weak().upgrade_in_event_loop(move |window| {
        let text = SharedString::from(key);
        let window = window.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_stand_for_what_fits_the_place() {
        let list = Place::List { can_leave: true };
        let root = Place::List { can_leave: false };
        for (text, place, expected) in [
            ("j", list, Some(Key::DownArrow)),
            ("K", list, Some(Key::UpArrow)),
            ("l", list, Some(Key::Return)),
            ("h", list, Some(Key::Escape)),
            ("h", root, None),
            ("l", Place::Sideways, Some(Key::RightArrow)),
            ("h", Place::Sideways, Some(Key::LeftArrow)),
            ("j", Place::Form, Some(Key::Tab)),
            ("h", Place::Form, Some(Key::Escape)),
        ] {
            assert_eq!(key(text, place), Some(expected), "{text} {place:?}");
        }
        assert_eq!(key("x", list), None);
    }
}

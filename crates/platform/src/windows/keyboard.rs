//! Pressing keys on behalf of the user.

use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};

/// Stands for no key, so no program does anything with it.
pub const NO_KEY: u16 = 0xE8;

/// Input that changes nothing.
pub fn press_nothing() {
    send(&[stroke(NO_KEY, 0), stroke(NO_KEY, KEYEVENTF_KEYUP)]);
}

/// Presses the keys in this order and lets go of them in the opposite one.
/// Waits until the user holds no modifier.
pub fn press(keys: &[u16]) {
    const MODIFIERS: [u16; 5] = [VK_MENU, VK_SHIFT, VK_CONTROL, VK_LWIN, VK_RWIN];
    // SAFETY: Plain query; the sign bit means the key is down.
    let is_held = |key: &u16| unsafe { GetAsyncKeyState(i32::from(*key)) } < 0;
    // A shortcut's own keys would turn Ctrl+V into something else.
    let deadline = Instant::now() + Duration::from_secs(1);
    while MODIFIERS.iter().any(is_held) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let held = MODIFIERS.into_iter().filter(is_held);
    let mut inputs: Vec<INPUT> = held.map(|held| stroke(held, KEYEVENTF_KEYUP)).collect();
    inputs.extend(keys.iter().map(|code| stroke(*code, 0)));
    inputs.extend(keys.iter().rev().map(|code| stroke(*code, KEYEVENTF_KEYUP)));
    send(&inputs);
}

fn stroke(key: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send(inputs: &[INPUT]) {
    // SAFETY: The array and element size match.
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
}

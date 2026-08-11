//! Win32 Global Hotkey listener using `RegisterHotKey` & message loop thread.

use crate::HotkeyHandle;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_SPACE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, TranslateMessage, WM_HOTKEY,
};

static HOTKEY_ID_COUNTER: AtomicU32 = AtomicU32::new(1);

pub fn register_hotkey(
    hotkey_str: &str,
    callback: Box<dyn Fn() + Send + Sync + 'static>,
) -> Result<HotkeyHandle, String> {
    let hotkey_id = HOTKEY_ID_COUNTER.fetch_add(1, Ordering::SeqCst) as i32;

    let (modifiers, vk) = parse_hotkey_string(hotkey_str)?;
    let callback = Arc::new(callback);
    let hotkey_name = hotkey_str.to_string();

    let (tx, rx) = std::sync::mpsc::channel();

    let thread = std::thread::spawn(move || unsafe {
        // Ensure a message queue exists before the handle can be dropped
        // (PostThreadMessageW requires the target queue to exist).
        let mut msg: MSG = std::mem::zeroed();
        let _ = PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let thread_id = GetCurrentThreadId();

        let ret = RegisterHotKey(std::ptr::null_mut(), hotkey_id, modifiers, vk);
        if ret == 0 {
            let _ = UnregisterHotKey(std::ptr::null_mut(), hotkey_id);
            let err_msg = format!("Failed to register Win32 hotkey: {hotkey_name}");
            let _ = tx.send(Err(err_msg));
            return;
        }

        let _ = tx.send(Ok((hotkey_id as u32, thread_id)));

        while GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_HOTKEY && msg.wParam as i32 == hotkey_id {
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

        UnregisterHotKey(std::ptr::null_mut(), hotkey_id);
    });

    rx.recv()
        .map_err(|_| "Hotkey registration thread terminated unexpectedly".to_string())?
        .map(|(id, thread_id)| HotkeyHandle::new(id, thread_id, thread))
}

fn parse_hotkey_string(s: &str) -> Result<(u32, u32), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOD_WIN, VK_BACK, VK_DELETE, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7,
        VK_F8, VK_F9, VK_F10, VK_F11, VK_F12, VK_RETURN, VK_TAB,
    };

    const MOD_NOREPEAT: u32 = 0x4000;
    let mut modifiers = 0u32;
    let mut vk = 0u32;

    for part in s.split('+') {
        let part = part.trim().to_uppercase();
        match part.as_str() {
            "ALT" => modifiers |= MOD_ALT,
            "CTRL" | "CONTROL" => modifiers |= MOD_CONTROL,
            "SHIFT" => modifiers |= MOD_SHIFT,
            "WIN" | "SUPER" | "CMD" => modifiers |= MOD_WIN,
            "SPACE" => vk = u32::from(VK_SPACE),
            "TAB" => vk = u32::from(VK_TAB),
            "ESC" | "ESCAPE" => vk = u32::from(VK_ESCAPE),
            "ENTER" | "RETURN" => vk = u32::from(VK_RETURN),
            "BACKSPACE" => vk = u32::from(VK_BACK),
            "DELETE" => vk = u32::from(VK_DELETE),
            "F1" => vk = u32::from(VK_F1),
            "F2" => vk = u32::from(VK_F2),
            "F3" => vk = u32::from(VK_F3),
            "F4" => vk = u32::from(VK_F4),
            "F5" => vk = u32::from(VK_F5),
            "F6" => vk = u32::from(VK_F6),
            "F7" => vk = u32::from(VK_F7),
            "F8" => vk = u32::from(VK_F8),
            "F9" => vk = u32::from(VK_F9),
            "F10" => vk = u32::from(VK_F10),
            "F11" => vk = u32::from(VK_F11),
            "F12" => vk = u32::from(VK_F12),
            other => {
                if other.len() == 1 {
                    let ch = other.chars().next().unwrap();
                    if ch.is_ascii_alphanumeric() {
                        vk = ch as u32;
                    } else {
                        return Err(format!("Unsupported hotkey key: {part}"));
                    }
                } else {
                    return Err(format!("Unsupported hotkey key: {part}"));
                }
            }
        }
    }

    if vk == 0 {
        return Err("No main key specified in hotkey string".to_string());
    }

    modifiers |= MOD_NOREPEAT;

    Ok((modifiers, vk))
}

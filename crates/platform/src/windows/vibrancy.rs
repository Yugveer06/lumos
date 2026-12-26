//! The Acrylic backdrop of the window, or a solid one before Windows 10 1809.
//!
//! IMPORTANT: the backdrop must be applied *after* the window exists and its
//! swapchain is live, i.e. from inside the event loop — not between
//! `Window::new()` and `run()`.

use super::window::hwnd_from;
use crate::{PlatformError, WindowBackdrop};
use raw_window_handle::{RawWindowHandle, WindowHandle};
use window_vibrancy::{apply_acrylic, clear_acrylic};

/// Only applies to the acrylic of Windows 10.
const TINT: (u8, u8, u8, u8) = (0x0d, 0x0e, 0x10, 0xE6);

pub fn apply_window_vibrancy(handle: RawWindowHandle) -> Result<WindowBackdrop, PlatformError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    };

    let hwnd = hwnd_from(handle)?;
    // SAFETY: The caller's window lives for the duration of this call.
    let window = unsafe { WindowHandle::borrow_raw(handle) };

    let backdrop = if apply_acrylic(window, Some(TINT)).is_ok() {
        WindowBackdrop::Acrylic
    } else {
        WindowBackdrop::Solid
    };

    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE;
    // SAFETY: Only has the frame of a live window worked out again.
    unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, flags) };

    Ok(backdrop)
}

pub fn set_clear(handle: RawWindowHandle, is_clear: bool) {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DwmSetWindowAttribute,
    };
    let Ok(hwnd) = hwnd_from(handle) else {
        return;
    };
    // SAFETY: The caller's window lives for the duration of this call.
    let window = unsafe { WindowHandle::borrow_raw(handle) };
    let changed = if is_clear {
        clear_acrylic(window)
    } else {
        apply_acrylic(window, Some(TINT))
    };
    if let Err(e) = changed {
        eprintln!("Failed to change the backdrop: {e}");
    }
    let border = if is_clear {
        DWMWA_COLOR_NONE
    } else {
        DWMWA_COLOR_DEFAULT
    };
    // SAFETY: The colour is a live u32 of the size given.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&raw const border).cast(),
            size_of::<u32>() as u32,
        )
    };
}

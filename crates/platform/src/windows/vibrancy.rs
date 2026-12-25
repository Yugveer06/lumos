//! The Acrylic backdrop of the window, or a solid one before Windows 10 1809.
//!
//! IMPORTANT: the backdrop must be applied *after* the window exists and its
//! swapchain is live, i.e. from inside the event loop — not between
//! `Window::new()` and `run()`.

use super::window::hwnd_from;
use crate::{PlatformError, WindowBackdrop};
use raw_window_handle::{RawWindowHandle, WindowHandle};
use window_vibrancy::apply_acrylic;

pub fn apply_window_vibrancy(handle: RawWindowHandle) -> Result<WindowBackdrop, PlatformError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    };

    let hwnd = hwnd_from(handle)?;
    // SAFETY: The caller's window lives for the duration of this call.
    let window = unsafe { WindowHandle::borrow_raw(handle) };

    // The tint only applies to the Windows 10 acrylic path.
    let backdrop = if apply_acrylic(window, Some((0x0d, 0x0e, 0x10, 0xE6))).is_ok() {
        WindowBackdrop::Acrylic
    } else {
        WindowBackdrop::Solid
    };

    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE;
    // SAFETY: Only has the frame of a live window worked out again.
    unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, flags) };

    Ok(backdrop)
}

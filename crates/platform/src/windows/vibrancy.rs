//! Windows system backdrop materials (Acrylic / Mica / Solid fallback).
//!
//! Uses the `window-vibrancy` crate with a 3-tier fallback chain:
//! 1. Acrylic: `DWMSBT_TRANSIENTWINDOW` on Win11 22H2+, or SWCA acrylic on Win10 1809+.
//! 2. Mica fallback: `DWMSBT_MAINWINDOW` on Win11 22H2+, or undocumented `DWMWA_MICA_EFFECT` on Win11 21H2.
//! 3. Solid second fallback: ensures transparency backdrops are cleared, preserving DWM
//!    rounded corners and dark mode, allowing the app UI to render its opaque dark surface.
//!
//! IMPORTANT: the backdrop must be applied *after* the window exists and its
//! swapchain is live, i.e. from inside the event loop — not between
//! `Window::new()` and `run()`.

use crate::{PlatformError, WindowBackdrop};
use raw_window_handle::RawWindowHandle;
use window_vibrancy::{apply_acrylic, apply_mica, clear_acrylic, clear_mica};

/// Wrapper so we can hand a bare `RawWindowHandle` to `window-vibrancy`,
/// which expects a `HasWindowHandle` implementor.
struct RawHandle(RawWindowHandle);

impl raw_window_handle::HasWindowHandle for RawHandle {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: the handle is owned by the live Slint window that the
        // caller holds for the duration of this call.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.0) })
    }
}

/// Apply native window backdrop using a 3-tier fallback:
/// Acrylic first -> Mica fallback -> Solid second fallback.
pub fn apply_window_vibrancy(handle: RawWindowHandle) -> Result<WindowBackdrop, PlatformError> {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        DwmSetWindowAttribute,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    };

    if !matches!(handle, RawWindowHandle::Win32(_)) {
        return Err(PlatformError::UnsupportedWindowHandle);
    }
    let window = RawHandle(handle);

    // The tint only applies to the Windows 10 acrylic path.
    let backdrop = if apply_acrylic(&window, Some((0x0d, 0x0e, 0x10, 0xE6))).is_ok() {
        WindowBackdrop::Acrylic
    } else if apply_mica(&window, Some(true)).is_ok() {
        WindowBackdrop::Mica
    } else {
        let _ = clear_acrylic(&window);
        let _ = clear_mica(&window);
        WindowBackdrop::Solid
    };

    if let RawWindowHandle::Win32(h) = handle {
        let hwnd = h.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        // SAFETY: DwmSetWindowAttribute and SetWindowPos call on valid Win32 HWND.
        unsafe {
            let dark_mode: i32 = 1;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&raw const dark_mode).cast(),
                std::mem::size_of::<i32>() as u32,
            );

            let preference = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&raw const preference).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            let _ = SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
        }
    }

    Ok(backdrop)
}

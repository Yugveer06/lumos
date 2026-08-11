//! Windows 11 system backdrop materials (Mica / Acrylic).
//!
//! Uses the `window-vibrancy` crate rather than hand-rolled DWM FFI: it
//! already handles the Windows build-number gates (`DWMWA_SYSTEMBACKDROP_TYPE`
//! on 22H2+, the undocumented `DWMWA_MICA_EFFECT` on 21H2, legacy
//! `SetWindowCompositionAttribute` acrylic on Win10) that we were getting
//! wrong by calling the 22H2-only attribute unconditionally.
//!
//! IMPORTANT: the backdrop must be applied *after* the window exists and its
//! swapchain is live, i.e. from inside the event loop — not between
//! `Window::new()` and `run()`.

use crate::PlatformError;
use raw_window_handle::RawWindowHandle;
use window_vibrancy::{apply_acrylic, apply_mica};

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

/// Apply the most native backdrop the OS can provide, best effort:
/// Acrylic (`DWMSBT_TRANSIENTWINDOW`) for the floating-palette glass feel,
/// falling back to Mica (`DWMSBT_MAINWINDOW`) on builds where Acrylic is
/// unavailable.
pub fn apply_mica_vibrancy(handle: RawWindowHandle) -> Result<(), PlatformError> {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    };

    if !matches!(handle, RawWindowHandle::Win32(_)) {
        return Err(PlatformError::UnsupportedWindowHandle);
    }
    let window = RawHandle(handle);

    // 1. Mica (system-tinted translucent) — best on Win11 22H2+.
    // 2. Tinted acrylic (dark glass) — fallback for Win10 / older Win11.
    // 3. Return error — app falls back to opaque Palette.background.
    apply_mica(&window, None)
        .or_else(|_| apply_acrylic(&window, Some((0xE6, 0x10, 0x10, 0x10))))
        .map_err(|e| PlatformError::Win32Failed(format!("backdrop unavailable: {e}")))?;

    if let RawWindowHandle::Win32(h) = handle {
        let hwnd = h.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        // SAFETY: DwmSetWindowAttribute and SetWindowPos call on valid Win32 HWND.
        unsafe {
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

    Ok(())
}

//! System Tray (Notification Area) Icon for Lumos.

use super::wide;
use super::window::hwnd_from;
use crate::PlatformError;
use raw_window_handle::RawWindowHandle;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IDI_APPLICATION, LoadIconW, RegisterWindowMessageW, WM_USER,
};

pub const WM_TRAYICON: u32 = WM_USER + 100;

const ICON_ID: u32 = 1001;

static IS_WANTED: AtomicBool = AtomicBool::new(false);

pub struct SystemTrayIcon {
    hwnd: HWND,
}

impl SystemTrayIcon {
    pub fn create(handle: RawWindowHandle) -> Result<Self, PlatformError> {
        let hwnd = hwnd_from(handle)?;
        if !add(hwnd) {
            return Err(PlatformError::Win32Failed(
                "Shell_NotifyIconW(NIM_ADD) failed".to_string(),
            ));
        }
        IS_WANTED.store(true, Ordering::Relaxed);
        Ok(Self { hwnd })
    }
}

impl Drop for SystemTrayIcon {
    fn drop(&mut self) {
        IS_WANTED.store(false, Ordering::Relaxed);
        let data = icon_data(self.hwnd);
        // SAFETY: Only reads the window and number of the icon.
        unsafe { Shell_NotifyIconW(NIM_DELETE, &raw const data) };
    }
}

/// What Explorer sends to all windows when it starts, with an empty tray.
pub(super) fn taskbar_created() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    // SAFETY: The name is null-terminated and copied by the call.
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) })
}

pub(super) fn restore(hwnd: HWND) {
    if IS_WANTED.load(Ordering::Relaxed) {
        add(hwnd);
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn add(hwnd: HWND) -> bool {
    let mut data = icon_data(hwnd);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = WM_TRAYICON;
    let tip = wide("Lumos");
    data.szTip[..tip.len()].copy_from_slice(&tip);
    // SAFETY: Loads shared icons, which are never freed, and passes complete data.
    unsafe {
        // The build script gives the program's own icon this number.
        let own = std::ptr::without_provenance(1);
        data.hIcon = LoadIconW(GetModuleHandleW(std::ptr::null()), own);
        if data.hIcon.is_null() {
            data.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        }
        Shell_NotifyIconW(NIM_ADD, &raw const data) != 0
    }
}

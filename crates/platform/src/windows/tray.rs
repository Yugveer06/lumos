//! System Tray (Notification Area) Icon for Lumos.

use crate::PlatformError;
use raw_window_handle::RawWindowHandle;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, LoadIconW, WM_USER};

pub const WM_TRAYICON: u32 = WM_USER + 100;

pub struct SystemTrayIcon {
    hwnd: HWND,
    uid: u32,
}

impl SystemTrayIcon {
    pub fn create(handle: RawWindowHandle, tip: &str) -> Result<Self, PlatformError> {
        let hwnd = match handle {
            RawWindowHandle::Win32(h) => h.hwnd.get() as HWND,
            _ => return Err(PlatformError::UnsupportedWindowHandle),
        };

        let uid = 1001u32;
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = uid;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;

        unsafe {
            // The build script gives the program's own icon this number.
            let own = std::ptr::without_provenance(1);
            nid.hIcon = LoadIconW(GetModuleHandleW(std::ptr::null()), own);
            if nid.hIcon.is_null() {
                nid.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
            }
        }

        let tip_wide: Vec<u16> = std::ffi::OsStr::new(tip)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let copy_len = tip_wide.len().min(nid.szTip.len() - 1);
        nid.szTip[..copy_len].copy_from_slice(&tip_wide[..copy_len]);

        let success = unsafe { Shell_NotifyIconW(NIM_ADD, &raw mut nid) != 0 };
        if success {
            Ok(Self { hwnd, uid })
        } else {
            Err(PlatformError::Win32Failed(
                "Shell_NotifyIconW(NIM_ADD) failed".to_string(),
            ))
        }
    }
}

impl Drop for SystemTrayIcon {
    fn drop(&mut self) {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = self.uid;
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &raw mut nid);
        }
    }
}

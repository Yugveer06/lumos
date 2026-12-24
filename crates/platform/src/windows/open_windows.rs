//! Enumerating and focusing other applications' top-level windows.

use crate::{OpenWindowInfo, PlatformError};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SW_RESTORE, SetForegroundWindow,
    ShowWindow, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

pub fn list() -> Result<Vec<OpenWindowInfo>, PlatformError> {
    let mut windows: Vec<OpenWindowInfo> = Vec::new();
    // SAFETY: EnumWindows calls back synchronously, so the borrow behind LPARAM
    // outlives every use.
    let completed = unsafe { EnumWindows(Some(collect_window), (&raw mut windows) as LPARAM) };
    if completed == 0 {
        return Err(PlatformError::Win32Failed("EnumWindows failed".to_string()));
    }
    Ok(windows)
}

pub fn activate(window_id: u64) -> Result<(), PlatformError> {
    let hwnd = window_id as HWND;
    // SAFETY: These calls accept stale handles and report failure.
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Err(PlatformError::Win32Failed(
                "the window was closed".to_string(),
            ));
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        if SetForegroundWindow(hwnd) == 0 {
            return Err(PlatformError::Win32Failed(
                "SetForegroundWindow was refused".to_string(),
            ));
        }
    }
    Ok(())
}

unsafe extern "system" fn collect_window(hwnd: HWND, windows: LPARAM) -> i32 {
    // SAFETY: `list` passes a live, exclusively borrowed Vec.
    let windows = unsafe { &mut *(windows as *mut Vec<OpenWindowInfo>) };
    if let Some(window) = describe_switchable_window(hwnd) {
        windows.push(window);
    }
    1
}

fn describe_switchable_window(hwnd: HWND) -> Option<OpenWindowInfo> {
    let mut title = [0u16; 512];
    let mut process_id = 0;
    // SAFETY: Read-only queries with correctly sized buffers.
    let title_length = unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return None;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let has_owner = !GetWindow(hwnd, GW_OWNER).is_null();
        if style & WS_EX_TOOLWINDOW != 0 || (has_owner && style & WS_EX_APPWINDOW == 0) {
            return None;
        }
        // Suspended store apps and windows on other desktops stay "visible".
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        GetWindowThreadProcessId(hwnd, &raw mut process_id);
        if cloaked != 0 || process_id == GetCurrentProcessId() {
            return None;
        }
        GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32)
    };
    (title_length > 0).then(|| OpenWindowInfo {
        hwnd_id: hwnd as u64,
        title: String::from_utf16_lossy(&title[..title_length as usize]),
        exec_path: process_path(process_id).unwrap_or_default(),
    })
}

pub(super) fn process_path(process_id: u32) -> Option<PathBuf> {
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    // SAFETY: The handle is closed before returning and the buffer length is passed in.
    let succeeded = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id);
        if process.is_null() {
            return None;
        }
        let succeeded =
            QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &raw mut length) != 0;
        CloseHandle(process);
        succeeded
    };
    succeeded.then(|| PathBuf::from(OsString::from_wide(&path[..length as usize])))
}

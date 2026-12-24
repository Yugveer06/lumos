//! Windows platform services implementation.

pub mod app_indexer;
pub mod hotkey;
pub mod icon_extractor;
mod open_windows;
pub mod tray;
pub mod vibrancy;
pub mod window;

use crate::{
    DiscoveredApp, HotkeyHandle, KnownFolder, OpenWindowInfo, PlatformError, PlatformServices,
    WindowBackdrop,
};
use raw_window_handle::RawWindowHandle;
use std::path::{Path, PathBuf};

pub struct WindowsPlatformServices;

impl WindowsPlatformServices {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WindowsPlatformServices {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformServices for WindowsPlatformServices {
    fn discover_applications(&self) -> Result<Vec<DiscoveredApp>, PlatformError> {
        Ok(app_indexer::discover_start_menu_apps())
    }

    fn known_folder_path(&self, folder: KnownFolder) -> Result<Option<PathBuf>, PlatformError> {
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, KF_FLAG_DEFAULT,
            SHGetKnownFolderPath,
        };

        let guid = match folder {
            KnownFolder::Documents => FOLDERID_Documents,
            KnownFolder::Desktop => FOLDERID_Desktop,
            KnownFolder::Downloads => FOLDERID_Downloads,
        };
        let mut path_ptr: *mut u16 = std::ptr::null_mut();
        // SAFETY: SHGetKnownFolderPath writes a CoTaskMem-allocated string to
        // path_ptr; we free it with CoTaskMemFree after converting to a PathBuf.
        let hr = unsafe {
            SHGetKnownFolderPath(
                &raw const guid,
                KF_FLAG_DEFAULT as u32,
                std::ptr::null_mut(),
                &raw mut path_ptr,
            )
        };
        if hr != 0 || path_ptr.is_null() {
            return Ok(None);
        }
        // SAFETY: path_ptr points to a null-terminated UTF-16 string; we only
        // read up to the terminator and never write.
        let mut len = 0;
        while unsafe { *path_ptr.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: path_ptr is a valid null-terminated UTF-16 string owned by us.
        let wide = unsafe { std::slice::from_raw_parts(path_ptr, len) };
        let os_string = <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(wide);
        let path = PathBuf::from(os_string);
        // SAFETY: path_ptr was allocated by CoTaskMemAlloc inside SHGetKnownFolderPath.
        unsafe { CoTaskMemFree(path_ptr.cast()) };
        Ok(Some(path))
    }

    fn register_global_hotkey(
        &self,
        hotkey: &str,
        callback: Box<dyn Fn() + Send + Sync + 'static>,
    ) -> Result<HotkeyHandle, PlatformError> {
        hotkey::register_hotkey(hotkey, callback).map_err(PlatformError::HotkeyFailed)
    }

    fn launch_app(&self, app: &DiscoveredApp) -> Result<(), PlatformError> {
        self.launch_path(&app.exec_path)
    }

    fn launch_path(&self, path: &Path) -> Result<(), PlatformError> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::{
            SEE_MASK_NO_CONSOLE, SHELLEXECUTEINFOW, ShellExecuteExW,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let path_os = path.as_os_str();

        // UWP apps are stored as `shell:AppsFolder\{aumid}` URIs. ShellExecute
        // does not tokenize lpFile, so the URI must go in lpParameters with
        // `explorer.exe` as the host binary.
        let (file_wide, params_wide): (Vec<u16>, Option<Vec<u16>>) = match path_os.to_str() {
            Some(s) if s.starts_with("shell:AppsFolder\\") => (
                std::ffi::OsStr::new("explorer.exe")
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect(),
                Some(
                    s.encode_utf16()
                        .chain(std::iter::once(0))
                        .collect::<Vec<u16>>(),
                ),
            ),
            _ => (
                path_os.encode_wide().chain(std::iter::once(0)).collect(),
                None,
            ),
        };

        let operation_wide: Vec<u16> = std::ffi::OsStr::new("open")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NO_CONSOLE;
        info.lpVerb = operation_wide.as_ptr();
        info.lpFile = file_wide.as_ptr();
        if let Some(params) = &params_wide {
            info.lpParameters = params.as_ptr();
        }
        info.nShow = SW_SHOWNORMAL;

        // SAFETY: ShellExecuteExW is called with zeroed SHELLEXECUTEINFOW struct and valid wide string pointers.
        let res = unsafe { ShellExecuteExW(&raw mut info) };
        if res != 0 {
            Ok(())
        } else {
            Err(PlatformError::LaunchFailed(
                "ShellExecuteExW failed".to_string(),
            ))
        }
    }

    fn reveal_in_file_manager(&self, path: &Path) -> Result<(), PlatformError> {
        match std::process::Command::new("explorer")
            .arg("/select,")
            .arg(path)
            .spawn()
        {
            Ok(_) => Ok(()),
            Err(e) => Err(PlatformError::LaunchFailed(format!(
                "Failed to open Windows Explorer: {e}"
            ))),
        }
    }

    fn get_clipboard_text(&self) -> Result<Option<String>, PlatformError> {
        // Basic Win32 clipboard text read
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, GetClipboardData, OpenClipboard,
        };
        use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
        const CF_UNICODETEXT: u32 = 13;

        // SAFETY: Standard Win32 clipboard APIs. OpenClipboard requires subsequent CloseClipboard call.
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return Ok(None);
            }
            let handle = GetClipboardData(CF_UNICODETEXT);
            if handle.is_null() {
                let _ = CloseClipboard();
                return Ok(None);
            }
            let ptr = GlobalLock(handle).cast::<u16>();
            if ptr.is_null() {
                let _ = CloseClipboard();
                return Ok(None);
            }

            let byte_size = GlobalSize(handle);
            let max_chars = byte_size / std::mem::size_of::<u16>();
            let mut len = 0;
            while len < max_chars && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);

            let _ = GlobalUnlock(handle);
            let _ = CloseClipboard();
            Ok(Some(text))
        }
    }

    fn set_clipboard_text(&self, text: &str) -> Result<(), PlatformError> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::GlobalFree;
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
        };
        use windows_sys::Win32::System::Memory::{
            GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
        };
        const CF_UNICODETEXT: u32 = 13;

        let wide: Vec<u16> = std::ffi::OsStr::new(text)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let bytes_len = wide.len() * std::mem::size_of::<u16>();

        // SAFETY: Allocate global memory for clipboard data and copy wide string.
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return Err(PlatformError::Win32Failed("OpenClipboard failed".into()));
            }
            EmptyClipboard();
            let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes_len);
            if hmem.is_null() {
                let _ = CloseClipboard();
                return Err(PlatformError::Win32Failed("GlobalAlloc failed".into()));
            }
            let ptr = GlobalLock(hmem).cast::<u16>();
            if ptr.is_null() {
                let _ = GlobalFree(hmem);
                let _ = CloseClipboard();
                return Err(PlatformError::Win32Failed("GlobalLock failed".into()));
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            GlobalUnlock(hmem);
            // SetClipboardData takes ownership of hmem on success; on failure
            // the caller still owns it and must free it.
            let set_res = SetClipboardData(CF_UNICODETEXT, hmem.cast());
            let _ = CloseClipboard();
            if set_res.is_null() {
                // SAFETY: Free the global handle we still own after a failed
                // SetClipboardData.
                GlobalFree(hmem);
                return Err(PlatformError::Win32Failed("SetClipboardData failed".into()));
            }
        }
        Ok(())
    }

    fn list_open_windows(&self) -> Result<Vec<OpenWindowInfo>, PlatformError> {
        open_windows::list()
    }

    fn activate_window(&self, window_id: u64) -> Result<(), PlatformError> {
        open_windows::activate(window_id)
    }

    fn apply_window_vibrancy(
        &self,
        handle: RawWindowHandle,
    ) -> Result<WindowBackdrop, PlatformError> {
        vibrancy::apply_window_vibrancy(handle)
    }
}

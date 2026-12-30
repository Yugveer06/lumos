//! Windows platform services implementation.

pub mod app_indexer;
mod audio;
mod chords;
mod clipboard;
mod com;
mod desktop;
mod foreground;
mod glass;
mod hook;
pub mod hotkey;
pub mod icon_extractor;
mod keyboard;
mod open_windows;
mod secret;
mod system;
mod system_settings;
pub mod tray;
pub mod vibrancy;
pub mod window;

use crate::{
    ClipboardCapture, ClipboardData, Content, Corners, DiscoveredApp, Foreground, GlassMotion,
    GlassPane, HotkeyHandle, KnownFolder, OnRecorded, OpenWindowInfo, PlatformError,
    PlatformServices, SuperKey, SystemAppearance, WindowBackdrop,
};
use api::{SettingTarget, SystemAction, WindowsSetting};
use raw_window_handle::RawWindowHandle;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where Windows keeps apps from the Store, by their id.
const APPS_FOLDER: &str = "shell:AppsFolder\\";

pub struct WindowsPlatformServices;

impl PlatformServices for WindowsPlatformServices {
    fn discover_applications(&self) -> Result<Vec<DiscoveredApp>, PlatformError> {
        Ok(app_indexer::discover_start_menu_apps())
    }

    fn known_folder_path(&self, folder: KnownFolder) -> Option<PathBuf> {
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
            return None;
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
        Some(path)
    }

    fn register_global_hotkey(
        &self,
        hotkey: &str,
        callback: Box<dyn Fn() + Send + Sync + 'static>,
    ) -> Result<HotkeyHandle, PlatformError> {
        hotkey::register(hotkey, callback.into()).map_err(PlatformError::HotkeyFailed)
    }

    fn record_hotkeys(&self, super_key: Option<SuperKey>, on_press: Option<OnRecorded>) {
        let super_key = super_key.map(chords::SuperKey::from);
        hook::record(on_press.map(|on_press| {
            let on_chord = move |chord| on_press(hotkey::name(chord));
            (super_key, Arc::new(on_chord) as Arc<_>)
        }));
    }

    fn set_super_key(&self, super_key: Option<SuperKey>) {
        hook::set_super_key(super_key.map(chords::SuperKey::from));
    }

    fn launch_path(&self, path: &Path) -> Result<(), PlatformError> {
        launch(path, "open")
    }

    fn launch_as_administrator(&self, path: &Path) -> Result<(), PlatformError> {
        launch(path, "runas")
    }

    fn currency(&self) -> Option<String> {
        desktop::currency()
    }

    fn appearance(&self) -> SystemAppearance {
        desktop::appearance()
    }

    fn perform(&self, action: SystemAction) -> Result<String, PlatformError> {
        system::perform(action)
    }

    fn recycle_bin(&self) -> (u64, u64) {
        system::recycle_bin()
    }

    fn windows_settings(&self) -> Vec<WindowsSetting> {
        system_settings::read()
    }

    fn open_windows_setting(&self, target: &SettingTarget) -> Result<(), PlatformError> {
        system_settings::open(target)
    }

    fn watch_foreground(&self, on_change: Box<dyn Fn(Foreground) + Send>) {
        foreground::watch(on_change);
    }

    fn accepts_messages(&self) -> bool {
        window::accepts_messages()
    }

    fn style_window(&self, handle: RawWindowHandle, corners: Corners, is_dark: bool) {
        window::style(handle, corners, is_dark);
    }

    fn reveal_in_file_manager(&self, path: &Path) -> Result<(), PlatformError> {
        use std::os::windows::process::CommandExt as _;

        // Explorer also splits its arguments at commas, unless they are quoted.
        let mut selection = std::ffi::OsString::from("/select,\"");
        selection.push(path);
        selection.push("\"");
        std::process::Command::new("explorer")
            .raw_arg(selection)
            .spawn()
            .map(drop)
            .map_err(|e| {
                PlatformError::LaunchFailed(format!("Failed to open Windows Explorer: {e}"))
            })
    }

    fn get_clipboard_text(&self) -> Result<Option<String>, PlatformError> {
        Ok(clipboard::text())
    }

    fn set_clipboard(&self, data: &ClipboardData) -> Result<(), PlatformError> {
        clipboard::set(data)
    }

    fn watch_clipboard(
        &self,
        is_wanted: Box<dyn Fn() -> bool + Send>,
        on_change: Box<dyn Fn(ClipboardCapture) + Send>,
    ) {
        clipboard::watch(is_wanted, on_change);
    }

    fn launches_at_login(&self) -> bool {
        desktop::launches_at_login()
    }

    fn set_launch_at_login(&self, enabled: bool) -> Result<(), PlatformError> {
        desktop::set_launch_at_login(enabled)
    }

    fn encrypt(&self, text: &str) -> Option<String> {
        secret::encrypt(text)
    }

    fn decrypt(&self, encrypted: &str) -> Option<String> {
        secret::decrypt(encrypted)
    }

    fn protect(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        secret::protect(bytes)
    }

    fn unprotect(&self, protected: &[u8]) -> Option<Vec<u8>> {
        secret::unprotect(protected)
    }

    fn pick_folder(&self, title: &str) -> Option<PathBuf> {
        desktop::pick_folder(title)
    }

    fn paste_into_active_app(&self) {
        clipboard::paste_into_active_app();
    }

    fn paste_text(&self, text: &str) {
        clipboard::paste_text(text.to_string());
    }

    fn list_open_windows(&self) -> Result<Vec<OpenWindowInfo>, PlatformError> {
        open_windows::list()
    }

    fn activate_window(&self, window_id: u64) -> Result<(), PlatformError> {
        open_windows::activate(window_id)
    }

    fn set_window_clear(&self, handle: RawWindowHandle, is_clear: bool) {
        vibrancy::set_clear(handle, is_clear);
    }

    fn set_glass(
        &self,
        handle: RawWindowHandle,
        panes: &[GlassPane],
        motion: GlassMotion,
    ) -> Result<(), PlatformError> {
        glass::set(handle, panes, motion)
    }

    fn show_glass_of(&self, content: Content) {
        glass::show(content);
    }

    fn shrink_glass(&self, by: f32) {
        glass::shrink(by);
    }

    fn apply_window_vibrancy(
        &self,
        handle: RawWindowHandle,
    ) -> Result<WindowBackdrop, PlatformError> {
        vibrancy::apply_window_vibrancy(handle)
    }
}

/// Null-terminated, as Windows expects it.
fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    let text = text.as_ref();
    text.encode_wide().chain(std::iter::once(0)).collect()
}

fn launch(path: &Path, verb: &str) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NO_CONSOLE, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    // UWP apps are stored as `shell:AppsFolder\{aumid}` URIs. ShellExecute
    // does not tokenize lpFile, so the URI must go in lpParameters with
    // `explorer.exe` as the host binary.
    let (file, parameters) = match path.to_str() {
        Some(uri) if uri.starts_with(APPS_FOLDER) => (wide("explorer.exe"), Some(wide(uri))),
        _ => (wide(path), None),
    };
    let verb = wide(verb);

    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NO_CONSOLE | SEE_MASK_FLAG_NO_UI;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    if let Some(parameters) = &parameters {
        info.lpParameters = parameters.as_ptr();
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

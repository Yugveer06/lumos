//! Platform abstraction: `PlatformServices` trait with windows/linux/macos implementations.

#[cfg(target_os = "windows")]
pub mod windows;

mod error;
pub mod image;
pub use error::PlatformError;

use raw_window_handle::RawWindowHandle;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppType {
    Win32,
    Uwp,
    Portable,
    Steam,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredApp {
    pub id: String,
    pub name: String,
    pub exec_path: PathBuf,
    pub icon_path: Option<PathBuf>,
    pub app_type: AppType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownFolder {
    Documents,
    Desktop,
    Downloads,
}

/// Material applied to the native window backdrop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowBackdrop {
    /// Windows Acrylic backdrop (translucent blur behind).
    Acrylic,
    /// Windows Mica backdrop (subtle desktop-tinted material).
    Mica,
    /// Solid opaque background (system/theme surface fallback).
    Solid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardData {
    Text(String),
    Image(image::RgbaImage),
    Files(Vec<PathBuf>),
}

#[derive(Debug, Clone)]
pub struct ClipboardCapture {
    pub data: ClipboardData,
    /// Executable of the program that copied it.
    pub source: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct OpenWindowInfo {
    pub hwnd_id: u64,
    pub title: String,
    pub exec_path: PathBuf,
}

#[derive(Debug)]
pub struct HotkeyHandle {
    pub id: u32,
    thread_id: u32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl HotkeyHandle {
    #[cfg(target_os = "windows")]
    pub(crate) fn new(id: u32, thread_id: u32, thread: std::thread::JoinHandle<()>) -> Self {
        Self {
            id,
            thread_id,
            thread: Some(thread),
        }
    }

    #[cfg(target_os = "windows")]
    fn request_quit(&self) {
        // SAFETY: PostThreadMessageW posts WM_QUIT to the hotkey message loop thread.
        // Thread ID is valid as long as the hotkey thread is alive.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                self.thread_id,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_QUIT,
                0,
                0,
            );
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn request_quit(&self) {
        let _ = self.thread_id;
    }
}

impl Drop for HotkeyHandle {
    fn drop(&mut self) {
        self.request_quit();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemAppearance {
    pub is_dark: bool,
    /// Red, green and blue.
    pub accent: Option<[u8; 3]>,
    /// `false` when the user asked Windows for less motion.
    pub has_motion: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corners {
    Square,
    Small,
    Round,
}

pub trait PlatformServices: Send + Sync {
    /// Enumerate all installed applications asynchronously/synchronously.
    fn discover_applications(&self) -> Result<Vec<DiscoveredApp>, PlatformError>;

    /// Resolve a well-known OS folder (Documents, Desktop, Downloads) to its
    /// absolute path. Returns `Ok(None)` when the folder does not exist on
    /// this system (or the platform does not define it).
    fn known_folder_path(&self, folder: KnownFolder) -> Result<Option<PathBuf>, PlatformError>;

    /// Register global activation hotkey (e.g. Alt+Space).
    fn register_global_hotkey(
        &self,
        hotkey: &str,
        callback: Box<dyn Fn() + Send + Sync + 'static>,
    ) -> Result<HotkeyHandle, PlatformError>;

    /// Launch application by `DiscoveredApp`.
    fn launch_app(&self, app: &DiscoveredApp) -> Result<(), PlatformError>;

    /// Launch arbitrary executable or file path.
    fn launch_path(&self, path: &Path) -> Result<(), PlatformError>;

    /// Launch a program with administrator rights, which Windows asks about.
    fn launch_as_administrator(&self, path: &Path) -> Result<(), PlatformError>;

    /// The light or dark mode and accent colour chosen in Windows.
    fn appearance(&self) -> SystemAppearance;

    /// Reveal a file in the OS file manager (e.g. Explorer's `/select,`).
    fn reveal_in_file_manager(&self, path: &Path) -> Result<(), PlatformError>;

    /// Clipboard history monitoring & management
    fn get_clipboard_text(&self) -> Result<Option<String>, PlatformError>;
    fn set_clipboard(&self, data: &ClipboardData) -> Result<(), PlatformError>;
    fn set_clipboard_text(&self, text: &str) -> Result<(), PlatformError> {
        self.set_clipboard(&ClipboardData::Text(text.to_string()))
    }
    /// Calls back on a background thread whenever another program or Lumos
    /// copies something that is not marked private.
    fn watch_clipboard(&self, on_change: Box<dyn Fn(ClipboardCapture) + Send>);
    fn launches_at_login(&self) -> bool;
    fn set_launch_at_login(&self, enabled: bool) -> Result<(), PlatformError>;
    /// Shows the system dialog; blocks until the user is done.
    fn pick_folder(&self, title: &str) -> Option<PathBuf>;

    /// Pastes into whichever program takes focus after Lumos hides.
    fn paste_into_active_app(&self);
    /// Like [`Self::paste_into_active_app`], but with this text, and puts back
    /// what was in the clipboard.
    fn paste_text(&self, text: &str);

    /// Window Manager integration
    /// Windows a user would expect in Alt+Tab, front to back, without our own.
    fn list_open_windows(&self) -> Result<Vec<OpenWindowInfo>, PlatformError>;
    fn activate_window(&self, window_id: u64) -> Result<(), PlatformError>;

    /// Corners, and whether what Windows draws around the window is dark.
    fn style_window(&self, handle: RawWindowHandle, corners: Corners, is_dark: bool);

    /// Apply native OS window vibrancy/backdrop effects with fallback order:
    /// Acrylic -> Mica -> Solid.
    fn apply_window_vibrancy(
        &self,
        handle: RawWindowHandle,
    ) -> Result<WindowBackdrop, PlatformError>;
}

/// Create default platform services implementation for the current OS.
pub fn create_platform_services() -> Box<dyn PlatformServices> {
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsPlatformServices::new())
    }
    #[cfg(not(target_os = "windows"))]
    {
        struct DummyPlatform;
        impl PlatformServices for DummyPlatform {
            fn discover_applications(&self) -> Result<Vec<DiscoveredApp>, PlatformError> {
                Ok(Vec::new())
            }
            fn known_folder_path(
                &self,
                _folder: KnownFolder,
            ) -> Result<Option<PathBuf>, PlatformError> {
                Ok(None)
            }
            fn register_global_hotkey(
                &self,
                _hotkey: &str,
                _callback: Box<dyn Fn() + Send + Sync + 'static>,
            ) -> Result<HotkeyHandle, PlatformError> {
                Err(PlatformError::HotkeyFailed(
                    "Hotkeys not implemented on non-windows platform".to_string(),
                ))
            }
            fn launch_app(&self, _app: &DiscoveredApp) -> Result<(), PlatformError> {
                Err(PlatformError::LaunchFailed(
                    "App launch not implemented on non-windows platform".to_string(),
                ))
            }
            fn launch_path(&self, _path: &Path) -> Result<(), PlatformError> {
                Err(PlatformError::LaunchFailed(
                    "Path launch not implemented on non-windows platform".to_string(),
                ))
            }
            fn reveal_in_file_manager(&self, _path: &Path) -> Result<(), PlatformError> {
                Err(PlatformError::LaunchFailed(
                    "File manager reveal not implemented on non-windows platform".to_string(),
                ))
            }
            fn launch_as_administrator(&self, path: &Path) -> Result<(), PlatformError> {
                self.launch_path(path)
            }
            fn appearance(&self) -> SystemAppearance {
                SystemAppearance {
                    is_dark: true,
                    accent: None,
                    has_motion: true,
                }
            }
            fn style_window(&self, _handle: RawWindowHandle, _corners: Corners, _is_dark: bool) {}
            fn get_clipboard_text(&self) -> Result<Option<String>, PlatformError> {
                Ok(None)
            }
            fn set_clipboard(&self, _data: &ClipboardData) -> Result<(), PlatformError> {
                Ok(())
            }
            fn watch_clipboard(&self, _on_change: Box<dyn Fn(ClipboardCapture) + Send>) {}
            fn paste_into_active_app(&self) {}
            fn paste_text(&self, _text: &str) {}
            fn launches_at_login(&self) -> bool {
                false
            }
            fn set_launch_at_login(&self, _enabled: bool) -> Result<(), PlatformError> {
                Ok(())
            }
            fn pick_folder(&self, _title: &str) -> Option<PathBuf> {
                None
            }
            fn list_open_windows(&self) -> Result<Vec<OpenWindowInfo>, PlatformError> {
                Ok(Vec::new())
            }
            fn activate_window(&self, _window_id: u64) -> Result<(), PlatformError> {
                Ok(())
            }
            fn apply_window_vibrancy(
                &self,
                _handle: RawWindowHandle,
            ) -> Result<WindowBackdrop, PlatformError> {
                Ok(WindowBackdrop::Solid)
            }
        }
        Box::new(DummyPlatform)
    }
}

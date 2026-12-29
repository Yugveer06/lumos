//! Platform abstraction: `PlatformServices` trait, implemented for Windows. Elsewhere it does nothing yet.

#[cfg(target_os = "windows")]
pub mod windows;

mod error;
pub mod image;
pub use error::PlatformError;

use api::{SettingTarget, SystemAction, WindowsSetting};
use raw_window_handle::RawWindowHandle;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppType {
    Win32,
    Uwp,
    Portable,
    Steam,
}

/// Given to Lumos when it starts at login, so that it does not open.
pub const BACKGROUND_ARGUMENT: &str = "--background";

/// Starts the id of an entry of the Start Menu; the path of its file follows.
pub const START_MENU_ID: &str = "win32:";

/// What to open to start an application. A shortcut also holds the arguments
/// and the folder that its program is started with.
pub fn launch_target<'a>(app_id: &'a str, exec_path: &'a str) -> &'a Path {
    Path::new(app_id.strip_prefix(START_MENU_ID).unwrap_or(exec_path))
}

#[derive(Debug, Clone)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowBackdrop {
    /// Windows Acrylic backdrop (translucent blur behind).
    Acrylic,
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

/// The shortcut works until this is dropped.
#[derive(Debug)]
pub struct HotkeyHandle {
    #[cfg(target_os = "windows")]
    _registration: windows::hotkey::Registration,
}

#[cfg(target_os = "windows")]
impl HotkeyHandle {
    pub(crate) fn new(registration: windows::hotkey::Registration) -> Self {
        Self {
            _registration: registration,
        }
    }
}

/// Gets the name of a pressed shortcut, or nothing if it cannot be used.
pub type OnRecorded = Box<dyn Fn(Option<String>) + Send + Sync>;

/// The key that stands for Ctrl, Alt, Shift and Win together while it is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuperKey {
    pub key: SuperKeyChoice,
    pub tap: SuperKeyTap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuperKeyChoice {
    CapsLock,
    RightCtrl,
    RightShift,
}

/// What the super key does when it is pressed alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuperKeyTap {
    Nothing,
    Escape,
    CapsLock,
}

/// The program that the user is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foreground {
    pub program: PathBuf,
    /// Its window covers a whole screen.
    pub covers_screen: bool,
    /// It draws to the screen without Windows in between, as only games do.
    pub owns_screen: bool,
    /// Windows itself has seen it as a game.
    pub is_known_game: bool,
}

/// The shades of the accent colour that Windows gives its own controls, as red,
/// green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemAccent {
    pub on_dark: [u8; 3],
    pub on_light: [u8; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemAppearance {
    pub is_dark: bool,
    pub accent: Option<SystemAccent>,
    /// `false` when the user asked Windows for less motion.
    pub has_motion: bool,
    pub has_transparency: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corners {
    Square,
    Small,
    Round,
}

/// Part of the launcher that blurs what is behind it. Lengths are in pixels at
/// a scale of 100 %, times in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassPane {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub entrance: PaneEntrance,
    pub delay: f32,
    pub time: PaneTime,
    /// Its top moves down when there are few results.
    pub can_shrink: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneTime {
    Always,
    /// Also without a single result.
    List,
    Results,
    Page,
}

/// What the launcher shows below its search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    Nothing,
    Results,
    /// A grid, a form or details.
    Page,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneEntrance {
    None,
    Rise,
    Fall,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassMotion {
    pub time: f32,
    pub distance: f32,
    pub goes_too_far: bool,
}

pub trait PlatformServices: Send + Sync {
    /// Enumerate all installed applications.
    fn discover_applications(&self) -> Result<Vec<DiscoveredApp>, PlatformError>;

    /// Resolve a well-known OS folder (Documents, Desktop, Downloads) to its
    /// absolute path. Returns `None` when the folder does not exist on
    /// this system (or the platform does not define it).
    fn known_folder_path(&self, folder: KnownFolder) -> Option<PathBuf>;

    /// Register a global shortcut, such as `Alt+Space`, `Super+C` or only `Win`.
    fn register_global_hotkey(
        &self,
        hotkey: &str,
        callback: Box<dyn Fn() + Send + Sync + 'static>,
    ) -> Result<HotkeyHandle, PlatformError>;

    /// Tells which shortcuts with the super key or the Windows key are pressed,
    /// instead of running them, until this is called with `None`.
    fn record_hotkeys(&self, _super_key: Option<SuperKey>, _on_press: Option<OnRecorded>) {}
    /// `None` makes it an ordinary key again.
    fn set_super_key(&self, _super_key: Option<SuperKey>) {}

    /// Launch arbitrary executable or file path.
    fn launch_path(&self, path: &Path) -> Result<(), PlatformError>;

    /// Launch a program with administrator rights, which Windows asks about.
    fn launch_as_administrator(&self, path: &Path) -> Result<(), PlatformError>;

    /// The light or dark mode and accent colour chosen in Windows.
    fn appearance(&self) -> SystemAppearance;

    /// Code of the currency used where the user lives, such as `EUR`.
    fn currency(&self) -> Option<String>;

    /// Reveal a file in the OS file manager (e.g. Explorer's `/select,`).
    fn reveal_in_file_manager(&self, path: &Path) -> Result<(), PlatformError>;

    fn get_clipboard_text(&self) -> Result<Option<String>, PlatformError>;
    fn set_clipboard(&self, data: &ClipboardData) -> Result<(), PlatformError>;
    fn set_clipboard_text(&self, text: &str) -> Result<(), PlatformError> {
        self.set_clipboard(&ClipboardData::Text(text.to_string()))
    }
    /// Calls back on a background thread whenever another program or Lumos
    /// copies something that is not marked private.
    fn watch_clipboard(
        &self,
        is_wanted: Box<dyn Fn() -> bool + Send>,
        on_change: Box<dyn Fn(ClipboardCapture) + Send>,
    );
    fn launches_at_login(&self) -> bool;
    fn set_launch_at_login(&self, enabled: bool) -> Result<(), PlatformError>;
    /// Text that only this user of this computer can turn back with [`Self::decrypt`].
    fn encrypt(&self, text: &str) -> Option<String>;
    fn decrypt(&self, encrypted: &str) -> Option<String>;
    /// Like [`Self::encrypt`], for contents of any kind and size.
    fn protect(&self, bytes: &[u8]) -> Option<Vec<u8>>;
    fn unprotect(&self, protected: &[u8]) -> Option<Vec<u8>>;
    /// Shows the system dialog; blocks until the user is done.
    fn pick_folder(&self, title: &str) -> Option<PathBuf>;

    /// Pastes into whichever program takes focus after Lumos hides.
    fn paste_into_active_app(&self);
    /// Like [`Self::paste_into_active_app`], but with this text, and puts back
    /// what was in the clipboard.
    fn paste_text(&self, text: &str);

    /// Windows a user would expect in Alt+Tab, front to back, without our own.
    fn list_open_windows(&self) -> Result<Vec<OpenWindowInfo>, PlatformError>;
    fn activate_window(&self, window_id: u64) -> Result<(), PlatformError>;

    /// Returns what to tell the user; empty if it can be seen or heard anyway.
    fn perform(&self, _action: SystemAction) -> Result<String, PlatformError> {
        Err(PlatformError::Unsupported)
    }
    /// How many things the recycle bin holds, and their bytes.
    fn recycle_bin(&self) -> (u64, u64) {
        (0, 0)
    }

    /// What Windows Settings and Control Panel can open on its own. Takes seconds.
    fn windows_settings(&self) -> Vec<WindowsSetting> {
        Vec::new()
    }
    fn open_windows_setting(&self, _target: &SettingTarget) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported)
    }

    /// Calls back on a background thread whenever the user goes to another
    /// program, or that one starts to fill the screen.
    fn watch_foreground(&self, _on_change: Box<dyn Fn(Foreground) + Send>) {}

    /// Whether something may appear on the screen that the user did not ask for.
    fn accepts_messages(&self) -> bool {
        true
    }

    /// Corners, and whether what Windows draws around the window is dark.
    fn style_window(&self, handle: RawWindowHandle, corners: Corners, is_dark: bool);

    /// Lets what is behind a window show unchanged where it draws nothing, or
    /// blurs it again.
    fn set_window_clear(&self, _handle: RawWindowHandle, _is_clear: bool) {}

    /// Blurs what is behind these parts of a clear window, or nothing any more.
    fn set_glass(
        &self,
        _handle: RawWindowHandle,
        panes: &[GlassPane],
        _motion: GlassMotion,
    ) -> Result<(), PlatformError> {
        if panes.is_empty() {
            Ok(())
        } else {
            Err(PlatformError::Unsupported)
        }
    }
    /// Shows only the glass that is there with this.
    fn show_glass_of(&self, _content: Content) {}
    /// Moves the top of the glass that can shrink down by this much.
    fn shrink_glass(&self, _by: f32) {}

    /// Apply native OS window vibrancy/backdrop effects.
    fn apply_window_vibrancy(
        &self,
        handle: RawWindowHandle,
    ) -> Result<WindowBackdrop, PlatformError>;
}

/// Create default platform services implementation for the current OS.
pub fn create_platform_services() -> Box<dyn PlatformServices> {
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsPlatformServices)
    }
    #[cfg(not(target_os = "windows"))]
    {
        struct DummyPlatform;
        impl PlatformServices for DummyPlatform {
            fn discover_applications(&self) -> Result<Vec<DiscoveredApp>, PlatformError> {
                Ok(Vec::new())
            }
            fn known_folder_path(&self, _folder: KnownFolder) -> Option<PathBuf> {
                None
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
            fn currency(&self) -> Option<String> {
                None
            }
            fn appearance(&self) -> SystemAppearance {
                SystemAppearance {
                    is_dark: true,
                    accent: None,
                    has_motion: true,
                    has_transparency: false,
                }
            }
            fn style_window(&self, _handle: RawWindowHandle, _corners: Corners, _is_dark: bool) {}
            fn get_clipboard_text(&self) -> Result<Option<String>, PlatformError> {
                Ok(None)
            }
            fn set_clipboard(&self, _data: &ClipboardData) -> Result<(), PlatformError> {
                Ok(())
            }
            fn watch_clipboard(
                &self,
                _is_wanted: Box<dyn Fn() -> bool + Send>,
                _on_change: Box<dyn Fn(ClipboardCapture) + Send>,
            ) {
            }
            fn paste_into_active_app(&self) {}
            fn paste_text(&self, _text: &str) {}
            fn launches_at_login(&self) -> bool {
                false
            }
            fn set_launch_at_login(&self, _enabled: bool) -> Result<(), PlatformError> {
                Ok(())
            }
            fn encrypt(&self, _text: &str) -> Option<String> {
                None
            }
            fn decrypt(&self, _encrypted: &str) -> Option<String> {
                None
            }
            fn protect(&self, _bytes: &[u8]) -> Option<Vec<u8>> {
                None
            }
            fn unprotect(&self, _protected: &[u8]) -> Option<Vec<u8>> {
                None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_menu_entries_start_through_their_shortcut() {
        let (shortcut, program) = (r"C:\Menu\Discord.lnk", r"C:\Discord\Update.exe");
        let id = format!("{START_MENU_ID}{shortcut}");
        assert_eq!(launch_target(&id, program), Path::new(shortcut));
        assert_eq!(launch_target("sys:Notepad", program), Path::new(program));
    }
}

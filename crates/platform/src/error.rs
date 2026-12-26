//! Typed error type for platform services.

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("unsupported window handle: expected Win32")]
    UnsupportedWindowHandle,
    #[error("Win32 call failed: {0}")]
    Win32Failed(String),
    #[error("hotkey registration failed: {0}")]
    HotkeyFailed(String),
    #[error("launch failed: {0}")]
    LaunchFailed(String),
    /// In words for the user.
    #[error("{0}")]
    Refused(String),
    #[error("This does not work on this system yet")]
    Unsupported,
}

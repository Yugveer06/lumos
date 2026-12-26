//! Starting with Windows, and the system folder picker.

use super::icon_extractor::ComGuard;
use super::wide;
use crate::{BACKGROUND_ARGUMENT, PlatformError, SystemAppearance};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW,
    RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::UI::Shell::{
    BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, SHBrowseForFolderW, SHGetPathFromIDListW,
};

use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
};
use windows_sys::core::BOOL;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "Lumos";

/// This executable, quoted for spaces.
fn own_command() -> Result<OsString, PlatformError> {
    let program = std::env::current_exe()
        .map_err(|e| PlatformError::Win32Failed(format!("own path unknown: {e}")))?;
    let mut command = OsString::from("\"");
    command.push(program);
    command.push("\"");
    Ok(command)
}

/// The command Windows runs at login.
fn login_command() -> Result<Vec<u16>, PlatformError> {
    let mut command = own_command()?;
    command.push(" ");
    command.push(BACKGROUND_ARGUMENT);
    Ok(wide(command))
}

pub(super) fn number(key: &str, value: &str) -> Option<u32> {
    let mut stored = 0u32;
    let mut size = size_of_val(&stored) as u32;
    // SAFETY: The size passed matches the buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(value).as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut stored).cast(),
            &raw mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(stored)
}

pub(super) fn set_number(key: &str, name: &str, value: u32) -> Result<(), PlatformError> {
    // SAFETY: Null-terminated names, and the size of the value.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            REG_DWORD,
            (&raw const value).cast(),
            size_of::<u32>() as u32,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(PlatformError::Refused("Windows refused the change".into()))
    }
}

pub fn appearance() -> SystemAppearance {
    const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
    let accent = number("Software\\Microsoft\\Windows\\DWM", "AccentColor");
    SystemAppearance {
        is_dark: number(PERSONALIZE, "AppsUseLightTheme") == Some(0),
        accent: accent.map(|abgr| {
            let [red, green, blue, _] = abgr.to_le_bytes();
            [red, green, blue]
        }),
        has_motion: has_motion(),
        has_transparency: number(PERSONALIZE, "EnableTransparency") != Some(0),
    }
}

fn has_motion() -> bool {
    let mut enabled: BOOL = 1;
    // SAFETY: This query writes one BOOL.
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut enabled).cast(), 0) };
    enabled != 0
}

/// Whether this very executable starts at login; a moved copy does not count.
pub fn launches_at_login() -> bool {
    let mut stored = [0u16; 1024];
    let mut size = size_of_val(&stored) as u32;
    // SAFETY: The size passed matches the buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(RUN_VALUE).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            stored.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    let stored = &stored[..size as usize / 2];
    // Versions up to 0.4.1 stored only the executable.
    let known = [login_command(), own_command().map(wide)];
    known.iter().flatten().any(|command| stored == command)
}

pub fn set_launch_at_login(enabled: bool) -> Result<(), PlatformError> {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    // SAFETY: Null-terminated names, and a byte length matching the command.
    let status = unsafe {
        if enabled {
            let command = login_command()?;
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                command.as_ptr().cast(),
                size_of_val(command.as_slice()) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr())
        }
    };
    if status == ERROR_SUCCESS || (!enabled && status == ERROR_FILE_NOT_FOUND) {
        Ok(())
    } else {
        Err(PlatformError::Win32Failed(format!(
            "changing the login entry failed: {status}"
        )))
    }
}

/// Blocks until the user chose a folder or cancelled.
pub fn pick_folder(title: &str) -> Option<PathBuf> {
    let _com = ComGuard::new();
    let title = wide(title);
    let mut path = [0u16; 1024];
    // SAFETY: The strings outlive the dialog, SHGetPathFromIDListW writes at
    // most MAX_PATH units, and the returned list is freed once.
    unsafe {
        let mut dialog: BROWSEINFOW = std::mem::zeroed();
        dialog.lpszTitle = title.as_ptr();
        dialog.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        let chosen = SHBrowseForFolderW(&raw const dialog);
        if chosen.is_null() {
            return None;
        }
        let found = SHGetPathFromIDListW(chosen, path.as_mut_ptr());
        CoTaskMemFree(chosen.cast_const().cast());
        if found == 0 {
            return None;
        }
    }
    let length = path.iter().position(|unit| *unit == 0)?;
    Some(PathBuf::from(OsString::from_wide(&path[..length])))
}

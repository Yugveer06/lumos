//! Starting with Windows, and the system folder picker.

use super::icon_extractor::ComGuard;
use super::wide;
use crate::{BACKGROUND_ARGUMENT, PlatformError, SystemAccent, SystemAppearance};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::Globalization::{GEO_CURRENCYCODE, GetGeoInfoEx, GetUserDefaultGeoName};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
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
    SystemAppearance {
        is_dark: number(PERSONALIZE, "AppsUseLightTheme") == Some(0),
        accent: accent_palette().map(shades).or_else(window_accent),
        has_motion: has_motion(),
        has_transparency: number(PERSONALIZE, "EnableTransparency") != Some(0),
    }
}

/// Goes by the country, as many people prefer how another one writes dates.
pub fn currency() -> Option<String> {
    let mut country = [0u16; 16];
    let mut code = [0u16; 9];
    // SAFETY: The lengths match the buffers, and the name is null-terminated
    // as soon as it is found.
    let length = unsafe {
        if GetUserDefaultGeoName(country.as_mut_ptr(), country.len() as i32) == 0 {
            return None;
        }
        GetGeoInfoEx(
            country.as_ptr(),
            GEO_CURRENCYCODE,
            code.as_mut_ptr(),
            code.len() as i32,
        )
    };
    let length = usize::try_from(length).ok()?.checked_sub(1)?;
    String::from_utf16(&code[..length]).ok()
}

/// Red, green, blue and an unused byte for each shade: three lighter ones from
/// the lightest, the chosen colour, three darker ones, and an unrelated colour.
type AccentPalette = [[u8; 4]; 8];

fn accent_palette() -> Option<AccentPalette> {
    let mut stored = AccentPalette::default();
    let mut size = size_of_val(&stored) as u32;
    // SAFETY: The size passed matches the buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent").as_ptr(),
            wide("AccentPalette").as_ptr(),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            stored.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    (status == ERROR_SUCCESS && size as usize == size_of_val(&stored)).then_some(stored)
}

fn shades(palette: AccentPalette) -> SystemAccent {
    let [_, [r, g, b, _], _, _, [dark_r, dark_g, dark_b, _], ..] = palette;
    SystemAccent {
        on_dark: [r, g, b],
        on_light: [dark_r, dark_g, dark_b],
    }
}

/// The colour of window frames, which can differ from that of controls.
fn window_accent() -> Option<SystemAccent> {
    let abgr = number("Software\\Microsoft\\Windows\\DWM", "AccentColor")?;
    let [red, green, blue, _] = abgr.to_le_bytes();
    Some(SystemAccent {
        on_dark: [red, green, blue],
        on_light: [red, green, blue],
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_get_the_shades_windows_gives_its_own() {
        let palette = [
            0xF9AB_9E00_u32,
            0xF288_8000,
            0xE54A_4B00,
            0xE032_3700,
            0xC91E_2300,
            0x9917_1A00,
            0x6709_0A00,
            0x8817_9800,
        ];
        let accent = shades(palette.map(u32::to_be_bytes));
        assert_eq!(accent.on_dark, [0xF2, 0x88, 0x80]);
        assert_eq!(accent.on_light, [0xC9, 0x1E, 0x23]);
    }
}

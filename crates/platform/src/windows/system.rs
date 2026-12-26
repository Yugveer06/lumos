//! Power, sound, media and settings of the computer.

use super::desktop::{number, set_number};
use super::icon_extractor::ComGuard;
use super::{audio, keyboard, launch, wide};
use crate::PlatformError;
use api::SystemAction;
use std::os::windows::process::CommandExt as _;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use std::{ptr, thread};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Power::{IsPwrHibernateAllowed, SetSuspendState};
use windows_sys::Win32::System::Shutdown::LockWorkStation;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_D, VK_LWIN, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_VOLUME_DOWN,
    VK_VOLUME_MUTE, VK_VOLUME_UP,
};
use windows_sys::Win32::UI::Shell::{
    SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHQUERYRBINFO,
    SHQueryRecycleBinW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, HWND_BROADCAST, PostMessageW, SC_MONITORPOWER, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_COMMAND, WM_SETTINGCHANGE, WM_SYSCOMMAND,
};

/// The key that chose the action is still down, and letting go of it would
/// wake the computer again.
const KEY_RELEASE: Duration = Duration::from_millis(600);

pub fn perform(action: SystemAction) -> Result<String, PlatformError> {
    match action {
        SystemAction::LockScreen => lock()?,
        SystemAction::Sleep => {
            thread::spawn(|| {
                thread::sleep(KEY_RELEASE);
                // SAFETY: Takes three plain values. Returns after waking up.
                if !unsafe { SetSuspendState(false, false, false) } {
                    // Newer notebooks have no such state, and sleep with the display.
                    turn_off_displays();
                }
            });
        }
        SystemAction::Hibernate => {
            // SAFETY: Plain query.
            if !unsafe { IsPwrHibernateAllowed() } {
                let reason = "Hibernation is turned off in Windows";
                return Err(PlatformError::Refused(reason.to_string()));
            }
            thread::spawn(|| {
                thread::sleep(KEY_RELEASE);
                // SAFETY: Takes three plain values. Returns after waking up.
                unsafe { SetSuspendState(true, false, false) }
            });
        }
        SystemAction::ShutDown => shut_down(&["/s", "/hybrid", "/t", "0"])?,
        SystemAction::Restart => shut_down(&["/r", "/t", "0"])?,
        SystemAction::LogOut => shut_down(&["/l"])?,
        SystemAction::TurnOffDisplays => {
            thread::spawn(|| {
                thread::sleep(KEY_RELEASE);
                turn_off_displays();
            });
        }
        SystemAction::ToggleMute => press(&[VK_VOLUME_MUTE]),
        SystemAction::VolumeUp => press(&[VK_VOLUME_UP]),
        SystemAction::VolumeDown => press(&[VK_VOLUME_DOWN]),
        SystemAction::SetVolume(percent) => {
            audio::set_volume(percent)?;
            return Ok("Done".to_string());
        }
        SystemAction::ToggleMicrophone => {
            let is_on = audio::toggle_microphone()?;
            return Ok(if is_on { "On" } else { "Off" }.to_string());
        }
        SystemAction::PlayPause => press(&[VK_MEDIA_PLAY_PAUSE]),
        SystemAction::NextTrack => press(&[VK_MEDIA_NEXT_TRACK]),
        SystemAction::PreviousTrack => press(&[VK_MEDIA_PREV_TRACK]),
        SystemAction::ToggleDarkMode => toggle_dark_mode()?,
        SystemAction::ShowDesktop => press(&[VK_LWIN, VK_D]),
        SystemAction::OpenRecycleBin => launch(Path::new("shell:RecycleBinFolder"), "open")?,
        SystemAction::EmptyRecycleBin => {
            empty_recycle_bin()?;
            return Ok("Emptied".to_string());
        }
        SystemAction::ToggleHiddenFiles => {
            let are_shown = toggle_hidden_files()?;
            return Ok(if are_shown { "Shown" } else { "Hidden" }.to_string());
        }
    }
    Ok(String::new())
}

/// On a thread of its own, because it can wait for the user to let go of a key.
fn press(keys: &'static [u16]) {
    thread::spawn(|| keyboard::press(keys));
}

fn lock() -> Result<(), PlatformError> {
    // SAFETY: Takes nothing.
    if unsafe { LockWorkStation() } == 0 {
        return Err(PlatformError::Refused(
            "Windows did not lock the screen".into(),
        ));
    }
    Ok(())
}

/// Programs with unsaved work can still object this way.
fn shut_down(arguments: &[&str]) -> Result<(), PlatformError> {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    Command::new(Path::new(&windows).join("System32\\shutdown.exe"))
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(drop)
        .map_err(|e| PlatformError::Refused(e.to_string()))
}

fn turn_off_displays() {
    const OFF: isize = 2;
    // SAFETY: Posts plain numbers to all windows.
    unsafe { PostMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER as usize, OFF) };
}

fn toggle_dark_mode() -> Result<(), PlatformError> {
    const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
    let light = u32::from(number(PERSONALIZE, "AppsUseLightTheme") == Some(0));
    for value in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
        set_number(PERSONALIZE, value, light)?;
    }
    thread::spawn(|| {
        const PATIENCE_MS: u32 = 200;
        let changed = wide("ImmersiveColorSet");
        // SAFETY: The text outlives the call, which waits for the windows.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                changed.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                PATIENCE_MS,
                ptr::null_mut(),
            )
        };
    });
    Ok(())
}

/// Returns whether hidden files are shown now.
fn toggle_hidden_files() -> Result<bool, PlatformError> {
    const ADVANCED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
    const SHOWN: u32 = 1;
    const HIDDEN: u32 = 2;
    /// What F5 stands for in Explorer.
    const REFRESH: usize = 41504;
    let are_shown = number(ADVANCED, "Hidden") != Some(SHOWN);
    set_number(ADVANCED, "Hidden", if are_shown { SHOWN } else { HIDDEN })?;
    let refresh = |window: HWND| {
        // SAFETY: Posts plain numbers; a window that is gone is an error.
        unsafe { PostMessageW(window, WM_COMMAND, REFRESH, 0) }
    };
    for window in windows_of_class(ptr::null_mut(), "CabinetWClass") {
        refresh(window);
    }
    for desktop in windows_of_class(ptr::null_mut(), "Progman") {
        for view in windows_of_class(desktop, "SHELLDLL_DefView") {
            refresh(view);
        }
    }
    Ok(are_shown)
}

fn windows_of_class(parent: HWND, class: &str) -> Vec<HWND> {
    let class = wide(class);
    let mut found = Vec::new();
    let mut last = ptr::null_mut();
    loop {
        // SAFETY: The name outlives the call; a stale window ends the search.
        last = unsafe { FindWindowExW(parent, last, class.as_ptr(), ptr::null()) };
        if last.is_null() {
            return found;
        }
        found.push(last);
    }
}

pub fn recycle_bin() -> (u64, u64) {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    // SAFETY: The structure knows its size. No path means all drives.
    unsafe { SHQueryRecycleBinW(ptr::null(), &raw mut info) };
    (info.i64NumItems.unsigned_abs(), info.i64Size.unsigned_abs())
}

fn empty_recycle_bin() -> Result<(), PlatformError> {
    let _com = ComGuard::new();
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    // SAFETY: Neither a window nor a path is given, which means all drives.
    let result = unsafe { SHEmptyRecycleBinW(ptr::null_mut(), ptr::null(), flags) };
    if result < 0 && recycle_bin().0 > 0 {
        return Err(PlatformError::Refused(
            "Some things could not be deleted".into(),
        ));
    }
    Ok(())
}

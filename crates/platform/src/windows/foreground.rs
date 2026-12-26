//! Which program the user is in, and whether it may be a game.

use super::open_windows::process_path;
use super::wide;
use crate::Foreground;
use std::cell::RefCell;
use std::path::Path;
use std::{ptr, thread};
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_SYSTEM_FOREGROUND, GetForegroundWindow, GetMessageW, GetWindowRect,
    GetWindowThreadProcessId, KillTimer, MSG, SetTimer, WINEVENT_OUTOFCONTEXT, WM_TIMER,
};

type OnChange = Box<dyn Fn(Foreground) + Send>;

/// Games often start in a small window, and fill the screen some time later.
const LOOKS: u32 = 8;
const LOOK_AGAIN_MS: u32 = 2000;

struct Watcher {
    on_change: OnChange,
    last: Option<Foreground>,
    looks_left: u32,
    timer: usize,
}

thread_local! {
    static WATCHER: RefCell<Option<Watcher>> = const { RefCell::new(None) };
}

/// Calls back on a thread of its own, at first with the program of now.
pub fn watch(on_change: OnChange) {
    thread::spawn(move || {
        WATCHER.set(Some(Watcher {
            on_change,
            last: None,
            looks_left: 0,
            timer: 0,
        }));
        look();
        let mut message = MSG::default();
        // SAFETY: The callback matches, and this thread pumps its messages for as
        // long as the program runs.
        unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                ptr::null_mut(),
                Some(changed),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            while GetMessageW(&raw mut message, ptr::null_mut(), 0, 0) > 0 {
                if message.message == WM_TIMER {
                    look_again();
                }
                DispatchMessageW(&raw const message);
            }
        }
    });
}

unsafe extern "system" fn changed(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    WATCHER.with_borrow_mut(|watcher| {
        if let Some(watcher) = watcher {
            watcher.looks_left = LOOKS;
            // SAFETY: Without a window, the message comes to this thread.
            watcher.timer =
                unsafe { SetTimer(ptr::null_mut(), watcher.timer, LOOK_AGAIN_MS, None) };
        }
    });
    look();
}

fn look_again() {
    look();
    WATCHER.with_borrow_mut(|watcher| {
        if let Some(watcher) = watcher {
            watcher.looks_left = watcher.looks_left.saturating_sub(1);
            if watcher.looks_left == 0 && watcher.timer != 0 {
                // SAFETY: Set by this thread.
                unsafe { KillTimer(ptr::null_mut(), watcher.timer) };
                watcher.timer = 0;
            }
        }
    });
}

fn look() {
    let Some(now) = WATCHER.with_borrow(|watcher| describe(watcher.as_ref()?.last.as_ref())) else {
        return;
    };
    WATCHER.with_borrow_mut(|watcher| {
        if let Some(watcher) = watcher
            && watcher.last.as_ref() != Some(&now)
        {
            watcher.last = Some(now.clone());
            (watcher.on_change)(now);
        }
    });
}

/// `None` between two windows, and for programs that do not say who they are.
fn describe(last: Option<&Foreground>) -> Option<Foreground> {
    let mut process = 0;
    // SAFETY: Plain queries, which accept a window that is gone.
    let window = unsafe {
        let window = GetForegroundWindow();
        GetWindowThreadProcessId(window, &raw mut process);
        window
    };
    if window.is_null() || process == 0 {
        return None;
    }
    let program = process_path(process)?;
    let is_known_game = match last {
        Some(last) if last.program == program => last.is_known_game,
        _ => is_known_game(&program),
    };
    Some(Foreground {
        covers_screen: covers_screen(window),
        owns_screen: owns_screen(),
        is_known_game,
        program,
    })
}

fn covers_screen(window: HWND) -> bool {
    let mut place = RECT::default();
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Both structures are live, and the second one knows its size.
    let is_known = unsafe {
        let nearest = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        GetWindowRect(window, &raw mut place) != 0
            && GetMonitorInfoW(nearest, &raw mut monitor) != 0
    };
    let screen = monitor.rcMonitor;
    is_known
        && place.left <= screen.left
        && place.top <= screen.top
        && place.right >= screen.right
        && place.bottom >= screen.bottom
}

fn owns_screen() -> bool {
    let mut state = 0;
    // SAFETY: Writes the state to a live i32.
    let result = unsafe { SHQueryUserNotificationState(&raw mut state) };
    result >= 0 && state == QUNS_RUNNING_D3D_FULL_SCREEN
}

/// Windows keeps a list of the games it has seen, for its Game Bar.
fn is_known_game(program: &Path) -> bool {
    const GAMES: &str = "System\\GameConfigStore\\Children";
    let mut games: HKEY = ptr::null_mut();
    // SAFETY: The name ends in a null character. The key is closed below.
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(GAMES).as_ptr(),
            0,
            KEY_READ,
            &raw mut games,
        )
    };
    if opened != ERROR_SUCCESS {
        return false;
    }
    let program = program.to_string_lossy();
    let is_known = (0..)
        .map_while(|index| program_of_game(games, index))
        .any(|game| game.eq_ignore_ascii_case(&program));
    // SAFETY: Opened above.
    unsafe { RegCloseKey(games) };
    is_known
}

/// `None` after the last one; empty for games without a known file.
fn program_of_game(games: HKEY, index: u32) -> Option<String> {
    let mut name = [0u16; 256];
    let mut name_length = name.len() as u32;
    // SAFETY: The length is that of the buffer; the other results are optional.
    let found = unsafe {
        RegEnumKeyExW(
            games,
            index,
            name.as_mut_ptr(),
            &raw mut name_length,
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    if found != ERROR_SUCCESS {
        return None;
    }
    let mut path = [0u16; 1024];
    let mut size = size_of_val(&path) as u32;
    // SAFETY: The name ends in a null character, and the size is in bytes.
    let read = unsafe {
        RegGetValueW(
            games,
            name.as_ptr(),
            wide("MatchedExeFullPath").as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            path.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    if read != ERROR_SUCCESS {
        return Some(String::new());
    }
    let length = path.iter().position(|unit| *unit == 0).unwrap_or(0);
    Some(String::from_utf16_lossy(&path[..length]))
}

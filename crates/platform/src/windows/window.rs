//! Win32 window management helpers: tool-window styling, centering,
//! show/hide with foreground focus, and caption-drag initiation.

use super::icon_extractor::ComGuard;
use crate::{Corners, PlatformError};
use raw_window_handle::RawWindowHandle;
use std::cell::RefCell;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::HMONITOR;
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, RemoveWindowSubclass, SUBCLASSPROC, SetWindowSubclass,
};
use windows_sys::Win32::UI::WindowsAndMessaging::WM_APP;

thread_local! {
    /// Those that Lumos itself hid.
    static HIDDEN: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}

const GIVE_FOCUS_BACK: u32 = WM_APP + 2;

type Callback = Box<dyn Fn() + Send + Sync>;

pub(super) fn hwnd_from(handle: RawWindowHandle) -> Result<HWND, PlatformError> {
    match handle {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get() as HWND),
        _ => Err(PlatformError::UnsupportedWindowHandle),
    }
}

/// Explicitly remove the HWND from the Windows Taskbar via `ITaskbarList::DeleteTab`.
pub(crate) fn remove_from_taskbar(hwnd: HWND) {
    use std::ffi::c_void;
    use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};

    const CLSID_TASKBARLIST: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x56fd_f344,
        data2: 0xfd6d,
        data3: 0x11d0,
        data4: [0x95, 0x8a, 0x00, 0x60, 0x97, 0xc5, 0x10, 0x13],
    };

    const IID_ITASKBARLIST: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x56fd_f342,
        data2: 0xfd6d,
        data3: 0x11d0,
        data4: [0x95, 0x8a, 0x00, 0x60, 0x97, 0xc5, 0x10, 0x13],
    };

    #[repr(C)]
    struct ITaskbarListVtbl {
        pub query_interface: unsafe extern "system" fn(
            this: *mut c_void,
            riid: *const windows_sys::core::GUID,
            ppv: *mut *mut c_void,
        ) -> i32,
        pub add_ref: unsafe extern "system" fn(this: *mut c_void) -> u32,
        pub release: unsafe extern "system" fn(this: *mut c_void) -> u32,
        pub hr_init: unsafe extern "system" fn(this: *mut c_void) -> i32,
        pub add_tab: unsafe extern "system" fn(this: *mut c_void, hwnd: HWND) -> i32,
        pub delete_tab: unsafe extern "system" fn(this: *mut c_void, hwnd: HWND) -> i32,
    }

    let _com_guard = ComGuard::new();
    // SAFETY: Query and invoke ITaskbarList interface on the created COM instance.
    unsafe {
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let clsid = CLSID_TASKBARLIST;
        let iid = IID_ITASKBARLIST;
        let hr = CoCreateInstance(
            &raw const clsid,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &raw const iid,
            &raw mut ptr,
        );
        if hr == 0 && !ptr.is_null() {
            let vtbl = *(ptr as *const *const ITaskbarListVtbl);
            let _ = ((*vtbl).hr_init)(ptr);
            let _ = ((*vtbl).delete_tab)(ptr, hwnd);
            let _ = ((*vtbl).release)(ptr);
        }
    }
}

/// Configure the window as a tool window (no taskbar icon).
pub fn setup_tool_window_style(handle: RawWindowHandle) -> Result<(), PlatformError> {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_HWNDPARENT, GetDesktopWindow, GetWindowLongPtrW, SWP_FRAMECHANGED,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
    };
    let hwnd = hwnd_from(handle)?;
    // SAFETY: Window style modification on valid HWND.
    unsafe {
        SetWindowSubclass(hwnd, Some(subclass_proc_tool_window), 203, 0);
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_style = (ex_style & !(WS_EX_APPWINDOW as isize)) | (WS_EX_TOOLWINDOW as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);

        let desktop = GetDesktopWindow();
        if !desktop.is_null() {
            SetWindowLongPtrW(hwnd, GWL_HWNDPARENT, desktop as isize);
        }

        let disable_transitions: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            (&raw const disable_transitions).cast(),
            std::mem::size_of::<i32>() as u32,
        );

        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
    }
    remove_from_taskbar(hwnd);
    Ok(())
}

/// Cloaked windows are composed and painted normally but never reach the screen.
pub fn cloak_window(handle: RawWindowHandle) -> Result<(), PlatformError> {
    set_cloaked(hwnd_from(handle)?, true)
}

fn set_cloaked(hwnd: HWND, cloaked: bool) -> Result<(), PlatformError> {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};

    let value = i32::from(cloaked);
    // SAFETY: DWMWA_CLOAK takes a BOOL, passed here as a live i32 of matching size.
    let result = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK as u32,
            (&raw const value).cast(),
            std::mem::size_of::<i32>() as u32,
        )
    };
    if result < 0 {
        return Err(PlatformError::Win32Failed(format!(
            "DWMWA_CLOAK failed: {result:#x}"
        )));
    }
    super::glass::follow();
    Ok(())
}

fn is_hidden(hwnd: HWND) -> bool {
    HIDDEN.with_borrow(|hidden| hidden.contains(&hwnd))
}

/// Showing the window before its first paint flashes the bare backdrop.
fn cloak_until_painted(hwnd: HWND) -> Result<(), PlatformError> {
    HIDDEN.with_borrow_mut(|hidden| hidden.retain(|other| *other != hwnd));
    set_cloaked(hwnd, true)?;
    // SAFETY: Installs a stateless subclass procedure on a live HWND owned by this thread.
    if unsafe { SetWindowSubclass(hwnd, Some(subclass_proc_reveal), 202, 0) } == 0 {
        return set_cloaked(hwnd, false);
    }
    Ok(())
}

/// The screen that a window opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    WithPointer,
    WithActiveWindow,
    Main,
}

fn pointer() -> POINT {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pointer = POINT::default();
    // SAFETY: Writes to a live structure.
    unsafe { GetCursorPos(&raw mut pointer) };
    pointer
}

fn monitor_at(point: POINT) -> HMONITOR {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    // SAFETY: Any point is accepted.
    unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) }
}

fn monitor_of(screen: Screen) -> HMONITOR {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    match screen {
        Screen::WithPointer => monitor_at(pointer()),
        // SAFETY: Any window is accepted, also none.
        Screen::WithActiveWindow => unsafe {
            MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY)
        },
        // The main screen is where the coordinates begin.
        Screen::Main => monitor_at(POINT::default()),
    }
}

/// What the taskbar leaves of a screen.
fn work_area(monitor: HMONITOR) -> Result<RECT, PlatformError> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: The structure is live and knows its size.
    if unsafe { GetMonitorInfoW(monitor, &raw mut info) } != 0 {
        Ok(info.rcWork)
    } else {
        Err(PlatformError::Win32Failed("GetMonitorInfoW failed".into()))
    }
}

/// Center the window on a screen (upper third, so the palette floats above
/// the taskbar like Raycast).
fn center_window(hwnd: HWND, screen: Screen) -> Result<(), PlatformError> {
    let work_area = work_area(monitor_of(screen))?;
    center_in(hwnd, work_area)?;
    // A screen with another scale changes the size of the window that arrives.
    center_in(hwnd, work_area)
}

fn center_in(hwnd: HWND, work_area: RECT) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SetWindowPos,
    };
    // SAFETY: Read current window bounds, position window at top-center.
    unsafe {
        let mut win_rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &raw mut win_rect) == 0 {
            return Err(PlatformError::Win32Failed(
                "GetWindowRect failed".to_string(),
            ));
        }
        let win_w = win_rect.right - win_rect.left;
        let win_h = win_rect.bottom - win_rect.top;

        let x = work_area.left + (work_area.right - work_area.left - win_w) / 2;
        let y = work_area.top + (work_area.bottom - work_area.top - win_h) / 4;
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
    }
    Ok(())
}

/// Shows a window of this size in pixels at the bottom of the primary screen,
/// in the middle or beside the clock, without giving it the focus, now or when
/// it is clicked.
pub fn show_message(
    handle: RawWindowHandle,
    (width, height): (i32, i32),
    is_aside: bool,
) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, IsWindowVisible, SPI_GETWORKAREA,
        SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, SystemParametersInfoW,
        WS_EX_NOACTIVATE,
    };
    let hwnd = hwnd_from(handle)?;
    // SAFETY: Reads and changes the style of a live window.
    let was_visible = unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_NOACTIVATE as isize);
        IsWindowVisible(hwnd) != 0
    };
    if !was_visible {
        cloak_until_painted(hwnd)?;
    }
    let mut area = RECT::default();
    // SAFETY: The work area is written to a RECT, and the window is live.
    let is_placed = unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0) != 0 && {
            let gap = height / 4;
            let x = if is_aside {
                area.right - width - gap
            } else {
                area.left + (area.right - area.left - width) / 2
            };
            let y = area.bottom - height - gap;
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, flags) != 0
        }
    };
    if is_placed {
        Ok(())
    } else {
        Err(PlatformError::Win32Failed(
            "SetWindowPos failed".to_string(),
        ))
    }
}

/// Shows a window of this size in pixels above the pointer and gives it the focus.
pub fn show_at_pointer(
    handle: RawWindowHandle,
    (width, height): (i32, i32),
) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_TOPMOST, SWP_SHOWWINDOW, SetWindowPos};
    let hwnd = hwnd_from(handle)?;
    cloak_until_painted(hwnd)?;
    let pointer = pointer();
    let area = work_area(monitor_at(pointer))?;
    let x = pointer.x.min(area.right - width).max(area.left);
    let y = (pointer.y - height).min(area.bottom - height).max(area.top);
    // SAFETY: Accepts any window handle.
    let is_placed =
        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_SHOWWINDOW) != 0 };
    if !is_placed {
        return Err(PlatformError::Win32Failed("SetWindowPos failed".into()));
    }
    take_focus(hwnd);
    Ok(())
}

/// Whether nobody plays a game, watches something in full screen or presents.
pub(super) fn accepts_messages() -> bool {
    use windows_sys::Win32::UI::Shell::{
        QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, SHQueryUserNotificationState,
    };
    let mut state = 0;
    // SAFETY: Writes the state to a live i32.
    let result = unsafe { SHQueryUserNotificationState(&raw mut state) };
    result < 0 || [QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP].contains(&state)
}

/// Windows refuses the focus to a program that the user did not use last. A key
/// from Lumos makes it the last one.
fn take_focus(hwnd: HWND) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};
    // SAFETY: Accepts any window handle.
    unsafe {
        SetForegroundWindow(hwnd);
        if GetForegroundWindow() != hwnd {
            super::keyboard::press_nothing();
            SetForegroundWindow(hwnd);
        }
        // A window that was hidden while it was active comes to the front
        // without the keyboard focus, and Windows then beeps at every key.
        SetFocus(hwnd);
    }
}

/// Show the window, position it, and steal foreground focus.
/// Uses `SW_SHOW` without `SW_RESTORE` to prevent Windows Shell taskbar button creation.
pub fn show_and_focus_window(handle: RawWindowHandle, screen: Screen) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_SHOW, ShowWindow};
    let hwnd = hwnd_from(handle)?;
    center_window(hwnd, screen)?;
    cloak_until_painted(hwnd)?;
    // SAFETY: Accepts any window handle.
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
    }
    take_focus(hwnd);
    remove_from_taskbar(hwnd);
    Ok(())
}

/// Lets the program that is started next take the focus.
pub fn share_focus() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // SAFETY: Takes a plain number.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// Restore a minimized window and give it focus.
pub fn bring_to_front(handle: RawWindowHandle) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    if let Ok(hwnd) = hwnd_from(handle) {
        // SAFETY: Accepts any window handle.
        unsafe { SetForegroundWindow(hwnd) };
    }
}

pub fn style(handle: RawWindowHandle, corners: Corners, is_dark: bool) {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        DWMWCP_ROUND, DWMWCP_ROUNDSMALL, DwmSetWindowAttribute,
    };
    let Ok(hwnd) = hwnd_from(handle) else {
        return;
    };
    let corners = match corners {
        Corners::Square => DWMWCP_DONOTROUND,
        Corners::Small => DWMWCP_ROUNDSMALL,
        Corners::Round => DWMWCP_ROUND,
    };
    for (attribute, value) in [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, i32::from(is_dark)),
        (DWMWA_WINDOW_CORNER_PREFERENCE, corners),
    ] {
        // SAFETY: Both attributes are 32-bit, passed as a live i32.
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attribute as u32,
                (&raw const value).cast(),
                size_of::<i32>() as u32,
            )
        };
    }
}

/// Gives a window the icon of the program, which winit leaves out.
pub fn use_program_icon(handle: RawWindowHandle) {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED, LoadImageW, SendMessageW, WM_SETICON,
    };
    const ICON_RESOURCE: *const u16 = std::ptr::without_provenance(1);

    let Ok(hwnd) = hwnd_from(handle) else {
        return;
    };
    for (kind, size) in [(ICON_SMALL, 16), (ICON_BIG, 32)] {
        // SAFETY: Loads a shared icon, which is never freed, from this program
        // and hands it to a live window.
        unsafe {
            let program = GetModuleHandleW(std::ptr::null());
            let icon = LoadImageW(program, ICON_RESOURCE, IMAGE_ICON, size, size, LR_SHARED);
            if !icon.is_null() {
                SendMessageW(hwnd, WM_SETICON, kind as usize, icon as isize);
            }
        }
    }
}

/// Extends the content over the title bar of a window. Its top `height` pixels
/// still move the window, except for the last `buttons` pixels, which are left
/// to the content. Both are given for a scale of 100 %.
pub fn replace_title_bar(handle: RawWindowHandle, height: u16, buttons: u16) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    };
    let Ok(hwnd) = hwnd_from(handle) else {
        return;
    };
    let sizes = usize::from(height) << 16 | usize::from(buttons);
    let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED;
    // SAFETY: Installs a stateless procedure on a live window of this thread and
    // has its frame worked out again.
    unsafe {
        SetWindowSubclass(hwnd, Some(subclass_proc_title_bar), 204, sizes);
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, flags);
    }
}

pub fn hide_window(handle: RawWindowHandle) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
    let hwnd = hwnd_from(handle)?;
    HIDDEN.with_borrow_mut(|hidden| {
        hidden.retain(|other| *other != hwnd);
        hidden.push(hwnd);
    });
    // SAFETY: Hide HWND.
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
    }
    Ok(())
}

/// Start an OS-level move of the window (drag anywhere on the handle).
pub fn begin_drag_move(handle: RawWindowHandle) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PostMessageW, SendMessageW, WM_LBUTTONUP, WM_SYSCOMMAND,
    };

    const SC_MOVE_DRAG: usize = 0xF012; // SC_MOVE (0xF010) + HTCAPTION (0x0002)

    let hwnd = hwnd_from(handle)?;
    // SAFETY: Sends and posts plain numbers to a live window.
    unsafe {
        ReleaseCapture();
        // Returns once the user let go of the button, which Windows tells nobody.
        SendMessageW(hwnd, WM_SYSCOMMAND, SC_MOVE_DRAG, 0);
        PostMessageW(hwnd, WM_LBUTTONUP, 0, 0);
    }
    Ok(())
}

/// winit rewrites the extended style whenever it changes the window, which
/// would bring back the taskbar button.
unsafe extern "system" fn subclass_proc_tool_window(
    hwnd: HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    uid_subclass: usize,
    _ref_data: usize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, IsIconic, PostMessageW, STYLESTRUCT, SWP_NOACTIVATE, SWP_SHOWWINDOW,
        WINDOWPOS, WM_ACTIVATE, WM_NCDESTROY, WM_STYLECHANGING, WM_WINDOWPOSCHANGING,
        WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    // SAFETY: Delegates to the next procedure with the arguments it was given.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if msg == WM_STYLECHANGING && wparam as i32 == GWL_EXSTYLE && lparam != 0 {
        // SAFETY: For this message lparam points to a STYLESTRUCT to adjust.
        let styles = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
        styles.styleNew = (styles.styleNew & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW;
    } else if msg == WM_WINDOWPOSCHANGING && lparam != 0 {
        // After showing the desktop for a moment, Windows brings back what was
        // in front before, even if that was closed meanwhile.
        if is_hidden(hwnd) {
            // SAFETY: For this message lparam points to a WINDOWPOS to adjust.
            let change = unsafe { &mut *(lparam as *mut WINDOWPOS) };
            if change.flags & SWP_SHOWWINDOW != 0 {
                change.flags = (change.flags & !SWP_SHOWWINDOW) | SWP_NOACTIVATE;
            }
        }
    } else if msg == WM_ACTIVATE && wparam & 0xFFFF != 0 && is_hidden(hwnd) {
        // SAFETY: Posts a plain message, as nothing can be activated during this one.
        unsafe { PostMessageW(hwnd, GIVE_FOCUS_BACK, 0, 0) };
    } else if msg == GIVE_FOCUS_BACK && is_hidden(hwnd) {
        let windows = super::open_windows::list().unwrap_or_default();
        // SAFETY: Accepts any window handle.
        let is_open = |id: u64| unsafe { IsIconic(id as HWND) } == 0;
        if let Some(front) = windows.iter().find(|window| is_open(window.hwnd_id)) {
            let _ = super::open_windows::activate(front.hwnd_id);
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: Removes the subclass this procedure was installed with.
        unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc_tool_window), uid_subclass) };
    }
    result
}

unsafe extern "system" fn subclass_proc_title_bar(
    hwnd: HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    uid_subclass: usize,
    sizes: usize,
) -> isize {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, HTCAPTION, HTCLIENT, HTTOP, IsZoomed, NCCALCSIZE_PARAMS, SM_CXPADDEDBORDER,
        SM_CYFRAME, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST,
    };

    // SAFETY: Plain queries of a live window.
    let (dpi, is_maximized) = unsafe { (GetDpiForWindow(hwnd), IsZoomed(hwnd) != 0) };
    // SAFETY: As above.
    let border = unsafe {
        GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    };
    let proposed = (msg == WM_NCCALCSIZE && wparam != 0).then(|| {
        // SAFETY: For this message lparam points to the proposed window area.
        unsafe { (*(lparam as *const NCCALCSIZE_PARAMS)).rgrc[0].top }
    });
    // SAFETY: Delegates to the next procedure with the arguments it was given.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if let Some(top) = proposed {
        // A maximized window reaches past the screen by the width of its border.
        let top = if is_maximized { top + border } else { top };
        // SAFETY: As above; what it holds now is the area of the content.
        unsafe { (*(lparam as *mut NCCALCSIZE_PARAMS)).rgrc[0].top = top };
    } else if msg == WM_NCHITTEST && result == HTCLIENT as isize {
        let mut window = RECT::default();
        // SAFETY: Fills in a live RECT.
        unsafe { GetWindowRect(hwnd, &raw mut window) };
        let scaled = |size: usize| (size & 0xFFFF) as i32 * dpi as i32 / 96;
        let hidden = if is_maximized { border } else { 0 };
        let (x, y) = (
            i32::from(lparam as i16),
            i32::from((lparam >> 16) as i16) - window.top - hidden,
        );
        let is_button = x >= window.right - border - scaled(sizes);
        if y < border && !is_maximized {
            return HTTOP as isize;
        } else if y < scaled(sizes >> 16) && !is_button {
            return HTCAPTION as isize;
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: Removes the subclass this procedure was installed with.
        unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc_title_bar), uid_subclass) };
    }
    result
}

unsafe extern "system" fn subclass_proc_reveal(
    hwnd: HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    uid_subclass: usize,
    _ref_data: usize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_NCDESTROY, WM_PAINT};

    // SAFETY: Delegate first so that WM_PAINT has presented its frame below.
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if msg == WM_PAINT || msg == WM_NCDESTROY {
        // SAFETY: Removes the subclass this procedure was installed with.
        unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc_reveal), uid_subclass) };
    }
    if msg == WM_PAINT {
        let _ = set_cloaked(hwnd, false);
    }
    result
}

unsafe extern "system" fn subclass_proc_focus(
    hwnd: HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    uid_subclass: usize,
    ref_data: usize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WA_INACTIVE, WM_ACTIVATE, WM_NCDESTROY};

    if msg == WM_ACTIVATE && (wparam & 0xFFFF) == WA_INACTIVE as usize {
        // SAFETY: `install` passed a boxed callback, which lives until WM_NCDESTROY.
        unsafe { (*(ref_data as *const Callback))() };
    } else if msg == WM_NCDESTROY {
        // SAFETY: Nothing uses the callback after the subclass is gone.
        unsafe {
            RemoveWindowSubclass(hwnd, Some(subclass_proc_focus), uid_subclass);
            drop(Box::from_raw(ref_data as *mut Callback));
        }
    }
    // SAFETY: Delegate to default subclass procedure.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// `CLICK` is the message that a click of one of the buttons ends with.
unsafe extern "system" fn subclass_proc_tray<const CLICK: u32>(
    hwnd: HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    uid_subclass: usize,
    ref_data: usize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_LBUTTONUP, WM_NCDESTROY};

    if msg == super::tray::WM_TRAYICON && lparam as u32 == CLICK {
        // SAFETY: `install` passed a boxed callback, which lives until WM_NCDESTROY.
        unsafe { (*(ref_data as *const Callback))() };
    } else if CLICK == WM_LBUTTONUP && msg == super::tray::taskbar_created() {
        super::tray::restore(hwnd);
    } else if msg == WM_NCDESTROY {
        // SAFETY: Nothing uses the callback after the subclass is gone.
        unsafe {
            RemoveWindowSubclass(hwnd, Some(subclass_proc_tray::<CLICK>), uid_subclass);
            drop(Box::from_raw(ref_data as *mut Callback));
        }
    }
    // SAFETY: Delegate to default subclass procedure.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Calls back when the window loses focus.
pub fn setup_focus_loss_handler(
    handle: RawWindowHandle,
    callback: Callback,
) -> Result<(), PlatformError> {
    install(handle, Some(subclass_proc_focus), 200, callback)
}

/// Calls back on a click and on a right click on the tray icon, and keeps the
/// icon when Explorer restarts.
pub fn setup_tray_click_handlers(
    handle: RawWindowHandle,
    on_click: Callback,
    on_right_click: Callback,
) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_LBUTTONUP, WM_RBUTTONUP};
    install(
        handle,
        Some(subclass_proc_tray::<WM_LBUTTONUP>),
        201,
        on_click,
    )?;
    install(
        handle,
        Some(subclass_proc_tray::<WM_RBUTTONUP>),
        205,
        on_right_click,
    )
}

fn install(
    handle: RawWindowHandle,
    procedure: SUBCLASSPROC,
    id: usize,
    callback: Callback,
) -> Result<(), PlatformError> {
    let hwnd = hwnd_from(handle)?;
    let callback = Box::into_raw(Box::new(callback));
    // SAFETY: The procedure owns the callback from here on, unless this fails.
    unsafe {
        if SetWindowSubclass(hwnd, procedure, id, callback as usize) == 0 {
            drop(Box::from_raw(callback));
            return Err(PlatformError::Win32Failed(format!(
                "SetWindowSubclass({id}) failed"
            )));
        }
    }
    Ok(())
}

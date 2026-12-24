//! Win32 window management helpers: tool-window styling, centering,
//! show/hide with foreground focus, and caption-drag initiation.

use crate::{Corners, PlatformError};
use raw_window_handle::RawWindowHandle;
use windows_sys::Win32::Foundation::HWND;

fn hwnd_from(handle: RawWindowHandle) -> Result<HWND, PlatformError> {
    match handle {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get() as HWND),
        _ => Err(PlatformError::UnsupportedWindowHandle),
    }
}

/// RAII guard ensuring `CoInitializeEx` and `CoUninitialize` are paired symmetrically on the current thread.
struct ComGuard(bool);

impl ComGuard {
    fn new() -> Self {
        use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        // SAFETY: CoInitializeEx initializes COM library for current thread.
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED as u32) };
        Self(hr >= 0)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            use windows_sys::Win32::System::Com::CoUninitialize;
            // SAFETY: Balance CoInitializeEx call.
            unsafe { CoUninitialize() };
        }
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
        if let Some(fns) = get_comctl_fns() {
            (fns.set_window_subclass)(hwnd, Some(subclass_proc_tool_window), 203, 0);
        }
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
    Ok(())
}

/// Showing the window before its first paint flashes the bare backdrop.
fn cloak_until_painted(hwnd: HWND) -> Result<(), PlatformError> {
    let Some(fns) = get_comctl_fns() else {
        return set_cloaked(hwnd, false);
    };
    set_cloaked(hwnd, true)?;
    // SAFETY: Installs a stateless subclass procedure on a live HWND owned by this thread.
    if unsafe { (fns.set_window_subclass)(hwnd, Some(subclass_proc_reveal), 202, 0) } == 0 {
        return set_cloaked(hwnd, false);
    }
    Ok(())
}

/// Center the window on the primary monitor's work area (upper third,
/// so the palette floats above the taskbar like Raycast).
pub fn center_window(handle: RawWindowHandle) -> Result<(), PlatformError> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, HWND_TOPMOST, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOSIZE, SetWindowPos,
        SystemParametersInfoW,
    };
    let hwnd = hwnd_from(handle)?;
    // SAFETY: Read current window and monitor work area bounds, position window at top-center.
    unsafe {
        let mut win_rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &raw mut win_rect) == 0 {
            return Err(PlatformError::Win32Failed(
                "GetWindowRect failed".to_string(),
            ));
        }
        let win_w = win_rect.right - win_rect.left;
        let win_h = win_rect.bottom - win_rect.top;

        let mut work_area: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut work_area).cast(), 0) == 0 {
            return Err(PlatformError::Win32Failed(
                "SystemParametersInfoW(SPI_GETWORKAREA) failed".to_string(),
            ));
        }
        let x = work_area.left + (work_area.right - work_area.left - win_w) / 2;
        let y = work_area.top + (work_area.bottom - work_area.top - win_h) / 4;
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
    }
    Ok(())
}

/// Show the window, position it, and steal foreground focus.
/// Uses `SW_SHOW` without `SW_RESTORE` to prevent Windows Shell taskbar button creation.
pub fn show_and_focus_window(handle: RawWindowHandle) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_SHOW, SetForegroundWindow, ShowWindow};
    let hwnd = hwnd_from(handle)?;
    center_window(handle)?;
    cloak_until_painted(hwnd)?;
    // SAFETY: Show and steal foreground focus on active HWND.
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
    remove_from_taskbar(hwnd);
    Ok(())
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

/// Hide the window from the taskbar.
pub fn hide_window(handle: RawWindowHandle) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
    let hwnd = hwnd_from(handle)?;
    // SAFETY: Hide HWND.
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
    }
    Ok(())
}

/// Start an OS-level move of the window (drag anywhere on the handle).
pub fn begin_drag_move(handle: RawWindowHandle) -> Result<(), PlatformError> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_SYSCOMMAND};

    const SC_MOVE_DRAG: usize = 0xF012; // SC_MOVE (0xF010) + HTCAPTION (0x0002)

    let hwnd = hwnd_from(handle)?;
    // SAFETY: Initiate WM_SYSCOMMAND SC_MOVE drag on current HWND.
    unsafe {
        ReleaseCapture();
        SendMessageW(hwnd, WM_SYSCOMMAND, SC_MOVE_DRAG, 0);
    }
    Ok(())
}

type PfnSubclassProc = unsafe extern "system" fn(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    uid_subclass: usize,
    ref_data: usize,
) -> isize;

type FnSetWindowSubclass = unsafe extern "system" fn(
    hwnd: windows_sys::Win32::Foundation::HWND,
    pfn_subclass: Option<PfnSubclassProc>,
    u_id_subclass: usize,
    dw_ref_data: usize,
) -> i32;

type FnGetWindowSubclass = unsafe extern "system" fn(
    hwnd: windows_sys::Win32::Foundation::HWND,
    pfn_subclass: Option<PfnSubclassProc>,
    u_id_subclass: usize,
    pdw_ref_data: *mut usize,
) -> i32;

type FnRemoveWindowSubclass = unsafe extern "system" fn(
    hwnd: windows_sys::Win32::Foundation::HWND,
    pfn_subclass: Option<PfnSubclassProc>,
    u_id_subclass: usize,
) -> i32;

type FnDefSubclassProc = unsafe extern "system" fn(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize;

struct ComCtlFns {
    set_window_subclass: FnSetWindowSubclass,
    get_window_subclass: FnGetWindowSubclass,
    remove_window_subclass: FnRemoveWindowSubclass,
    def_subclass_proc: FnDefSubclassProc,
}

fn get_comctl_fns() -> Option<&'static ComCtlFns> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    static FNS: OnceLock<Option<ComCtlFns>> = OnceLock::new();

    FNS.get_or_init(|| unsafe {
        let name_wide: Vec<u16> = OsStr::new("comctl32.dll")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let hmodule = LoadLibraryW(name_wide.as_ptr());
        if hmodule.is_null() {
            return None;
        }

        let get_fn = |name: &str, ordinal: usize| -> Option<*const ()> {
            let name_c = std::ffi::CString::new(name).ok()?;
            if let Some(proc_fn) = GetProcAddress(hmodule, name_c.as_ptr().cast()) {
                return Some(proc_fn as usize as *const ());
            }
            if let Some(ord_fn) = GetProcAddress(hmodule, ordinal as *const u8) {
                return Some(ord_fn as usize as *const ());
            }
            None
        };

        let set_ptr = get_fn("SetWindowSubclass", 410)?;
        let get_ptr = get_fn("GetWindowSubclass", 411)?;
        let rem_ptr = get_fn("RemoveWindowSubclass", 412)?;
        let def_ptr = get_fn("DefSubclassProc", 413)?;

        Some(ComCtlFns {
            set_window_subclass: std::mem::transmute::<*const (), FnSetWindowSubclass>(set_ptr),
            get_window_subclass: std::mem::transmute::<*const (), FnGetWindowSubclass>(get_ptr),
            remove_window_subclass: std::mem::transmute::<*const (), FnRemoveWindowSubclass>(
                rem_ptr,
            ),
            def_subclass_proc: std::mem::transmute::<*const (), FnDefSubclassProc>(def_ptr),
        })
    })
    .as_ref()
}

/// winit rewrites the extended style whenever it changes the window, which
/// would bring back the taskbar button.
unsafe extern "system" fn subclass_proc_tool_window(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    uid_subclass: usize,
    _ref_data: usize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, STYLESTRUCT, WM_NCDESTROY, WM_STYLECHANGING, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    let Some(fns) = get_comctl_fns() else {
        return 0;
    };
    // SAFETY: Delegates to the next procedure with the arguments it was given.
    let result = unsafe { (fns.def_subclass_proc)(hwnd, msg, wparam, lparam) };
    if msg == WM_STYLECHANGING && wparam as i32 == GWL_EXSTYLE && lparam != 0 {
        // SAFETY: For this message lparam points to a STYLESTRUCT to adjust.
        let styles = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
        styles.styleNew = (styles.styleNew & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW;
    } else if msg == WM_NCDESTROY {
        // SAFETY: Removes the subclass this procedure was installed with.
        unsafe {
            (fns.remove_window_subclass)(hwnd, Some(subclass_proc_tool_window), uid_subclass)
        };
    }
    result
}

unsafe extern "system" fn subclass_proc_reveal(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    uid_subclass: usize,
    _ref_data: usize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_NCDESTROY, WM_PAINT};

    let Some(fns) = get_comctl_fns() else {
        return 0;
    };

    // SAFETY: Delegate first so that WM_PAINT has presented its frame below.
    let result = unsafe { (fns.def_subclass_proc)(hwnd, msg, wparam, lparam) };
    if msg == WM_PAINT || msg == WM_NCDESTROY {
        // SAFETY: Removes the subclass this procedure was installed with.
        unsafe { (fns.remove_window_subclass)(hwnd, Some(subclass_proc_reveal), uid_subclass) };
    }
    if msg == WM_PAINT {
        let _ = set_cloaked(hwnd, false);
    }
    result
}

unsafe extern "system" fn subclass_proc_focus(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    uid_subclass: usize,
    ref_data: usize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WA_INACTIVE, WM_ACTIVATE, WM_NCDESTROY};

    let Some(fns) = get_comctl_fns() else {
        return 0;
    };

    // SAFETY: ref_data points to a thin-pointer Box<Box<dyn Fn()>>. Called on UI thread.
    if msg == WM_ACTIVATE {
        let is_inactive = (wparam & 0xFFFF) == WA_INACTIVE as usize;
        if is_inactive && ref_data != 0 {
            let cb = unsafe { &*(ref_data as *const Box<dyn Fn() + Send + Sync + 'static>) };
            cb();
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: Remove subclass proc and reclaim thin-pointer heap allocation.
        unsafe {
            (fns.remove_window_subclass)(hwnd, Some(subclass_proc_focus), uid_subclass);
            if ref_data != 0 {
                let _ = Box::from_raw(ref_data as *mut Box<dyn Fn() + Send + Sync + 'static>);
            }
        }
    }
    // SAFETY: Delegate to default subclass procedure.
    unsafe { (fns.def_subclass_proc)(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn subclass_proc_tray(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    uid_subclass: usize,
    ref_data: usize,
) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCDESTROY,
    };

    let Some(fns) = get_comctl_fns() else {
        return 0;
    };

    // SAFETY: Process WM_TRAYICON events for tray clicks.
    if msg == crate::windows::tray::WM_TRAYICON {
        let event = lparam as u32;
        if (event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK) && ref_data != 0 {
            let cb = unsafe { &*(ref_data as *const Box<dyn Fn() + Send + Sync + 'static>) };
            cb();
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: Remove subclass proc and reclaim thin-pointer heap allocation.
        unsafe {
            (fns.remove_window_subclass)(hwnd, Some(subclass_proc_tray), uid_subclass);
            if ref_data != 0 {
                let _ = Box::from_raw(ref_data as *mut Box<dyn Fn() + Send + Sync + 'static>);
            }
        }
    }
    // SAFETY: Delegate to default subclass procedure.
    unsafe { (fns.def_subclass_proc)(hwnd, msg, wparam, lparam) }
}

/// Install a Win32 subclass handler to invoke a callback when the window loses focus (`WM_ACTIVATE` deactivation).
pub fn setup_focus_loss_handler(
    handle: RawWindowHandle,
    callback: Box<dyn Fn() + Send + Sync + 'static>,
) -> Result<(), PlatformError> {
    let fns = get_comctl_fns().ok_or_else(|| {
        PlatformError::Win32Failed("comctl32 subclassing APIs unavailable".to_string())
    })?;

    let hwnd = hwnd_from(handle)?;
    let callback_ptr = Box::into_raw(Box::new(callback)) as usize;

    // SAFETY: If subclass 200 was previously installed, reclaim old callback heap memory first.
    unsafe {
        let mut old_ref = 0usize;
        if (fns.get_window_subclass)(hwnd, Some(subclass_proc_focus), 200, &raw mut old_ref) != 0
            && old_ref != 0
        {
            let _ = Box::from_raw(old_ref as *mut Box<dyn Fn() + Send + Sync + 'static>);
        }
        let set_res = (fns.set_window_subclass)(hwnd, Some(subclass_proc_focus), 200, callback_ptr);
        if set_res == 0 {
            // SAFETY: SetWindowSubclass failed; reclaim the callback heap
            // allocation we would otherwise leak.
            let _ = Box::from_raw(callback_ptr as *mut Box<dyn Fn() + Send + Sync + 'static>);
            return Err(PlatformError::Win32Failed(
                "SetWindowSubclass (focus loss) failed".to_string(),
            ));
        }
    }
    Ok(())
}

/// Install a Win32 subclass handler to invoke a callback when clicked in the System Tray (`WM_TRAYICON`).
pub fn setup_tray_click_handler(
    handle: RawWindowHandle,
    callback: Box<dyn Fn() + Send + Sync + 'static>,
) -> Result<(), PlatformError> {
    let fns = get_comctl_fns().ok_or_else(|| {
        PlatformError::Win32Failed("comctl32 subclassing APIs unavailable".to_string())
    })?;

    let hwnd = hwnd_from(handle)?;
    let callback_ptr = Box::into_raw(Box::new(callback)) as usize;

    // SAFETY: If subclass 201 was previously installed, reclaim old callback heap memory first.
    unsafe {
        let mut old_ref = 0usize;
        if (fns.get_window_subclass)(hwnd, Some(subclass_proc_tray), 201, &raw mut old_ref) != 0
            && old_ref != 0
        {
            let _ = Box::from_raw(old_ref as *mut Box<dyn Fn() + Send + Sync + 'static>);
        }
        let set_res = (fns.set_window_subclass)(hwnd, Some(subclass_proc_tray), 201, callback_ptr);
        if set_res == 0 {
            // SAFETY: SetWindowSubclass failed; reclaim the callback heap
            // allocation we would otherwise leak.
            let _ = Box::from_raw(callback_ptr as *mut Box<dyn Fn() + Send + Sync + 'static>);
            return Err(PlatformError::Win32Failed(
                "SetWindowSubclass (tray click) failed".to_string(),
            ));
        }
    }
    Ok(())
}

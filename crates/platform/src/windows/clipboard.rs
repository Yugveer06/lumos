//! Reading, writing and watching the Windows clipboard.

use super::open_windows::process_path;
use crate::image::RgbaImage;
use crate::{ClipboardCapture, ClipboardData, PlatformError};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, EnumClipboardFormats,
    GetClipboardData, GetClipboardOwner, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
};
use windows_sys::Win32::UI::Shell::DragQueryFileW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    HWND_MESSAGE, MSG, WM_CLIPBOARDUPDATE,
};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
/// `DROPFILES`: offset of the names, a drop point, and two flags.
const DROP_HEADER: [u32; 5] = [20, 0, 0, 0, 1];

/// Programs write several formats in a row, each announcing a change.
const SETTLE_TIME: Duration = Duration::from_millis(50);

/// How long a program may take to read what was pasted into it.
const PASTE_TIME: Duration = Duration::from_millis(500);

const EXCLUDED_FORMAT: &str = "ExcludeClipboardContentFromMonitorProcessing";
/// Marks contents that were only put back, so they are not recorded again.
const RESTORED_FORMAT: &str = "Lumos Restored";

struct OpenedClipboard;

impl OpenedClipboard {
    /// Only one program can hold the clipboard, usually for a few milliseconds.
    fn open() -> Result<Self, PlatformError> {
        for _ in 0..20 {
            // SAFETY: Paired with CloseClipboard in Drop.
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Ok(Self);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(PlatformError::Win32Failed("OpenClipboard failed".into()))
    }
}

impl Drop for OpenedClipboard {
    fn drop(&mut self) {
        // SAFETY: Paired with OpenClipboard.
        unsafe { CloseClipboard() };
    }
}

// These take the opened clipboard as proof that it is held.

fn bytes(_clipboard: &OpenedClipboard, format: u32) -> Option<Vec<u8>> {
    // SAFETY: The handle stays valid while the clipboard is open, and the
    // copy is bounded by the size of the allocation.
    unsafe {
        let handle = GetClipboardData(format);
        if handle.is_null() {
            return None;
        }
        let pointer = GlobalLock(handle).cast::<u8>();
        if pointer.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(pointer, GlobalSize(handle)).to_vec();
        GlobalUnlock(handle);
        Some(bytes)
    }
}

fn read_text(clipboard: &OpenedClipboard) -> Option<String> {
    let bytes = bytes(clipboard, CF_UNICODETEXT)?;
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn files(_clipboard: &OpenedClipboard) -> Option<Vec<PathBuf>> {
    // SAFETY: The drop handle stays valid while the clipboard is open.
    unsafe {
        let drop = GetClipboardData(CF_HDROP);
        if drop.is_null() {
            return None;
        }
        let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
        let files = (0..count)
            .map(|index| {
                let length = DragQueryFileW(drop, index, std::ptr::null_mut(), 0);
                let mut name = vec![0u16; length as usize + 1];
                DragQueryFileW(drop, index, name.as_mut_ptr(), length + 1);
                PathBuf::from(OsString::from_wide(&name[..length as usize]))
            })
            .collect();
        Some(files)
    }
}

fn image(clipboard: &OpenedClipboard) -> Option<RgbaImage> {
    bytes(clipboard, registered_format("PNG"))
        .and_then(|png| RgbaImage::from_png(&png))
        .or_else(|| RgbaImage::from_dib(&bytes(clipboard, CF_DIB)?))
}

fn replace(clipboard: &OpenedClipboard, contents: &[(u32, Vec<u8>)]) -> Result<(), PlatformError> {
    // SAFETY: The clipboard is open.
    unsafe { EmptyClipboard() };
    for (format, bytes) in contents {
        store(clipboard, *format, bytes)?;
    }
    Ok(())
}

fn store(_clipboard: &OpenedClipboard, format: u32, bytes: &[u8]) -> Result<(), PlatformError> {
    let failed = |call: &str| PlatformError::Win32Failed(format!("{call} failed"));
    // SAFETY: The allocation is as large as the copy. The system owns it
    // once SetClipboardData succeeds; until then it is freed here.
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if memory.is_null() {
            return Err(failed("GlobalAlloc"));
        }
        let pointer = GlobalLock(memory).cast::<u8>();
        if pointer.is_null() {
            GlobalFree(memory);
            return Err(failed("GlobalLock"));
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
        GlobalUnlock(memory);
        if SetClipboardData(format, memory).is_null() {
            GlobalFree(memory);
            return Err(failed("SetClipboardData"));
        }
    }
    Ok(())
}

/// Password managers mark secrets with some of these formats.
fn is_private(clipboard: &OpenedClipboard) -> bool {
    let is_present = |name: &str| {
        // SAFETY: Plain query.
        unsafe { IsClipboardFormatAvailable(registered_format(name)) != 0 }
    };
    is_present(EXCLUDED_FORMAT)
        || is_present(RESTORED_FORMAT)
        || is_present("Clipboard Viewer Ignore")
        || bytes(clipboard, registered_format("CanIncludeInClipboardHistory"))
            .is_some_and(|flag| flag.iter().all(|byte| *byte == 0))
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

fn registered_format(name: &str) -> u32 {
    // SAFETY: The name is null-terminated and copied by the call.
    unsafe { RegisterClipboardFormatW(wide(OsStr::new(name)).as_ptr()) }
}

pub fn text() -> Option<String> {
    read_text(&OpenedClipboard::open().ok()?)
}

pub fn set(data: &ClipboardData) -> Result<(), PlatformError> {
    let contents = match data {
        ClipboardData::Text(text) => vec![(CF_UNICODETEXT, le_bytes(&wide(OsStr::new(text))))],
        ClipboardData::Image(image) => {
            let mut contents = vec![(CF_DIB, image.to_dib())];
            contents.extend(image.to_png().map(|png| (registered_format("PNG"), png)));
            contents
        }
        ClipboardData::Files(files) => {
            let mut drop: Vec<u8> = DROP_HEADER.iter().flat_map(|v| v.to_le_bytes()).collect();
            for file in files {
                drop.extend(le_bytes(&wide(file.as_os_str())));
            }
            drop.extend([0, 0]);
            vec![(CF_HDROP, drop)]
        }
    };
    replace(&OpenedClipboard::open()?, &contents)
}

fn le_bytes(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

/// Calls back on a background thread for every change that is not private.
pub fn watch(on_change: Box<dyn Fn(ClipboardCapture) + Send>) {
    std::thread::spawn(move || {
        // SAFETY: A message-only window owned by this thread, which pumps it.
        unsafe {
            let window = CreateWindowExW(
                0,
                wide(OsStr::new("Static")).as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if window.is_null() || AddClipboardFormatListener(window) == 0 {
                eprintln!("Failed to watch the clipboard");
                return;
            }
            let mut seen = GetClipboardSequenceNumber();
            let mut message: MSG = std::mem::zeroed();
            while GetMessageW(&raw mut message, std::ptr::null_mut(), 0, 0) > 0 {
                if message.message != WM_CLIPBOARDUPDATE {
                    DispatchMessageW(&raw const message);
                    continue;
                }
                std::thread::sleep(SETTLE_TIME);
                let current = GetClipboardSequenceNumber();
                if current != seen {
                    seen = current;
                    if let Some(capture) = capture() {
                        on_change(capture);
                    }
                }
            }
        }
    });
}

fn capture() -> Option<ClipboardCapture> {
    let source = source_program();
    let clipboard = OpenedClipboard::open().ok()?;
    if is_private(&clipboard) {
        return None;
    }
    // Spreadsheets offer a picture of the cells next to their text.
    let data = files(&clipboard)
        .map(ClipboardData::Files)
        .or_else(|| read_text(&clipboard).map(ClipboardData::Text))
        .or_else(|| image(&clipboard).map(ClipboardData::Image))?;
    Some(ClipboardCapture { data, source })
}

fn source_program() -> Option<PathBuf> {
    // SAFETY: Plain queries.
    let owner = unsafe { GetClipboardOwner() };
    let window = if owner.is_null() {
        unsafe { GetForegroundWindow() }
    } else {
        owner
    };
    process_path(process_of(window))
}

fn process_of(window: HWND) -> u32 {
    let mut process_id = 0;
    // SAFETY: Accepts stale handles and leaves the output untouched then.
    unsafe { GetWindowThreadProcessId(window, &raw mut process_id) };
    process_id
}

/// Every format of the clipboard except those that are not plain memory, which
/// Windows derives from the others.
fn snapshot(clipboard: &OpenedClipboard) -> Vec<(u32, Vec<u8>)> {
    let mut contents = Vec::new();
    let mut format = 0;
    loop {
        // SAFETY: The clipboard is open.
        format = unsafe { EnumClipboardFormats(format) };
        if format == 0 {
            return contents;
        }
        let is_handle = matches!(format, 2 | 3 | 9 | 14 | 0x80..=0x8E | 0x200..=0x3FF);
        if !is_handle
            && let Some(bytes) = bytes(clipboard, format)
            && !bytes.is_empty()
        {
            contents.push((format, bytes));
        }
    }
}

/// Sends Ctrl+V once focus has returned to another program.
pub fn paste_into_active_app() {
    std::thread::spawn(|| {
        if wait_for_target() {
            send_paste();
        }
    });
}

pub fn paste_text(text: String) {
    // The next text must not mistake this one for the user's clipboard.
    static PASTING: Mutex<()> = Mutex::new(());
    std::thread::spawn(move || {
        let _pasting = PASTING.lock().unwrap_or_else(PoisonError::into_inner);
        if !wait_for_target() {
            return;
        }
        match swap_and_paste(&text) {
            Ok(()) => {}
            Err(e) => eprintln!("Failed to paste text: {e}"),
        }
    });
}

fn swap_and_paste(text: &str) -> Result<(), PlatformError> {
    let marker = |name: &str| (registered_format(name), vec![1]);
    let clipboard = OpenedClipboard::open()?;
    let mut previous = snapshot(&clipboard);
    let text = (CF_UNICODETEXT, le_bytes(&wide(OsStr::new(text))));
    replace(&clipboard, &[text, marker(EXCLUDED_FORMAT)])?;
    drop(clipboard);
    // SAFETY: Plain query.
    let pasted = unsafe { GetClipboardSequenceNumber() };
    send_paste();
    std::thread::sleep(PASTE_TIME);

    let clipboard = OpenedClipboard::open()?;
    // SAFETY: Plain query.
    if unsafe { GetClipboardSequenceNumber() } != pasted {
        return Ok(());
    }
    previous.push(marker(RESTORED_FORMAT));
    replace(&clipboard, &previous)
}

/// Whether another program has focus and can receive a paste.
fn wait_for_target() -> bool {
    let deadline = Instant::now() + Duration::from_millis(500);
    // SAFETY: Plain queries.
    let own_process = unsafe { GetCurrentProcessId() };
    loop {
        // SAFETY: Plain query.
        let window = unsafe { GetForegroundWindow() };
        if !window.is_null() && process_of(window) != own_process {
            break;
        }
        if Instant::now() >= deadline {
            eprintln!("Nothing to paste into: no other window took focus");
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(30));
    true
}

fn send_paste() {
    const MODIFIERS: [u16; 5] = [VK_MENU, VK_SHIFT, VK_CONTROL, VK_LWIN, VK_RWIN];
    // SAFETY: Plain query; the sign bit means the key is down.
    let is_held = |key: &u16| unsafe { GetAsyncKeyState(i32::from(*key)) } < 0;
    // A shortcut's own keys would turn Ctrl+V into something else.
    let deadline = Instant::now() + Duration::from_secs(1);
    while MODIFIERS.iter().any(is_held) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let key = |key: u16, flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let held = MODIFIERS.into_iter().filter(is_held);
    let mut keys: Vec<INPUT> = held.map(|held| key(held, KEYEVENTF_KEYUP)).collect();
    keys.extend([
        key(VK_CONTROL, 0),
        key(VK_V, 0),
        key(VK_V, KEYEVENTF_KEYUP),
        key(VK_CONTROL, KEYEVENTF_KEYUP),
    ]);
    // SAFETY: The array and element size match.
    unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) };
}

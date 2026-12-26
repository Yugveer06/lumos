//! Shortcuts that Windows itself does not offer: those with a super key, and
//! those that Windows keeps for its own use. They need to see every key press
//! before other programs do, so nothing here runs unless one of them is set.

use super::chords::{Chord, Chords, KeyEvent, Modifiers, Recorder, Stroke, SuperKey};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VK_CAPITAL, VK_CONTROL, VK_LWIN, VK_MENU,
    VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, EVENT_SYSTEM_DESKTOPSWITCH, GetMessageW, HC_ACTION, HHOOK,
    KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WINEVENT_OUTOFCONTEXT, WM_APP, WM_KEYDOWN, WM_QUIT,
    WM_SYSKEYDOWN,
};

type Callback = Arc<dyn Fn() + Send + Sync>;
type OnChord = Arc<dyn Fn(Chord) + Send + Sync>;

/// Marks what this module sends, which must not be judged again.
const OWN: usize = 0x4C75_6D6F;
const CHANGED: u32 = WM_APP + 1;

struct Shortcut {
    id: u64,
    chord: Chord,
    callback: Callback,
}

struct Wanted {
    super_key: Option<SuperKey>,
    shortcuts: Vec<Shortcut>,
    last_id: u64,
    /// The next shortcut is not to run, but to be set.
    recorder: Option<(Option<SuperKey>, OnChord)>,
    /// The thread that listens, while there is anything to listen for.
    thread_id: Option<u32>,
}

static WANTED: Mutex<Wanted> = Mutex::new(Wanted {
    super_key: None,
    shortcuts: Vec::new(),
    last_id: 0,
    recorder: None,
    thread_id: None,
});

/// What the listening thread works with.
struct Listener {
    chords: Chords,
    callbacks: Vec<Callback>,
    recorder: Option<(Recorder, OnChord)>,
    hook: HHOOK,
}

thread_local! {
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

fn change<R>(action: impl FnOnce(&mut Wanted) -> R) -> R {
    let mut wanted = WANTED.lock().unwrap_or_else(PoisonError::into_inner);
    let result = action(&mut wanted);
    let is_needed =
        wanted.super_key.is_some() || !wanted.shortcuts.is_empty() || wanted.recorder.is_some();
    match (wanted.thread_id, is_needed) {
        (None, true) => wanted.thread_id = start(),
        (Some(thread), _) => {
            let message = if is_needed { CHANGED } else { WM_QUIT };
            // SAFETY: Posts plain numbers; a thread that is gone is an error.
            unsafe { PostThreadMessageW(thread, message, 0, 0) };
            if !is_needed {
                wanted.thread_id = None;
            }
        }
        (None, false) => {}
    }
    result
}

/// Takes effect with the next key press.
pub fn set_super_key(super_key: Option<SuperKey>) {
    change(|wanted| wanted.super_key = super_key);
}

/// Tells of shortcuts instead of running them, until this is called with `None`.
pub fn record(recorder: Option<(Option<SuperKey>, OnChord)>) {
    change(|wanted| wanted.recorder = recorder);
}

/// `None` if the chord is taken.
pub fn add(chord: Chord, callback: Callback) -> Option<u64> {
    change(|wanted| {
        if wanted.shortcuts.iter().any(|other| other.chord == chord) {
            return None;
        }
        wanted.last_id += 1;
        let id = wanted.last_id;
        wanted.shortcuts.push(Shortcut {
            id,
            chord,
            callback,
        });
        Some(id)
    })
}

pub fn remove(id: u64) {
    change(|wanted| wanted.shortcuts.retain(|shortcut| shortcut.id != id));
}

/// Returns the number of the new thread once it can get messages.
fn start() -> Option<u32> {
    let (ready, started) = channel();
    thread::spawn(move || {
        let mut message = MSG::default();
        // SAFETY: Creates the message queue of this thread, which has to exist
        // before others can post to it.
        unsafe {
            PeekMessageW(&raw mut message, ptr::null_mut(), 0, 0, PM_NOREMOVE);
            // Every key press of every program waits for this thread.
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            let _ = ready.send(GetCurrentThreadId());
        }
        listen(&mut message);
    });
    started.recv().ok()
}

fn listen(message: &mut MSG) {
    reload();
    // SAFETY: The callback matches, and is removed below.
    let desktop = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_DESKTOPSWITCH,
            EVENT_SYSTEM_DESKTOPSWITCH,
            ptr::null_mut(),
            Some(desktop_switched),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    // SAFETY: Reads messages of this thread into a live structure.
    while unsafe { GetMessageW(message, ptr::null_mut(), 0, 0) } > 0 {
        if message.message == CHANGED {
            reload();
        }
        // SAFETY: Passes on what was just read.
        unsafe { DispatchMessageW(message) };
    }
    // SAFETY: Set by this thread.
    unsafe { UnhookWinEvent(desktop) };
    if let Some(listener) = LISTENER.take() {
        listener.stop();
    }
}

/// Listens anew for what is wanted now.
fn reload() {
    if let Some(listener) = LISTENER.take() {
        listener.stop();
    }
    let (super_key, chords, callbacks, recorder) = {
        let wanted = WANTED.lock().unwrap_or_else(PoisonError::into_inner);
        let shortcuts = wanted.shortcuts.iter();
        let (chords, callbacks): (Vec<_>, Vec<_>) = shortcuts
            .map(|shortcut| (shortcut.chord, shortcut.callback.clone()))
            .unzip();
        (wanted.super_key, chords, callbacks, wanted.recorder.clone())
    };
    if super_key.is_some_and(|super_key| super_key.key == VK_CAPITAL) {
        turn_off_caps_lock();
    }
    // SAFETY: The callback matches, and `stop` removes it on this thread.
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_event), ptr::null_mut(), 0) };
    if hook.is_null() {
        eprintln!("Windows does not let Lumos listen for shortcuts");
    }
    LISTENER.set(Some(Listener {
        chords: Chords::new(super_key, chords),
        callbacks,
        recorder: recorder.map(|(super_key, on_chord)| (Recorder::new(super_key), on_chord)),
        hook,
    }));
}

impl Listener {
    fn stop(mut self) {
        send(&self.chords.reset());
        // SAFETY: Set by this thread; a failed one is null, which is an error.
        unsafe { UnhookWindowsHookEx(self.hook) };
    }
}

/// Once it is the super key, nobody could turn it off any more.
fn turn_off_caps_lock() {
    // SAFETY: Plain query; the lowest bit tells whether it is on.
    if unsafe { GetKeyState(i32::from(VK_CAPITAL)) } & 1 != 0 {
        send(&[(VK_CAPITAL, true), (VK_CAPITAL, false)]);
    }
}

/// The screen was locked, or an administrator was asked for. Windows may also
/// have given up on the hook meanwhile.
unsafe extern "system" fn desktop_switched(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    reload();
}

unsafe extern "system" fn key_event(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: Windows passes this structure for this code.
        let pressed = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let is_down = [WM_KEYDOWN, WM_SYSKEYDOWN].contains(&(wparam as u32));
        if pressed.dwExtraInfo != OWN && judge(pressed.vkCode as u16, is_down, pressed.time) {
            return 1;
        }
    }
    // SAFETY: Passes on what Windows gave.
    unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) }
}

/// Whether nobody else gets to see it.
fn judge(key: u16, is_down: bool, time: u32) -> bool {
    let event = KeyEvent {
        key,
        is_down,
        time,
        held: held_modifiers(),
    };
    let recorded = LISTENER.with_borrow_mut(|listener| {
        let (recorder, on_chord) = listener.as_mut()?.recorder.as_mut()?;
        let (is_swallowed, chord) = recorder.judge(event);
        Some((is_swallowed, chord.zip(Some(on_chord.clone()))))
    });
    if let Some((is_swallowed, chord)) = recorded {
        if let Some((chord, on_chord)) = chord {
            on_chord(chord);
        }
        return is_swallowed;
    }
    let (verdict, callback) = LISTENER.with_borrow_mut(|listener| {
        let Some(listener) = listener else {
            return Default::default();
        };
        let verdict = listener.chords.judge(event);
        let callback = verdict
            .fires
            .and_then(|index| listener.callbacks.get(index));
        let callback = callback.cloned();
        (verdict, callback)
    });
    send(&verdict.sends);
    if let Some(callback) = callback {
        // Unwinding must not reach Windows.
        if catch_unwind(AssertUnwindSafe(|| callback())).is_err() {
            eprintln!("A shortcut panicked");
        }
    }
    verdict.is_swallowed
}

fn held_modifiers() -> Modifiers {
    // SAFETY: Plain query; the sign bit means the key is down.
    let is_held = |key: u16| unsafe { GetAsyncKeyState(i32::from(key)) } < 0;
    [
        (Modifiers::CTRL, is_held(VK_CONTROL)),
        (Modifiers::ALT, is_held(VK_MENU)),
        (Modifiers::SHIFT, is_held(VK_SHIFT)),
        (Modifiers::WIN, is_held(VK_LWIN) || is_held(VK_RWIN)),
    ]
    .into_iter()
    .filter(|(_, is_held)| *is_held)
    .fold(Modifiers::NONE, |all, (modifier, _)| all.with(modifier))
}

fn send(strokes: &[Stroke]) {
    if strokes.is_empty() {
        return;
    }
    let inputs: Vec<INPUT> = strokes
        .iter()
        .map(|(key, is_down)| {
            let is_extended = [VK_LWIN, VK_RWIN].contains(key);
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: *key,
                        wScan: 0,
                        dwFlags: if *is_down { 0 } else { KEYEVENTF_KEYUP }
                            | if is_extended {
                                KEYEVENTF_EXTENDEDKEY
                            } else {
                                0
                            },
                        time: 0,
                        dwExtraInfo: OWN,
                    },
                },
            }
        })
        .collect();
    // SAFETY: The array and element size match.
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
}

//! Lumos runs once. Starting it again opens the one that runs.

#[cfg(target_os = "windows")]
pub use native::{Instance, on_open_request, request_open};

#[cfg(target_os = "windows")]
mod native {
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject,
    };

    const RUNS: &str = "Local\\LumosSingleInstanceMutex";
    const OPEN: &str = "Local\\LumosOpenRequest";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// Held for as long as Lumos runs.
    pub struct Instance(HANDLE);

    impl Instance {
        /// `None` if Lumos runs already.
        pub fn acquire() -> Option<Self> {
            // SAFETY: The name ends in a null character, and the handle is closed
            // once: here, or when the value is dropped.
            unsafe {
                let handle = CreateMutexW(ptr::null(), 0, wide(RUNS).as_ptr());
                if handle.is_null() {
                    return None;
                }
                match WaitForSingleObject(handle, 0) {
                    // Abandoned means that the last one crashed.
                    WAIT_OBJECT_0 | WAIT_ABANDONED => Some(Self(handle)),
                    outcome => {
                        debug_assert_eq!(outcome, WAIT_TIMEOUT);
                        CloseHandle(handle);
                        None
                    }
                }
            }
        }
    }

    impl Drop for Instance {
        fn drop(&mut self) {
            // SAFETY: Open until here.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// Whoever comes first makes it. It stays signalled until somebody waits.
    fn open_event() -> HANDLE {
        // SAFETY: The name ends in a null character.
        unsafe { CreateEventW(ptr::null(), 0, 0, wide(OPEN).as_ptr()) }
    }

    /// Asks the Lumos that runs to open.
    pub fn request_open() {
        let event = open_event();
        if event.is_null() {
            return;
        }
        platform::windows::window::share_focus();
        // SAFETY: The handle is open until here.
        unsafe {
            SetEvent(event);
            CloseHandle(event);
        }
    }

    /// Calls back from a thread of its own.
    pub fn on_open_request(open: impl Fn() + Send + 'static) {
        std::thread::spawn(move || {
            let event = open_event();
            if event.is_null() {
                return;
            }
            // SAFETY: The handle stays open for as long as the program runs.
            while unsafe { WaitForSingleObject(event, INFINITE) } == WAIT_OBJECT_0 {
                open();
            }
        });
    }
}

#[cfg(not(target_os = "windows"))]
pub struct Instance;

#[cfg(not(target_os = "windows"))]
impl Instance {
    pub fn acquire() -> Option<Self> {
        Some(Self)
    }
}

#[cfg(not(target_os = "windows"))]
pub fn request_open() {}

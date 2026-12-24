//! The process of a running plugin, as Lumos sees it.

use protocol::{Request, Response, Start, read_line, write_line};
use std::io::{self, BufReader};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread;

pub enum Event {
    Response(Response),
    /// It ended, or said something that makes no sense.
    Ended,
}

pub struct Process {
    child: Child,
    input: ChildStdin,
    #[cfg(windows)]
    _limits: Option<limits::Job>,
}

impl Process {
    /// `on_event` runs on a thread of its own.
    pub fn start(
        program: &Path,
        start: &Start,
        mut on_event: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Self> {
        let mut command = Command::new(program);
        command
            .arg(crate::WORKER_ARGUMENT)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        #[cfg(windows)]
        let limits = limits::Job::around(&child);
        let pipes = child.stdin.take().zip(child.stdout.take());
        let Some((mut input, output)) = pipes else {
            return Err(io::Error::other("the process has no input or output"));
        };
        thread::spawn(move || {
            let mut output = BufReader::new(output);
            while let Ok(Some(response)) = read_line(&mut output) {
                on_event(Event::Response(response));
            }
            on_event(Event::Ended);
        });
        write_line(&mut input, start)?;
        Ok(Self {
            child,
            input,
            #[cfg(windows)]
            _limits: limits,
        })
    }

    pub fn send(&mut self, request: &Request) -> io::Result<()> {
        write_line(&mut self.input, request)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(windows)]
mod limits {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
        JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    const MAX_MEMORY: usize = 256 * 1024 * 1024;

    /// Ends the process together with Lumos, however Lumos ends, and keeps it
    /// from taking much memory or starting others.
    pub struct Job(HANDLE);

    impl Job {
        pub fn around(child: &Child) -> Option<Self> {
            // SAFETY: Neither a name nor special security is asked for.
            let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
            if handle.is_null() {
                return None;
            }
            let job = Self(handle);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            limits.BasicLimitInformation.ActiveProcessLimit = 1;
            limits.ProcessMemoryLimit = MAX_MEMORY;
            // SAFETY: The size is that of the structure this class of limits takes,
            // and both handles are open.
            let is_limited = unsafe {
                SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ) != 0
                    && AssignProcessToJobObject(job.0, child.as_raw_handle()) != 0
            };
            is_limited.then_some(job)
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: Open until here.
            unsafe { CloseHandle(self.0) };
        }
    }
}

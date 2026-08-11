//! Standalone update helper binary: swaps app files while the app is not
//! running, with bounded retries and rollback (Windows-first).

use std::env;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

const MOVE_RETRIES: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_secs(2);
#[cfg(target_os = "windows")]
const PARENT_WAIT_TIMEOUT_MS: u32 = 10_000;

#[derive(Debug, Default)]
struct HelperArgs {
    target_dir: PathBuf,
    staged_dir: PathBuf,
    parent_pid: Option<u32>,
    launch: bool,
}

fn parse_args() -> HelperArgs {
    let mut args = HelperArgs::default();
    let mut iter = env::args().skip(1);

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--target-dir" => {
                if let Some(val) = iter.next() {
                    args.target_dir = PathBuf::from(val);
                }
            }
            "--staged-dir" => {
                if let Some(val) = iter.next() {
                    args.staged_dir = PathBuf::from(val);
                }
            }
            "--parent-pid" => {
                if let Some(val) = iter.next()
                    && let Ok(pid) = val.parse::<u32>()
                {
                    args.parent_pid = Some(pid);
                }
            }
            "--launch" => {
                args.launch = true;
            }
            _ => {}
        }
    }
    args
}

fn log_message(target_dir: &Path, msg: &str) {
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(target_dir.join("updater.log"))
    {
        let _ = writeln!(file, "[updater-helper] {msg}");
    }
    println!("[updater-helper] {msg}");
}

/// Wait for the parent app process to exit. Returns `true` when it is safe to
/// swap its files (parent gone, or already unreachable).
#[cfg(target_os = "windows")]
fn wait_for_parent_pid(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    // SAFETY: `OpenProcess` returns a handle valid until `CloseHandle`; the
    // PID comes from our own parent process and stays valid for the lifetime
    // of this wait.
    let handle: HANDLE = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        // Parent already gone (or cannot be opened): nothing left to wait for.
        return true;
    }

    // SAFETY: `handle` is a valid open process handle for the duration of this
    // call, which passes an infinite-style timeout in milliseconds.
    let result = unsafe { WaitForSingleObject(handle, PARENT_WAIT_TIMEOUT_MS) };
    // SAFETY: `handle` is still a valid open handle; `CloseHandle` consumes it.
    unsafe {
        CloseHandle(handle);
    }

    if result == WAIT_OBJECT_0 {
        // Small grace period after the parent exits before touching its files.
        sleep(Duration::from_millis(200));
        true
    } else {
        false
    }
}

#[cfg(not(target_os = "windows"))]
fn wait_for_parent_pid(_pid: u32) -> bool {
    sleep(Duration::from_millis(500));
    true
}

struct SwapOperation {
    from: PathBuf,
    to: PathBuf,
}

/// Move `from` to `to` with a bounded retry loop, absorbing transient locks
/// (antivirus scans, Explorer). A last-attempt failure propagates to the
/// caller, which decides on the copy+delete fallback. Cross-volume failures
/// skip the retry loop entirely: retrying cannot fix them.
fn move_with_retry(from: &Path, to: &Path) -> Result<(), String> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            // EXDEV: source and destination are on different volumes (e.g.
            // a staged update on D: swapped into C:). Waiting 2s per retry
            // would waste the whole budget; fail fast so the caller's
            // copy + delete fallback runs immediately.
            Err(e) if e.kind() == ErrorKind::CrossesDevices => {
                return Err(format!(
                    "Failed to move {} -> {}: cross-device rename requires copy fallback: {e}",
                    from.display(),
                    to.display()
                ));
            }
            Err(_) if attempt + 1 < MOVE_RETRIES => {
                attempt += 1;
                sleep(RETRY_DELAY);
            }
            Err(e) => {
                return Err(format!(
                    "Failed to move {} -> {} after {MOVE_RETRIES} attempts: {e}",
                    from.display(),
                    to.display()
                ));
            }
        }
    }
}

fn rollback_moves(target_dir: &Path, moves: &[SwapOperation]) {
    log_message(target_dir, "Rolling back completed moves...");
    for op in moves.iter().rev() {
        if op.to.exists() {
            log_message(
                target_dir,
                &format!("Rollback: {} -> {}", op.to.display(), op.from.display()),
            );
            if let Err(e) = fs::rename(&op.to, &op.from) {
                let _ = fs::copy(&op.to, &op.from);
                let _ = fs::remove_file(&op.to);
                log_message(
                    target_dir,
                    &format!("Rollback error restoring {}: {e}", op.from.display()),
                );
            }
        }
    }
}

fn execute_swap_transaction(target_dir: &Path, staged_dir: &Path) -> Result<(), String> {
    let lumos_staged = staged_dir.join("lumos.exe");
    let helper_staged = staged_dir.join("auto-update-helper.exe");

    // Mandatory steps must never be skipped: swapping a partial stage would
    // leave the app without a working binary.
    if !lumos_staged.is_file() || !helper_staged.is_file() {
        return Err(format!(
            "Staged update incomplete (missing {} or {}); aborting swap",
            lumos_staged.display(),
            helper_staged.display()
        ));
    }

    // Fail loudly up front when the install dir cannot be written (e.g. an
    // unelevated install under Program Files), instead of discovering it
    // half-way through when the old binaries are already moved aside.
    let probe = target_dir.join(".lumos-update-probe");
    match fs::File::create(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
        }
        Err(e) => {
            return Err(format!(
                "Target directory {} is not writable: {e}",
                target_dir.display()
            ));
        }
    }

    let old_dir = target_dir.join("old");
    if old_dir.exists() {
        let _ = fs::remove_dir_all(&old_dir);
    }
    fs::create_dir_all(&old_dir).map_err(|e| format!("Failed to create old dir: {e}"))?;

    let lumos_target = target_dir.join("lumos.exe");
    let lumos_old = old_dir.join("lumos.exe");
    let helper_target = target_dir.join("auto-update-helper.exe");
    let helper_old = old_dir.join("auto-update-helper.exe");

    let mut completed_moves: Vec<SwapOperation> = Vec::new();

    let steps = [
        (&lumos_target, &lumos_old),
        (&lumos_staged, &lumos_target),
        (&helper_target, &helper_old),
        (&helper_staged, &helper_target),
    ];

    for (from, to) in steps {
        if !from.exists() {
            return Err(format!("Required file missing: {}", from.display()));
        }
        log_message(
            target_dir,
            &format!("Moving {} -> {}", from.display(), to.display()),
        );
        match move_with_retry(from, to) {
            Ok(()) => completed_moves.push(SwapOperation {
                from: from.clone(),
                to: to.clone(),
            }),
            Err(rename_err) => {
                log_message(
                    target_dir,
                    &format!("{rename_err}; attempting copy + delete fallback"),
                );
                if let Err(copy_err) = fs::copy(from, to) {
                    let err_msg = format!(
                        "Swap failed moving {} -> {}: {copy_err}",
                        from.display(),
                        to.display()
                    );
                    log_message(target_dir, &err_msg);
                    rollback_moves(target_dir, &completed_moves);
                    return Err(err_msg);
                }
                let _ = fs::remove_file(from);
                completed_moves.push(SwapOperation {
                    from: from.clone(),
                    to: to.clone(),
                });
            }
        }
    }

    let _ = fs::remove_dir_all(&old_dir);
    let _ = fs::remove_dir_all(staged_dir);

    log_message(target_dir, "Swap transaction completed successfully.");
    Ok(())
}

fn main() {
    let args = parse_args();

    if args.target_dir.as_os_str().is_empty() || args.staged_dir.as_os_str().is_empty() {
        eprintln!(
            "Usage: updater-helper --target-dir <PATH> --staged-dir <PATH> [--parent-pid <PID>] [--launch]"
        );
        std::process::exit(1);
    }

    log_message(
        &args.target_dir,
        &format!("Starting updater-helper with args: {args:?}"),
    );

    if let Some(pid) = args.parent_pid
        && !wait_for_parent_pid(pid)
    {
        log_message(
            &args.target_dir,
            &format!("Parent process {pid} did not exit within the wait period; aborting swap"),
        );
        std::process::exit(2);
    }

    match execute_swap_transaction(&args.target_dir, &args.staged_dir) {
        Ok(()) => {
            if args.launch {
                let lumos_bin = args.target_dir.join("lumos.exe");
                log_message(
                    &args.target_dir,
                    &format!("Relaunching lumos from {}", lumos_bin.display()),
                );
                if let Err(e) = Command::new(&lumos_bin).spawn() {
                    log_message(&args.target_dir, &format!("Failed to relaunch lumos: {e}"));
                }
            }
        }
        Err(err) => {
            log_message(
                &args.target_dir,
                &format!("Fatal error during update swap: {err}"),
            );
            std::process::exit(1);
        }
    }
}

//! Standalone update helper binary: swaps app files while the app is not
//! running, with bounded retries and rollback (Windows-first).

// Lumos starts this in the background; a console program would open a window.
#![windows_subsystem = "windows"]

use std::env;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

const MOVE_RETRIES: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_secs(2);
/// Holds the replaced programs until the update is complete.
const BACKUP_FOLDER: &str = ".lumos-update-backup";
/// Come with the programs, but Lumos runs without them.
const NOTICES: [&str; 3] = [
    "lumos-license.txt",
    "lumos-credits.md",
    "lumos-library-licenses.txt",
];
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
    // call.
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

/// Move `from` to `to` with a bounded retry loop, absorbing transient locks
/// (antivirus scans, Explorer). A last-attempt failure propagates to the
/// caller, which decides on the copy+delete fallback. Cross-volume failures
/// and missing files skip the retry loop entirely: retrying cannot fix them.
fn move_with_retry(from: &Path, to: &Path) -> Result<(), String> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(format!("{} is missing: {e}", from.display()));
            }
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

fn rollback_moves(target_dir: &Path, moves: &[(&PathBuf, &PathBuf)]) {
    log_message(target_dir, "Rolling back completed moves...");
    for (from, to) in moves.iter().rev() {
        if to.exists() {
            log_message(
                target_dir,
                &format!("Rollback: {} -> {}", to.display(), from.display()),
            );
            let Err(e) = move_with_retry(to, from) else {
                continue;
            };
            log_message(target_dir, &e);
            match fs::copy(to, from) {
                Ok(_) => {
                    let _ = fs::remove_file(to);
                }
                Err(e) => log_message(
                    target_dir,
                    &format!(
                        "Could not restore {}: {e}. It is kept as {}",
                        from.display(),
                        to.display()
                    ),
                ),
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

    // After a failed rollback the backup can be the only working copy.
    let lumos_target = target_dir.join("lumos.exe");
    if !lumos_target.is_file() {
        return Err(format!("{} is missing", lumos_target.display()));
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

    let old_dir = target_dir.join(BACKUP_FOLDER);
    if old_dir.exists() {
        let _ = fs::remove_dir_all(&old_dir);
    }
    fs::create_dir_all(&old_dir).map_err(|e| format!("Failed to create old dir: {e}"))?;

    let lumos_old = old_dir.join("lumos.exe");
    let helper_target = target_dir.join("auto-update-helper.exe");
    let helper_old = old_dir.join("auto-update-helper.exe");

    let steps = [
        (&lumos_target, &lumos_old),
        (&lumos_staged, &lumos_target),
        (&helper_target, &helper_old),
        (&helper_staged, &helper_target),
    ];

    for (index, (from, to)) in steps.into_iter().enumerate() {
        log_message(
            target_dir,
            &format!("Moving {} -> {}", from.display(), to.display()),
        );
        let Err(rename_err) = move_with_retry(from, to) else {
            continue;
        };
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
            rollback_moves(target_dir, &steps[..index]);
            // Stays if something in it could not be restored.
            let _ = fs::remove_dir(&old_dir);
            return Err(err_msg);
        }
        let _ = fs::remove_file(from);
    }

    for notice in NOTICES {
        let staged = staged_dir.join(notice);
        if staged.is_file()
            && let Err(e) = fs::copy(&staged, target_dir.join(notice))
        {
            log_message(target_dir, &format!("Could not update {notice}: {e}"));
        }
    }

    // This program runs from the backup by now, so Windows keeps that one file.
    let _ = fs::remove_file(&lumos_old);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An installation and a staged update; each file holds where it is from.
    fn installation(name: &str) -> (PathBuf, PathBuf) {
        let root = env::temp_dir().join(format!("lumos-swap-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (target, staged) = (root.join("app"), root.join("install"));
        for (folder, version) in [(&target, "old"), (&staged, "new")] {
            fs::create_dir_all(folder).unwrap();
            for file in ["lumos.exe", "auto-update-helper.exe"] {
                fs::write(folder.join(file), version).unwrap();
            }
        }
        (target, staged)
    }

    fn content(folder: &Path, file: &str) -> String {
        fs::read_to_string(folder.join(file)).unwrap()
    }

    #[test]
    fn a_complete_update_replaces_both_programs() {
        let (target, staged) = installation("complete");
        fs::create_dir(target.join("old")).unwrap();
        fs::write(target.join("old/mine.txt"), "mine").unwrap();
        fs::write(target.join(NOTICES[0]), "old").unwrap();
        fs::write(staged.join(NOTICES[0]), "new").unwrap();
        execute_swap_transaction(&target, &staged).unwrap();
        assert_eq!(content(&target, "old/mine.txt"), "mine");
        assert_eq!(content(&target, NOTICES[0]), "new");
        assert_eq!(content(&target, "lumos.exe"), "new");
        assert_eq!(content(&target, "auto-update-helper.exe"), "new");
        assert!(!target.join(BACKUP_FOLDER).exists() && !staged.exists());
    }

    #[test]
    fn a_file_that_vanishes_half_way_brings_the_old_program_back() {
        let (target, staged) = installation("vanished");
        fs::remove_file(target.join("auto-update-helper.exe")).unwrap();
        assert!(execute_swap_transaction(&target, &staged).is_err());
        assert_eq!(content(&target, "lumos.exe"), "old");
        assert_eq!(content(&staged, "lumos.exe"), "new");
        assert!(!target.join(BACKUP_FOLDER).exists());
    }

    #[test]
    fn a_backup_that_cannot_be_restored_is_kept() {
        let (target, _) = installation("blocked");
        let (program, backup) = (target.join("lumos.exe"), target.join("backup.exe"));
        fs::rename(&program, &backup).unwrap();
        // Neither a move nor a copy can replace a folder.
        fs::create_dir(&program).unwrap();
        fs::write(program.join("file"), "").unwrap();
        rollback_moves(&target, &[(&program, &backup)]);
        assert_eq!(content(&target, "backup.exe"), "old");
    }

    #[test]
    fn a_backup_is_not_discarded_while_the_program_is_missing() {
        let (target, staged) = installation("missing");
        fs::create_dir(target.join(BACKUP_FOLDER)).unwrap();
        let backup = target.join(BACKUP_FOLDER).join("lumos.exe");
        fs::rename(target.join("lumos.exe"), &backup).unwrap();
        assert!(execute_swap_transaction(&target, &staged).is_err());
        assert!(backup.is_file());
    }
}

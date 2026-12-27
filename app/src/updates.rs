//! Looks for newer versions, downloads them, and installs one when Lumos ends.

use crate::{plugins, settings_window};
use api::{UpdateState, UpdatesApi};
use runtime::data_folder;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;
use updater::{Channel, UpdateChecker, UpdaterError};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Puts the new files in place while Lumos is not running.
const HELPER: &str = "auto-update-helper.exe";

/// The user wants to go on with the new version, instead of only quitting.
static RESTARTS: AtomicBool = AtomicBool::new(false);

type Shared = Arc<Mutex<UpdateState>>;

pub struct Updates {
    state: Shared,
    requests: Sender<()>,
}

impl Updates {
    /// Checks at once, then every now and then, on a thread of its own.
    pub fn start() -> Self {
        let state = Shared::new(Mutex::new(UpdateState::Unknown));
        let (requests, inbox) = channel();
        let shared = state.clone();
        thread::spawn(move || watch(&shared, &inbox));
        Self { state, requests }
    }
}

impl UpdatesApi for Updates {
    fn state(&self) -> UpdateState {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.clone()
    }

    fn check(&self) {
        if matches!(
            self.state(),
            UpdateState::Checking | UpdateState::Downloading(..)
        ) {
            return;
        }
        change(&self.state, UpdateState::Checking);
        let _ = self.requests.send(());
    }

    fn install(&self) {
        // The rest happens in `install_on_exit`.
        RESTARTS.store(true, Ordering::Relaxed);
        #[cfg(target_os = "windows")]
        platform::windows::window::share_focus();
        let _ = slint::quit_event_loop();
    }
}

fn watch(state: &Shared, inbox: &Receiver<()>) {
    let channel = Channel::for_version(VERSION);
    let pause = Duration::from_secs(channel.poll_interval_secs());
    loop {
        change(state, UpdateState::Checking);
        let found = look(channel, state);
        change(state, found);
        if inbox.recv_timeout(pause) == Err(RecvTimeoutError::Disconnected) {
            return;
        }
    }
}

fn look(channel: Channel, state: &Shared) -> UpdateState {
    let own_folder = own_folder();
    if !own_folder.is_some_and(|folder| folder.join(HELPER).is_file()) {
        return UpdateState::Failed("This copy of Lumos cannot update itself".to_string());
    }
    let newer = UpdateChecker::new(channel, VERSION).and_then(|checker| {
        let Some(release) = checker.check_for_updates()? else {
            return Ok(());
        };
        let version = release.version.to_string();
        let mut shown = 0;
        checker.download_and_stage(&release, &folder(), &mut |percent| {
            if percent > shown {
                shown = percent;
                change(state, UpdateState::Downloading(version.clone(), percent));
            }
        })?;
        Ok(())
    });
    // One from an earlier time can still be installed without a connection.
    match (updater::newer_stage(&stage(), VERSION), newer) {
        (Some(version), _) => UpdateState::Ready(version),
        (None, Ok(())) => UpdateState::Current,
        (None, Err(e)) => {
            eprintln!("[updater] {e}");
            UpdateState::Failed(explained(&e))
        }
    }
}

fn explained(error: &UpdaterError) -> String {
    match error {
        UpdaterError::Http(_) | UpdaterError::System(_) => {
            "Could not reach the download server".to_string()
        }
        UpdaterError::Status(status) => {
            format!("The download server answered with error {status}")
        }
        UpdaterError::ChecksumMismatch { .. } | UpdaterError::Zip(_) => {
            "The download arrived damaged".to_string()
        }
        UpdaterError::Io(_) => "The update could not be saved on this computer".to_string(),
        UpdaterError::Json(_)
        | UpdaterError::Semver(..)
        | UpdaterError::ChecksumMissing
        | UpdaterError::ChecksumEmpty => "The update was not published correctly".to_string(),
    }
}

fn change(state: &Shared, new: UpdateState) {
    *state.lock().unwrap_or_else(PoisonError::into_inner) = new;
    let _ = slint::invoke_from_event_loop(|| {
        plugins::tell_news();
        settings_window::refresh();
    });
}

fn folder() -> PathBuf {
    data_folder().join("updates")
}

fn stage() -> PathBuf {
    folder().join("install")
}

fn own_folder() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    program.parent().map(Path::to_path_buf)
}

/// Call last. The helper waits for this process to end.
pub fn install_on_exit() {
    let Some(target) = own_folder() else {
        return;
    };
    let helper = target.join(HELPER);
    if updater::newer_stage(&stage(), VERSION).is_none() || !helper.is_file() {
        return;
    }
    println!("[updater] Installing the new version");
    let restarts = RESTARTS.load(Ordering::Relaxed);
    let started = Command::new(helper)
        .arg("--target-dir")
        .arg(target)
        .arg("--staged-dir")
        .arg(stage())
        .arg("--parent-pid")
        .arg(std::process::id().to_string())
        .args(restarts.then_some("--launch"))
        .spawn();
    if let Err(e) = started {
        eprintln!("[updater] The helper did not start: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    #[test]
    fn only_a_lost_connection_blames_the_connection() {
        let offline = explained(&UpdaterError::Http("no route".into()));
        assert_eq!(offline, "Could not reach the download server");
        let full = io::Error::from(io::ErrorKind::StorageFull);
        let others = [
            UpdaterError::Status(403),
            UpdaterError::Io(full),
            UpdaterError::Zip("bad header".into()),
            UpdaterError::ChecksumMissing,
        ];
        let mut told: Vec<String> = others.iter().map(explained).collect();
        assert!(told[0].contains("403"));
        told.push(offline);
        let count = told.len();
        told.sort();
        told.dedup();
        assert_eq!(told.len(), count);
    }
}

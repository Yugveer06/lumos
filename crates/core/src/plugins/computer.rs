//! `lumos.computer` built-in plugin: power, sound, media and a few settings of
//! the computer.

use crate::plugins::builtin_manifest;
use api::{
    AfterAction, ApiError, Command, CommandProvider, ComputerApi, Outcome, PluginManifest, RunNews,
    Source, SystemAction,
};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

const ID: &str = "lumos.computer";
/// In front of a number, in the id of a result.
const VOLUME: &str = "volume-";

const ACTIONS: [(&str, SystemAction); 19] = [
    ("lock-screen", SystemAction::LockScreen),
    ("sleep", SystemAction::Sleep),
    ("hibernate", SystemAction::Hibernate),
    ("shut-down", SystemAction::ShutDown),
    ("restart", SystemAction::Restart),
    ("log-out", SystemAction::LogOut),
    ("turn-off-displays", SystemAction::TurnOffDisplays),
    ("toggle-mute", SystemAction::ToggleMute),
    ("volume-up", SystemAction::VolumeUp),
    ("volume-down", SystemAction::VolumeDown),
    ("toggle-microphone", SystemAction::ToggleMicrophone),
    ("play-pause", SystemAction::PlayPause),
    ("next-track", SystemAction::NextTrack),
    ("previous-track", SystemAction::PreviousTrack),
    ("toggle-dark-mode", SystemAction::ToggleDarkMode),
    ("show-desktop", SystemAction::ShowDesktop),
    ("open-recycle-bin", SystemAction::OpenRecycleBin),
    ("empty-recycle-bin", SystemAction::EmptyRecycleBin),
    ("toggle-hidden-files", SystemAction::ToggleHiddenFiles),
];

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("computer/plugin.toml"))
}

pub struct ComputerPlugin {
    computer: Arc<dyn ComputerApi>,
    /// Makes the host ask for news, from any thread.
    wake: Arc<dyn Fn() + Send + Sync>,
    last_run: Cell<u64>,
    ended: Sender<(u64, RunNews)>,
    news: Receiver<(u64, RunNews)>,
}

impl ComputerPlugin {
    #[must_use]
    pub fn new(computer: Arc<dyn ComputerApi>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (ended, news) = channel();
        Self {
            computer,
            wake,
            last_run: Cell::new(0),
            ended,
            news,
        }
    }

    fn empty_recycle_bin(&self) -> AfterAction {
        if self.computer.recycle_bin().0 == 0 {
            return said("There is nothing in it".to_string(), false);
        }
        let run = self.last_run.get() + 1;
        self.last_run.set(run);
        let (computer, wake) = (self.computer.clone(), self.wake.clone());
        let ended = self.ended.clone();
        std::thread::spawn(move || {
            let after = match computer.perform(SystemAction::EmptyRecycleBin) {
                Ok(text) => said(text, false),
                Err(e) => said(e.to_string(), true),
            };
            if ended.send((run, RunNews::Ended(after))).is_ok() {
                wake();
            }
        });
        AfterAction::Wait(run)
    }
}

fn said(text: String, is_failure: bool) -> AfterAction {
    AfterAction::Say(Outcome {
        text,
        is_failure,
        next: None,
    })
}

fn action_of(command_id: &str) -> Option<SystemAction> {
    let name = command_id.strip_prefix(ID)?.strip_prefix('/')?;
    let known = ACTIONS.iter().find(|(id, _)| *id == name);
    known.map(|(_, action)| *action).or_else(|| {
        let percent = name.strip_prefix(VOLUME)?.parse().ok()?;
        (percent <= 100).then_some(SystemAction::SetVolume(percent))
    })
}

/// The number in `volume 40`, `vol 40%` and the like.
fn asked_volume(text: &str) -> Option<u8> {
    let text = text.to_lowercase();
    let (name, number) = text.trim().split_once(char::is_whitespace)?;
    let is_volume = name.len() >= 3 && "volume".starts_with(name);
    let number = number.trim().trim_end_matches('%').trim_end();
    let percent: u8 = number.parse().ok()?;
    (is_volume && percent <= 100).then_some(percent)
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    let mut rest = bytes.div_ceil(1024);
    let mut unit = 0;
    while rest >= 1024 && unit + 1 < UNITS.len() {
        rest /= 1024;
        unit += 1;
    }
    format!("{rest} {}", UNITS[unit])
}

impl CommandProvider for ComputerPlugin {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Computer"
    }

    fn query(&self, text: &str, _max_results: usize) -> Vec<Command> {
        let volume = asked_volume(text).map(|percent| Command {
            id: format!("{ID}/{VOLUME}{percent}"),
            title: format!("Set Volume to {percent} %"),
            source: Source::Command,
            kind: "Command".to_string(),
            icon: Some("volume".to_string()),
            ..Command::default()
        });
        volume.into_iter().collect()
    }

    fn confirmation(&self, command_id: &str) -> Option<String> {
        match action_of(command_id)? {
            SystemAction::ShutDown => Some("Shut down the computer now?".to_string()),
            SystemAction::Restart => Some("Restart the computer now?".to_string()),
            SystemAction::LogOut => Some("Close all programs and log out?".to_string()),
            SystemAction::EmptyRecycleBin => match self.computer.recycle_bin() {
                (0, _) => None,
                (1, bytes) => Some(format!("Delete one thing for good? ({})", size(bytes))),
                (count, bytes) => {
                    Some(format!("Delete {count} things for good? ({})", size(bytes)))
                }
            },
            _ => None,
        }
    }

    fn run(&self, command_id: &str) -> Result<AfterAction, ApiError> {
        let action = action_of(command_id);
        let action = action.ok_or_else(|| ApiError::ItemNotFound(command_id.to_string()))?;
        if action == SystemAction::EmptyRecycleBin {
            return Ok(self.empty_recycle_bin());
        }
        let text = self.computer.perform(action)?;
        Ok(if text.is_empty() {
            AfterAction::Close
        } else {
            said(text, false)
        })
    }

    fn take_news(&self) -> Vec<(u64, RunNews)> {
        self.news.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Default)]
    struct FakeComputer {
        did: Mutex<Vec<SystemAction>>,
        in_bin: u64,
    }
    impl ComputerApi for FakeComputer {
        fn perform(&self, action: SystemAction) -> Result<String, ApiError> {
            self.did.lock().unwrap().push(action);
            match action {
                SystemAction::ToggleMicrophone => Ok("Off".to_string()),
                SystemAction::EmptyRecycleBin => Ok("Emptied".to_string()),
                SystemAction::Hibernate => Err(ApiError::Plugin("turned off".to_string())),
                _ => Ok(String::new()),
            }
        }
        fn recycle_bin(&self) -> (u64, u64) {
            (self.in_bin, self.in_bin * 1024 * 1024)
        }
    }

    fn plugin(in_bin: u64) -> (ComputerPlugin, Arc<FakeComputer>, Receiver<()>) {
        let computer = Arc::new(FakeComputer {
            in_bin,
            ..FakeComputer::default()
        });
        let (send, woken) = channel();
        let wake = Arc::new(move || {
            let _ = send.send(());
        });
        let plugin = ComputerPlugin::new(computer.clone(), wake);
        (plugin, computer, woken)
    }

    #[test]
    fn every_command_does_something() {
        let mut listed: Vec<String> = manifest().commands.into_iter().map(|c| c.id).collect();
        let mut known: Vec<&str> = ACTIONS.iter().map(|(id, _)| *id).collect();
        listed.sort();
        known.sort_unstable();
        assert_eq!(listed, known);
    }

    #[test]
    fn asks_only_before_something_is_lost() {
        let (plugin, ..) = plugin(3);
        let asked: Vec<&str> = ACTIONS
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| plugin.confirmation(&format!("{ID}/{id}")).is_some())
            .collect();
        assert_eq!(
            asked,
            ["shut-down", "restart", "log-out", "empty-recycle-bin"]
        );
        let question = plugin.confirmation("lumos.computer/empty-recycle-bin");
        assert_eq!(question.unwrap(), "Delete 3 things for good? (3 MB)");
    }

    #[test]
    fn says_what_cannot_be_seen() {
        let (plugin, computer, _) = plugin(0);
        let run = |id: &str| plugin.run(&format!("{ID}/{id}"));
        assert_eq!(run("lock-screen").unwrap(), AfterAction::Close);
        assert_eq!(
            run("toggle-microphone").unwrap(),
            said("Off".to_string(), false)
        );
        assert_eq!(run("hibernate").unwrap_err().to_string(), "turned off");
        assert!(run("volume-101").is_err());
        assert!(plugin.run("lumos.other/sleep").is_err());
        assert!(matches!(
            run("empty-recycle-bin").unwrap(),
            AfterAction::Say(_)
        ));
        assert!(
            plugin
                .confirmation("lumos.computer/empty-recycle-bin")
                .is_none()
        );
        let did = computer.did.lock().unwrap();
        assert!(!did.contains(&SystemAction::EmptyRecycleBin));
    }

    #[test]
    fn the_bin_is_emptied_in_the_background() {
        let (plugin, _, woken) = plugin(3);
        let after = plugin.run("lumos.computer/empty-recycle-bin").unwrap();
        let AfterAction::Wait(run) = after else {
            panic!("{after:?} is no run");
        };
        woken.recv_timeout(Duration::from_secs(5)).unwrap();
        let ended = RunNews::Ended(said("Emptied".to_string(), false));
        assert_eq!(plugin.take_news(), [(run, ended)]);
    }

    #[test]
    fn a_number_sets_the_volume() {
        for (text, percent) in [
            ("volume 40", Some(40)),
            ("Vol 5%", Some(5)),
            ("volume 100 %", Some(100)),
            ("volume 101", None),
            ("volume", None),
            ("vo 40", None),
            ("volumes 40", None),
            ("volume up", None),
        ] {
            assert_eq!(asked_volume(text), percent, "{text}");
        }
        let (plugin, computer, _) = plugin(0);
        let found = plugin.query("volume 40", 9);
        plugin.run(&found[0].id).unwrap();
        assert_eq!(*computer.did.lock().unwrap(), [SystemAction::SetVolume(40)]);
    }
}

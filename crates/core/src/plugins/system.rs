//! `lumos.system` built-in plugin: commands about Lumos. The host carries out
//! most of them itself.

use crate::plugins::builtin_manifest;
use api::{
    AfterAction, ApiError, Command, CommandProvider, NextAction, Outcome, PluginManifest, Progress,
    RunNews, Source, UpdateState, UpdatesApi,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const CHECK: &str = "lumos.system/check-for-updates";
const INSTALL: &str = "lumos.system/install-update";

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("system/plugin.toml"))
}

pub struct SystemPlugin {
    updates: Rc<dyn UpdatesApi>,
    last_run: Cell<u64>,
    /// The check that the user waits for, and what was said about it last.
    running: RefCell<Option<(u64, RunNews)>>,
}

impl SystemPlugin {
    #[must_use]
    pub fn new(updates: Rc<dyn UpdatesApi>) -> Self {
        Self {
            updates,
            last_run: Cell::new(0),
            running: RefCell::default(),
        }
    }

    fn check(&self) -> AfterAction {
        self.updates.check();
        let run = self.last_run.get() + 1;
        self.last_run.set(run);
        let nothing = RunNews::Progress(Progress::default());
        self.running.replace(Some((run, nothing)));
        AfterAction::Wait(run)
    }
}

/// The result that installs an update, once one is ready.
#[must_use]
pub fn offer(updates: &dyn UpdatesApi) -> Option<Command> {
    let UpdateState::Ready(version) = updates.state() else {
        return None;
    };
    Some(Command {
        id: INSTALL.to_string(),
        title: format!("Update to Lumos {version}"),
        subtitle: "Restarts Lumos, which takes a few seconds".to_string(),
        source: Source::Update,
        kind: "Update".to_string(),
        icon: Some("lumos".to_string()),
        ..Command::default()
    })
}

fn news(state: UpdateState) -> RunNews {
    let progress = |text: String, part| RunNews::Progress(Progress { text, part });
    let ended = |text: String, is_failure, next: Option<&str>| {
        RunNews::Ended(AfterAction::Say(Outcome {
            text,
            is_failure,
            next: next.map(|title| NextAction {
                title: title.to_string(),
                confirm: None,
            }),
        }))
    };
    match state {
        UpdateState::Unknown | UpdateState::Checking => progress("Checking".to_string(), None),
        UpdateState::Downloading(version, percent) => progress(
            format!("Downloading {version}"),
            Some(f32::from(percent) / 100.0),
        ),
        UpdateState::Ready(version) => ended(
            format!("{version} is ready"),
            false,
            Some("Restart to Update"),
        ),
        UpdateState::Current => ended("Lumos is up to date".to_string(), false, None),
        UpdateState::Failed(reason) => ended(reason, true, Some("Try Again")),
    }
}

impl CommandProvider for SystemPlugin {
    fn id(&self) -> &'static str {
        "lumos.system"
    }

    fn name(&self) -> &'static str {
        "Lumos"
    }

    fn run(&self, command_id: &str) -> Result<AfterAction, ApiError> {
        match command_id {
            CHECK => Ok(self.check()),
            INSTALL => {
                self.updates.install();
                Ok(AfterAction::Close)
            }
            _ => Err(ApiError::ItemNotFound(command_id.to_string())),
        }
    }

    fn take_news(&self) -> Vec<(u64, RunNews)> {
        let mut running = self.running.borrow_mut();
        let Some((run, last)) = running.as_mut() else {
            return Vec::new();
        };
        let news = news(self.updates.state());
        if *last == news {
            return Vec::new();
        }
        let run = *run;
        *last = news.clone();
        if matches!(news, RunNews::Ended(_)) {
            *running = None;
        }
        vec![(run, news)]
    }

    fn run_next(&self, _run: u64) -> Result<AfterAction, ApiError> {
        if matches!(self.updates.state(), UpdateState::Ready(_)) {
            self.updates.install();
            return Ok(AfterAction::Close);
        }
        Ok(self.check())
    }
}

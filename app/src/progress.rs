//! Shows in the palette what actions are doing and what came of them, and asks
//! before those that cannot be undone.

use crate::palette::{Core, action, refresh_selected};
use crate::{JobSign, LauncherWindow, ResultItem, Results};
use api::PageAction;
use launcher::{Job, JobState, Session};
use slint::{ComponentHandle, Model};
use std::cell::{Cell, RefCell};
use std::time::Instant;

pub const RUNNING: &str = "job:running";
pub const NEXT: &str = "job:next";
pub const CLEAR: &str = "job:clear";
pub const CANCEL: &str = "question:cancel";
pub const CONFIRM: &str = "question:confirm";

struct Question {
    about: String,
    action: PageAction,
}

thread_local! {
    static SESSION: Cell<u64> = const { Cell::new(0) };
    static QUESTION: RefCell<Option<Question>> = const { RefCell::new(None) };
}

pub fn session(is_open: bool) -> Session {
    Session {
        number: SESSION.get(),
        is_open,
    }
}

pub fn start_session() {
    SESSION.set(SESSION.get() + 1);
}

/// Asks what `action` wants to know before it runs.
pub fn ask(about: &str, action: PageAction) {
    let about = about.to_string();
    QUESTION.set(Some(Question { about, action }));
}

/// What a job offers next, if that has a question to answer first.
pub fn next_question(job: &Job) -> Option<PageAction> {
    let JobState::Ended(outcome) = &job.state else {
        return None;
    };
    let next = outcome.next.as_ref()?;
    next.confirm.as_ref()?;
    Some(PageAction {
        confirm: next.confirm.clone(),
        ..action(NEXT, &next.title, "")
    })
}

/// The action that the open question is about, which is closed with it.
pub fn take_question() -> Option<PageAction> {
    QUESTION.take().map(|question| question.action)
}

/// Whether the open question is about this item.
pub fn is_asked(about: &str) -> bool {
    QUESTION.with_borrow(|question| question.as_ref().is_some_and(|it| it.about == about))
}

/// What to say about an item, and whether something went wrong.
pub fn message(about: &str, job: Option<&Job>) -> (String, bool) {
    let question = QUESTION.with_borrow(|question| {
        let question = question.as_ref().filter(|it| it.about == about);
        question.and_then(|it| it.action.confirm.clone())
    });
    if let Some(question) = question {
        return (question, false);
    }
    match job.map(|job| &job.state) {
        Some(JobState::Ended(outcome)) => (outcome.text.clone(), outcome.is_failure),
        _ => (String::new(), false),
    }
}

/// What the place says meanwhile.
pub fn state(job: Option<&Job>, message: &str) -> String {
    let running = job.filter(|job| job.is_running() && job.shows(Instant::now()));
    let Some(job) = running.filter(|_| message.is_empty()) else {
        return message.to_string();
    };
    match part(job) {
        part if part > 0.0 => format!("{} {:.0} %", job.words(), part * 100.0),
        _ => job.words().to_string(),
    }
}

/// What can be done with an item now, given what could be done without
/// `job` and the open question.
pub fn offered(about: &str, usual: Vec<PageAction>, job: Option<&Job>) -> Vec<PageAction> {
    let answers = QUESTION.with_borrow(|question| {
        let question = question.as_ref().filter(|it| it.about == about)?;
        Some(vec![
            action(CANCEL, "Cancel", "Enter"),
            action(CONFIRM, &question.action.title, "Ctrl Enter"),
        ])
    });
    if let Some(answers) = answers {
        return answers;
    }
    match job.filter(|job| job.shows(Instant::now())) {
        Some(job) => with_job(usual, job),
        None => usual,
    }
}

/// The answer appears where the user pressed.
fn with_job(mut actions: Vec<PageAction>, job: &Job) -> Vec<PageAction> {
    let is_chosen = |action: &PageAction| action.id == job.chosen.action_id;
    let chosen = actions.iter().position(is_chosen);
    let (id, title) = match &job.state {
        JobState::Running(_) => (RUNNING, job.words()),
        JobState::Ended(outcome) => match (&outcome.next, chosen) {
            (Some(next), _) => (NEXT, next.title.as_str()),
            (None, Some(_)) if outcome.is_failure => (job.chosen.action_id.as_str(), "Try Again"),
            (None, _) if actions.is_empty() => (CLEAR, "Clear"),
            _ => return actions,
        },
    };
    let retried = chosen.filter(|_| id == job.chosen.action_id);
    let confirm = retried.and_then(|position| actions[position].confirm.clone());
    let answer = |shortcut: &str| PageAction {
        confirm: confirm.clone(),
        ..action(id, title, shortcut)
    };
    match chosen.unwrap_or(0) {
        position @ (0 | 1) if position < actions.len() => {
            actions[position] = answer(&actions[position].shortcut);
        }
        0 | 1 => actions.push(answer("Enter")),
        // Only the first two can be seen without the menu.
        position => {
            actions.remove(position);
            actions[1].shortcut.clear();
            actions.insert(1, answer("Ctrl Enter"));
        }
    }
    actions
}

/// Known part of the way, or less than 0.
pub fn part(job: &Job) -> f32 {
    match &job.state {
        JobState::Running(progress) => progress.part.unwrap_or(-1.0),
        JobState::Ended(_) => 1.0,
    }
}

pub fn sign(job: &Job) -> JobSign {
    match &job.state {
        JobState::Running(_) => JobSign::Running,
        JobState::Ended(outcome) if outcome.is_failure => JobSign::Failed,
        JobState::Ended(_) => JobSign::Done,
    }
}

/// Puts on a row what is known about its action.
pub fn mark(core: &Core, item: &mut ResultItem) {
    let core = core.borrow();
    let jobs = core.jobs();
    let job = jobs.of(&item.about).filter(|job| job.shows(Instant::now()));
    item.sign = job.map_or(JobSign::None, sign);
    item.part = job.map_or(0.0, part);
    item.note = match job {
        Some(job) if !job.is_running() => job.words().into(),
        _ => slint::SharedString::default(),
    };
}

/// Brings the signs of all rows up to date.
pub fn refresh(window: &LauncherWindow, core: &Core, is_visible: bool) {
    let items = window.global::<Results>().get_items();
    for row in 0..items.row_count() {
        let Some(shown) = items.row_data(row) else {
            continue;
        };
        let mut item = shown.clone();
        mark(core, &mut item);
        if is_visible {
            core.borrow().jobs().saw(&item.about);
        }
        if item != shown {
            items.set_row_data(row, item);
        }
    }
    refresh_selected(window, core);
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::{AfterAction, Command, NextAction, Outcome, Progress, RunNews};
    use launcher::{Chosen, Jobs};
    use std::time::Duration;

    fn usual() -> Vec<PageAction> {
        vec![
            action("0", "Get", "Enter"),
            action("1", "Look", "Ctrl Enter"),
            action("2", "Copy", "Ctrl C"),
        ]
    }

    fn shown(action_id: &str, news: RunNews, usual: Vec<PageAction>) -> Vec<String> {
        let mut jobs = Jobs::default();
        let chosen = Chosen {
            about: "a".to_string(),
            item: Command::default(),
            plugin_id: "plugin".to_string(),
            action_id: action_id.to_string(),
            action_title: "Get".to_string(),
        };
        let began = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .expect("the computer runs for longer");
        jobs.begin(chosen, 1, session(true), began);
        jobs.hear("plugin", 1, news, session(true), Instant::now());
        let actions = offered("a", usual, jobs.of("a"));
        let shown = actions.iter();
        shown
            .map(|it| format!("{} {} {}", it.id, it.title, it.shortcut))
            .collect()
    }

    #[test]
    fn trying_again_asks_again() {
        let mut jobs = Jobs::default();
        let chosen = Chosen {
            about: "a".to_string(),
            item: Command::default(),
            plugin_id: "plugin".to_string(),
            action_id: "2".to_string(),
            action_title: "Delete".to_string(),
        };
        jobs.fail(chosen, "disk full".into(), session(true), Instant::now());
        let mut actions = usual();
        actions[2].confirm = Some("Delete it?".to_string());
        let shown = offered("a", actions, jobs.of("a"));
        assert_eq!(shown[1].title, "Try Again");
        assert_eq!(shown[1].confirm.as_deref(), Some("Delete it?"));
        assert!(shown.iter().filter(|it| it.confirm.is_some()).count() == 1);
    }

    #[test]
    fn the_answer_appears_where_the_user_pressed() {
        let getting = || {
            RunNews::Progress(Progress {
                text: "Getting".to_string(),
                part: None,
            })
        };
        let ended = |is_failure, next: Option<&str>| {
            RunNews::Ended(AfterAction::Say(Outcome {
                text: "words".to_string(),
                is_failure,
                next: next.map(|title| NextAction {
                    title: title.to_string(),
                    confirm: None,
                }),
            }))
        };
        for (action_id, news, expected) in [
            (
                "0",
                getting(),
                [
                    "job:running Getting Enter",
                    "1 Look Ctrl Enter",
                    "2 Copy Ctrl C",
                ],
            ),
            (
                "1",
                getting(),
                [
                    "0 Get Enter",
                    "job:running Getting Ctrl Enter",
                    "2 Copy Ctrl C",
                ],
            ),
            (
                "2",
                getting(),
                ["0 Get Enter", "job:running Getting Ctrl Enter", "1 Look "],
            ),
            (
                "0",
                ended(false, Some("Open")),
                ["job:next Open Enter", "1 Look Ctrl Enter", "2 Copy Ctrl C"],
            ),
            (
                "1",
                ended(true, None),
                ["0 Get Enter", "1 Try Again Ctrl Enter", "2 Copy Ctrl C"],
            ),
            (
                "0",
                ended(false, None),
                ["0 Get Enter", "1 Look Ctrl Enter", "2 Copy Ctrl C"],
            ),
        ] {
            assert_eq!(shown(action_id, news, usual()), expected);
        }
        let alone = |news| shown("0", news, Vec::new());
        assert_eq!(alone(ended(true, None)), ["job:clear Clear Enter"]);
        assert_eq!(alone(getting()), ["job:running Getting Enter"]);
    }

    #[test]
    fn what_comes_next_can_ask_first() {
        let question = |confirm: Option<&str>| {
            let mut jobs = Jobs::default();
            let chosen = Chosen {
                about: "a".to_string(),
                item: Command::default(),
                plugin_id: "plugin".to_string(),
                action_id: "0".to_string(),
                action_title: "Get".to_string(),
            };
            let outcome = Outcome {
                next: Some(NextAction {
                    title: "Delete".to_string(),
                    confirm: confirm.map(String::from),
                }),
                ..Outcome::default()
            };
            jobs.tell(chosen, outcome, session(true), Instant::now());
            next_question(jobs.of("a").unwrap())
        };
        assert_eq!(question(None), None);
        let asked = question(Some("Delete it?")).unwrap();
        assert_eq!((asked.id.as_str(), asked.title.as_str()), (NEXT, "Delete"));
        assert_eq!(asked.confirm.as_deref(), Some("Delete it?"));
    }

    #[test]
    fn a_question_offers_the_harmless_answer_first() {
        let delete = PageAction {
            confirm: Some("Delete it?".to_string()),
            ..action("1", "Delete", "Ctrl Enter")
        };
        ask("a", delete.clone());
        let answers = offered("a", usual(), None);
        let answers: Vec<_> = answers
            .iter()
            .map(|it| (it.id.as_str(), it.title.as_str()))
            .collect();
        assert_eq!(answers, [(CANCEL, "Cancel"), (CONFIRM, "Delete")]);
        assert_eq!(offered("b", usual(), None), usual());
        assert_eq!(message("a", None), ("Delete it?".to_string(), false));
        assert_eq!(message("b", None).0, "");
        assert_eq!(take_question(), Some(delete));
        assert_eq!(offered("a", usual(), None), usual());
    }
}

//! Actions that take a while: what they are doing, what came of them, and what
//! to say about it while Lumos is closed.

use api::{AfterAction, Command, NextAction, Outcome, Progress, RunNews};
use std::time::{Duration, Instant};

/// Most actions are done sooner, and a sign for them would only flicker.
pub const SIGN_DELAY: Duration = Duration::from_millis(200);
/// A press meant for the action that was offered until now.
const PRESS_PAUSE: Duration = Duration::from_millis(400);
/// How late the outcome of a global shortcut may still act on another program.
const PROMPT: Duration = Duration::from_secs(3);
const LONG: Duration = Duration::from_secs(5);
const WORDS_TIME: Duration = Duration::from_millis(2600);
const FAILURE_TIME: Duration = Duration::from_secs(6);
const QUIET_CHECK: Duration = Duration::from_secs(10);

/// In front of the number of a job, in the id of its result.
pub const JOB_ID: &str = "lumos.jobs/";

/// What the user sees of Lumos at some moment. Counting the times it was
/// opened tells one search from the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session {
    pub number: u64,
    pub is_open: bool,
}

/// An action chosen by the user, and the item it belongs to.
#[derive(Debug, Clone)]
pub struct Chosen {
    /// See [`about`].
    pub about: String,
    pub item: Command,
    pub plugin_id: String,
    pub action_id: String,
    pub action_title: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum JobState {
    Running(Progress),
    Ended(Outcome),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    Nothing,
    Since(Instant),
    Everything,
}

#[derive(Debug, Clone)]
pub struct Job {
    pub chosen: Chosen,
    pub state: JobState,
    number: u64,
    run: Option<u64>,
    began: Instant,
    began_in: Session,
    changed: Instant,
    was_seen: bool,
    said: Said,
    was_aside: bool,
    /// Only said once, and not kept for later.
    is_passing: bool,
    /// Came too late to happen by itself.
    held: Option<AfterAction>,
}

impl Job {
    #[must_use]
    pub fn is_running(&self) -> bool {
        matches!(self.state, JobState::Running(_))
    }

    #[must_use]
    pub fn shows(&self, now: Instant) -> bool {
        !self.is_running() || now.duration_since(self.began) >= SIGN_DELAY
    }

    #[must_use]
    pub fn takes_presses(&self, now: Instant) -> bool {
        !self.is_running() && now.duration_since(self.changed) >= PRESS_PAUSE
    }

    /// What it is doing, or what came of it.
    #[must_use]
    pub fn words(&self) -> &str {
        match &self.state {
            JobState::Running(progress) if progress.text.is_empty() => &self.chosen.action_title,
            JobState::Running(progress) => &progress.text,
            JobState::Ended(outcome) => &outcome.text,
        }
    }

    fn end(&mut self, outcome: Outcome, now: Instant) {
        self.state = JobState::Ended(outcome);
        self.changed = now;
        self.said = Said::Nothing;
    }
}

/// What an item is recognized by, wherever it is shown.
#[must_use]
pub fn about(page: Option<&crate::ListView>, item: &Command) -> String {
    match page {
        _ if !item.identity.is_empty() => item.identity.clone(),
        Some(page) => format!("{}/{}\n{}", page.plugin_id, page.command_id, item.id),
        None => item.id.clone(),
    }
}

/// What an ended job offers.
#[derive(Debug)]
pub(crate) enum Next {
    Held(AfterAction),
    /// Continue after this run.
    Run(Box<Chosen>, u64),
}

/// What to show while Lumos is closed.
#[derive(Debug, Clone)]
pub struct Message {
    pub job: Job,
    /// Otherwise only the icon and how far it is.
    pub has_words: bool,
    /// Beside the clock instead of in the middle.
    pub is_aside: bool,
}

#[derive(Debug, Default)]
pub struct Jobs {
    jobs: Vec<Job>,
    last_number: u64,
}

impl Jobs {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    /// The latest one of an item.
    #[must_use]
    pub fn of(&self, about: &str) -> Option<&Job> {
        let mut jobs = self.jobs.iter().rev();
        jobs.find(|job| job.chosen.about == about)
    }

    fn add(&mut self, chosen: Chosen, state: JobState, session: Session, now: Instant) -> &mut Job {
        self.jobs
            .retain(|job| job.is_running() || job.chosen.about != chosen.about);
        self.last_number += 1;
        self.jobs.push(Job {
            chosen,
            state,
            number: self.last_number,
            run: None,
            began: now,
            began_in: session,
            changed: now,
            was_seen: false,
            said: Said::Nothing,
            was_aside: false,
            is_passing: false,
            held: None,
        });
        self.jobs.last_mut().expect("one was added")
    }

    pub fn begin(&mut self, chosen: Chosen, run: u64, session: Session, now: Instant) {
        let state = JobState::Running(Progress::default());
        self.add(chosen, state, session, now).run = Some(run);
    }

    /// Something that was done at once, but cannot be seen.
    pub fn tell(&mut self, chosen: Chosen, outcome: Outcome, session: Session, now: Instant) {
        let state = JobState::Ended(outcome);
        self.add(chosen, state, session, now).is_passing = true;
    }

    pub(crate) fn palette_opened(&mut self) {
        self.jobs.retain(|job| !job.is_passing);
    }

    /// Something that Lumos itself could not do.
    pub fn fail(&mut self, chosen: Chosen, reason: String, session: Session, now: Instant) {
        let outcome = Outcome {
            text: reason,
            is_failure: true,
            next: None,
        };
        self.add(chosen, JobState::Ended(outcome), session, now);
    }

    /// Takes in what a plugin reported, and returns what is left to do now.
    pub fn hear(
        &mut self,
        plugin_id: &str,
        run: u64,
        news: RunNews,
        session: Session,
        now: Instant,
    ) -> Option<AfterAction> {
        let is_it = |job: &Job| {
            job.run == Some(run) && job.is_running() && job.chosen.plugin_id == plugin_id
        };
        let index = self.jobs.iter().position(is_it)?;
        let job = &mut self.jobs[index];
        let after = match news {
            RunNews::Progress(progress) => {
                job.state = JobState::Running(progress);
                return None;
            }
            RunNews::Ended(after) => after,
        };
        let is_prompt = session.is_open || now.duration_since(job.began) < PROMPT;
        let outcome = match after {
            AfterAction::Say(outcome) => outcome,
            AfterAction::Reload | AfterAction::Stay | AfterAction::Wait(_) => {
                self.jobs.remove(index);
                return None;
            }
            after if job.began_in == session && is_prompt => {
                self.jobs.remove(index);
                return Some(after);
            }
            after @ (AfterAction::Paste | AfterAction::PasteText(_)) => {
                job.held = Some(after);
                Outcome {
                    text: "Ready to paste".to_string(),
                    is_failure: false,
                    next: Some(NextAction {
                        title: "Paste".to_string(),
                        confirm: None,
                    }),
                }
            }
            _ => Outcome {
                text: "Done".to_string(),
                ..Outcome::default()
            },
        };
        job.end(outcome, now);
        if session.is_open {
            job.said = Said::Everything;
        }
        None
    }

    /// Takes out what a job offers next: something held back, or the run to
    /// continue.
    pub(crate) fn take_next(&mut self, about: &str) -> Option<Next> {
        let index = self.jobs.iter().rposition(|job| {
            let offers = matches!(&job.state, JobState::Ended(outcome) if outcome.next.is_some());
            offers && job.chosen.about == about
        })?;
        let job = self.jobs.remove(index);
        match job.held {
            Some(held) => Some(Next::Held(held)),
            None => job.run.map(|run| Next::Run(Box::new(job.chosen), run)),
        }
    }

    pub fn dismiss(&mut self, about: &str) {
        self.jobs
            .retain(|job| job.is_running() || job.chosen.about != about);
    }

    /// The user saw the item together with what came of its action.
    pub fn saw(&mut self, about: &str) {
        for job in &mut self.jobs {
            if job.chosen.about == about && !job.is_running() {
                job.was_seen = true;
            }
        }
    }

    pub fn palette_closed(&mut self) {
        self.jobs.retain(|job| job.is_running() || !job.was_seen);
    }

    /// Plugins that were read again know nothing of their earlier runs.
    pub(crate) fn lose_runs(&mut self, is_lost: impl Fn(&str) -> bool, now: Instant) {
        for job in &mut self.jobs {
            if job.held.is_some() || !is_lost(&job.chosen.plugin_id) {
                continue;
            }
            job.run = None;
            match &mut job.state {
                JobState::Ended(outcome) => outcome.next = None,
                JobState::Running(_) => {
                    let outcome = Outcome {
                        text: "Ended because its plugin was changed".to_string(),
                        is_failure: true,
                        next: None,
                    };
                    job.end(outcome, now);
                }
            }
        }
    }

    /// One result for each item, the latest first.
    pub(crate) fn results(&self) -> Vec<Command> {
        let mut known: Vec<&str> = Vec::new();
        let mut results = Vec::new();
        for job in self.jobs.iter().rev() {
            if !known.contains(&job.chosen.about.as_str()) {
                known.push(&job.chosen.about);
                results.push(Command {
                    id: format!("{JOB_ID}{}", job.number),
                    identity: job.chosen.about.clone(),
                    ..job.chosen.item.clone()
                });
            }
        }
        results
    }

    /// What to show while Lumos is closed, and when to ask again.
    pub fn message(&mut self, is_quiet: bool, now: Instant) -> (Option<Message>, Option<Duration>) {
        if is_quiet {
            for job in &mut self.jobs {
                if !job.is_running() {
                    job.said = Said::Everything;
                }
            }
            let has_running = self.jobs.iter().any(Job::is_running);
            return (None, has_running.then_some(QUIET_CHECK));
        }
        for job in &mut self.jobs {
            let JobState::Ended(outcome) = &job.state else {
                continue;
            };
            let time = if outcome.is_failure {
                FAILURE_TIME
            } else {
                WORDS_TIME
            };
            if let Some(left) = job.say(time, now) {
                let message = Message {
                    job: job.clone(),
                    has_words: true,
                    is_aside: job.was_aside,
                };
                return (Some(message), Some(left));
            }
        }
        let has_been_long = |job: &&mut Job| now.duration_since(job.began) >= LONG;
        let running = self.jobs.iter_mut().rev().filter(|job| job.is_running());
        if let Some(job) = running.into_iter().find(has_been_long) {
            let left = job.say(WORDS_TIME, now);
            job.was_aside |= left.is_none();
            let message = Message {
                job: job.clone(),
                has_words: left.is_some(),
                is_aside: job.was_aside,
            };
            return (Some(message), Some(left.unwrap_or(QUIET_CHECK)));
        }
        let running = self.jobs.iter().filter(|job| job.is_running());
        let next = running.map(|job| LONG.saturating_sub(now.duration_since(job.began)));
        (None, next.min())
    }
}

impl Job {
    /// How much longer to show its words.
    fn say(&mut self, time: Duration, now: Instant) -> Option<Duration> {
        let since = match self.said {
            Said::Nothing => now,
            Said::Since(since) => since,
            Said::Everything => return None,
        };
        let left = time.checked_sub(now.duration_since(since));
        let left = left.filter(|left| !left.is_zero());
        self.said = left.map_or(Said::Everything, |_| Said::Since(since));
        left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: Session = Session {
        number: 1,
        is_open: true,
    };
    const CLOSED: Session = Session {
        number: 1,
        is_open: false,
    };

    fn chosen(about: &str) -> Chosen {
        Chosen {
            about: about.to_string(),
            item: Command {
                title: about.to_string(),
                ..Command::default()
            },
            plugin_id: "plugin".to_string(),
            action_id: "0".to_string(),
            action_title: "Download".to_string(),
        }
    }

    fn said(text: &str, is_failure: bool) -> RunNews {
        RunNews::Ended(AfterAction::Say(Outcome {
            text: text.to_string(),
            is_failure,
            next: Some(NextAction {
                title: "Open".to_string(),
                confirm: None,
            }),
        }))
    }

    fn after(seconds: f32, start: Instant) -> Instant {
        start + Duration::from_secs_f32(seconds)
    }

    #[test]
    fn a_late_outcome_leaves_other_windows_alone() {
        let start = Instant::now();
        let paste = AfterAction::PasteText("x".to_string());
        let reopened = Session { number: 2, ..OPEN };
        for (began, ended, seconds, acts) in [
            (OPEN, OPEN, 60.0, true),
            (OPEN, CLOSED, 1.0, false),
            (OPEN, reopened, 1.0, false),
            (CLOSED, CLOSED, 1.0, true),
            (CLOSED, CLOSED, 4.0, false),
        ] {
            let mut jobs = Jobs::default();
            jobs.begin(chosen("a"), 1, began, start);
            let news = RunNews::Ended(paste.clone());
            let left = jobs.hear("plugin", 1, news, ended, after(seconds, start));
            assert_eq!(left, acts.then(|| paste.clone()), "{began:?} {ended:?}");
            if acts {
                assert!(jobs.of("a").is_none());
            } else {
                assert_eq!(jobs.of("a").unwrap().words(), "Ready to paste");
                assert!(matches!(jobs.take_next("a"), Some(Next::Held(held)) if held == paste));
                assert!(jobs.of("a").is_none());
            }
        }
    }

    #[test]
    fn news_reach_only_the_run_they_are_about() {
        let start = Instant::now();
        let mut jobs = Jobs::default();
        jobs.begin(chosen("a"), 1, OPEN, start);
        jobs.begin(chosen("b"), 2, OPEN, start);
        let progress = |part| {
            RunNews::Progress(Progress {
                text: "Getting".to_string(),
                part: Some(part),
            })
        };
        jobs.hear("plugin", 2, progress(0.5), OPEN, start);
        jobs.hear("other", 1, progress(0.9), OPEN, start);
        assert_eq!(jobs.of("a").unwrap().words(), "Download");
        assert_eq!(jobs.of("b").unwrap().words(), "Getting");
        jobs.hear("plugin", 1, said("Got it", false), OPEN, start);
        jobs.hear("plugin", 1, progress(0.9), OPEN, start);
        assert_eq!(jobs.of("a").unwrap().words(), "Got it");
        assert!(!jobs.of("a").unwrap().takes_presses(after(0.3, start)));
        assert!(jobs.of("a").unwrap().takes_presses(after(0.5, start)));
        assert!(!jobs.of("b").unwrap().takes_presses(after(9.0, start)));
        let titles: Vec<String> = jobs.results().into_iter().map(|c| c.title).collect();
        assert_eq!(titles, ["b", "a"]);
    }

    #[test]
    fn results_stay_until_they_were_seen() {
        let start = Instant::now();
        let mut jobs = Jobs::default();
        jobs.begin(chosen("a"), 1, OPEN, start);
        jobs.begin(chosen("b"), 2, OPEN, start);
        jobs.saw("a");
        jobs.hear("plugin", 1, said("Got it", false), CLOSED, start);
        jobs.palette_closed();
        assert!(jobs.of("a").is_some());
        jobs.saw("a");
        jobs.saw("b");
        jobs.palette_closed();
        assert!(jobs.of("a").is_none());
        assert!(jobs.of("b").is_some());
        jobs.lose_runs(|plugin| plugin == "plugin", start);
        assert!(jobs.of("b").unwrap().words().contains("plugin was changed"));
    }

    #[test]
    fn closed_it_says_little() {
        let start = Instant::now();
        let mut jobs = Jobs::default();
        jobs.begin(chosen("a"), 1, OPEN, start);
        let shown = |jobs: &mut Jobs, seconds| {
            let (message, wake) = jobs.message(false, after(seconds, start));
            (message.map(|it| (it.has_words, it.is_aside)), wake)
        };
        let seconds = |seconds| Some(Duration::from_secs_f32(seconds));
        assert_eq!(shown(&mut jobs, 1.0), (None, seconds(4.0)));
        assert_eq!(shown(&mut jobs, 5.0).0, Some((true, false)));
        assert_eq!(shown(&mut jobs, 7.0).0, Some((true, false)));
        assert_eq!(shown(&mut jobs, 8.0).0, Some((false, true)));
        jobs.hear(
            "plugin",
            1,
            said("Got it", false),
            CLOSED,
            after(9.0, start),
        );
        assert_eq!(shown(&mut jobs, 9.0).0, Some((true, true)));
        assert_eq!(shown(&mut jobs, 12.0), (None, None));
        assert_eq!(jobs.results().len(), 1);

        jobs.begin(chosen("b"), 2, OPEN, start);
        jobs.hear("plugin", 2, said("No", true), CLOSED, after(1.0, start));
        assert_eq!(shown(&mut jobs, 1.0).0, Some((true, false)));
        assert_eq!(shown(&mut jobs, 6.9).0, Some((true, false)));
        assert_eq!(shown(&mut jobs, 7.1).0, None);

        let done = Outcome {
            text: "Off".to_string(),
            ..Outcome::default()
        };
        jobs.tell(chosen("m"), done, CLOSED, start);
        assert_eq!(shown(&mut jobs, 1.0).0, Some((true, false)));
        jobs.palette_opened();
        assert!(jobs.of("m").is_none());

        jobs.begin(chosen("c"), 3, OPEN, start);
        jobs.hear("plugin", 3, said("Got it", false), OPEN, start);
        assert_eq!(shown(&mut jobs, 1.0).0, None);
        jobs.begin(chosen("d"), 4, OPEN, start);
        jobs.hear("plugin", 4, said("Got it", false), CLOSED, start);
        assert!(jobs.message(true, start).0.is_none());
        assert_eq!(shown(&mut jobs, 1.0).0, None);
    }
}

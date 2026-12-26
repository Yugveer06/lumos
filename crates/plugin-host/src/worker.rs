//! The plugin's side: a process that runs one script and nothing else.

use crate::engine::{Engine, Step, Waiting};
use crate::outside::Answer;
use crate::permissions::Permissions;
use protocol::{Call, Reply, Request, Response, Start, read_line, write_line};
use std::collections::HashMap;
use std::io;
use std::rc::Rc;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

const IDLE_LIMIT: Duration = Duration::from_secs(5 * 60);
/// Typing on makes most searches pointless before a website would have to
/// answer them.
const TYPING_PAUSE: Duration = Duration::from_millis(150);

enum Event {
    Request(Request),
    Answer(u64, Result<Answer, String>),
    /// Of the task that a request waits for.
    Progress(u64, Reply),
    Gone,
}

struct Task {
    waiting: Waiting,
    /// `None` once the request is on its way.
    sends_at: Option<Instant>,
}

/// Serves until Lumos is gone or nothing was asked for a while.
pub fn run() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let Some(start) = read_line::<Start>(&mut input)? else {
        return Ok(());
    };
    drop(input);
    let (events, inbox) = channel();
    let requests = events.clone();
    thread::spawn(move || {
        let mut input = io::stdin().lock();
        while let Ok(Some(request)) = read_line(&mut input) {
            if requests.send(Event::Request(request)).is_err() {
                return;
            }
        }
        let _ = requests.send(Event::Gone);
    });

    let permissions = Permissions::parse(&start.permissions);
    let engine = permissions.and_then(|permissions| {
        let permissions = Rc::new(permissions);
        Engine::start(&start, &permissions).map(|engine| (engine, permissions))
    });
    let mut worker = Worker {
        engine,
        tasks: HashMap::new(),
        events,
    };
    loop {
        let now = Instant::now();
        let next = worker.tasks.values().filter_map(|task| task.sends_at).min();
        let patience = next.map_or(IDLE_LIMIT, |next| next.saturating_duration_since(now));
        match inbox.recv_timeout(patience) {
            Ok(Event::Request(request)) => worker.begin(request)?,
            Ok(Event::Answer(id, answer)) => worker.go_on(id, answer)?,
            Ok(Event::Progress(id, reply)) => worker.pass_on(id, reply)?,
            Ok(Event::Gone) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) if worker.tasks.is_empty() => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {}
        }
        worker.send_due();
    }
}

struct Worker {
    /// Or why the script cannot run.
    engine: Result<(Engine, Rc<Permissions>), String>,
    tasks: HashMap<u64, Task>,
    events: Sender<Event>,
}

impl Worker {
    fn begin(&mut self, request: Request) -> io::Result<()> {
        if let Call::Search { command, .. } = &request.call {
            self.tasks.retain(|_, task| {
                !matches!(&task.waiting.call, Call::Search { command: other, .. } if other == command)
            });
        }
        let is_typing = matches!(&request.call, Call::Search { query, .. } if !query.is_empty());
        let step = match &mut self.engine {
            Ok((engine, _)) => engine.call(request.id, &request.settings, request.call),
            Err(e) => Step::Finished(Reply::Failed(e.clone())),
        };
        let pause = if is_typing {
            TYPING_PAUSE
        } else {
            Duration::ZERO
        };
        self.follow(request.id, step, pause)
    }

    fn go_on(&mut self, id: u64, answer: Result<Answer, String>) -> io::Result<()> {
        let (Some(task), Ok((engine, _))) = (self.tasks.remove(&id), &mut self.engine) else {
            return Ok(());
        };
        let step = engine.answer(id, task.waiting, answer);
        self.follow(id, step, Duration::ZERO)
    }

    fn pass_on(&self, id: u64, reply: Reply) -> io::Result<()> {
        if !self.tasks.contains_key(&id) {
            return Ok(());
        }
        write_line(&mut io::stdout().lock(), &Response { id, reply })
    }

    fn follow(&mut self, id: u64, step: Step, pause: Duration) -> io::Result<()> {
        let mut out = io::stdout().lock();
        if let Ok((engine, _)) = &self.engine {
            for line in engine.take_printed() {
                let reply = Reply::Printed(line);
                write_line(&mut out, &Response { id, reply })?;
            }
            if let Some(reply) = engine.take_progress() {
                write_line(&mut out, &Response { id, reply })?;
            }
        }
        match step {
            Step::Finished(reply) => write_line(&mut out, &Response { id, reply }),
            Step::Waits(waiting) => {
                let sends_at = Some(Instant::now() + pause);
                let waiting = *waiting;
                self.tasks.insert(id, Task { waiting, sends_at });
                Ok(())
            }
        }
    }

    fn send_due(&mut self) {
        let Ok((_, permissions)) = &self.engine else {
            return;
        };
        let now = Instant::now();
        for (id, task) in &mut self.tasks {
            if task.sends_at.is_none_or(|time| time > now) {
                continue;
            }
            task.sends_at = None;
            let (id, request) = (*id, task.waiting.task.clone());
            let (permissions, events) = (Permissions::clone(permissions), self.events.clone());
            thread::spawn(move || {
                let answer = request.perform(&permissions, |reply| {
                    let _ = events.send(Event::Progress(id, reply));
                });
                let _ = events.send(Event::Answer(id, answer));
            });
        }
    }
}

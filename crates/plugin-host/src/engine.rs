//! Runs the script of one plugin.

use crate::http::{WebRequest, encoded};
use crate::items::{Functions, read_items, read_outcome};
use crate::outside::{Answer, Task};
use crate::permissions::{Permissions, known_folders};
use crate::speed::SpeedTest;
use crate::sqlite;
use mlua::{
    Error, Function, IntoLuaMulti, Lua, LuaSerdeExt, MultiValue, SerializeOptions, Table, Thread,
    ThreadStatus, UserData, Value, VmState,
};
use protocol::{Action, Call, Effect, Reply, Start, Told};
use serde_json::{Map, Value as Json};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

const MAIN: &str = "main";
const MAX_MEMORY: usize = 64 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// How long a script may keep going without waiting for anything.
const TIME_LIMIT: Duration = Duration::from_secs(2);
/// Searches whose actions can still be run.
const REMEMBERED_SEARCHES: usize = 4;
/// Runs whose offered next step can still be taken.
const REMEMBERED_RUNS: usize = 32;
/// More does not fit where it is shown.
const MAX_PROGRESS_LETTERS: usize = 60;

/// A script that waits for something outside.
pub struct Waiting {
    thread: Thread,
    function: Function,
    pub task: Task,
    pub call: Call,
}

pub enum Step {
    Finished(Reply),
    Waits(Box<Waiting>),
}

pub struct Engine {
    lua: Lua,
    api: Table,
    commands: Table,
    deadline: Rc<Cell<Instant>>,
    printed: Rc<RefCell<Vec<String>>>,
    progress: Rc<RefCell<Option<Reply>>>,
    searches: VecDeque<(u64, Functions)>,
    next: VecDeque<(u64, Function)>,
}

struct Prepared(Task);
impl UserData for Prepared {}

impl Engine {
    pub fn start(start: &Start, permissions: &Rc<Permissions>) -> Result<Self, String> {
        let lua = Lua::new();
        let deadline = Rc::new(Cell::new(Instant::now() + TIME_LIMIT));
        let printed = Rc::default();
        let progress = Rc::default();
        let until = deadline.clone();
        lua.set_interrupt(move |_| {
            if Instant::now() < until.get() {
                Ok(VmState::Continue)
            } else {
                Err(Error::runtime("it ran for too long without an answer"))
            }
        });
        let folder = PathBuf::from(&start.folder);
        let prepared = lua
            .set_memory_limit(MAX_MEMORY)
            .and_then(|_| library(&lua, start, permissions, &printed, &deadline))
            .and_then(|api| add_progress(&lua, &api, &progress).map(|()| api))
            .map_err(|e| readable(&e))?;
        let commands = module(&lua, &folder, MAIN).map_err(|e| readable(&e))?;
        let Value::Table(commands) = commands else {
            return Err("main.luau returns no table of commands".to_string());
        };
        Ok(Self {
            lua,
            api: prepared,
            commands,
            deadline,
            printed,
            progress,
            searches: VecDeque::new(),
            next: VecDeque::new(),
        })
    }

    pub fn take_printed(&self) -> Vec<String> {
        self.printed.take()
    }

    pub fn take_progress(&self) -> Option<Reply> {
        self.progress.take()
    }

    pub fn call(&mut self, id: u64, settings: &Map<String, Json>, call: Call) -> Step {
        let thread = self.prepare(settings, &call);
        match thread {
            Ok((function, thread, arguments)) => self.resume(id, function, thread, call, arguments),
            Err(e) => Step::Finished(Reply::Failed(e)),
        }
    }

    fn prepare(
        &self,
        settings: &Map<String, Json>,
        call: &Call,
    ) -> Result<(Function, Thread, MultiValue), String> {
        let explained = |e: Error| readable(&e);
        let settings = to_lua(&self.lua, settings).map_err(explained)?;
        self.api.set_readonly(false);
        self.api.set("settings", settings).map_err(explained)?;
        self.api.set_readonly(true);
        let nothing = MultiValue::new;
        let (function, arguments) = match call {
            Call::Search {
                command,
                query,
                filter,
            } => {
                let words = (query.as_str(), filter.as_deref());
                let words = words.into_lua_multi(&self.lua).map_err(explained)?;
                (self.command(command)?, words)
            }
            Call::Run { command } => (self.command(command)?, nothing()),
            Call::Act {
                search,
                item,
                action,
            } => {
                let functions = self.searches.iter().find(|(id, _)| id == search);
                let function = functions
                    .and_then(|(_, items)| items.get(*item)?.get(*action)?.clone())
                    .ok_or("this list is out of date, search again")?;
                (function, nothing())
            }
            Call::Next { run } => {
                let next = self.next.iter().find(|(id, _)| id == run);
                let (_, function) = next.ok_or("this was too long ago, start again")?;
                (function.clone(), nothing())
            }
        };
        let thread = self
            .lua
            .create_thread(function.clone())
            .map_err(explained)?;
        Ok((function, thread, arguments))
    }

    fn command(&self, name: &str) -> Result<Function, String> {
        match self.commands.get(name) {
            Ok(Value::Function(function)) => Ok(function),
            _ => Err(format!("main.luau returns no function \"{name}\"")),
        }
    }

    pub fn answer(&mut self, id: u64, waiting: Waiting, answer: Result<Answer, String>) -> Step {
        let table = match self.answer_table(answer) {
            Ok(table) => table,
            Err(e) => return Step::Finished(Reply::Failed(readable(&e))),
        };
        let Waiting {
            thread,
            function,
            call,
            ..
        } = waiting;
        self.resume(id, function, thread, call, Value::Table(table))
    }

    fn answer_table(&self, answer: Result<Answer, String>) -> mlua::Result<Table> {
        let table = self.lua.create_table()?;
        match answer {
            Ok(Answer::Numbers(numbers)) => {
                for (name, value) in numbers {
                    table.set(name, value)?;
                }
            }
            Ok(Answer::Web(response)) => {
                table.set("status", response.status)?;
                table.set("text", self.lua.create_string(&response.body)?)?;
            }
            Err(e) => table.set("error", e)?,
        }
        Ok(table)
    }

    fn resume(
        &mut self,
        id: u64,
        function: Function,
        thread: Thread,
        call: Call,
        arguments: impl IntoLuaMulti,
    ) -> Step {
        self.deadline.set(Instant::now() + TIME_LIMIT);
        let result = match thread.resume::<Value>(arguments) {
            Ok(result) => result,
            Err(e) => return Step::Finished(self.failed(id, function, &call, readable(&e))),
        };
        if thread.status() == ThreadStatus::Resumable {
            let task = result
                .as_userdata()
                .and_then(|data| data.borrow::<Prepared>().ok())
                .map(|prepared| prepared.0.clone());
            return match task {
                Some(task) => Step::Waits(Box::new(Waiting {
                    thread,
                    function,
                    task,
                    call,
                })),
                None => Step::Finished(Reply::Failed(
                    "coroutine.yield only works inside your own coroutines".to_string(),
                )),
            };
        }
        let reply = if matches!(call, Call::Search { .. }) {
            read_items(result).map(|(items, functions)| {
                self.searches.push_front((id, functions));
                self.searches.truncate(REMEMBERED_SEARCHES);
                Reply::Items(items)
            })
        } else {
            read_outcome(&result).map(|(reply, next)| match reply {
                Reply::Told(told) if told.is_failure && told.next.is_none() => {
                    self.failed(id, function.clone(), &call, told.text)
                }
                reply => {
                    self.remember(id, next);
                    reply
                }
            })
        };
        Step::Finished(reply.unwrap_or_else(|e| self.failed(id, function, &call, e)))
    }

    /// Commands and actions can be tried again.
    fn failed(&mut self, id: u64, function: Function, call: &Call, text: String) -> Reply {
        if matches!(call, Call::Search { .. }) {
            return Reply::Failed(text);
        }
        self.remember(id, Some(function));
        Reply::Told(Told {
            text,
            is_failure: true,
            next: Some(Action {
                title: "Try Again".to_string(),
                shortcut: None,
                confirm: None,
                effect: Effect::Call,
            }),
        })
    }

    fn remember(&mut self, run: u64, next: Option<Function>) {
        if let Some(next) = next {
            self.next.push_front((run, next));
            self.next.truncate(REMEMBERED_RUNS);
        }
    }
}

/// Missing values become `nil`, which scripts expect.
fn to_lua(lua: &Lua, value: &impl serde::Serialize) -> mlua::Result<Value> {
    let options = SerializeOptions::new()
        .serialize_none_to_null(false)
        .serialize_unit_to_null(false)
        .set_array_metatable(false);
    lua.to_value_with(value, options)
}

fn add_progress(lua: &Lua, api: &Table, progress: &Rc<RefCell<Option<Reply>>>) -> mlua::Result<()> {
    let latest = progress.clone();
    let report = lua.create_function(move |_, (text, part): (Option<String>, Option<f32>)| {
        let line = text.unwrap_or_default();
        let line = line.lines().next().unwrap_or_default();
        latest.replace(Some(Reply::Progress {
            text: line.chars().take(MAX_PROGRESS_LETTERS).collect(),
            part: part
                .filter(|part| part.is_finite())
                .map(|part| part.clamp(0.0, 1.0)),
        }));
        Ok(())
    })?;
    api.set_readonly(false);
    api.set("progress", report)?;
    api.set_readonly(true);
    Ok(())
}

/// Makes `lumos` and takes away what could reach around it.
fn library(
    lua: &Lua,
    start: &Start,
    permissions: &Rc<Permissions>,
    printed: &Rc<RefCell<Vec<String>>>,
    deadline: &Rc<Cell<Instant>>,
) -> mlua::Result<Table> {
    let api = lua.create_table()?;
    let folders = lua.create_table()?;
    for (name, folder) in known_folders() {
        folders.set(name, folder)?;
    }
    api.set("folders", folders)?;
    api.set(
        "decode",
        lua.create_function(|lua, text: mlua::String| {
            let value: Json = serde_json::from_slice(&text.as_bytes())
                .map_err(|e| Error::runtime(format!("this is no JSON: {e}")))?;
            to_lua(lua, &value)
        })?,
    )?;
    api.set(
        "encode",
        lua.create_function(|lua, value: Value| {
            let value: Json = lua.from_value(value)?;
            Ok(value.to_string())
        })?,
    )?;
    api.set(
        "lower",
        lua.create_function(|_, text: String| Ok(text.to_lowercase()))?,
    )?;
    api.set(
        "encodeUrl",
        lua.create_function(|_, text: mlua::String| Ok(encoded(&text.to_string_lossy())))?,
    )?;
    add_files(lua, &api, permissions, deadline)?;
    api.set("storage", storage(lua, PathBuf::from(&start.storage_file))?)?;

    let allowed = permissions.clone();
    let prepare = lua.create_function(move |lua, options: Table| {
        let request = web_request(lua, &options)?;
        request.check(&allowed).map_err(Error::runtime)?;
        Ok(Prepared(Task::Web(request)))
    })?;
    let allowed = permissions.clone();
    let prepare_test = lua.create_function(move |_, options: Table| {
        let test = speed_test(&options)?;
        test.check(&allowed).map_err(Error::runtime)?;
        Ok(Prepared(Task::Speed(test)))
    })?;
    lua.load(include_str!("prelude.luau"))
        .set_name("=lumos")
        .call::<()>((api.clone(), prepare, prepare_test))?;

    let globals = lua.globals();
    globals.set("lumos", &api)?;
    let lines = printed.clone();
    globals.set(
        "print",
        lua.create_function(move |_, values: mlua::MultiValue| {
            let words: Result<Vec<String>, _> = values.iter().map(Value::to_string).collect();
            lines.borrow_mut().push(words?.join(" "));
            Ok(())
        })?,
    )?;
    let folder = PathBuf::from(&start.folder);
    let loaded = lua.create_table()?;
    globals.set(
        "require",
        lua.create_function(move |lua, name: String| {
            let file = name.strip_prefix("./").unwrap_or(&name).to_string();
            let is_plain = file
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/'));
            if !is_plain || file.is_empty() || file.starts_with('/') {
                return Err(Error::runtime(format!(
                    "\"{name}\" is no file of this plugin; write require(\"./file\")"
                )));
            }
            let known: Value = loaded.get(file.as_str())?;
            if !known.is_nil() {
                return Ok(known);
            }
            let value = module(lua, &folder, &file)?;
            loaded.set(file, &value)?;
            Ok(value)
        })?,
    )?;
    for name in ["loadstring", "collectgarbage", "getfenv", "setfenv"] {
        globals.set(name, Value::Nil)?;
    }
    lua.sandbox(true)?;
    Ok(api)
}

fn module(lua: &Lua, folder: &Path, name: &str) -> mlua::Result<Value> {
    let source = fs::read_to_string(folder.join(name).with_extension("luau"))
        .map_err(|e| Error::runtime(format!("{name}.luau could not be read: {e}")))?;
    lua.load(source)
        .set_name(format!("={name}.luau"))
        .set_mode(mlua::ChunkMode::Text)
        .eval()
}

fn add_files(
    lua: &Lua,
    api: &Table,
    permissions: &Rc<Permissions>,
    deadline: &Rc<Cell<Instant>>,
) -> mlua::Result<()> {
    let allowed = permissions.clone();
    api.set(
        "readFile",
        lua.create_function(move |lua, path: String| {
            let path = allowed.readable(&path).map_err(Error::runtime)?;
            let unreadable =
                |e: std::io::Error| Error::runtime(format!("the file could not be read: {e}"));
            let metadata = match fs::metadata(&path) {
                Ok(metadata) if metadata.is_dir() => return Ok(Value::Nil),
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Value::Nil),
                other => other.map_err(unreadable)?,
            };
            if metadata.len() > MAX_FILE_BYTES {
                return Err(Error::runtime("the file is larger than 8 MB"));
            }
            let content = fs::read(&path).map_err(unreadable)?;
            lua.create_string(content).map(Value::String)
        })?,
    )?;
    let allowed = permissions.clone();
    api.set(
        "exists",
        lua.create_function(move |_, path: String| {
            let path = allowed.visible(&path).map_err(Error::runtime)?;
            Ok(path.exists())
        })?,
    )?;
    let (allowed, deadline) = (permissions.clone(), deadline.clone());
    api.set(
        "queryDatabase",
        lua.create_function(
            move |lua, (path, sql, values): (String, String, Option<Table>)| {
                let path = allowed.readable(&path).map_err(Error::runtime)?;
                let values: Vec<Json> = match values {
                    Some(values) => values
                        .sequence_values::<Value>()
                        .map(|value| lua.from_value(value?))
                        .collect::<mlua::Result<_>>()?,
                    None => Vec::new(),
                };
                let rows =
                    sqlite::query(&path, &sql, &values, deadline.get()).map_err(Error::runtime)?;
                to_lua(lua, &rows)
            },
        )?,
    )
}

/// A small JSON document that only this plugin sees.
fn storage(lua: &Lua, file: PathBuf) -> mlua::Result<Table> {
    let read = |file: &Path| -> Map<String, Json> {
        let text = fs::read_to_string(file).ok();
        text.and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    };
    let storage = lua.create_table()?;
    let source = file.clone();
    storage.set(
        "get",
        lua.create_function(move |lua, key: String| match read(&source).get(&key) {
            Some(value) => to_lua(lua, value),
            None => Ok(Value::Nil),
        })?,
    )?;
    storage.set(
        "set",
        lua.create_function(move |lua, (key, value): (String, Value)| {
            let mut stored = read(&file);
            if value.is_nil() {
                stored.remove(&key);
            } else {
                stored.insert(key, lua.from_value(value)?);
            }
            let partial = file.with_extension("tmp");
            file.parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| fs::write(&partial, Json::Object(stored).to_string()))
                .and_then(|()| fs::rename(&partial, &file))
                .map_err(|e| Error::runtime(format!("this could not be saved: {e}")))
        })?,
    )?;
    Ok(storage)
}

fn speed_test(options: &Table) -> mlua::Result<SpeedTest> {
    let number = |key: &str, usual: f64, most: f64| -> mlua::Result<f64> {
        let given: Option<f64> = options.get(key)?;
        Ok(given.unwrap_or(usual).clamp(0.0, most))
    };
    let kind: String = options.get("kind")?;
    let from = number("from", 0.0, 1.0)? as f32;
    Ok(SpeedTest {
        url: options
            .get::<Option<String>>("url")?
            .ok_or_else(|| Error::runtime("a speed test needs a url"))?,
        kind: kind
            .parse()
            .map_err(|()| Error::runtime("kind must be ping, download or upload"))?,
        connections: number("connections", 4.0, 8.0)?.max(1.0) as usize,
        time: Duration::from_secs_f64(number("seconds", 8.0, 20.0)?.max(1.0)),
        progress: from..(number("to", 1.0, 1.0)? as f32).max(from),
    })
}

fn web_request(lua: &Lua, options: &Table) -> mlua::Result<WebRequest> {
    let mut url: String = options
        .get::<Option<String>>("url")?
        .ok_or_else(|| Error::runtime("a request needs a url"))?;
    if let Some(query) = options.get::<Option<Table>>("query")? {
        let mut pairs: Vec<(String, String)> = query
            .pairs::<String, Value>()
            .map(|pair| {
                let (name, value) = pair?;
                Ok((name, value.to_string()?))
            })
            .collect::<mlua::Result<_>>()?;
        pairs.sort();
        for (name, value) in pairs {
            url.push(if url.contains('?') { '&' } else { '?' });
            url.push_str(&encoded(&name));
            url.push('=');
            url.push_str(&encoded(&value));
        }
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    if let Some(given) = options.get::<Option<Table>>("headers")? {
        for pair in given.pairs::<String, String>() {
            headers.push(pair?);
        }
        headers.sort();
    }
    let body = match options.get::<Value>("body")? {
        Value::Nil => Vec::new(),
        Value::String(text) => text.as_bytes().to_vec(),
        value => {
            let has_type = |(name, _): &(String, String)| name.eq_ignore_ascii_case("content-type");
            if !headers.iter().any(has_type) {
                headers.push(("Content-Type".into(), "application/json".into()));
            }
            let value: Json = lua.from_value(value)?;
            value.to_string().into_bytes()
        }
    };
    let method = options.get::<Option<String>>("method")?;
    let usual = if body.is_empty() { "GET" } else { "POST" };
    Ok(WebRequest {
        method: method.map_or_else(|| usual.to_string(), |method| method.to_uppercase()),
        url,
        headers,
        body,
    })
}

/// What went wrong and where, without the parts that only concern the engine.
fn readable(error: &Error) -> String {
    match error {
        Error::RuntimeError(text) => without_trace(text),
        Error::SyntaxError { message, .. } => without_trace(message),
        Error::MemoryError(_) => "it used more than 64 MB of memory".to_string(),
        Error::CallbackError { traceback, cause } => {
            let place = traceback
                .lines()
                .map(str::trim)
                .find(|line| line.contains(".luau:"))
                .map(|line| line.split(" in ").next().unwrap_or(line));
            let place = place.map(|place| place.split(' ').next().unwrap_or(place));
            let cause = readable(cause);
            match place {
                Some(place) if !cause.contains(".luau:") => {
                    format!("{}: {cause}", place.trim_end_matches(':'))
                }
                _ => cause,
            }
        }
        other => without_trace(&other.to_string()),
    }
}

fn without_trace(text: &str) -> String {
    let text = text.split("\nstack traceback").next().unwrap_or(text);
    text.trim().to_string()
}

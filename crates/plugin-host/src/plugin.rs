//! Makes a script look like any other plugin to Lumos.

use crate::permissions::{Permissions, full_path};
use crate::process::{Event, Process};
use api::{
    AfterAction, ApiError, Command, CommandProvider, ItemDetail, MetadataItem, PageAction,
    PageFilter, PageStatus, PluginManifest, Preview,
};
use protocol::{Call, Effect, Item, Reply, Request, Start};
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

type Attempt = Result<(), String>;
/// Takes a program and its arguments.
type Launch = dyn Fn(&Path, &[String]) -> Attempt;

/// What Lumos does on behalf of plugins.
pub struct HostActions {
    pub open_url: Box<dyn Fn(&str) -> Attempt>,
    pub copy: Box<dyn Fn(&str) -> Attempt>,
    pub reveal: Box<dyn Fn(&Path) -> Attempt>,
    pub launch: Box<Launch>,
    /// Called from another thread when there is something new to show.
    pub on_news: Arc<dyn Fn() + Send + Sync>,
    /// The program that becomes the process of a plugin.
    pub worker: PathBuf,
}

pub struct ScriptPlugin {
    manifest: PluginManifest,
    folder: PathBuf,
    storage_file: PathBuf,
    permissions: Permissions,
    settings: Box<dyn Fn() -> Map<String, Value>>,
    host: Rc<HostActions>,
    state: RefCell<State>,
    events: Sender<(u32, Event)>,
    news: Receiver<(u32, Event)>,
}

#[derive(Default)]
struct State {
    process: Option<Process>,
    /// Tells the events of the running process from those of earlier ones.
    process_number: u32,
    last_id: u64,
    /// The scripts the process was started with, and when each was changed.
    scripts: Vec<(PathBuf, SystemTime)>,
    pages: HashMap<String, Page>,
    /// The action or command that runs right now.
    running: Option<u64>,
    outcomes: Vec<Result<AfterAction, ApiError>>,
}

#[derive(Default)]
struct Page {
    /// Search the items come from, and what was searched for.
    shown: Option<(u64, Wanted)>,
    items: Vec<Item>,
    asked: Option<(u64, Wanted)>,
    failure: Option<String>,
}

/// Search text and position of the chosen filter.
type Wanted = (String, usize);

impl ScriptPlugin {
    pub fn new(
        manifest: PluginManifest,
        folder: PathBuf,
        storage_file: PathBuf,
        settings: Box<dyn Fn() -> Map<String, Value>>,
        host: Rc<HostActions>,
    ) -> Result<Self, String> {
        let permissions = Permissions::parse(&manifest.capabilities)?;
        let (events, news) = channel();
        Ok(Self {
            manifest,
            folder,
            storage_file,
            permissions,
            settings,
            host,
            state: RefCell::default(),
            events,
            news,
        })
    }

    /// The process keeps its script, so a changed one needs a new process.
    fn restart_if_changed(&self, state: &mut State) {
        let mut scripts = Vec::new();
        find_scripts(&self.folder, &mut scripts);
        if state.scripts != scripts {
            state.scripts = scripts;
            state.process = None;
        }
    }

    fn send(&self, state: &mut State, call: Call) -> Result<u64, ApiError> {
        state.last_id += 1;
        let request = Request {
            id: state.last_id,
            settings: (self.settings)(),
            call,
        };
        if let Some(process) = &mut state.process
            && process.send(&request).is_ok()
        {
            return Ok(request.id);
        }
        // It ends by itself when it is not used for a while.
        state.process_number += 1;
        let (number, events) = (state.process_number, self.events.clone());
        let on_news = self.host.on_news.clone();
        let start = Start {
            folder: self.folder.to_string_lossy().into_owned(),
            storage_file: self.storage_file.to_string_lossy().into_owned(),
            permissions: self.manifest.capabilities.clone(),
        };
        let failed = |e: std::io::Error| ApiError::Plugin(e.to_string());
        let mut process = Process::start(&self.host.worker, &start, move |event| {
            if events.send((number, event)).is_ok() {
                on_news();
            }
        })
        .map_err(failed)?;
        process.send(&request).map_err(failed)?;
        state.process = Some(process);
        Ok(request.id)
    }

    fn listen(&self, state: &mut State) {
        while let Ok((number, event)) = self.news.try_recv() {
            if number != state.process_number {
                continue;
            }
            match event {
                Event::Response(response) => self.take(state, response.id, response.reply),
                Event::Ended => {
                    state.process = None;
                    let message = "it stopped unexpectedly";
                    for page in state.pages.values_mut() {
                        if let Some(asked) = page.asked.take() {
                            page.items.clear();
                            page.shown = Some(asked);
                            page.failure = Some(message.to_string());
                        }
                    }
                    if state.running.take().is_some() {
                        let failure = ApiError::Plugin(message.to_string());
                        state.outcomes.push(Err(failure));
                    }
                }
            }
        }
    }

    fn take(&self, state: &mut State, id: u64, reply: Reply) {
        if let Reply::Printed(line) = reply {
            println!("[{}] {line}", self.manifest.id);
            return;
        }
        if state.running == Some(id) {
            state.running = None;
            let outcome = match reply {
                Reply::Done(effect) => self.perform(state, &effect),
                Reply::Failed(e) => Err(ApiError::Plugin(e)),
                Reply::Items(_) | Reply::Printed(_) => Ok(AfterAction::Close),
            };
            state.outcomes.push(outcome);
            return;
        }
        let is_awaited =
            |page: &&mut Page| page.asked.as_ref().is_some_and(|(asked, _)| *asked == id);
        let Some(page) = state.pages.values_mut().find(is_awaited) else {
            return;
        };
        let asked = page.asked.take();
        match reply {
            Reply::Items(items) => {
                page.items = items;
                page.shown = asked;
                page.failure = None;
            }
            Reply::Failed(e) => {
                page.items.clear();
                page.shown = asked;
                page.failure = Some(e);
            }
            Reply::Done(_) | Reply::Printed(_) => {}
        }
    }

    fn perform(&self, state: &mut State, effect: &Effect) -> Result<AfterAction, ApiError> {
        let done = match effect {
            Effect::Close | Effect::Call => Ok(()),
            Effect::Reload => {
                for page in state.pages.values_mut() {
                    page.shown = None;
                }
                return Ok(AfterAction::Reload);
            }
            Effect::Paste(text) => return Ok(AfterAction::PasteText(text.clone())),
            Effect::Copy(text) => (self.host.copy)(text),
            Effect::OpenUrl(url) => {
                let is_web = ["https://", "http://", "mailto:"]
                    .iter()
                    .any(|start| url.starts_with(start));
                if is_web {
                    (self.host.open_url)(url)
                } else {
                    Err(format!("{url} is no web address"))
                }
            }
            Effect::Reveal(path) => full_path(path).and_then(|path| (self.host.reveal)(&path)),
            Effect::Launch { program, arguments } => self
                .permissions
                .runnable(program)
                .and_then(|program| (self.host.launch)(&program, arguments)),
        };
        done.map(|()| AfterAction::Close).map_err(ApiError::Plugin)
    }

    fn run_command(&self, command: &str) -> Result<AfterAction, ApiError> {
        let state = &mut *self.state.borrow_mut();
        self.restart_if_changed(state);
        let command = command.to_string();
        state.running = Some(self.send(state, Call::Run { command })?);
        Ok(AfterAction::Wait)
    }

    /// The item with an id made by [`item_id`].
    fn with_item<R>(&self, command: &str, id: &str, read: impl FnOnce(&Item) -> R) -> Option<R> {
        let (search, index) = parse_item_id(id)?;
        let state = self.state.borrow();
        let page = state.pages.get(command)?;
        let is_shown = page
            .shown
            .as_ref()
            .is_some_and(|(shown, _)| *shown == search);
        is_shown.then(|| page.items.get(index).map(read))?
    }
}

fn item_id(search: u64, index: usize) -> String {
    format!("{search}/{index}")
}

fn parse_item_id(id: &str) -> Option<(u64, usize)> {
    let (search, index) = id.split_once('/')?;
    Some((search.parse().ok()?, index.parse().ok()?))
}

/// Scripts in the folder and below, where `require` finds them as well.
fn find_scripts(folder: &Path, found: &mut Vec<(PathBuf, SystemTime)>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            if !entry.file_name().to_string_lossy().starts_with('.') {
                find_scripts(&path, found);
            }
        } else if path.extension().is_some_and(|ext| ext == "luau")
            && let Ok(changed) = entry.metadata().and_then(|metadata| metadata.modified())
        {
            found.push((path, changed));
        }
    }
}

impl CommandProvider for ScriptPlugin {
    fn id(&self) -> &str {
        &self.manifest.id
    }

    fn name(&self) -> &str {
        &self.manifest.name
    }

    fn run(&self, command_id: &str) -> Result<AfterAction, ApiError> {
        let command = command_id
            .strip_prefix(self.manifest.id.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .filter(|id| {
                self.manifest
                    .commands
                    .iter()
                    .any(|command| command.id == *id)
            });
        match command {
            Some(command) => self.run_command(command),
            None => Err(ApiError::ItemNotFound(command_id.to_string())),
        }
    }

    fn page_opened(&self, command_id: &str) {
        let state = &mut *self.state.borrow_mut();
        self.restart_if_changed(state);
        state.pages.insert(command_id.to_string(), Page::default());
    }

    fn page_filters(&self, command_id: &str) -> Vec<PageFilter> {
        let mut commands = self.manifest.commands.iter();
        commands
            .find(|command| command.id == command_id)
            .map_or_else(Vec::new, |command| command.filters.clone())
    }

    fn page_status(&self, command_id: &str) -> PageStatus {
        let state = self.state.borrow();
        match state.pages.get(command_id) {
            Some(Page {
                failure: Some(e), ..
            }) => PageStatus::Failed(e.clone()),
            Some(page) if page.asked.is_some() => PageStatus::Loading,
            _ => PageStatus::Ready,
        }
    }

    fn take_outcomes(&self) -> Vec<Result<AfterAction, ApiError>> {
        let state = &mut *self.state.borrow_mut();
        self.listen(state);
        std::mem::take(&mut state.outcomes)
    }

    /// What is known by now. The rest follows with the next news.
    fn view_items(
        &self,
        command_id: &str,
        text: &str,
        filter: usize,
        max_results: usize,
    ) -> Vec<Command> {
        let state = &mut *self.state.borrow_mut();
        self.listen(state);
        let wanted = (text.to_string(), filter);
        let is_for = |search: &Option<(u64, Wanted)>| {
            search.as_ref().is_some_and(|(_, search)| *search == wanted)
        };
        let page = state.pages.entry(command_id.to_string()).or_default();
        if !is_for(&page.asked) && (page.asked.is_some() || !is_for(&page.shown)) {
            let search = Call::Search {
                command: command_id.to_string(),
                query: text.to_string(),
                filter: self
                    .page_filters(command_id)
                    .get(filter)
                    .map(|f| f.id.clone()),
            };
            let sent = self.send(state, search);
            let page = state.pages.entry(command_id.to_string()).or_default();
            page.failure = None;
            match sent {
                Ok(id) => page.asked = Some((id, wanted)),
                Err(e) => {
                    page.items.clear();
                    page.shown = Some((0, wanted));
                    page.failure = Some(e.to_string());
                }
            }
        }
        let page = &state.pages[command_id];
        let search = page.shown.as_ref().map_or(0, |(search, _)| *search);
        let icon = self.manifest.icon_name(Some(command_id));
        let items = page.items.iter().take(max_results).enumerate();
        items
            .map(|(index, item)| Command {
                id: item_id(search, index),
                title: item.title.clone(),
                subtitle: item.subtitle.clone(),
                kind: item.kind.clone(),
                icon: item.icon.clone().or_else(|| Some(icon.to_string())),
                section: item.section.clone(),
                ..Command::default()
            })
            .collect()
    }

    fn view_detail(&self, command_id: &str, item_id: &str) -> Option<ItemDetail> {
        self.with_item(command_id, item_id, |item| {
            let entry = |label: &str, value: &str| MetadataItem {
                label: label.to_string(),
                value: value.to_string(),
            };
            let facts = item.facts.iter();
            let mut metadata: Vec<_> = facts.map(|fact| entry(&fact.label, &fact.value)).collect();
            if metadata.is_empty() && !item.subtitle.is_empty() {
                metadata.push(entry("Details", &item.subtitle));
            }
            ItemDetail {
                preview: item.text.clone().map_or(Preview::Icon, Preview::Text),
                metadata,
            }
        })
    }

    fn view_actions(&self, command_id: &str, item_id: &str) -> Vec<PageAction> {
        let actions = self.with_item(command_id, item_id, |item| {
            let actions = item.actions.iter().enumerate();
            actions
                .map(|(index, action)| PageAction {
                    id: index.to_string(),
                    title: action.title.clone(),
                    shortcut: match index {
                        0 => "Enter".to_string(),
                        1 => "Ctrl Enter".to_string(),
                        _ => action.shortcut.clone().unwrap_or_default(),
                    },
                })
                .collect::<Vec<_>>()
        });
        match actions {
            Some(actions) if !actions.is_empty() => actions,
            _ => vec![PageAction {
                id: "copy-title".to_string(),
                title: "Copy".to_string(),
                shortcut: "Enter".to_string(),
            }],
        }
    }

    fn run_view_action(
        &self,
        command_id: &str,
        item_id: &str,
        action_id: &str,
    ) -> Result<AfterAction, ApiError> {
        let not_found = || ApiError::ItemNotFound(action_id.to_string());
        // Until the answer comes, the items are still those of an earlier search.
        let is_outdated = |page: &Page| page.asked.is_some();
        if self
            .state
            .borrow()
            .pages
            .get(command_id)
            .is_some_and(is_outdated)
        {
            return Ok(AfterAction::Wait);
        }
        let effect = self
            .with_item(command_id, item_id, |item| {
                if action_id == "copy-title" {
                    return Some(Effect::Copy(item.title.clone()));
                }
                let index: usize = action_id.parse().ok()?;
                Some(item.actions.get(index)?.effect.clone())
            })
            .flatten()
            .ok_or_else(not_found)?;
        let state = &mut *self.state.borrow_mut();
        if effect != Effect::Call {
            return self.perform(state, &effect);
        }
        let (search, item) = parse_item_id(item_id).ok_or_else(not_found)?;
        let action = action_id.parse().map_err(|_| not_found())?;
        let call = Call::Act {
            search,
            item,
            action,
        };
        state.running = Some(self.send(state, call)?);
        Ok(AfterAction::Wait)
    }
}

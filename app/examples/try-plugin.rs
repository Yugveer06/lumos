//! Runs a plugin without Lumos and prints what it shows:
//!
//!     cargo run -p app --example try-plugin -- plugins/github search "some words" filter-id
//!     cargo run -p app --example try-plugin -- plugins/github search "" filter-id --run 1 2
//!
//! `--run 1 2` does the second action of the first item. Opening, copying and
//! starting something is only printed. Settings come from the plugin's defaults
//! or from variables such as `LUMOS_SETTING_token`.

use api::{
    AfterAction, CommandMode, CommandProvider, PageStatus, PluginManifest, Preview, Progress,
    RunNews,
};
use launcher::plugins::installed::scan;
use plugin_host::{HostActions, Permissions, ScriptPlugin, WORKER_ARGUMENT};
use serde_json::{Map, Value};
use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const LONGEST_WAIT: Duration = Duration::from_secs(30);

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments
        .first()
        .is_some_and(|first| first == WORKER_ARGUMENT)
    {
        return Ok(plugin_host::run_worker()?);
    }
    let chosen = match arguments.iter().position(|argument| argument == "--run") {
        Some(position) => {
            let numbers = arguments.split_off(position);
            let number = |index: usize| -> Result<usize, Box<dyn Error>> {
                let text = numbers.get(index).map_or("1", String::as_str);
                Ok(text.parse::<usize>()?.saturating_sub(1))
            };
            Some((number(1)?, number(2)?))
        }
        None => None,
    };
    let [folder, command, rest @ ..] = arguments.as_slice() else {
        return Err(
            "usage: try-plugin <folder> <command> [search] [filter] [--run item action]".into(),
        );
    };
    let folder = std::fs::canonicalize(folder)?;
    let all = folder.parent().ok_or("the plugin is in no folder")?;
    let found = scan(all, |names| Permissions::parse(names).map(drop));
    let manifest = found
        .into_iter()
        .find(|installed| std::fs::canonicalize(&installed.folder).is_ok_and(|it| it == folder))
        .ok_or("no plugin.toml there")?
        .manifest?;
    println!("{} asks for:", manifest.name);
    for line in Permissions::parse(&manifest.capabilities)?.descriptions() {
        println!("  {line}");
    }
    let known = manifest.commands.iter().find(|known| known.id == *command);
    let has_page = known.ok_or("plugin.toml has no such command")?.mode != CommandMode::NoView;
    let (plugin, news) = start(manifest, &folder)?;

    if !has_page {
        let after = plugin.run(&format!("{}/{command}", plugin.id()))?;
        return finish(&plugin, &news, &after);
    }
    let search = rest.first().map_or("", String::as_str);
    let filters = plugin.page_filters(command);
    let filter = match rest.get(1) {
        Some(id) => filters
            .iter()
            .position(|filter| filter.id == *id)
            .ok_or("no such filter")?,
        None => 0,
    };
    plugin.page_opened(command);
    let started = Instant::now();
    let items = loop {
        let items = plugin.view_items(command, search, filter, 500);
        match plugin.page_status(command) {
            PageStatus::Loading => news.recv_timeout(LONGEST_WAIT)?,
            PageStatus::Failed(message) => return Err(message.into()),
            PageStatus::Ready => break items,
        }
    };
    println!("\n{} items after {:?}", items.len(), started.elapsed());
    if let Some((item, action)) = chosen {
        let item = items.get(item).ok_or("no such item")?;
        let actions = plugin.view_actions(command, &item.id);
        let action = actions.get(action).ok_or("no such action")?;
        println!("{} > {}", item.title, action.title);
        let after = plugin.run_view_action(command, &item.id, &action.id)?;
        return finish(&plugin, &news, &after);
    }
    for (index, item) in items.iter().enumerate().take(40) {
        if let Some(section) = &item.section {
            print!("[{section}] ");
        }
        let icon = item.icon.as_deref().unwrap_or_default();
        println!(
            "{}. ({icon}) {} | {} | {}",
            index + 1,
            item.title,
            item.subtitle,
            item.kind
        );
        if let Some(detail) = plugin.view_detail(command, &item.id) {
            for fact in detail.metadata {
                println!("      {}: {}", fact.label, fact.value);
            }
            if let Preview::Text(text) = detail.preview {
                let start: String = text.chars().take(120).collect();
                println!("      text: {start:?}");
            }
        }
        for action in plugin.view_actions(command, &item.id) {
            println!("      > {} [{}]", action.title, action.shortcut);
        }
    }
    Ok(())
}

fn start(
    manifest: PluginManifest,
    folder: &Path,
) -> Result<(ScriptPlugin, Receiver<()>), Box<dyn Error>> {
    let mut settings = Map::new();
    for field in manifest.settings.iter().flat_map(|schema| &schema.fields) {
        let value = match std::env::var(format!("LUMOS_SETTING_{}", field.key)) {
            Ok(text) => serde_json::from_str(&text).unwrap_or(Value::String(text)),
            Err(_) => field.default.clone(),
        };
        settings.insert(field.key.clone(), value);
    }
    let (send, news) = channel();
    let host = HostActions {
        open_url: Box::new(|url| say(&format!("open {url}"))),
        copy: Box::new(|text| say(&format!("copy {text:?}"))),
        reveal: Box::new(|path| say(&format!("show {}", path.display()))),
        launch: Box::new(|program, arguments| {
            say(&format!("start {} {arguments:?}", program.display()))
        }),
        on_news: Arc::new(move || {
            let _ = send.send(());
        }),
        worker: std::env::current_exe()?,
    };
    let storage = std::env::temp_dir().join(format!("lumos-try-{}.json", manifest.id));
    // Without the prefix that makes it a path of its own kind.
    let folder = folder.to_string_lossy().trim_start_matches(r"\\?\").into();
    let plugin = ScriptPlugin::new(
        manifest,
        folder,
        storage,
        Box::new(move || settings.clone()),
        Rc::new(host),
    )?;
    Ok((plugin, news))
}

fn say(what: &str) -> Result<(), String> {
    writeln!(std::io::stdout(), "would {what}").map_err(|e| e.to_string())
}

fn finish(
    plugin: &ScriptPlugin,
    news: &Receiver<()>,
    after: &AfterAction,
) -> Result<(), Box<dyn Error>> {
    let AfterAction::Wait(run) = after else {
        println!("then {after:?}");
        return Ok(());
    };
    loop {
        news.recv_timeout(LONGEST_WAIT)?;
        for (_, news) in plugin.take_news().into_iter().filter(|(id, _)| *id == *run) {
            match news {
                RunNews::Progress(Progress { text, part }) => println!("{text} {part:?}"),
                RunNews::Ended(after) => {
                    println!("then {after:?}");
                    return Ok(());
                }
            }
        }
    }
}

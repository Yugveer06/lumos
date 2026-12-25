//! Whole plugins, each in a real process.
#![cfg(windows)]

use api::{
    AfterAction, CommandManifest, CommandMode, CommandProvider, PageFilter, PageStatus,
    PluginManifest, PluginSource,
};
use plugin_host::{HostActions, ScriptPlugin};
use serde_json::{Map, json};
use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

struct Bench {
    folder: PathBuf,
    plugin: ScriptPlugin,
    news: Receiver<()>,
    did: Rc<RefCell<Vec<String>>>,
}

impl Bench {
    fn new(script: &str, permissions: &[&str]) -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("lumos-script-{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("main.luau"), script).unwrap();
        let command = |id: &str, mode| CommandManifest {
            id: id.into(),
            title: id.into(),
            description: None,
            mode,
            icon: None,
            keyword: None,
            filters: vec![
                PageFilter::new("new", "clock"),
                PageFilter::new("old", "clock"),
            ],
            remembers_filter: false,
            settings: None,
        };
        let manifest = PluginManifest {
            id: "test.plugin".into(),
            name: "Test".into(),
            description: None,
            author: "test".into(),
            version: "1".into(),
            icon: None,
            source: PluginSource::Script {
                folder: String::new(),
            },
            capabilities: permissions.iter().map(ToString::to_string).collect(),
            commands: vec![
                command("search", CommandMode::ListView),
                command("go", CommandMode::NoView),
            ],
            tools: Vec::new(),
            settings: None,
            widget: None,
        };
        let did: Rc<RefCell<Vec<String>>> = Rc::default();
        let record = |what: &'static str| {
            let did = did.clone();
            move |text: String| {
                did.borrow_mut().push(format!("{what} {text}"));
                Ok(())
            }
        };
        let (opened, copied) = (record("open"), record("copy"));
        let (revealed, launched) = (record("reveal"), record("launch"));
        let (send, news) = channel();
        let host = HostActions {
            open_url: Box::new(move |url| opened(url.to_string())),
            copy: Box::new(move |text| copied(text.to_string())),
            reveal: Box::new(move |path| revealed(path.display().to_string())),
            launch: Box::new(move |program, arguments| {
                launched(format!("{} {}", program.display(), arguments.join(" ")))
            }),
            on_news: Arc::new(move || {
                let _ = send.send(());
            }),
            worker: env!("CARGO_BIN_EXE_plugin-worker").into(),
        };
        let settings = || Map::from_iter([("greeting".to_string(), json!("Hi"))]);
        let storage = folder.join("storage.json");
        let settings = Box::new(settings);
        let plugin =
            ScriptPlugin::new(manifest, folder.clone(), storage, settings, Rc::new(host)).unwrap();
        plugin.page_opened("search");
        Self {
            folder,
            plugin,
            news,
            did,
        }
    }

    fn wait(&self) {
        let news = self.news.recv_timeout(Duration::from_secs(20));
        news.expect("the plugin never answered");
    }

    /// Titles found, or the message shown instead.
    fn search(&self, query: &str) -> Result<Vec<String>, String> {
        self.search_in(query, 0)
    }

    fn search_in(&self, query: &str, filter: usize) -> Result<Vec<String>, String> {
        loop {
            let items = self.plugin.view_items("search", query, filter, 100);
            match self.plugin.page_status("search") {
                PageStatus::Loading => self.wait(),
                PageStatus::Failed(e) => return Err(e),
                PageStatus::Ready => return Ok(items.into_iter().map(|i| i.title).collect()),
            }
        }
    }

    fn outcome(&self) -> Result<AfterAction, String> {
        loop {
            if let Some(outcome) = self.plugin.take_outcomes().pop() {
                return outcome.map_err(|e| e.to_string());
            }
            self.wait();
        }
    }

    /// Runs an action of the first item.
    fn act(&self, query: &str, action: &str) -> Result<AfterAction, String> {
        let items = self.plugin.view_items("search", query, 0, 1);
        let ran = self.plugin.run_view_action("search", &items[0].id, action);
        match ran {
            Ok(AfterAction::Wait) => self.outcome(),
            other => other.map_err(|e| e.to_string()),
        }
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// The message a search ends in.
fn failure(body: &str, permissions: &[&str]) -> String {
    let script = format!("return {{ search = function(query)\n{body}\nend }}");
    Bench::new(&script, permissions).search("x").unwrap_err()
}

#[test]
fn shows_items_and_does_what_their_actions_say() {
    let bench = Bench::new(
        r#"
        local count = 0
        return {
            search = function(query: string)
                count += 1
                return {
                    {
                        title = `{lumos.settings.greeting} {query}`,
                        subtitle = 5,
                        facts = { { label = "Count", value = count } },
                        actions = {
                            { open = "https://example.org" },
                            { copy = "text" },
                            { title = "Bad", open = "C:/Windows/System32/calc.exe" },
                            { title = "Bad", launch = { "C:/Windows/System32/calc.exe" } },
                            { run = function() count += 10 return "reload" end },
                            { run = function() return { paste = "later" } end },
                            { run = function() error("no luck") end },
                        },
                    },
                    { title = "Second", copy = "x" },
                }
            end,
            go = function() return { copy = "went" } end,
        }
        "#,
        &[],
    );
    assert_eq!(bench.search("Sam").unwrap(), ["Hi Sam", "Second"]);
    let items = bench.plugin.view_items("search", "Sam", 0, 9);
    assert_eq!(items[0].subtitle, "5");
    let titles = |id: &str| -> Vec<String> {
        let actions = bench.plugin.view_actions("search", id).into_iter();
        actions.map(|action| action.title).collect()
    };
    assert_eq!(titles(&items[0].id)[..2], ["Open in Browser", "Copy"]);
    assert_eq!(titles(&items[1].id), ["Copy"]);

    assert_eq!(bench.act("Sam", "0"), Ok(AfterAction::Close));
    assert_eq!(bench.act("Sam", "1"), Ok(AfterAction::Close));
    assert!(
        bench
            .act("Sam", "2")
            .unwrap_err()
            .contains("no web address")
    );
    assert!(bench.act("Sam", "3").unwrap_err().contains("run:"));
    assert_eq!(
        *bench.did.borrow(),
        ["open https://example.org", "copy text"]
    );
    assert_eq!(
        bench.act("Sam", "5"),
        Ok(AfterAction::PasteText("later".into()))
    );
    assert_eq!(bench.act("Sam", "6").unwrap_err(), "main.luau:18: no luck");
    assert_eq!(bench.act("Sam", "4"), Ok(AfterAction::Reload));
    bench.search("Sam").unwrap();
    let items = bench.plugin.view_items("search", "Sam", 0, 9);
    let detail = bench.plugin.view_detail("search", &items[0].id).unwrap();
    assert_eq!(detail.metadata[0].value, "12");

    assert_eq!(
        bench.plugin.run("test.plugin/go").unwrap(),
        AfterAction::Wait
    );
    assert_eq!(bench.outcome(), Ok(AfterAction::Close));
    assert_eq!(bench.did.borrow().last().unwrap(), "copy went");
}

#[test]
fn a_script_learns_the_chosen_filter() {
    let script = "return { search = function(query, filter)
        return { { title = `{query} {filter}` } }
    end }";
    let bench = Bench::new(script, &[]);
    for (filter, title) in [(0, "a new"), (1, "a old"), (0, "a new")] {
        assert_eq!(bench.search_in("a", filter).unwrap(), [title]);
    }
}

#[test]
fn mistakes_are_explained() {
    for (body, message) in [
        (
            "local a = nil\nreturn a.b",
            "main.luau:3: attempt to index nil with 'b'",
        ),
        ("return { { subtitle = 'x' } }", "item 1: has no title"),
        ("return 5", "a list of items was expected, not number"),
        (
            "return { { title = 'x', actions = { {} } } }",
            "item 1: action 1: does nothing; give it open, copy, paste, reveal, launch or run",
        ),
        (
            "return lumos.decode('{')",
            "main.luau:2: this is no JSON: EOF while parsing an object at line 1 column 1",
        ),
    ] {
        assert_eq!(failure(body, &[]), message);
    }
    let broken = Bench::new("return {\nsearch = function( end }", &[]);
    assert!(broken.search("").unwrap_err().starts_with("main.luau:2:"));
    let empty = Bench::new("return {}", &[]);
    let message = "main.luau returns no function \"search\"";
    assert_eq!(empty.search("").unwrap_err(), message);
}

#[test]
fn a_plugin_cannot_take_over() {
    for (body, message) in [
        ("while true do end", "it ran for too long without an answer"),
        (
            "while true do pcall(function() while true do end end) end",
            "it ran for too long without an answer",
        ),
        (
            "local t = {} while true do table.insert(t, string.rep('x', 1000000) .. #t) end",
            "it used more than 64 MB of memory",
        ),
    ] {
        let got = failure(body, &[]);
        assert!(got.contains(message), "{body}: {got}");
    }
}

#[test]
fn only_what_was_allowed_can_be_reached() {
    let reading = "lumos.readFile('C:/Windows/win.ini')";
    let needs = |permission: &str| format!("this needs the permission \"{permission}\"");
    for (body, message) in [
        (reading, needs("files.read:C:/Windows/win.ini")),
        ("lumos.exists('C:/Windows')", needs("files.see")),
        (
            "lumos.queryDatabase('C:/x.db', 'select 1')",
            needs("files.read:C:/x.db"),
        ),
        (
            "lumos.fetch('https://example.org/a')",
            needs("network:example.org"),
        ),
        ("lumos.fetch('http://example.org')", "https://".to_string()),
        ("require('')", "is no file of this plugin".to_string()),
        (
            "require('../other')",
            "is no file of this plugin".to_string(),
        ),
        ("lumos.readFile = print", "readonly".to_string()),
        ("string.rep = print", "readonly".to_string()),
    ] {
        let got = failure(body, &["files.read:C:/Other/", "network:example.com"]);
        assert!(got.contains(&message), "{body}: {got}");
    }
    let absent = "for _, name in { 'io', 'loadstring', 'getfenv', 'collectgarbage' } do \
                  assert(_G[name] == nil, name) end \
                  assert(os.execute == nil and os.getenv == nil) \
                  assert(debug.getupvalue == nil) return { { title = 'fine' } }";
    let script = format!("return {{ search = function() {absent} end }}");
    assert_eq!(Bench::new(&script, &[]).search("").unwrap(), ["fine"]);
    let allowed = format!(
        "return {{ search = function() return {{ {{ title = {reading} and 'read' }} }} end }}"
    );
    let bench = Bench::new(&allowed, &["files.read:{windows}/win.ini"]);
    assert_eq!(bench.search("").unwrap(), ["read"]);
}

#[test]
fn changes_and_stored_values_survive_a_new_process() {
    let bench = Bench::new(
        "return { search = function() \
         local n = (lumos.storage.get('n') or 0) + 1 lumos.storage.set('n', n) \
         return { { title = `old {n}` } } end }",
        &[],
    );
    assert_eq!(bench.search("").unwrap(), ["old 1"]);
    std::thread::sleep(Duration::from_millis(30));
    fs::create_dir(bench.folder.join("lib")).unwrap();
    fs::write(bench.folder.join("lib/other.luau"), "return 'new'").unwrap();
    fs::write(
        bench.folder.join("main.luau"),
        "return { search = function() \
         return { { title = require('./lib/other') .. ` {lumos.storage.get('n')}` } } end }",
    )
    .unwrap();
    bench.plugin.page_opened("search");
    assert_eq!(bench.search("").unwrap(), ["new 1"]);

    fs::write(bench.folder.join("lib/other.luau"), "return 'newer'").unwrap();
    bench.plugin.page_opened("search");
    assert_eq!(bench.search("").unwrap(), ["newer 1"]);
}

#[test]
fn only_the_last_search_counts() {
    let bench = Bench::new(
        "return { search = function(query) return { { title = query } } end }",
        &[],
    );
    for query in ["a", "ab", "abc"] {
        bench.plugin.view_items("search", query, 0, 9);
    }
    assert_eq!(bench.search("abc").unwrap(), ["abc"]);
    assert_eq!(bench.search("").unwrap(), [""]);
}

#[test]
fn results_of_an_earlier_search_do_nothing() {
    let bench = Bench::new(
        "return { search = function(query) return { { title = query, copy = query } } end }",
        &[],
    );
    bench.search("Berlin").unwrap();
    let shown = bench.plugin.view_items("search", "Paris", 0, 9);
    let act = |id: &str| bench.plugin.run_view_action("search", id, "0").unwrap();
    assert_eq!(act(&shown[0].id), AfterAction::Wait);
    assert!(bench.did.borrow().is_empty());

    bench.search("Paris").unwrap();
    let shown = bench.plugin.view_items("search", "Paris", 0, 9);
    assert_eq!(act(&shown[0].id), AfterAction::Close);
    assert_eq!(*bench.did.borrow(), ["copy Paris"]);
}

#[test]
fn a_filter_ignores_case_in_every_alphabet() {
    let bench = Bench::new(
        "return { search = function(query) return lumos.filter({ { title = 'Über Ärger' }, { title = 'Uber' } }, query) end }",
        &[],
    );
    assert_eq!(bench.search("ärger ÜBER").unwrap(), ["Über Ärger"]);
}

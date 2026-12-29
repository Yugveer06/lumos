//! Searches that must find the right thing first, among made-up applications,
//! files, windows and settings.

use crate::test_support::{MemorySettings, MemoryStorage, MockWindowsSettings};
use crate::tests::services;
use crate::{HostServices, LauncherCore, Scope};
use api::{
    ApiError, AppInfo, ApplicationsApi, FileInfo, FileSearchApi, SettingTarget, SettingsApi,
    Source, Uses, WindowInfo, WindowsApi, WindowsSetting,
};
use search::{SearchEngine, SearchItem};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// How many results are asked for. The first must not depend on it.
const LIMITS: [usize; 2] = [10, 50];

/// What is typed, and what must come first.
const RIGHT: [(&str, &str); 28] = [
    ("code", "Visual Studio Code"),
    ("vsc", "Visual Studio Code"),
    ("vscode", "Visual Studio Code"),
    ("studio code", "Visual Studio Code"),
    ("chrome", "Google Chrome"),
    ("fire", "Firefox"),
    ("firefox", "Firefox"),
    ("ffox", "Firefox"),
    ("snip", "Snipping Tool"),
    ("port", "Remote Port Control"),
    ("remote desk", "Remote Desktop Connection"),
    ("budget", "Budget 2026.xlsx"),
    ("invoice march", "Invoice March.pdf"),
    ("notes work", "Meeting Notes.docx"),
    ("holiday", "Holiday list.txt"),
    ("beach", "beach.jpg"),
    ("restart", "Restart"),
    ("reboot", "Restart"),
    ("shutdown", "Shut Down"),
    ("clip", "Clipboard History"),
    ("emoji", "Search Emoji & Symbols"),
    ("windows", "Switch Windows"),
    ("settings", "Lumos Settings"),
    ("blue", "Bluetooth settings"),
    ("wireless", "Bluetooth settings"),
    ("google", "Google"),
    ("google rust", "Google"),
    ("how tall is everest", "DuckDuckGo"),
];

/// What is typed, what must come first, and what does so far for each of the
/// limits.
const STILL_WRONG: [(&str, &str, [&str; 2]); 11] = [
    ("re", "Remote Desktop Connection", ["Restart", "Restart"]),
    (
        "report",
        "report.xlsx",
        ["Remote Port Control", "Remote Port Control"],
    ),
    ("volume", "Volume Up", ["Volume Down", "Volume Down"]),
    (
        "volume 40",
        "Set Volume to 40 %",
        ["Track 45.mp3", "Track 1.mp3"],
    ),
    ("track", "Track 45.mp3", ["Track 45.mp3", "Track 1.mp3"]),
    (
        "mute",
        "Toggle Mute",
        ["Toggle Microphone", "Toggle Microphone"],
    ),
    (
        "calc",
        "Calculator",
        ["Calculator History", "Calculator History"],
    ),
    ("win", "Switch Windows", ["PowerPoint", "PowerPoint"]),
    ("word", "Word", ["WordPad", "WordPad"]),
    (
        "clpboard",
        "Clipboard History",
        ["DuckDuckGo", "DuckDuckGo"],
    ),
    ("inbox", "Inbox", ["DuckDuckGo", "DuckDuckGo"]),
];

const APPLICATIONS: [&str; 16] = [
    "Calculator",
    "Command Prompt",
    "Firefox",
    "Google Chrome",
    "Notepad",
    "OBS Studio",
    "Outlook",
    "PowerPoint",
    "Remote Desktop Connection",
    "Remote Port Control",
    "Snipping Tool",
    "Terminal",
    "Visual Studio 2026",
    "Visual Studio Code",
    "Word",
    "WordPad",
];

const FILES: [&str; 10] = [
    "C:\\Users\\me\\Desktop\\Holiday\\beach.jpg",
    "C:\\Users\\me\\Documents\\Budget 2026.xlsx",
    "C:\\Users\\me\\Documents\\Code\\README.md",
    "C:\\Users\\me\\Documents\\Code\\restart.rs",
    "C:\\Users\\me\\Documents\\Holiday list.txt",
    "C:\\Users\\me\\Documents\\report.xlsx",
    "C:\\Users\\me\\Documents\\Work\\Invoice April.pdf",
    "C:\\Users\\me\\Documents\\Work\\Invoice March.pdf",
    "C:\\Users\\me\\Documents\\Work\\Meeting Notes.docx",
    "C:\\Users\\me\\Downloads\\firefox-setup.exe",
];

/// Names, and the other words that Windows finds them by.
const SETTINGS: [(&str, &str); 4] = [
    ("Bluetooth settings", "wireless;devices"),
    ("Mute notifications", "sound;quiet"),
    ("Remote Desktop settings", "rdp"),
    ("Windows Update settings", "check for updates"),
];

/// What was opened, and how often.
const OPENED: [(&str, usize); 2] = [("track 45", 1), ("wordpad", 3)];

#[test]
fn the_right_thing_comes_first() {
    let core = core();
    let found = RIGHT.map(|(text, right)| (text, right, first(&core, text)));
    let wrong = found
        .iter()
        .filter(|(_, right, found)| *found != [*right; 2]);
    let wrong: Vec<_> = wrong.collect();
    assert!(wrong.is_empty(), "typed, right, found: {wrong:#?}");
}

#[test]
fn searches_that_are_still_wrong() {
    let core = core();
    for (text, right, today) in STILL_WRONG {
        let found = first(&core, text);
        assert_ne!(found, [right; 2], "{text} is right now: move it to RIGHT");
        assert_eq!(found, today, "{text} is wrong in another way than before");
    }
}

/// The title of the first result for each of the limits.
fn first(core: &LauncherCore, text: &str) -> [String; 2] {
    LIMITS.map(|limit| core.query(text, limit).swap_remove(0).title)
}

#[test]
fn every_result_says_what_it_is() {
    let core = core();
    let mut known = Vec::new();
    for (text, _) in RIGHT {
        for result in core.query(text, 50) {
            assert_ne!(result.source, Source::PluginItem, "{}", result.title);
            if !known.contains(&result.source) {
                known.push(result.source);
            }
        }
    }
    for source in [
        Source::App,
        Source::File,
        Source::Command,
        Source::WindowsSetting,
        Source::Quicklink,
    ] {
        assert!(known.contains(&source), "{source:?}");
    }
}

#[test]
fn what_is_used_more_is_still_first_after_a_restart() {
    let storage = Arc::new(MemoryStorage::default());
    let apps = |core: &LauncherCore| {
        core.query_in(Scope::Apps, "visual", 10)
            .swap_remove(0)
            .title
    };
    let core = core_with(storage.clone());
    assert_eq!(apps(&core), "Visual Studio 2026");
    core.run_item("Visual Studio Code").unwrap();
    assert_eq!(apps(&core), "Visual Studio Code");

    let core = core_with(storage);
    assert_eq!(apps(&core), "Visual Studio Code");
    core.forget_use("Visual Studio Code");
    assert_eq!(apps(&core), "Visual Studio 2026");
}

fn core() -> LauncherCore {
    let core = core_with(Arc::new(MemoryStorage::default()));
    for (text, times) in OPENED {
        let id = core.query(text, 10).swap_remove(0).id;
        for _ in 0..times {
            core.run_item(&id).unwrap();
        }
    }
    core
}

fn core_with(storage: Arc<MemoryStorage>) -> LauncherCore {
    let songs = (1..=60).map(|n| format!("C:\\Users\\me\\Music\\Volume 40\\Track {n}.mp3"));
    let files = FILES.map(String::from).into_iter().chain(songs);
    let files = files.map(|path| {
        let name = path.rsplit('\\').next().unwrap_or_default().to_string();
        let path = native(&path);
        let text = format!("{name} {path}");
        (SearchItem::new(path, name), text)
    });
    let applications = APPLICATIONS.map(|name| {
        let item = SearchItem::new(name.to_string(), name.to_string());
        (item, format!("{name} Application"))
    });
    let windows_settings = SETTINGS.map(|(name, words)| WindowsSetting {
        id: name.to_string(),
        name: name.to_string(),
        area: "Windows".to_string(),
        words: words.to_string(),
        target: SettingTarget::Settings(String::new()),
    });
    let settings = Arc::new(MemorySettings::default());
    let aliases = json!({ "Remote Desktop Connection": "re" });
    settings.set_value("lumos.applications", "aliases", Some(aliases));
    LauncherCore::new(HostServices {
        storage,
        applications: Rc::new(Apps(engine(applications))),
        file_search: Rc::new(Files(engine(files))),
        windows: Rc::new(Windows),
        windows_settings: Rc::new(MockWindowsSettings {
            settings: RefCell::new(windows_settings.into()),
            ..MockWindowsSettings::default()
        }),
        settings,
        ..services()
    })
}

/// Only absolute paths can be opened, and what those look like depends on the
/// system.
pub fn native(path: &str) -> String {
    if cfg!(windows) {
        path.to_string()
    } else {
        path.trim_start_matches("C:").replace('\\', "/")
    }
}

fn engine(items: impl IntoIterator<Item = (SearchItem, String)>) -> RefCell<SearchEngine> {
    let mut engine = SearchEngine::with_workers(1);
    engine.set_items(items);
    RefCell::new(engine)
}

fn app(name: &str) -> AppInfo {
    AppInfo {
        id: name.to_string(),
        name: name.to_string(),
        subtitle: "Application".to_string(),
        exec_path: format!("C:\\Program Files\\{name}.exe"),
        icon_path: None,
    }
}

struct Apps(RefCell<SearchEngine>);

impl ApplicationsApi for Apps {
    fn list_apps(&self) -> Result<Vec<AppInfo>, ApiError> {
        Ok(APPLICATIONS.map(app).into())
    }
    fn search_apps(
        &self,
        query: &str,
        max_results: usize,
        uses: &Uses,
    ) -> Result<Vec<AppInfo>, ApiError> {
        let found = self.0.borrow_mut().search(query, max_results, uses);
        Ok(found.iter().map(|found| app(&found.item.id)).collect())
    }
    fn app(&self, app_id: &str) -> Option<AppInfo> {
        APPLICATIONS.contains(&app_id).then(|| app(app_id))
    }
    fn launch_app(&self, app_id: &str) -> Result<(), ApiError> {
        if !APPLICATIONS.contains(&app_id) {
            return Err(ApiError::ItemNotFound(app_id.to_string()));
        }
        Ok(())
    }
}

struct Files(RefCell<SearchEngine>);

impl FileSearchApi for Files {
    fn search_files(
        &self,
        query: &str,
        max_results: usize,
        uses: &Uses,
    ) -> Result<Vec<FileInfo>, ApiError> {
        let found = self
            .0
            .borrow_mut()
            .search(query, max_results, uses)
            .into_iter();
        let files = found.map(|found| FileInfo {
            path: found.item.id,
            name: found.item.title,
            size: 0,
            modified_secs: 0,
        });
        Ok(files.collect())
    }
    fn open_file(&self, _path: &str) -> Result<(), ApiError> {
        Ok(())
    }
    fn indexed_file_count(&self) -> usize {
        self.0.borrow().len()
    }
}

struct Windows;

impl WindowsApi for Windows {
    fn list_windows(&self) -> Result<Vec<WindowInfo>, ApiError> {
        Ok(vec![WindowInfo {
            id: 1,
            title: "Inbox".to_string(),
            app_name: "Outlook".to_string(),
            exec_path: "C:\\Program Files\\Outlook.exe".to_string(),
        }])
    }
    fn activate_window(&self, _id: u64) -> Result<(), ApiError> {
        Ok(())
    }
}

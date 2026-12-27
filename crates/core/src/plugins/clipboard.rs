//! `lumos.clipboard` built-in plugin: a page with everything copied recently.

mod history;
mod pinned;
mod saved;

use std::rc::Rc;
use std::sync::Arc;

use crate::plugins::builtin_manifest;
use crate::plugins::user_items::action;
use crate::settings::PluginSettings;
use api::{
    AfterAction, ApiError, BrowserApi, ClipboardApi, ClipboardContent, Command, CommandProvider,
    ItemDetail, MetadataItem, Outcome, PageAction, PageFilter, PluginManifest, Preview,
    SettingsApi,
};
pub use history::{ClipboardHistory, Limits};
use history::{Content, Entry, Kind};
use jiff::ZonedDateTime;
use jiff::civil::Date;

const ID: &str = "lumos.clipboard";
const HISTORY: &str = "history";
const IS_RECORDING: &str = "is_recording";
/// Stands on the page while nothing is recorded.
const RESUME: &str = "resume";

const FILTERS: [(&str, &str); 6] = [
    ("Everything", "clipboard"),
    ("Text", "text-file"),
    ("Links", "link"),
    ("Images", "image"),
    ("Files", "file"),
    ("Colors", "color"),
];
const MAX_TITLE_CHARS: usize = 120;
const MAX_PREVIEW_CHARS: usize = 5000;

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("clipboard/plugin.toml"))
}

/// Applies the user's settings to everything the host sees being copied.
pub struct ClipboardRecorder {
    history: Arc<ClipboardHistory>,
    settings: PluginSettings,
}

impl ClipboardRecorder {
    #[must_use]
    pub fn new(history: Arc<ClipboardHistory>, settings: Arc<dyn SettingsApi>) -> Self {
        Self {
            history,
            settings: PluginSettings::new(settings, &manifest()),
        }
    }

    #[must_use]
    pub fn is_recording(&self) -> bool {
        self.settings.is_command_enabled(HISTORY) && self.settings.boolean(IS_RECORDING)
    }

    pub fn copied(&self, content: ClipboardContent, source: Option<String>) {
        if !self.is_recording() || self.is_ignored(source.as_deref()) {
            return;
        }
        self.history.record(content, source, ZonedDateTime::now());
    }

    fn is_ignored(&self, source: Option<&str>) -> bool {
        let Some(source) = source else {
            return false;
        };
        let program = format!("{source}.exe");
        self.settings.list("ignored_apps").iter().any(|app| {
            let app = app.trim();
            app.eq_ignore_ascii_case(source) || app.eq_ignore_ascii_case(&program)
        })
    }
}

pub struct ClipboardPlugin {
    history: Arc<ClipboardHistory>,
    settings: PluginSettings,
    clipboard: Rc<dyn ClipboardApi>,
    browser: Rc<dyn BrowserApi>,
}

impl ClipboardPlugin {
    #[must_use]
    pub fn new(
        history: Arc<ClipboardHistory>,
        settings: PluginSettings,
        clipboard: Rc<dyn ClipboardApi>,
        browser: Rc<dyn BrowserApi>,
    ) -> Self {
        Self {
            history,
            settings,
            clipboard,
            browser,
        }
    }

    fn entry(&self, item_id: &str) -> Option<Entry> {
        self.history.get(item_id.parse().ok()?)
    }
}

impl CommandProvider for ClipboardPlugin {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Clipboard"
    }

    fn run(&self, command_id: &str) -> Result<AfterAction, ApiError> {
        if command_id.strip_prefix(ID) != Some("/pause") {
            return Err(ApiError::ItemNotFound(command_id.to_string()));
        }
        if !self.settings.is_command_enabled(HISTORY) {
            return Ok(said("Clipboard History is turned off in Settings", true));
        }
        let records = !self.settings.boolean(IS_RECORDING);
        self.settings.set(IS_RECORDING, records.into());
        let text = if records {
            "Recording what you copy"
        } else {
            "Clipboard recording is paused"
        };
        Ok(said(text, false))
    }

    fn settings_closed(&self) {
        self.history.follow(Limits::of(&self.settings));
    }

    fn page_opened(&self, _command_id: &str) {
        self.history.tidy();
    }

    fn page_filters(&self, _command_id: &str) -> Vec<PageFilter> {
        FILTERS
            .map(|(title, icon)| PageFilter::new(title, icon))
            .into()
    }

    fn view_items(
        &self,
        _command_id: &str,
        text: &str,
        filter: usize,
        max_results: usize,
    ) -> Vec<Command> {
        let today = ZonedDateTime::now().date();
        let accepts = |kind: Kind| match filter {
            1 => kind == Kind::Text,
            2 => kind == Kind::Link,
            3 => kind == Kind::Image,
            4 => kind == Kind::Files,
            5 => matches!(kind, Kind::Color(_)),
            _ => true,
        };
        let is_paused = text.is_empty() && !self.settings.boolean(IS_RECORDING);
        let paused = is_paused.then(|| Command {
            id: RESUME.to_string(),
            title: "Recording is paused".to_string(),
            icon: Some("clipboard".to_string()),
            ..Command::default()
        });
        let entries = self.history.matching(text, accepts, max_results);
        let entries = entries.into_iter().map(|entry| Command {
            id: entry.id.to_string(),
            title: title(&entry.content),
            kind: entry.copied_at.strftime("%H:%M").to_string(),
            icon: Some(icon(entry.kind).to_string()),
            section: Some(if entry.is_pinned {
                "Pinned".to_string()
            } else {
                day_name(entry.copied_at.date(), today)
            }),
            ..Command::default()
        });
        paused.into_iter().chain(entries).collect()
    }

    fn view_detail(&self, _command_id: &str, item_id: &str) -> Option<ItemDetail> {
        let entry = self.entry(item_id)?;
        let thumbnail = self.history.thumbnail(&entry);
        Some(detail(&entry, thumbnail, ZonedDateTime::now().date()))
    }

    fn view_actions(&self, _command_id: &str, item_id: &str) -> Vec<PageAction> {
        if item_id == RESUME {
            return vec![action(RESUME, "Resume Recording", "Enter")];
        }
        let Some(entry) = self.entry(item_id) else {
            return Vec::new();
        };
        let mut actions = vec![
            action("paste", "Paste", "Enter"),
            action("copy", "Copy to Clipboard", "Ctrl Enter"),
        ];
        if entry.kind == Kind::Link {
            actions.push(action("open-link", "Open in Browser", "Ctrl O"));
        }
        actions.push(if entry.is_pinned {
            action("unpin", "Unpin Entry", "Ctrl Shift P")
        } else {
            action("pin", "Pin Entry", "Ctrl Shift P")
        });
        actions.push(action("delete", "Delete Entry", "Ctrl X"));
        actions.push(action("clear", "Clear History", ""));
        actions
    }

    fn run_view_action(
        &self,
        _command_id: &str,
        item_id: &str,
        action_id: &str,
    ) -> Result<AfterAction, ApiError> {
        if item_id == RESUME {
            self.settings.set(IS_RECORDING, true.into());
            return Ok(AfterAction::Reload);
        }
        let not_found = || ApiError::ItemNotFound(item_id.to_string());
        let entry = self.entry(item_id).ok_or_else(not_found)?;
        match action_id {
            "paste" => {
                self.clipboard.set_content(&self.history.content(&entry)?)?;
                Ok(AfterAction::Paste)
            }
            "copy" => {
                self.clipboard.set_content(&self.history.content(&entry)?)?;
                Ok(AfterAction::Close)
            }
            "open-link" => {
                let Content::Text(link) = &entry.content else {
                    return Err(not_found());
                };
                self.browser.open_url(link.trim())?;
                Ok(AfterAction::Close)
            }
            "pin" | "unpin" => {
                self.history.set_pinned(entry.id, action_id == "pin")?;
                Ok(AfterAction::Reload)
            }
            "delete" => {
                self.history.remove(entry.id)?;
                Ok(AfterAction::Reload)
            }
            "clear" => {
                self.history.clear()?;
                Ok(AfterAction::Reload)
            }
            _ => Err(ApiError::ItemNotFound(action_id.to_string())),
        }
    }
}

fn said(text: &str, is_failure: bool) -> AfterAction {
    AfterAction::Say(Outcome {
        text: text.to_string(),
        is_failure,
        next: None,
    })
}

fn icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "file",
        Kind::Link => "link",
        Kind::Color(_) => "color",
        Kind::Image => "image",
        Kind::Files => "folder",
    }
}

fn title(content: &Content) -> String {
    match content {
        Content::Text(text) => {
            let line = text.lines().map(str::trim).find(|line| !line.is_empty());
            line.unwrap_or_default()
                .chars()
                .take(MAX_TITLE_CHARS)
                .collect()
        }
        Content::Image(image) => format!("Image ({} × {})", image.width, image.height),
        Content::Files(files) => match files.as_slice() {
            [file] => file_name(file).to_string(),
            _ => format!("{} files", files.len()),
        },
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub(crate) fn day_name(date: Date, today: Date) -> String {
    match (today - date).get_days() {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        _ => date.strftime("%a, %-d %b").to_string(),
    }
}

fn detail(entry: &Entry, thumbnail: Option<Arc<[u8]>>, today: Date) -> ItemDetail {
    let mut metadata = Vec::new();
    let mut add = |label: &str, value: String| {
        metadata.push(MetadataItem {
            label: label.to_string(),
            value,
        });
    };
    if let Some(source) = &entry.source {
        add("Source", source.clone());
    }
    let type_name = match entry.kind {
        Kind::Text => "Text",
        Kind::Link => "Link",
        Kind::Color(_) => "Color",
        Kind::Image => "Image",
        Kind::Files => "Files",
    };
    add("Type", type_name.to_string());
    let preview = match &entry.content {
        Content::Text(text) => {
            if entry.kind == Kind::Text {
                add("Characters", text.chars().count().to_string());
                add("Words", text.split_whitespace().count().to_string());
            }
            match entry.kind {
                Kind::Color(color) => Preview::Color(color),
                _ => Preview::Text(text.chars().take(MAX_PREVIEW_CHARS).collect()),
            }
        }
        Content::Image(image) => {
            add("Dimensions", format!("{} × {}", image.width, image.height));
            add("Size", readable_size(image.size));
            thumbnail.map_or(Preview::Icon, Preview::Png)
        }
        Content::Files(files) => {
            add("Count", files.len().to_string());
            Preview::Text(files.join("\n"))
        }
    };
    let day = day_name(entry.copied_at.date(), today);
    add(
        "Copied",
        format!("{day} at {}", entry.copied_at.strftime("%H:%M")),
    );
    ItemDetail { preview, metadata }
}

fn readable_size(bytes: usize) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        let tenths = bytes * 10 / (1024 * 1024);
        format!("{}.{} MB", tenths / 10, tenths % 10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemoryBrowser, MemoryClipboard, MemorySecretFiles, MemorySettings};
    use api::ClipboardImage;
    struct Page {
        plugin: ClipboardPlugin,
        clipboard: Rc<MemoryClipboard>,
        browser: Rc<MemoryBrowser>,
    }

    fn page(contents: &[ClipboardContent]) -> Page {
        let settings = PluginSettings::new(Arc::new(MemorySettings::default()), &manifest());
        let limits = Limits::of(&settings);
        let files = Arc::new(MemorySecretFiles::default());
        let history = Arc::new(ClipboardHistory::new(files, limits));
        assert_eq!((limits.days, limits.entries), (Some(7), 200));
        for content in contents {
            let source = Some("Editor".to_string());
            history.record(content.clone(), source, ZonedDateTime::now());
        }
        let clipboard = Rc::new(MemoryClipboard::default());
        let browser = Rc::new(MemoryBrowser::default());
        Page {
            plugin: ClipboardPlugin::new(history, settings, clipboard.clone(), browser.clone()),
            clipboard,
            browser,
        }
    }

    fn samples() -> Vec<ClipboardContent> {
        vec![
            ClipboardContent::Text("\n  first line\nsecond".into()),
            ClipboardContent::Text("https://example.com ".into()),
            ClipboardContent::Image(ClipboardImage {
                png: vec![1; 1025].into(),
                thumbnail: vec![2].into(),
                width: 640,
                height: 480,
            }),
            ClipboardContent::Files(vec!["C:\\a\\report.pdf".into()]),
            ClipboardContent::Text("#ff8800".into()),
        ]
    }

    impl Page {
        fn titles(&self, filter: usize) -> Vec<String> {
            let items = self.plugin.view_items("history", "", filter, 50);
            items.into_iter().map(|item| item.title).collect()
        }

        fn only_id(&self, filter: usize) -> String {
            let items = self.plugin.view_items("history", "", filter, 50);
            assert_eq!(items.len(), 1);
            items[0].id.clone()
        }

        fn metadata(&self, filter: usize) -> Vec<String> {
            let detail = self.plugin.view_detail("history", &self.only_id(filter));
            let metadata = detail.unwrap().metadata;
            let rows = metadata.iter().filter(|row| row.label != "Copied");
            rows.map(|row| format!("{}={}", row.label, row.value))
                .collect()
        }
    }

    #[test]
    fn each_filter_shows_its_type() {
        let page = page(&samples());
        let expected = [
            "first line",
            "https://example.com",
            "Image (640 × 480)",
            "report.pdf",
            "#ff8800",
        ];
        assert_eq!(page.titles(0).len(), expected.len());
        for (index, title) in expected.iter().enumerate() {
            assert_eq!(page.titles(index + 1), [*title]);
        }
        assert_eq!(FILTERS.len(), expected.len() + 1);
    }

    #[test]
    fn details_describe_the_entry() {
        let page = page(&samples());
        assert_eq!(
            page.metadata(1),
            ["Source=Editor", "Type=Text", "Characters=20", "Words=3"]
        );
        assert_eq!(page.metadata(2), ["Source=Editor", "Type=Link"]);
        assert_eq!(
            page.metadata(3),
            [
                "Source=Editor",
                "Type=Image",
                "Dimensions=640 × 480",
                "Size=2 KB"
            ]
        );
        let color = page.plugin.view_detail("history", &page.only_id(5));
        assert_eq!(color.unwrap().preview, Preview::Color(0x00FF_8800));
    }

    #[test]
    fn paste_and_copy_restore_the_original_content() {
        let samples = samples();
        let page = page(&samples);
        for (index, content) in samples.iter().enumerate() {
            let id = page.only_id(index + 1);
            let run = |action| page.plugin.run_view_action("history", &id, action).unwrap();
            assert_eq!(run("paste"), AfterAction::Paste);
            assert_eq!(run("copy"), AfterAction::Close);
            let written = page.clipboard.0.take();
            assert_eq!(written, [content.clone(), content.clone()]);
        }
    }

    #[test]
    fn only_links_open_in_the_browser() {
        let page = page(&samples());
        let offers_open = |filter| {
            let actions = page.plugin.view_actions("history", &page.only_id(filter));
            assert_eq!(actions[0].id, "paste");
            actions.iter().any(|action| action.id == "open-link")
        };
        assert!(offers_open(2));
        assert!(!offers_open(1));
        let link = page.only_id(2);
        page.plugin
            .run_view_action("history", &link, "open-link")
            .unwrap();
        assert_eq!(*page.browser.0.borrow(), ["https://example.com"]);
    }

    #[test]
    fn deleting_keeps_the_rest_and_clearing_empties_the_page() {
        let page = page(&samples());
        let id = page.only_id(1);
        let run = |id: &str, action| page.plugin.run_view_action("history", id, action);
        assert_eq!(run(&id, "delete").unwrap(), AfterAction::Reload);
        assert!(page.titles(1).is_empty());
        assert_eq!(page.titles(0).len(), 4);
        assert!(run(&id, "paste").is_err());
        assert_eq!(run(&page.only_id(2), "clear").unwrap(), AfterAction::Reload);
        assert!(page.titles(0).is_empty());
    }

    #[test]
    fn pinning_moves_an_entry_to_its_own_section() {
        let page = page(&samples());
        let id = page.only_id(1);
        let offers = |action: &str| {
            let actions = page.plugin.view_actions("history", &id);
            actions.iter().any(|offered| offered.id == action)
        };
        assert!(offers("pin") && !offers("unpin"));
        page.plugin.run_view_action("history", &id, "pin").unwrap();
        assert!(offers("unpin") && !offers("pin"));
        let items = page.plugin.view_items("history", "", 0, 50);
        assert_eq!(items[0].id, id);
        assert_eq!(items[0].section.as_deref(), Some("Pinned"));
        assert_eq!(items[1].section.as_deref(), Some("Today"));
        page.plugin
            .run_view_action("history", &id, "unpin")
            .unwrap();
        assert_ne!(page.plugin.view_items("history", "", 0, 50)[0].id, id);
    }

    #[test]
    fn recording_follows_the_settings() {
        use serde_json::json;

        let store = Arc::new(MemorySettings::default());
        let settings = PluginSettings::new(store.clone(), &manifest());
        let files = Arc::new(MemorySecretFiles::default());
        let history = Arc::new(ClipboardHistory::new(files, Limits::of(&settings)));
        let plugin = ClipboardPlugin::new(
            history.clone(),
            settings,
            Rc::new(MemoryClipboard::default()),
            Rc::new(MemoryBrowser::default()),
        );
        let recorder = ClipboardRecorder::new(history.clone(), store.clone());
        let copy = |text: &str, app: &str| {
            recorder.copied(ClipboardContent::Text(text.into()), Some(app.into()));
        };
        let count = || history.matching("", |_| true, usize::MAX).len();
        let set = |key: &str, value| store.set_value("lumos.clipboard", key, Some(value));

        for ignored in ["keepass.exe", "KeePass.EXE", " KEEPASS "] {
            set("ignored_apps", json!([ignored]));
            copy("secret", "KeePass");
            assert_eq!(count(), 0, "{ignored}");
        }
        copy("note", "KeePassHelper");
        assert_eq!(count(), 1);

        set("max_entries", json!("50"));
        for number in 0..60 {
            copy(&number.to_string(), "Editor");
        }
        // It could still be one that is only passed on the way to another.
        assert_eq!(count(), 61);
        plugin.settings_closed();
        assert_eq!(count(), 50);

        set("enabled", json!(false));
        copy("after disabling", "Editor");
        set("enabled", json!(true));
        set("disabled_commands", json!(["history"]));
        copy("after disabling the page", "Editor");
        assert!(!recorder.is_recording());
        assert!(history.matching("disabling", |_| true, 1).is_empty());
        set("disabled_commands", json!([]));
        assert!(recorder.is_recording());
    }

    #[test]
    fn a_pause_is_shown_on_the_page_and_ends_there() {
        let page = page(&samples());
        let toggle = || page.plugin.run("lumos.clipboard/pause").unwrap();
        assert_eq!(toggle(), said("Clipboard recording is paused", false));
        assert!(!page.plugin.settings.boolean(IS_RECORDING));
        assert_eq!(page.titles(0)[0], "Recording is paused");
        assert_eq!(page.titles(0).len(), samples().len() + 1);
        let offered = page.plugin.view_actions(HISTORY, RESUME);
        page.plugin
            .run_view_action(HISTORY, RESUME, &offered[0].id)
            .unwrap();
        assert!(page.plugin.settings.boolean(IS_RECORDING));
        assert_eq!(page.titles(0).len(), samples().len());
        toggle();
        toggle();
        assert!(page.plugin.settings.boolean(IS_RECORDING));
        assert!(page.plugin.run("lumos.clipboard/other").is_err());

        page.plugin.settings.set_command_enabled(HISTORY, false);
        assert!(matches!(
            toggle(),
            AfterAction::Say(Outcome {
                is_failure: true,
                ..
            })
        ));
        assert!(page.plugin.settings.boolean(IS_RECORDING));
    }

    #[test]
    fn names_days_relative_to_today() {
        let today: Date = "2026-12-24".parse().unwrap();
        for (date, name) in [
            ("2026-12-24", "Today"),
            ("2026-12-23", "Yesterday"),
            ("2026-12-21", "Mon, 21 Dec"),
        ] {
            assert_eq!(day_name(date.parse().unwrap(), today), name);
        }
    }
}

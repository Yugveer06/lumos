//! `lumos.quicklinks` built-in plugin: links, folders and files opened by name.

mod target;

use crate::placeholder::{PlaceholderContext, PlaceholderResolver};
use crate::plugins::plugin_manifest_from_toml;
use crate::plugins::user_items::{
    ItemKind, UserItem, UserItems, action, alias_field, field, rejected,
};
use crate::settings::PluginSettings;
use api::{
    AfterAction, ApiError, BrowserApi, ClipboardApi, Command, CommandProvider, Form, FormError,
    PageAction, PluginManifest, StorageApi,
};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub const MANIFEST_TOML: &str = include_str!("quicklinks/plugin.toml");

const ID: &str = "lumos.quicklinks";
const NEW_ITEM: &str = "new";
const MAX_COPIED_LINK_LENGTH: usize = 2000;

/// Manifest parsed from the embedded `plugin.toml` — single source of truth.
#[must_use]
pub fn manifest() -> PluginManifest {
    plugin_manifest_from_toml(MANIFEST_TOML).expect("embedded quicklinks/plugin.toml is invalid")
}

pub struct QuicklinksPlugin {
    items: UserItems,
    clipboard: Rc<dyn ClipboardApi>,
    browser: Rc<dyn BrowserApi>,
}

impl QuicklinksPlugin {
    #[must_use]
    pub fn new(
        storage: Arc<dyn StorageApi>,
        settings: PluginSettings,
        clipboard: Rc<dyn ClipboardApi>,
        browser: Rc<dyn BrowserApi>,
    ) -> Self {
        let kind = ItemKind {
            plugin_id: ID,
            storage_key: "quicklinks",
            words_token: "query",
        };
        Self {
            items: UserItems::open(kind, storage, settings),
            clipboard,
            browser,
        }
    }

    fn open(&self, quicklink: &UserItem, query: &str) -> Result<(), ApiError> {
        let copied = quicklink.has_token("clipboard");
        let copied = copied.then(|| self.clipboard.text()).flatten();
        let value = |text: &str| {
            if target::is_path(&quicklink.text) {
                text.trim().to_string()
            } else {
                PlaceholderResolver::percent_encode_query(text.trim())
            }
        };
        let context = PlaceholderContext {
            query: Some(value(query)),
            clipboard: copied.as_deref().map(value),
            ..PlaceholderContext::default()
        };
        self.browser
            .open_url(&PlaceholderResolver::resolve(&quicklink.text, &context))
    }

    fn command(&self, quicklink: &UserItem) -> Command {
        let hint = if self.items.takes_words(quicklink) {
            "Quicklink · Type your text after the name"
        } else {
            "Quicklink"
        };
        Command {
            id: quicklink.key(),
            title: quicklink.name.clone(),
            subtitle: hint.to_string(),
            icon: Some("link".to_string()),
            keywords: Vec::new(),
            section: None,
            action: target::shown(&quicklink.text),
        }
    }
}

impl CommandProvider for QuicklinksPlugin {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Quicklinks"
    }

    /// Quicklinks addressed by name or alias, with the words to fill in.
    fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        let found = self.items.addressed(text, max_results).into_iter();
        found
            .map(|(quicklink, id, words)| Command {
                id,
                subtitle: format!("Quicklink with \"{words}\""),
                ..self.command(&quicklink)
            })
            .collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        let (quicklink, words) = self.items.parse_id(command_id)?;
        self.open(&quicklink, words)
    }

    fn user_commands(&self) -> Vec<Command> {
        let all = self.items.all();
        all.iter()
            .map(|quicklink| self.command(quicklink))
            .collect()
    }

    fn takes_query(&self, command_id: &str) -> bool {
        let quicklink = self.items.find(command_id);
        quicklink.is_some_and(|quicklink| self.items.takes_words(&quicklink))
    }

    fn view_items(
        &self,
        _command_id: &str,
        text: &str,
        _filter: usize,
        max_results: usize,
    ) -> Vec<Command> {
        if self.items.all().is_empty() {
            return vec![Command {
                id: NEW_ITEM.to_string(),
                title: "Create Quicklink".to_string(),
                subtitle: "You have none yet".to_string(),
                icon: Some("link".to_string()),
                keywords: Vec::new(),
                section: None,
                action: String::new(),
            }];
        }
        let found = self.items.matching(text, max_results);
        found
            .iter()
            .map(|quicklink| Command {
                subtitle: quicklink.text.clone(),
                ..self.command(quicklink)
            })
            .collect()
    }

    fn view_actions(&self, _command_id: &str, item_id: &str) -> Vec<PageAction> {
        if item_id == NEW_ITEM {
            return vec![action("create", "Create Quicklink", "Enter")];
        }
        vec![
            action("open", "Open Quicklink", "Enter"),
            action("edit", "Edit Quicklink", "Ctrl E"),
            action("copy", "Copy Link", "Ctrl Enter"),
            action("create", "Create Quicklink", "Ctrl N"),
            action("delete", "Delete Quicklink", "Ctrl X"),
        ]
    }

    fn run_view_action(
        &self,
        _command_id: &str,
        item_id: &str,
        action_id: &str,
    ) -> Result<AfterAction, ApiError> {
        if action_id == "create" {
            return Ok(AfterAction::Create);
        }
        let not_found = || ApiError::ItemNotFound(item_id.to_string());
        let quicklink = self.items.find(item_id).ok_or_else(not_found)?;
        match action_id {
            "open" if self.items.takes_words(&quicklink) => {
                Ok(AfterAction::Search(format!("{} ", quicklink.name)))
            }
            "open" => {
                self.open(&quicklink, "")?;
                Ok(AfterAction::Close)
            }
            "edit" => Ok(AfterAction::Edit),
            "copy" => {
                self.clipboard.set_text(&quicklink.text)?;
                Ok(AfterAction::Close)
            }
            "delete" => {
                self.items.remove(&quicklink)?;
                Ok(AfterAction::Reload)
            }
            _ => Err(ApiError::ItemNotFound(action_id.to_string())),
        }
    }

    fn form(&self, _command_id: &str, item_id: Option<&str>) -> Option<Form> {
        let (title, name, link, alias) = match item_id {
            Some(id) => {
                let quicklink = self.items.find(id)?;
                let alias = self.items.alias(&quicklink);
                ("Edit Quicklink", quicklink.name, quicklink.text, alias)
            }
            None => (
                "Create Quicklink",
                String::new(),
                copied_link(self.clipboard.as_ref()),
                String::new(),
            ),
        };
        Some(Form {
            title: title.to_string(),
            submit_title: "Save Quicklink".to_string(),
            fields: vec![
                field("name", "Name", "Search GitHub", "", name),
                field(
                    "link",
                    "Link",
                    "https://github.com/search?q={Query}",
                    "A web address, folder or file. {Query} becomes the text you type after the name. \
                     {Clipboard}, {Date} and {Time} work too",
                    link,
                ),
                alias_field("gh", alias),
            ],
        })
    }

    fn submit_form(
        &self,
        _command_id: &str,
        item_id: Option<&str>,
        values: &HashMap<String, String>,
    ) -> Result<String, FormError> {
        self.items.save(item_id, values, || {
            let link = values.get("link").map_or("", String::as_str);
            target::parse(link).map_err(|message| rejected("link", &message))
        })
    }
}

fn copied_link(clipboard: &dyn ClipboardApi) -> String {
    let copied = clipboard.text().unwrap_or_default();
    let copied = copied.trim();
    let is_link = (copied.starts_with("https://") || copied.starts_with("http://"))
        && copied.len() <= MAX_COPIED_LINK_LENGTH
        && !copied.contains(char::is_whitespace);
    if is_link {
        copied.to_string()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemoryClipboard, MemorySettings, MemoryStorage};
    use std::cell::RefCell;

    #[derive(Default)]
    struct Browser(RefCell<Vec<String>>);
    impl BrowserApi for Browser {
        fn open_url(&self, url: &str) -> Result<(), ApiError> {
            self.0.borrow_mut().push(url.to_string());
            Ok(())
        }
    }

    struct Fixture {
        plugin: QuicklinksPlugin,
        settings: Arc<MemorySettings>,
        clipboard: Rc<MemoryClipboard>,
        browser: Rc<Browser>,
    }

    fn fixture() -> Fixture {
        let settings = Arc::new(MemorySettings::default());
        let clipboard = Rc::new(MemoryClipboard::default());
        let browser = Rc::new(Browser::default());
        Fixture {
            plugin: QuicklinksPlugin::new(
                Arc::new(MemoryStorage::default()),
                PluginSettings::new(settings.clone(), &manifest()),
                clipboard.clone(),
                browser.clone(),
            ),
            settings,
            clipboard,
            browser,
        }
    }

    impl Fixture {
        fn save(
            &self,
            item: Option<&str>,
            name: &str,
            link: &str,
            alias: &str,
        ) -> Result<String, String> {
            let values = [("name", name), ("link", link), ("alias", alias)]
                .map(|(id, value)| (id.to_string(), value.to_string()));
            self.plugin
                .submit_form("create", item, &HashMap::from(values))
                .map_err(|e| e.field_id)
        }

        fn run(&self, item: &str, action: &str) -> AfterAction {
            self.plugin.run_view_action("search", item, action).unwrap()
        }

        fn names(&self, text: &str) -> Vec<String> {
            let items = self.plugin.view_items("search", text, 0, 10);
            items.into_iter().map(|item| item.title).collect()
        }

        fn ids(&self, text: &str) -> Vec<String> {
            let found = self.plugin.query(text, 10);
            found.into_iter().map(|command| command.id).collect()
        }
    }

    #[test]
    fn name_or_alias_with_words_fills_in_the_query() {
        let f = fixture();
        f.save(None, "GitHub", "https://github.com/{Query}", "gh")
            .unwrap();
        f.save(
            None,
            "GitHub Search",
            "https://github.com/search?q={query}",
            "",
        )
        .unwrap();
        f.save(None, "Docs", "https://docs.rs", "d").unwrap();

        assert_eq!(f.ids("gh rust & c"), ["lumos.quicklinks/1/rust & c"]);
        assert_eq!(
            f.ids("github search a/b"),
            ["lumos.quicklinks/2/a/b", "lumos.quicklinks/1/search a/b"]
        );
        for text in ["gh", "gh ", "ghx y", "d words", "docs words", "Gi x", ""] {
            assert!(f.ids(text).is_empty(), "{text}");
        }

        f.plugin.execute("lumos.quicklinks/1/rust & c").unwrap();
        f.plugin.execute("lumos.quicklinks/2/a/b").unwrap();
        f.plugin.execute("lumos.quicklinks/3").unwrap();
        assert_eq!(
            *f.browser.0.borrow(),
            [
                "https://github.com/rust%20%26%20c",
                "https://github.com/search?q=a%2Fb",
                "https://docs.rs"
            ]
        );
        for id in ["lumos.quicklinks/9", "lumos.quicklinks", "3"] {
            assert!(matches!(
                f.plugin.execute(id),
                Err(ApiError::ItemNotFound(_))
            ));
        }
    }

    #[test]
    fn clipboard_is_encoded_in_addresses_but_not_in_paths() {
        let f = fixture();
        f.save(None, "Lookup", "https://a.example/{Clipboard}", "")
            .unwrap();
        f.save(None, "Folder", "C:\\Projects\\{Clipboard}", "")
            .unwrap();
        f.clipboard.set_text(" my notes\n").unwrap();
        assert_eq!(f.run("1", "open"), AfterAction::Close);
        assert_eq!(f.run("2", "open"), AfterAction::Close);
        assert_eq!(
            *f.browser.0.borrow(),
            ["https://a.example/my%20notes", "C:\\Projects\\my notes"]
        );
    }

    #[test]
    fn invalid_forms_name_the_field_and_store_nothing() {
        let f = fixture();
        f.save(None, "Docs", "https://docs.rs", "d").unwrap();
        for (name, link, alias, field) in [
            (" ", "https://a.example", "", "name"),
            ("dOCS", "https://a.example", "", "name"),
            ("New", "", "", "link"),
            ("New", "https://a.example/{Nope}", "", "link"),
            ("New", "https://a.example", "D", "alias"),
        ] {
            assert_eq!(f.save(None, name, link, alias), Err(field.to_string()));
        }
        assert_eq!(f.names(""), ["Docs"]);
    }

    #[test]
    fn editing_keeps_the_identity_and_deleting_forgets_the_settings() {
        let f = fixture();
        f.save(None, "Docs", "https://docs.rs", "d").unwrap();
        f.save(None, "Wiki", "https://wiki.example/{Query}", "w")
            .unwrap();
        let settings = PluginSettings::new(f.settings.clone(), &manifest());
        settings.set_hotkey("1", "Ctrl+Alt+D");
        assert_eq!(f.run("1", "edit"), AfterAction::Edit);
        let form = f.plugin.form("search", Some("1")).unwrap();
        let values: Vec<_> = form.fields.into_iter().map(|field| field.value).collect();
        assert_eq!(values, ["Docs", "https://docs.rs", "d"]);

        f.save(Some("1"), "Rust Docs", "docs.rs/std", "d").unwrap();
        assert_eq!(f.names(""), ["Rust Docs", "Wiki"]);
        assert_eq!(f.names("docs.rs/STD"), ["Rust Docs"]);
        assert_eq!(f.names("w"), ["Wiki"]);
        assert_eq!(settings.hotkey("1"), "Ctrl+Alt+D");

        assert_eq!(f.run("2", "open"), AfterAction::Search("Wiki ".into()));
        assert_eq!(f.run("1", "delete"), AfterAction::Reload);
        assert_eq!(f.run("2", "delete"), AfterAction::Reload);
        assert!(f.settings.is_empty());
        assert_eq!(f.names("anything"), ["Create Quicklink"]);
        assert_eq!(f.run("new", "create"), AfterAction::Create);
    }

    #[test]
    fn a_copied_address_is_filled_in() {
        let f = fixture();
        let link = || {
            f.plugin.form("create", None).unwrap().fields[1]
                .value
                .clone()
        };
        assert_eq!(link(), "");
        f.clipboard.set_text("https://a.example/x ").unwrap();
        assert_eq!(link(), "https://a.example/x");
        f.clipboard.set_text("https://a.example and more").unwrap();
        assert_eq!(link(), "");
    }
}

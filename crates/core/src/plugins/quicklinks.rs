//! `lumos.quicklinks` built-in plugin: links, folders and files opened by name.

mod store;
mod target;

use crate::placeholder::{PlaceholderContext, PlaceholderResolver};
use crate::plugins::plugin_manifest_from_toml;
use crate::settings::PluginSettings;
use api::{
    AfterAction, ApiError, BrowserApi, ClipboardApi, Command, CommandProvider, Form, FormError,
    FormField, PageAction, PluginManifest, SettingsFieldType, StorageApi,
};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use store::{Quicklink, Store};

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
    store: Store,
    settings: PluginSettings,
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
        Self {
            store: Store::open(storage),
            settings,
            clipboard,
            browser,
        }
    }

    fn open(&self, quicklink: &Quicklink, query: &str) -> Result<(), ApiError> {
        let tokens = PlaceholderResolver::tokens(&quicklink.link);
        let copied = tokens.iter().any(|token| token == "clipboard");
        let copied = copied.then(|| self.clipboard.text()).flatten();
        let value = |text: &str| {
            if target::is_path(&quicklink.link) {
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
            .open_url(&PlaceholderResolver::resolve(&quicklink.link, &context))
    }

    /// Checks everything before anything is stored.
    fn save(&self, id: Option<u64>, values: &HashMap<String, String>) -> Result<String, FormError> {
        let value = |field: &str| values.get(field).map_or("", |value| value.trim());
        let reject = |field: &str, message: String| FormError {
            field_id: field.to_string(),
            message,
        };
        let (name, alias) = (value("name"), value("alias"));
        if name.is_empty() {
            return Err(reject("name", "Enter a name".to_string()));
        }
        let link = target::parse(value("link")).map_err(|message| reject("link", message))?;
        for other in self.store.all() {
            if Some(other.id) == id {
                continue;
            }
            if same(&other.name, name) {
                let message = "Another quicklink has this name".to_string();
                return Err(reject("name", message));
            }
            if !alias.is_empty() && same(&self.settings.alias(&other.key()), alias) {
                let message = format!("{} already uses this alias", other.name);
                return Err(reject("alias", message));
            }
        }
        let saved = self
            .store
            .save(id, name, &link)
            .map_err(|e| reject("name", format!("Could not save it: {e}")))?;
        self.settings.set_alias(&saved.key(), alias);
        Ok(name.to_string())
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
        let text = text.trim();
        let mut found: Vec<(usize, Command)> = self
            .store
            .all()
            .into_iter()
            .filter(|quicklink| {
                takes_query(quicklink) && self.settings.is_command_enabled(&quicklink.key())
            })
            .filter_map(|quicklink| {
                let alias = self.settings.alias(&quicklink.key());
                let (length, words) = words_after(text, &quicklink.name)
                    .map(|words| (quicklink.name.len(), words))
                    .or_else(|| Some((alias.len(), words_after(text, &alias)?)))?;
                let command = Command {
                    id: format!("{ID}/{}/{words}", quicklink.id),
                    subtitle: format!("Quicklink with \"{words}\""),
                    ..command(&quicklink)
                };
                Some((length, command))
            })
            .collect();
        found.sort_by_key(|(length, _)| std::cmp::Reverse(*length));
        found.truncate(max_results);
        found.into_iter().map(|(_, command)| command).collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        let not_found = || ApiError::ItemNotFound(command_id.to_string());
        let item = command_id
            .strip_prefix(ID)
            .and_then(|rest| rest.strip_prefix('/'))
            .ok_or_else(not_found)?;
        let (id, query) = item.split_once('/').unwrap_or((item, ""));
        self.open(&self.store.find(id).ok_or_else(not_found)?, query)
    }

    fn user_commands(&self) -> Vec<Command> {
        let all = self.store.all();
        all.iter().map(command).collect()
    }

    fn takes_query(&self, command_id: &str) -> bool {
        self.store
            .find(command_id)
            .as_ref()
            .is_some_and(takes_query)
    }

    fn view_items(
        &self,
        _command_id: &str,
        text: &str,
        _filter: usize,
        max_results: usize,
    ) -> Vec<Command> {
        let quicklinks = self.store.all();
        if quicklinks.is_empty() {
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
        let text = text.trim().to_lowercase();
        quicklinks
            .iter()
            .filter(|quicklink| {
                quicklink.name.to_lowercase().contains(&text)
                    || quicklink.link.to_lowercase().contains(&text)
                    || self.settings.alias(&quicklink.key()).to_lowercase() == text
            })
            .take(max_results)
            .map(|quicklink| Command {
                subtitle: quicklink.link.clone(),
                ..command(quicklink)
            })
            .collect()
    }

    fn view_actions(&self, _command_id: &str, item_id: &str) -> Vec<PageAction> {
        let action = |id: &str, title: &str, shortcut: &str| PageAction {
            id: id.to_string(),
            title: title.to_string(),
            shortcut: shortcut.to_string(),
        };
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
        let quicklink = self.store.find(item_id).ok_or_else(not_found)?;
        match action_id {
            "open" if takes_query(&quicklink) => {
                Ok(AfterAction::Search(format!("{} ", quicklink.name)))
            }
            "open" => {
                self.open(&quicklink, "")?;
                Ok(AfterAction::Close)
            }
            "edit" => Ok(AfterAction::Edit),
            "copy" => {
                self.clipboard.set_text(&quicklink.link)?;
                Ok(AfterAction::Close)
            }
            "delete" => {
                self.store.remove(quicklink.id)?;
                self.settings.forget_command(&quicklink.key());
                Ok(AfterAction::Reload)
            }
            _ => Err(ApiError::ItemNotFound(action_id.to_string())),
        }
    }

    fn form(&self, _command_id: &str, item_id: Option<&str>) -> Option<Form> {
        let quicklink = match item_id {
            Some(id) => Some(self.store.find(id)?),
            None => None,
        };
        let (title, name, link, alias) = match quicklink {
            Some(quicklink) => {
                let alias = self.settings.alias(&quicklink.key());
                ("Edit Quicklink", quicklink.name, quicklink.link, alias)
            }
            None => (
                "Create Quicklink",
                String::new(),
                copied_link(self.clipboard.as_ref()),
                String::new(),
            ),
        };
        let field =
            |id: &str, label: &str, placeholder: &str, description: &str, value| FormField {
                id: id.to_string(),
                label: label.to_string(),
                placeholder: Some(placeholder.to_string()),
                description: (!description.is_empty()).then(|| description.to_string()),
                value,
                field_type: SettingsFieldType::String,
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
                field(
                    "alias",
                    "Alias",
                    "gh",
                    "Optional short word that finds it",
                    alias,
                ),
            ],
        })
    }

    fn submit_form(
        &self,
        _command_id: &str,
        item_id: Option<&str>,
        values: &HashMap<String, String>,
    ) -> Result<String, FormError> {
        let id = item_id
            .and_then(|id| self.store.find(id))
            .map(|quicklink| quicklink.id);
        self.save(id, values)
    }
}

fn command(quicklink: &Quicklink) -> Command {
    let hint = if takes_query(quicklink) {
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
        action: target::shown(&quicklink.link),
    }
}

fn takes_query(quicklink: &Quicklink) -> bool {
    let tokens = PlaceholderResolver::tokens(&quicklink.link);
    tokens.iter().any(|token| token == "query")
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The words following `name` in `text`, if there are any.
fn words_after<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let (start, rest) = text.split_at_checked(name.len())?;
    let words = rest.trim_start();
    let is_separate = words.len() < rest.len();
    (!name.is_empty() && is_separate && !words.is_empty() && same(start, name)).then_some(words)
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
        f.plugin.settings.set_hotkey("1", "Ctrl+Alt+D");
        assert_eq!(f.run("1", "edit"), AfterAction::Edit);
        let form = f.plugin.form("search", Some("1")).unwrap();
        let values: Vec<_> = form.fields.into_iter().map(|field| field.value).collect();
        assert_eq!(values, ["Docs", "https://docs.rs", "d"]);

        f.save(Some("1"), "Rust Docs", "docs.rs/std", "d").unwrap();
        assert_eq!(f.names(""), ["Rust Docs", "Wiki"]);
        assert_eq!(f.names("docs.rs/STD"), ["Rust Docs"]);
        assert_eq!(f.names("w"), ["Wiki"]);
        assert_eq!(f.plugin.settings.hotkey("1"), "Ctrl+Alt+D");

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

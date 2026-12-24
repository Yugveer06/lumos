//! `lumos.snippets` built-in plugin: saved texts pasted by name.

use crate::placeholder::{PlaceholderContext, PlaceholderResolver};
use crate::plugins::plugin_manifest_from_toml;
use crate::plugins::user_items::{
    ItemKind, UserItem, UserItems, action, alias_field, field, rejected,
};
use crate::settings::PluginSettings;
use api::{
    AfterAction, ApiError, ClipboardApi, Command, CommandProvider, Form, FormError, FormField,
    ItemDetail, MetadataItem, PageAction, PluginManifest, Preview, StorageApi,
};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub const MANIFEST_TOML: &str = include_str!("snippets/plugin.toml");

const ID: &str = "lumos.snippets";
const NEW_ITEM: &str = "new";

/// Manifest parsed from the embedded `plugin.toml` — single source of truth.
#[must_use]
pub fn manifest() -> PluginManifest {
    plugin_manifest_from_toml(MANIFEST_TOML).expect("embedded snippets/plugin.toml is invalid")
}

pub struct SnippetsPlugin {
    items: UserItems,
    clipboard: Rc<dyn ClipboardApi>,
}

impl SnippetsPlugin {
    #[must_use]
    pub fn new(
        storage: Arc<dyn StorageApi>,
        settings: PluginSettings,
        clipboard: Rc<dyn ClipboardApi>,
    ) -> Self {
        let kind = ItemKind {
            plugin_id: ID,
            storage_key: "snippets",
            words_token: "argument",
        };
        Self {
            items: UserItems::open(kind, storage, settings),
            clipboard,
        }
    }

    fn resolve(&self, snippet: &UserItem, words: &str) -> String {
        let copied = snippet.has_token("clipboard");
        let context = PlaceholderContext {
            clipboard: copied.then(|| self.clipboard.text()).flatten(),
            arguments: vec![words.to_string()],
            ..PlaceholderContext::default()
        };
        let text = PlaceholderResolver::resolve_text(&snippet.text, &context);
        // Older Windows programs show a lone line feed as no break at all.
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    }

    fn command(&self, snippet: &UserItem) -> Command {
        let hint = if self.items.takes_words(snippet) {
            "Type your text after the name"
        } else {
            let mut lines = snippet.text.lines().map(str::trim);
            lines.find(|line| !line.is_empty()).unwrap_or_default()
        };
        Command {
            id: snippet.key(),
            title: snippet.name.clone(),
            subtitle: hint.to_string(),
            kind: "Snippet".to_string(),
            icon: Some("snippet".to_string()),
            ..Command::default()
        }
    }
}

impl CommandProvider for SnippetsPlugin {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Snippets"
    }

    /// Snippets addressed by name or alias, with the words to fill in.
    fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        let found = self.items.addressed(text, max_results).into_iter();
        found
            .map(|(snippet, id, words)| Command {
                id,
                subtitle: format!("With \"{words}\""),
                ..self.command(&snippet)
            })
            .collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        Err(ApiError::ItemNotFound(command_id.to_string()))
    }

    fn run(&self, command_id: &str) -> Result<AfterAction, ApiError> {
        let (snippet, words) = self.items.parse_id(command_id)?;
        Ok(AfterAction::PasteText(self.resolve(&snippet, words)))
    }

    fn user_commands(&self) -> Vec<Command> {
        let all = self.items.all();
        all.iter().map(|snippet| self.command(snippet)).collect()
    }

    fn takes_query(&self, command_id: &str) -> bool {
        let snippet = self.items.find(command_id);
        snippet.is_some_and(|snippet| self.items.takes_words(&snippet))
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
                title: "Create Snippet".to_string(),
                subtitle: "You have none yet".to_string(),
                icon: Some("snippet".to_string()),
                kind: "Command".to_string(),
                ..Command::default()
            }];
        }
        let found = self.items.matching(text, max_results);
        found
            .iter()
            .map(|snippet| Command {
                subtitle: String::new(),
                ..self.command(snippet)
            })
            .collect()
    }

    fn view_detail(&self, _command_id: &str, item_id: &str) -> Option<ItemDetail> {
        let snippet = self.items.find(item_id)?;
        let alias = self.items.alias(&snippet);
        let mut metadata = vec![MetadataItem {
            label: "Characters".to_string(),
            value: snippet.text.chars().count().to_string(),
        }];
        if !alias.is_empty() {
            metadata.push(MetadataItem {
                label: "Alias".to_string(),
                value: alias,
            });
        }
        Some(ItemDetail {
            preview: Preview::Text(snippet.text),
            metadata,
        })
    }

    fn view_actions(&self, _command_id: &str, item_id: &str) -> Vec<PageAction> {
        if item_id == NEW_ITEM {
            return vec![action("create", "Create Snippet", "Enter")];
        }
        vec![
            action("paste", "Paste Snippet", "Enter"),
            action("copy", "Copy to Clipboard", "Ctrl Enter"),
            action("edit", "Edit Snippet", "Ctrl E"),
            action("create", "Create Snippet", "Ctrl N"),
            action("delete", "Delete Snippet", "Ctrl X"),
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
        let snippet = self.items.find(item_id).ok_or_else(not_found)?;
        match action_id {
            "paste" | "copy" if self.items.takes_words(&snippet) => {
                Ok(AfterAction::Search(format!("{} ", snippet.name)))
            }
            "paste" => Ok(AfterAction::PasteText(self.resolve(&snippet, ""))),
            "copy" => {
                self.clipboard.set_text(&self.resolve(&snippet, ""))?;
                Ok(AfterAction::Close)
            }
            "edit" => Ok(AfterAction::Edit),
            "delete" => {
                self.items.remove(&snippet)?;
                Ok(AfterAction::Reload)
            }
            _ => Err(ApiError::ItemNotFound(action_id.to_string())),
        }
    }

    fn form(&self, _command_id: &str, item_id: Option<&str>) -> Option<Form> {
        let (title, name, text, alias) = match item_id {
            Some(id) => {
                let snippet = self.items.find(id)?;
                let alias = self.items.alias(&snippet);
                ("Edit Snippet", snippet.name, snippet.text, alias)
            }
            None => (
                "Create Snippet",
                String::new(),
                String::new(),
                String::new(),
            ),
        };
        let help = "{Clipboard}, {Date}, {Time} and {UUID} are filled in when you paste. \
                    {Argument} becomes the text you type after the name";
        Some(Form {
            title: title.to_string(),
            submit_title: "Save Snippet".to_string(),
            fields: vec![
                field("name", "Name", "Email signature", "", name),
                FormField {
                    is_multiline: true,
                    ..field("text", "Snippet", "Kind regards,", help, text)
                },
                alias_field("sig", alias),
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
            let text = values.get("text").cloned().unwrap_or_default();
            if text.trim().is_empty() {
                return Err(rejected("text", "Enter the text to paste"));
            }
            Ok(text)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemoryClipboard, MemorySettings, MemoryStorage};
    use api::ClipboardContent;

    fn fixture() -> (SnippetsPlugin, Rc<MemoryClipboard>) {
        let settings = PluginSettings::new(Arc::new(MemorySettings::default()), &manifest());
        let clipboard = Rc::new(MemoryClipboard::default());
        let storage = Arc::new(MemoryStorage::default());
        let plugin = SnippetsPlugin::new(storage, settings, clipboard.clone());
        (plugin, clipboard)
    }

    fn save(plugin: &SnippetsPlugin, name: &str, text: &str, alias: &str) -> Result<(), FormError> {
        let values = [("name", name), ("text", text), ("alias", alias)]
            .map(|(id, value)| (id.to_string(), value.to_string()));
        plugin
            .submit_form("create", None, &values.into())
            .map(|_| ())
    }

    fn pasted(text: &str) -> AfterAction {
        AfterAction::PasteText(text.to_string())
    }

    #[test]
    fn pastes_with_placeholders_filled_in() {
        let (plugin, clipboard) = fixture();
        save(
            &plugin,
            "Greeting",
            "Hi {Argument|trim},\n\n{Clipboard}",
            "hi",
        )
        .unwrap();
        save(&plugin, "Signature", "  Kind regards,\r\nMe\n", "").unwrap();
        clipboard.set_text("see you").unwrap();

        let found = plugin.query("hi Sam", 10);
        assert_eq!(found[0].title, "Greeting");
        assert_eq!(
            plugin.run(&found[0].id).unwrap(),
            pasted("Hi Sam,\r\n\r\nsee you")
        );
        assert!(plugin.takes_query("1") && !plugin.takes_query("2"));
        assert_eq!(
            plugin.run("lumos.snippets/2").unwrap(),
            pasted("  Kind regards,\r\nMe\r\n")
        );
        assert!(plugin.run("lumos.snippets/3").is_err());
        assert!(plugin.run("lumos.quicklinks/1").is_err());
        assert_eq!(clipboard.0.borrow().len(), 1, "pasting left it alone");
    }

    #[test]
    fn page_actions() {
        let (plugin, clipboard) = fixture();
        assert_eq!(plugin.view_items("search", "x", 0, 9)[0].id, NEW_ITEM);
        save(&plugin, "Greeting", "Hi {Argument}", "").unwrap();
        save(&plugin, "Address", "Street 1", "adr").unwrap();
        let run = |id: &str, action: &str| plugin.run_view_action("search", id, action).unwrap();
        assert_eq!(run("1", "paste"), AfterAction::Search("Greeting ".into()));
        assert_eq!(run("2", "paste"), pasted("Street 1"));
        assert_eq!(run("2", "copy"), AfterAction::Close);
        assert_eq!(
            clipboard.0.take(),
            [ClipboardContent::Text("Street 1".into())]
        );
        let detail = plugin.view_detail("search", "2").unwrap();
        assert_eq!(detail.preview, Preview::Text("Street 1".into()));
        assert_eq!(run("2", "delete"), AfterAction::Reload);
        assert!(plugin.view_items("search", "address", 0, 9).is_empty());
    }

    #[test]
    fn keeps_code_and_refuses_blank_text() {
        let (plugin, _) = fixture();
        for text in ["", " \n"] {
            let error = save(&plugin, "Code", text, "").unwrap_err();
            assert_eq!(error.field_id, "text");
        }
        save(&plugin, "Code", "fn main() { run(); }", "").unwrap();
        assert_eq!(
            plugin.run("lumos.snippets/1").unwrap(),
            pasted("fn main() { run(); }")
        );
    }
}

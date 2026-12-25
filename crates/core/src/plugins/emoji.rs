//! `lumos.emoji` built-in plugin: a grid of emoji and symbols to paste.

use crate::plugins::plugin_manifest_from_toml;
use crate::plugins::user_items::action;
use crate::settings::PluginSettings;
use crate::stored;
use api::{
    AfterAction, ApiError, ClipboardApi, Command, CommandProvider, PageAction, PageFilter,
    PluginManifest, StorageApi,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const MANIFEST_TOML: &str = include_str!("emoji/plugin.toml");

/// `## Group` lines, each followed by its emoji: text, name, search words
/// separated by `|`, and the text in the lightest skin tone if it has any.
const DATA: &str = include_str!("emoji/emoji.tsv");
const DATA_SKIN_TONE: &str = "🏻";

const ID: &str = "lumos.emoji";
const STORAGE_KEY: &str = "emoji-usage";
const MAX_REMEMBERED: usize = 200;
/// The group that is not drawn in colour.
const TEXT_SYMBOLS: &str = "Text Symbols";
/// Two rows of the grid.
const MAX_FREQUENT: usize = 20;

/// Stands for each group on its tab, in the order of the data.
const TABS: [&str; 11] = [
    "emoji", "😀", "👋", "🐻", "🍔", "🚗", "⚽", "💡", "✅", "🏁", "→",
];

/// Manifest parsed from the embedded `plugin.toml` — single source of truth.
#[must_use]
pub fn manifest() -> PluginManifest {
    plugin_manifest_from_toml(MANIFEST_TOML).expect("embedded emoji/plugin.toml is invalid")
}

struct Emoji {
    text: &'static str,
    name: &'static str,
    words: &'static str,
    toned: Option<&'static str>,
    group: usize,
}

struct Catalog {
    groups: Vec<&'static str>,
    emoji: Vec<Emoji>,
}

impl Catalog {
    fn read() -> Self {
        let mut groups = Vec::new();
        let mut emoji = Vec::new();
        for line in DATA.lines().skip(1) {
            if let Some(group) = line.strip_prefix("## ") {
                groups.push(group);
                continue;
            }
            let mut fields = line.split('\t');
            let (Some(text), Some(name)) = (fields.next(), fields.next()) else {
                continue;
            };
            emoji.push(Emoji {
                text,
                name,
                words: fields.next().unwrap_or_default(),
                toned: fields.next(),
                group: groups.len().saturating_sub(1),
            });
        }
        Self { groups, emoji }
    }

    fn find(&self, text: &str) -> Option<&Emoji> {
        self.emoji.iter().find(|emoji| emoji.text == text)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Used {
    text: String,
    count: u32,
}

pub struct EmojiPlugin {
    catalog: OnceCell<Catalog>,
    /// Most recently used first.
    used: RefCell<Vec<Used>>,
    storage: Arc<dyn StorageApi>,
    settings: PluginSettings,
    clipboard: Rc<dyn ClipboardApi>,
}

impl EmojiPlugin {
    #[must_use]
    pub fn new(
        storage: Arc<dyn StorageApi>,
        settings: PluginSettings,
        clipboard: Rc<dyn ClipboardApi>,
    ) -> Self {
        let used = stored::load(storage.as_ref(), STORAGE_KEY).unwrap_or_default();
        Self {
            catalog: OnceCell::new(),
            used: RefCell::new(used),
            storage,
            settings,
            clipboard,
        }
    }

    fn catalog(&self) -> &Catalog {
        self.catalog.get_or_init(Catalog::read)
    }

    fn frequent(&self) -> Vec<&Emoji> {
        let mut used = self.used.borrow().clone();
        used.sort_by_key(|used| std::cmp::Reverse(used.count));
        let known = used
            .iter()
            .filter_map(|used| self.catalog().find(&used.text));
        known.take(MAX_FREQUENT).collect()
    }

    fn record(&self, text: &str) {
        self.change_used(|all| {
            let previous = all.iter().position(|used| used.text == text);
            let count = previous.map_or(0, |position| all.remove(position).count);
            all.insert(
                0,
                Used {
                    text: text.to_string(),
                    count: count.saturating_add(1),
                },
            );
            all.truncate(MAX_REMEMBERED);
        });
    }

    fn change_used(&self, change: impl FnOnce(&mut Vec<Used>)) {
        let mut used = self.used.borrow_mut();
        change(&mut used);
        // Not worth interrupting anyone for.
        if let Ok(text) = serde_json::to_string(&*used) {
            let _ = self.storage.save(STORAGE_KEY, &text);
        }
    }

    fn matching(&self, query: &str, group: Option<usize>) -> Vec<&Emoji> {
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let used = self.used.borrow();
        let is_shown = |emoji: &&Emoji| group.is_none_or(|group| emoji.group == group);
        let mut found: Vec<_> = self
            .catalog()
            .emoji
            .iter()
            .filter(is_shown)
            .filter_map(|emoji| {
                let distance = emoji.distance(&query, &words)?;
                let count = used
                    .iter()
                    .find(|used| used.text == emoji.text)
                    .map_or(0, |used| used.count);
                let length = parts(emoji.name).count();
                Some(((distance, std::cmp::Reverse(count), length), emoji))
            })
            .collect();
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, emoji)| emoji).collect()
    }
}

impl Emoji {
    fn in_tone(&self, tone: &str) -> Cow<'static, str> {
        match self.toned {
            Some(toned) if !tone.is_empty() => Cow::Owned(toned.replace(DATA_SKIN_TONE, tone)),
            _ => Cow::Borrowed(self.text),
        }
    }

    /// How far off the lowercase `query` is, or `None` if one of its words
    /// starts no word of this emoji.
    fn distance(&self, query: &str, words: &[&str]) -> Option<usize> {
        if self.text == query || self.toned.is_some_and(|_| query.starts_with(self.text)) {
            return Some(0);
        }
        let name = self.name.to_lowercase();
        if name == query {
            return Some(0);
        }
        let mut distance = 1;
        for word in words {
            distance += if parts(&name).any(|part| part == *word) {
                0
            } else if parts(self.words).any(|part| part == *word) {
                1
            } else if parts(&name).any(|part| part.starts_with(word)) {
                2
            } else if parts(self.words).any(|part| part.starts_with(word)) {
                3
            } else {
                return None;
            };
        }
        Some(distance)
    }
}

fn parts(text: &str) -> impl Iterator<Item = &str> {
    text.split([' ', '|', ':', ',', '-', '“', '”'])
}

impl CommandProvider for EmojiPlugin {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Emoji & Symbols"
    }

    fn query(&self, _text: &str, _max_results: usize) -> Vec<Command> {
        Vec::new()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        Err(ApiError::ItemNotFound(command_id.to_string()))
    }

    fn page_filters(&self, _command_id: &str) -> Vec<PageFilter> {
        let groups = self.catalog().groups.iter().copied();
        let titles = std::iter::once("Everything").chain(groups);
        titles
            .zip(TABS)
            .map(|(title, icon)| PageFilter::new(title, icon))
            .collect()
    }

    fn view_items(
        &self,
        _command_id: &str,
        text: &str,
        filter: usize,
        max_results: usize,
    ) -> Vec<Command> {
        let tone = self.settings.text("skin_tone");
        let shown = |emoji: &Emoji, section: &str| Command {
            id: emoji.text.to_string(),
            title: emoji.name.to_string(),
            kind: if self.catalog().groups[emoji.group] == TEXT_SYMBOLS {
                "Symbol"
            } else {
                "Emoji"
            }
            .to_string(),
            icon: Some(emoji.in_tone(&tone).into_owned()),
            section: Some(section.to_string()),
            ..Command::default()
        };
        let group = filter.checked_sub(1);
        if !text.trim().is_empty() {
            let found = self.matching(text.trim(), group).into_iter();
            return found
                .take(max_results)
                .map(|emoji| shown(emoji, "Results"))
                .collect();
        }
        let catalog = self.catalog();
        let frequent = if group.is_none() {
            self.frequent()
        } else {
            Vec::new()
        };
        let all = catalog
            .emoji
            .iter()
            .filter(|emoji| group.is_none_or(|group| emoji.group == group));
        frequent
            .into_iter()
            .map(|emoji| shown(emoji, "Frequently Used"))
            .chain(all.map(|emoji| shown(emoji, catalog.groups[emoji.group])))
            .take(max_results)
            .collect()
    }

    fn view_actions(&self, _command_id: &str, item_id: &str) -> Vec<PageAction> {
        let mut actions = vec![
            action("paste", "Paste", "Enter"),
            action("copy", "Copy to Clipboard", "Ctrl Enter"),
        ];
        if self.used.borrow().iter().any(|used| used.text == item_id) {
            actions.push(action("forget", "Remove from Frequently Used", "Ctrl X"));
        }
        actions
    }

    fn run_view_action(
        &self,
        _command_id: &str,
        item_id: &str,
        action_id: &str,
    ) -> Result<AfterAction, ApiError> {
        let not_found = || ApiError::ItemNotFound(item_id.to_string());
        let emoji = self.catalog().find(item_id).ok_or_else(not_found)?;
        let text = emoji.in_tone(&self.settings.text("skin_tone"));
        match action_id {
            "paste" => {
                self.record(item_id);
                Ok(AfterAction::PasteText(text.into_owned()))
            }
            "copy" => {
                self.clipboard.set_text(&text)?;
                self.record(item_id);
                Ok(AfterAction::Close)
            }
            "forget" => {
                self.change_used(|all| all.retain(|used| used.text != item_id));
                Ok(AfterAction::Reload)
            }
            _ => Err(ApiError::ItemNotFound(action_id.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemoryClipboard, MemorySettings, MemoryStorage};
    use api::SettingsApi as _;
    use serde_json::json;

    fn plugin(storage: &Arc<MemoryStorage>, settings: &Arc<MemorySettings>) -> EmojiPlugin {
        let settings = PluginSettings::new(settings.clone(), &manifest());
        EmojiPlugin::new(
            storage.clone(),
            settings,
            Rc::new(MemoryClipboard::default()),
        )
    }

    fn found(plugin: &EmojiPlugin, text: &str, filter: usize) -> Vec<String> {
        let items = plugin.view_items("search", text, filter, 3000);
        items.into_iter().map(|item| item.id).collect()
    }

    fn sections(plugin: &EmojiPlugin, filter: usize) -> Vec<String> {
        let items = plugin.view_items("search", "", filter, 3000);
        let mut names: Vec<_> = items.into_iter().filter_map(|item| item.section).collect();
        names.dedup();
        names
    }

    #[test]
    fn every_group_has_a_tab() {
        let plugin = plugin(&Arc::default(), &Arc::default());
        let groups = sections(&plugin, 0);
        assert_eq!(groups.len() + 1, TABS.len());
        assert_eq!(groups[0], "Smileys");
        assert_eq!(sections(&plugin, 10), [TEXT_SYMBOLS]);
        for (filter, tab) in TABS.iter().enumerate().skip(1) {
            assert!(found(&plugin, "", filter).iter().any(|e| e == tab), "{tab}");
        }
        assert!(plugin.catalog().emoji.iter().all(|e| !e.name.is_empty()));
    }

    #[test]
    fn finds_by_name_meaning_and_text() {
        let plugin = plugin(&Arc::default(), &Arc::default());
        for (query, expected) in [
            ("fire", "🔥"),
            ("Thumbs up", "👍"),
            ("skull", "💀"),
            ("germany", "🇩🇪"),
            ("euro", "€"),
            ("heart", "❤️"),
            ("arrow right", "➡️"),
            ("👍", "👍"),
            ("👍🏽", "👍"),
        ] {
            assert_eq!(found(&plugin, query, 0)[0], expected, "{query}");
        }
        assert!(found(&plugin, "lol", 0).iter().any(|e| e == "😂"));
        assert!(found(&plugin, "heart red", 0).iter().any(|e| e == "❤️"));
        assert!(found(&plugin, "fire", 10).is_empty());
        assert!(found(&plugin, "zxqv", 0).is_empty());
    }

    #[test]
    fn frequently_used_come_first_until_removed() {
        let storage = Arc::default();
        let settings = Arc::default();
        let used = plugin(&storage, &settings);
        for text in ["🔥", "🗿", "🔥", "💀"] {
            used.run_view_action("search", text, "paste").unwrap();
        }
        let reopened = plugin(&storage, &settings);
        assert_eq!(found(&reopened, "", 0)[..3], ["🔥", "💀", "🗿"]);
        assert_eq!(sections(&reopened, 0)[0], "Frequently Used");
        assert_eq!(sections(&reopened, 1), ["Smileys"]);
        assert_eq!(reopened.view_actions("search", "🔥").len(), 3);
        assert_eq!(reopened.view_actions("search", "👍").len(), 2);
        reopened.run_view_action("search", "🔥", "forget").unwrap();
        assert_eq!(found(&reopened, "", 0)[..2], ["💀", "🗿"]);
    }

    #[test]
    fn pastes_in_the_chosen_skin_tone() {
        let settings = Arc::new(MemorySettings::default());
        let plugin = plugin(&Arc::default(), &settings);
        let pasted = |text| plugin.run_view_action("search", text, "paste").unwrap();
        assert_eq!(pasted("👍"), AfterAction::PasteText("👍".into()));
        settings.set_value(ID, "skin_tone", Some(json!("🏽")));
        assert_eq!(pasted("👍"), AfterAction::PasteText("👍🏽".into()));
        assert_eq!(pasted("🔥"), AfterAction::PasteText("🔥".into()));
        let couple = pasted("🧑‍🤝‍🧑");
        assert_eq!(couple, AfterAction::PasteText("🧑🏽‍🤝‍🧑🏽".into()));
        assert_eq!(found(&plugin, "", 0)[..3], ["👍", "🧑‍🤝‍🧑", "🔥"]);
    }
}

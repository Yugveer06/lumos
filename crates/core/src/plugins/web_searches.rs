//! `lumos.web-searches` built-in plugin — web search commands.

use crate::placeholder::{PlaceholderContext, PlaceholderResolver};
use crate::plugins::builtin_manifest;
use crate::settings::PluginSettings;
use api::{ApiError, BrowserApi, Command, PluginManifest};
use std::rc::Rc;

pub const ID: &str = "lumos.web-searches";

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("web_searches/plugin.toml"))
}

#[derive(Debug, Clone)]
struct WebSearchEntry {
    id: &'static str,
    title: &'static str,
    template: &'static str,
    /// Opened when there is nothing to search for.
    homepage: &'static str,
}

impl WebSearchEntry {
    /// Searches for `words`, or opens the homepage without any.
    fn result(&self, words: &str) -> Command {
        let (id, action) = if words.is_empty() {
            (format!("{ID}/{}", self.id), self.homepage.to_string())
        } else {
            let url = self.address(words);
            (format!("{ID}/{}:{url}", self.id), url)
        };
        Command {
            id,
            title: self.title.into(),
            kind: "Web".into(),
            icon: Some("web".into()),
            action,
            ..Command::default()
        }
    }

    fn address(&self, words: &str) -> String {
        let ctx = PlaceholderContext {
            // Percent-encode at the boundary so bare `{Query}` in the URL
            // templates can't split/invalidate URLs. Templates must keep the
            // bare form — never `{Query|percent-encode}` here, or the query
            // would double-encode (`%` → `%25` → `%2525`).
            query: Some(PlaceholderResolver::percent_encode(words)),
            ..Default::default()
        };
        PlaceholderResolver::resolve(self.template, &ctx)
    }
}

const ENTRIES: &[WebSearchEntry] = &[
    WebSearchEntry {
        id: "google",
        title: "Google Search",
        template: "https://www.google.com/search?q={Query}",
        homepage: "https://www.google.com",
    },
    WebSearchEntry {
        id: "bing",
        title: "Bing",
        template: "https://www.bing.com/search?q={Query}",
        homepage: "https://www.bing.com",
    },
    WebSearchEntry {
        id: "duckduckgo",
        title: "DuckDuckGo",
        template: "https://duckduckgo.com/?q={Query}",
        homepage: "https://duckduckgo.com",
    },
];

/// Finds results by the name of a search engine. The id of a result holds its
/// address, because running it is only told the id.
pub struct WebSearchesPlugin {
    settings: PluginSettings,
    browser: Rc<dyn BrowserApi>,
}

impl WebSearchesPlugin {
    #[must_use]
    pub fn new(settings: PluginSettings, browser: Rc<dyn BrowserApi>) -> Self {
        Self { settings, browser }
    }

    fn enabled_entries(&self) -> impl Iterator<Item = &'static WebSearchEntry> {
        ENTRIES
            .iter()
            .filter(|entry| self.settings.is_command_enabled(entry.id))
    }
}

impl api::CommandProvider for WebSearchesPlugin {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Web Searches"
    }

    fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        self.enabled_entries()
            .filter_map(|entry| {
                let alias = self.settings.alias(entry.id);
                let terms = search_terms(entry.title, &alias, text)?;
                Some(entry.result(terms))
            })
            .take(max_results)
            .collect()
    }

    fn with_words(&self, command_id: &str, words: &str) -> Option<Command> {
        let mut entries = ENTRIES.iter();
        let entry = entries.find(|entry| entry.id == command_id)?;
        Some(entry.result(words))
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        let not_found = || ApiError::ItemNotFound(command_id.to_string());
        let target = command_id.strip_prefix(self.id());
        let target = target.and_then(|target| target.strip_prefix('/'));
        let target = target.ok_or_else(not_found)?;
        let (id, url) = target.split_once(':').unwrap_or((target, ""));
        let mut entries = ENTRIES.iter();
        let entry = entries.find(|entry| entry.id == id).ok_or_else(not_found)?;
        let has_url = url.starts_with("https://");
        let url = if has_url { url } else { entry.homepage };
        self.browser.open_url(url)
    }
}

/// What to search for when `text` addresses the engine by name or alias: the
/// words after it, or nothing while the name is still being typed.
fn search_terms<'a>(title: &str, alias: &str, text: &'a str) -> Option<&'a str> {
    let text = text.trim();
    let title = title.to_ascii_lowercase();
    let is_alias = !alias.is_empty() && text.eq_ignore_ascii_case(alias);
    if is_alias || text.eq_ignore_ascii_case(&title) {
        return Some("");
    }
    let engine = title.split_whitespace().next()?;
    let addressed = text.split_once(char::is_whitespace).filter(|(first, _)| {
        first.eq_ignore_ascii_case(engine)
            || (!alias.is_empty() && first.eq_ignore_ascii_case(alias))
    });
    if let Some((_, terms)) = addressed {
        return Some(terms.trim_start());
    }
    title.starts_with(&text.to_ascii_lowercase()).then_some("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemoryBrowser, MemorySettings};
    use api::{CommandProvider as _, SettingsApi as _};
    use serde_json::json;
    use std::sync::Arc;

    fn plugin() -> (WebSearchesPlugin, Rc<MemoryBrowser>) {
        let settings = PluginSettings::new(Arc::new(MemorySettings::default()), &manifest());
        let browser = Rc::new(MemoryBrowser::default());
        (WebSearchesPlugin::new(settings, browser.clone()), browser)
    }

    #[test]
    fn follows_the_settings() {
        let store = Arc::new(MemorySettings::default());
        let settings = PluginSettings::new(store.clone(), &manifest());
        let plugin = WebSearchesPlugin::new(settings, Rc::new(MemoryBrowser::default()));
        let set = |key: &str, value| store.set_value("lumos.web-searches", key, Some(value));
        let titles = |commands: Vec<Command>| -> Vec<String> {
            commands.into_iter().map(|command| command.title).collect()
        };
        assert_eq!(titles(plugin.query("bing cats", 10)), ["Bing"]);
        set("disabled_commands", json!(["bing"]));
        assert!(plugin.query("bing cats", 10).is_empty());

        assert!(plugin.query("g cats", 10).is_empty());
        set("aliases", json!({"google": "g"}));
        assert_eq!(
            plugin.query("g cats", 10)[0].action,
            "https://www.google.com/search?q=cats"
        );
    }

    #[test]
    fn engine_table_matches_manifest() {
        let m = manifest();
        for entry in ENTRIES {
            let cmd = m
                .commands
                .iter()
                .find(|c| c.id == entry.id)
                .unwrap_or_else(|| panic!("engine {} missing from manifest", entry.id));
            assert_eq!(cmd.title, entry.title);
        }
        for cmd in &m.commands {
            assert!(
                ENTRIES.iter().any(|e| e.id == cmd.id),
                "manifest command {} has no engine entry",
                cmd.id
            );
        }
    }

    #[test]
    fn engine_name_selects_the_engine_and_is_not_searched_for() {
        let (plugin, _) = plugin();
        let actions = |text: &str| -> Vec<String> {
            let results = plugin.query(text, 10);
            results.into_iter().map(|command| command.action).collect()
        };
        assert_eq!(
            actions("Google rust books"),
            ["https://www.google.com/search?q=rust%20books"]
        );
        assert_eq!(actions("bing cats"), ["https://www.bing.com/search?q=cats"]);
        assert_eq!(
            actions("google sea"),
            ["https://www.google.com/search?q=sea"]
        );
        for text in ["goo", "google search"] {
            assert_eq!(actions(text), ["https://www.google.com"], "{text}");
        }
        assert!(actions("search").is_empty());
        assert!(actions("rust google").is_empty());
        assert!(actions("goo cats").is_empty());
    }

    #[test]
    fn results_open_their_search_or_the_homepage() {
        let (plugin, browser) = plugin();
        for text in ["google rust", "google", "bing", "duckduckgo"] {
            plugin.execute(&plugin.query(text, 10)[0].id).unwrap();
        }
        assert_eq!(
            *browser.0.borrow(),
            [
                "https://www.google.com/search?q=rust",
                "https://www.google.com",
                "https://www.bing.com",
                "https://duckduckgo.com"
            ]
        );
        for id in [
            "lumos.web-searches/nope",
            "lumos.web-searches:google",
            "https://a.example",
        ] {
            assert!(plugin.execute(id).is_err(), "{id}");
        }
    }
}

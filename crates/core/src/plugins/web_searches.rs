//! `lumos.web-searches` built-in plugin — fallback web search commands.

use crate::placeholder::{PlaceholderContext, PlaceholderResolver};
use crate::plugins::builtin_manifest;
use crate::settings::PluginSettings;
use api::{ApiError, BrowserApi, Command, PluginManifest};
use std::rc::Rc;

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

/// Finds results by the name of a search engine, and offers all of them when
/// nothing else matches. The id of a result holds its address, because running
/// it is only told the id.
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

    fn resolve(template: &str, query: &str) -> String {
        let ctx = PlaceholderContext {
            // Percent-encode at the boundary so bare `{Query}` in the URL
            // templates can't split/invalidate URLs. Templates must keep the
            // bare form — never `{Query|percent-encode}` here, or the query
            // would double-encode (`%` → `%25` → `%2525`).
            query: Some(PlaceholderResolver::percent_encode(query)),
            ..Default::default()
        };
        PlaceholderResolver::resolve(template, &ctx)
    }
}

impl api::CommandProvider for WebSearchesPlugin {
    fn id(&self) -> &'static str {
        "lumos.web-searches"
    }

    fn name(&self) -> &'static str {
        "Web Searches"
    }

    fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        self.enabled_entries()
            .filter_map(|entry| {
                let alias = self.settings.alias(entry.id);
                let terms = search_terms(entry.title, &alias, text)?;
                let (id, action) = if terms.is_empty() {
                    (
                        format!("{}:{}", self.id(), entry.id),
                        entry.homepage.to_string(),
                    )
                } else {
                    let url = Self::resolve(entry.template, terms);
                    (format!("{}:{url}", self.id()), url)
                };
                Some(Command {
                    id,
                    title: entry.title.into(),
                    kind: "Web".into(),
                    icon: Some("web".into()),
                    action,
                    ..Command::default()
                })
            })
            .take(max_results)
            .collect()
    }

    fn fallbacks(&self, text: &str) -> Vec<Command> {
        let preferred = self.settings.text("default_fallback");
        let mut entries: Vec<_> = self.enabled_entries().collect();
        entries.sort_by_key(|entry| entry.id != preferred);
        entries
            .into_iter()
            .map(|entry| {
                let url = Self::resolve(entry.template, text.trim());
                Command {
                    id: format!("{}:{url}", self.id()),
                    title: entry.title.into(),
                    kind: "Web".into(),
                    icon: Some("web".into()),
                    section: Some(format!("Use \"{}\" with", text.trim())),
                    action: url,
                    ..Command::default()
                }
            })
            .collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        let not_found = || ApiError::ItemNotFound(command_id.to_string());
        let target = command_id
            .strip_prefix(self.id())
            .and_then(|rest| rest.strip_prefix(':'))
            .ok_or_else(not_found)?;
        if target.starts_with("https://") {
            return self.browser.open_url(target);
        }
        let mut entries = ENTRIES.iter();
        let entry = entries.find(|entry| entry.id == target);
        self.browser.open_url(entry.ok_or_else(not_found)?.homepage)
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
        assert_eq!(
            titles(plugin.fallbacks("rust")),
            ["Google Search", "Bing", "DuckDuckGo"]
        );
        set("default_fallback", json!("duckduckgo"));
        set("disabled_commands", json!(["bing"]));
        let fallbacks = plugin.fallbacks(" rust ");
        assert_eq!(fallbacks[0].action, "https://duckduckgo.com/?q=rust");
        assert_eq!(titles(fallbacks), ["DuckDuckGo", "Google Search"]);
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
        // Every engine in code must be declared in plugin.toml with the same
        // title, and vice versa — guards against silent drift either way.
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
        for id in ["lumos.web-searches:nope", "google", "https://a.example"] {
            assert!(plugin.execute(id).is_err(), "{id}");
        }
    }
}

//! `lumos.web-searches` built-in plugin — fallback web search commands.

use crate::placeholder::{PlaceholderContext, PlaceholderResolver};
use crate::plugins::plugin_manifest_from_toml;
use crate::settings::PluginSettings;
use api::{ApiError, Command, PluginManifest};

pub const MANIFEST_TOML: &str = include_str!("web_searches/plugin.toml");

/// Manifest parsed from the embedded `plugin.toml` — single source of truth.
#[must_use]
pub fn manifest() -> PluginManifest {
    plugin_manifest_from_toml(MANIFEST_TOML).expect("embedded web_searches/plugin.toml is invalid")
}

#[derive(Debug, Clone)]
struct WebSearchEntry {
    id: &'static str,
    title: &'static str,
    template: &'static str,
}

const ENTRIES: &[WebSearchEntry] = &[
    WebSearchEntry {
        id: "google",
        title: "Google Search",
        template: "https://www.google.com/search?q={Query}",
    },
    WebSearchEntry {
        id: "bing",
        title: "Bing",
        template: "https://www.bing.com/search?q={Query}",
    },
    WebSearchEntry {
        id: "duckduckgo",
        title: "DuckDuckGo",
        template: "https://duckduckgo.com/?q={Query}",
    },
];

type LaunchUrlFn = Box<dyn Fn(&str) -> Result<(), ApiError> + 'static>;

/// Web search provider — contributes fallback commands to root search and
/// resolves `{Query}` via `PlaceholderResolver`.
///
/// Launch is delegated to the host's platform service via `launch_url`
/// callback so the core crate stays platform-agnostic (plan §2).
///
/// Command-ID scheme (intentional, Phase 3a tech-debt): `CommandProvider`
/// is stateless — `execute` receives only `command_id`, not the `Command`.
/// Root-search results therefore embed the resolved URL in both `id`
/// (`"lumos.web-searches:<url>"`) and `action` so the query survives the
/// round-trip. Fallback dispatch keeps stable engine ids (`"google"`) and
/// goes through `execute_query`. A future API change to
/// `execute(&Command)` should restore stable IDs; until then treat URL-ids
/// as opaque and never persist them as stable history keys.
pub struct WebSearchesPlugin {
    settings: PluginSettings,
    launch_url: LaunchUrlFn,
}

impl WebSearchesPlugin {
    #[must_use]
    pub fn new<F>(settings: PluginSettings, launch_url: F) -> Self
    where
        F: Fn(&str) -> Result<(), ApiError> + 'static,
    {
        Self {
            settings,
            launch_url: Box::new(launch_url),
        }
    }

    fn enabled_entries(&self) -> impl Iterator<Item = &'static WebSearchEntry> {
        ENTRIES
            .iter()
            .filter(|entry| self.settings.is_command_enabled(entry.id))
    }

    fn template_for(id: &str) -> Option<&'static str> {
        ENTRIES.iter().find(|e| e.id == id).map(|e| e.template)
    }

    fn engine_id(command_id: &str) -> &str {
        command_id
            .strip_prefix("lumos.web-searches:")
            .unwrap_or(command_id)
    }

    fn resolve(template: &str, query: &str) -> String {
        let ctx = PlaceholderContext {
            // Percent-encode at the boundary so bare `{Query}` in the URL
            // templates can't split/invalidate URLs. Templates must keep the
            // bare form — never `{Query|percent-encode}` here, or the query
            // would double-encode (`%` → `%25` → `%2525`).
            query: Some(PlaceholderResolver::percent_encode_query(query)),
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
                    (format!("{}:{}", self.id(), entry.id), String::new())
                } else {
                    let url = Self::resolve(entry.template, terms);
                    (format!("{}:{url}", self.id()), url)
                };
                Some(Command {
                    id,
                    title: entry.title.into(),
                    subtitle: "Web Search".into(),
                    icon: None,
                    keywords: Vec::new(),
                    section: None,
                    action,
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
                    subtitle: "Web Search".into(),
                    icon: None,
                    keywords: Vec::new(),
                    section: Some(format!("Use \"{}\" with", text.trim())),
                    action: url,
                }
            })
            .collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        let engine_id = Self::engine_id(command_id);
        if engine_id.starts_with("http://") || engine_id.starts_with("https://") {
            return (self.launch_url)(engine_id);
        }
        let template = Self::template_for(engine_id)
            .ok_or_else(|| ApiError::ItemNotFound(command_id.to_string()))?;
        // Executing a bare engine id (no query) opens the engine homepage,
        // not `search?q=` with an empty query.
        let url = match engine_id {
            "google" => "https://www.google.com".to_string(),
            "bing" => "https://www.bing.com".to_string(),
            "duckduckgo" => "https://duckduckgo.com".to_string(),
            _ => Self::resolve(template, ""),
        };
        (self.launch_url)(&url)
    }

    fn execute_query(&self, command_id: &str, query: &str) -> Result<(), ApiError> {
        // Fallback path (spec §9): inject the unmatched root-search query.
        let engine_id = Self::engine_id(command_id);
        let template = Self::template_for(engine_id)
            .ok_or_else(|| ApiError::ItemNotFound(command_id.to_string()))?;
        let url = Self::resolve(template, query);
        (self.launch_url)(&url)
    }
}

/// What to search for when `text` addresses the engine by name or alias: the
/// words after it, or nothing while the name is still being typed.
fn search_terms<'a>(title: &str, alias: &str, text: &'a str) -> Option<&'a str> {
    let text = text.trim();
    let title = title.to_ascii_lowercase();
    let is_alias = !alias.is_empty() && text.eq_ignore_ascii_case(alias);
    if is_alias || title.starts_with(&text.to_ascii_lowercase()) {
        return Some("");
    }
    let (first, terms) = text.split_once(char::is_whitespace)?;
    let engine = title.split_whitespace().next()?;
    let addresses = first.eq_ignore_ascii_case(engine)
        || (!alias.is_empty() && first.eq_ignore_ascii_case(alias));
    addresses.then(|| terms.trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemorySettings;
    use api::SettingsApi as _;
    use serde_json::json;
    use std::sync::Arc;

    fn plugin_with(
        launch_url: impl Fn(&str) -> Result<(), ApiError> + 'static,
    ) -> WebSearchesPlugin {
        let settings = PluginSettings::new(Arc::new(MemorySettings::default()), &manifest());
        WebSearchesPlugin::new(settings, launch_url)
    }

    #[test]
    fn follows_the_settings() {
        let store = Arc::new(MemorySettings::default());
        let settings = PluginSettings::new(store.clone(), &manifest());
        let plugin = WebSearchesPlugin::new(settings, |_| Ok(()));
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
    use crate::plugin_registry::FallbackEntry;
    use api::CommandProvider as _;

    #[test]
    fn manifest_matches_embedded_toml() {
        let m = manifest();
        assert_eq!(m.id, "lumos.web-searches");
        assert_eq!(m.name, "Web Searches");
        assert_eq!(m.author, "lumos");
        assert_eq!(m.version, "1.0.0");

        let ids: Vec<&str> = m.commands.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            ["google", "bing", "duckduckgo"],
            "toml command ids must match the engine table"
        );
        assert!(m.commands.iter().all(|c| c.accepts_fallback_query));

        // [settings] default_fallback survives toml → manifest.
        let settings = m.settings.as_ref().expect("manifest declares settings");
        assert_eq!(
            settings.fields[0].default.as_str(),
            Some("google"),
            "default_fallback default must be 'google'"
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
    fn placeholder_resolves() {
        let url = WebSearchesPlugin::resolve("https://example.com?q={Query}", "rust ownership");
        assert_eq!(url, "https://example.com?q=rust%20ownership");
    }

    #[test]
    fn query_filters() {
        let plugin = plugin_with(|_| Ok(()));
        let results = plugin.query("google", 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Google Search");
    }

    #[test]
    fn engine_name_selects_the_engine_and_is_not_searched_for() {
        let plugin = plugin_with(|_| Ok(()));
        let actions = |text: &str| -> Vec<String> {
            let results = plugin.query(text, 10);
            results.into_iter().map(|command| command.action).collect()
        };
        assert_eq!(
            actions("Google rust books"),
            ["https://www.google.com/search?q=rust%20books"]
        );
        assert_eq!(actions("bing cats"), ["https://www.bing.com/search?q=cats"]);
        assert_eq!(actions("goo"), [""]);
        assert!(actions("search").is_empty());
        assert!(actions("rust google").is_empty());
        assert!(actions("goo cats").is_empty());
    }

    #[test]
    fn fallback_execution_injects_query() {
        let url = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let captured = url.clone();
        let plugin = plugin_with(move |u| {
            captured.borrow_mut().push_str(u);
            Ok(())
        });
        let fallback = FallbackEntry {
            plugin_id: "lumos.web-searches".into(),
            command_id: "google".into(),
            title: "Google Search".into(),
            subtitle: "Web Searches".into(),
            icon: None,
        };
        plugin
            .execute_query(&fallback.command_id, "rust ownership")
            .unwrap();
        assert_eq!(
            *url.borrow(),
            "https://www.google.com/search?q=rust%20ownership"
        );
    }

    #[test]
    fn direct_query_execution_preserves_query() {
        let url = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let captured = url.clone();
        let plugin = plugin_with(move |u| {
            captured.borrow_mut().push_str(u);
            Ok(())
        });
        let results = plugin.query("google rust", 10);
        assert_eq!(results.len(), 1);
        plugin.execute(&results[0].id).unwrap();
        assert_eq!(*url.borrow(), "https://www.google.com/search?q=rust");
    }

    #[test]
    fn bare_engine_id_opens_homepage() {
        for (engine, homepage) in [
            ("google", "https://www.google.com"),
            ("bing", "https://www.bing.com"),
            ("duckduckgo", "https://duckduckgo.com"),
        ] {
            let url = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
            let captured = url.clone();
            let plugin = plugin_with(move |u| {
                captured.borrow_mut().push_str(u);
                Ok(())
            });
            plugin.execute(engine).unwrap();
            assert_eq!(*url.borrow(), homepage);
        }
    }

    #[test]
    fn unknown_engine_rejected() {
        let plugin = plugin_with(|_| Ok(()));
        assert!(plugin.execute("nope").is_err());
        assert!(plugin.execute_query("nope", "q").is_err());
    }
}

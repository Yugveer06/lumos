//! `lumos.web-searches` built-in plugin — fallback web search commands.

use crate::placeholder::{PlaceholderContext, PlaceholderResolver};
use api::Icon;
use api::{
    ApiError, Command, CommandManifest, CommandMode, IconSource, PluginManifest, PluginSource,
    SelectOption, SettingsField, SettingsFieldType, SettingsSchema,
};

pub const MANIFEST_TOML: &str = include_str!("web_searches/plugin.toml");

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

#[must_use]
pub fn manifest() -> PluginManifest {
    let _: toml::Value = toml::from_str(MANIFEST_TOML).expect("web_searches plugin.toml invalid");
    PluginManifest {
        id: "lumos.web-searches".into(),
        name: "Web Searches".into(),
        description: Some("Fallback web search commands".into()),
        author: "lumos".into(),
        version: "1.0.0".into(),
        icon: Some(Icon::Globe.into()),
        source: PluginSource::Builtin,
        capabilities: Vec::new(),
        commands: ENTRIES
            .iter()
            .map(|e| CommandManifest {
                id: e.id.into(),
                title: e.title.into(),
                description: Some(format!("Search with {}", e.title)),
                mode: CommandMode::WebSearch,
                icon: Some(IconSource::Builtin(Icon::Globe)),
                accepts_fallback_query: true,
                settings: None,
            })
            .collect(),
        tools: Vec::new(),
        settings: Some(SettingsSchema {
            fields: vec![SettingsField {
                key: "default_fallback".into(),
                field_type: SettingsFieldType::Select {
                    options: vec![
                        SelectOption {
                            value: "google".into(),
                            label: "Google".into(),
                        },
                        SelectOption {
                            value: "bing".into(),
                            label: "Bing".into(),
                        },
                        SelectOption {
                            value: "duckduckgo".into(),
                            label: "DuckDuckGo".into(),
                        },
                    ],
                },
                label: "Default Fallback".into(),
                description: None,
                default: serde_json::Value::String("google".into()),
            }],
            has_reset: false,
        }),
        widget: None,
    }
}

type LaunchUrlFn = Box<dyn Fn(&str) -> Result<(), ApiError> + 'static>;

/// Web search provider — contributes fallback commands to root search and
/// resolves `{Query}` via `PlaceholderResolver`.
///
/// Launch is delegated to the host's platform service via `launch_url`
/// callback so the core crate stays platform-agnostic (plan §2).
pub struct WebSearchesPlugin {
    launch_url: LaunchUrlFn,
}

impl WebSearchesPlugin {
    #[must_use]
    pub fn new<F>(launch_url: F) -> Self
    where
        F: Fn(&str) -> Result<(), ApiError> + 'static,
    {
        Self {
            launch_url: Box::new(launch_url),
        }
    }

    fn template_for(id: &str) -> Option<&'static str> {
        ENTRIES.iter().find(|e| e.id == id).map(|e| e.template)
    }

    fn resolve(template: &str, query: &str) -> String {
        let ctx = PlaceholderContext {
            query: Some(query.to_string()),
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
        // Web searches are fallback commands: they surface via
        // `PluginRegistry::fallback_commands` when root search yields no
        // results. To keep them searchable as regular commands, emit one
        // entry per engine filtered by fuzzy title match here.
        let lower = text.to_ascii_lowercase();
        let mut out = Vec::new();
        for entry in ENTRIES {
            if text.is_empty() || entry.title.to_ascii_lowercase().contains(&lower) {
                let url = Self::resolve(entry.template, text);
                out.push(Command {
                    id: format!("{}:{}", self.id(), entry.id),
                    title: entry.title.into(),
                    subtitle: "Web Search".into(),
                    icon: None,
                    keywords: Vec::new(),
                    action: url,
                });
            }
            if out.len() >= max_results {
                break;
            }
        }
        out
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        // `command_id` is either `lumos.web-searches:google` or just `google`.
        let engine_id = command_id
            .strip_prefix("lumos.web-searches:")
            .unwrap_or(command_id);
        // Also handle `command_id` being a full URL (from fallback query).
        if engine_id.starts_with("http://") || engine_id.starts_with("https://") {
            return (self.launch_url)(engine_id);
        }
        let template = Self::template_for(engine_id)
            .ok_or_else(|| ApiError::ItemNotFound(command_id.to_string()))?;
        // Without a query, the URL still resolves (empty query).
        let url = Self::resolve(template, "");
        (self.launch_url)(&url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::CommandProvider as _;

    #[test]
    fn web_search_manifest_valid() {
        let m = manifest();
        assert_eq!(m.id, "lumos.web-searches");
        assert_eq!(m.commands.len(), 3);
        assert!(m.commands.iter().all(|c| c.accepts_fallback_query));
    }

    #[test]
    fn placeholder_resolves() {
        let url = WebSearchesPlugin::resolve("https://example.com?q={Query}", "rust ownership");
        assert_eq!(url, "https://example.com?q=rust ownership");
    }

    #[test]
    fn query_filters() {
        let plugin = WebSearchesPlugin::new(|_| Ok(()));
        let results = plugin.query("google", 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Google Search");
    }
}

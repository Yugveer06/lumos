//! `PluginRegistry` per `docs/plugin-system.md §7`.

use std::collections::HashMap;

use api::{
    CommandProvider, IconSource, PluginManifest, PluginSource, WidgetDescriptor, WidgetMode,
    WidgetProvider,
};

/// Host-side plugin entry.
pub struct RegisteredPlugin {
    pub manifest: PluginManifest,
    pub provider: Box<dyn CommandProvider>,
}

/// Widget provider entry with dispatch mode and keyword index metadata.
pub struct RegisteredWidget {
    pub plugin_id: String,
    pub mode: WidgetMode,
    pub source: PluginSource,
    pub keywords: Vec<String>,
    pub timeout_ms: u64,
    pub provider: Box<dyn WidgetProvider>,
}

/// Fallback command ("Use with...") derived from `CommandManifest.accepts_fallback_query`.
#[derive(Debug, Clone)]
pub struct FallbackEntry {
    pub plugin_id: String,
    pub command_id: String,
    pub title: String,
    pub subtitle: String,
    pub icon: Option<IconSource>,
}

/// Central registry holding built-in and external plugins.
pub struct PluginRegistry {
    plugins: Vec<RegisteredPlugin>,
    widget_providers: Vec<RegisteredWidget>,
    widget_keyword_index: HashMap<String, Vec<usize>>,
    fallback_commands: Vec<FallbackEntry>,
}

impl Default for PluginRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self {
            plugins: Vec::new(),
            widget_providers: Vec::new(),
            widget_keyword_index: HashMap::new(),
            fallback_commands: Vec::new(),
        }
    }

    /// Register a plugin and index its fallback commands.
    /// Panics on duplicate plugin ids. Duplicates are a host programming error
    /// for built-ins; the Phase 3b external loader must validate the plugin
    /// directory beforehand so a corrupt on-disk manifest never reaches this
    /// assert.
    pub fn register(&mut self, manifest: PluginManifest, provider: Box<dyn CommandProvider>) {
        assert!(
            !self.plugins.iter().any(|p| p.manifest.id == manifest.id),
            "plugin '{}' is already registered",
            manifest.id
        );
        for cmd in &manifest.commands {
            if cmd.accepts_fallback_query {
                self.fallback_commands.push(FallbackEntry {
                    plugin_id: manifest.id.clone(),
                    command_id: cmd.id.clone(),
                    title: cmd.title.clone(),
                    subtitle: manifest.name.clone(),
                    icon: cmd.icon.clone().or_else(|| manifest.icon.clone()),
                });
            }
        }
        self.plugins.push(RegisteredPlugin { manifest, provider });
    }

    /// Register a widget provider and index its keywords (case-insensitive).
    pub fn register_widget(&mut self, widget: RegisteredWidget) {
        let idx = self.widget_providers.len();
        for kw in &widget.keywords {
            let key = kw.trim().to_ascii_lowercase();
            if !key.is_empty() {
                self.widget_keyword_index.entry(key).or_default().push(idx);
            }
        }
        self.widget_providers.push(widget);
    }

    /// Puts `plugins` in place of all that are not part of Lumos.
    pub fn replace_installed(&mut self, plugins: Vec<RegisteredPlugin>) {
        self.plugins
            .retain(|plugin| plugin.manifest.source == PluginSource::Builtin);
        for plugin in plugins {
            self.register(plugin.manifest, plugin.provider);
        }
    }

    pub fn plugins(&self) -> &[RegisteredPlugin] {
        &self.plugins
    }

    pub fn fallback_commands(&self) -> &[FallbackEntry] {
        &self.fallback_commands
    }

    pub fn widget_providers(&self) -> &[RegisteredWidget] {
        &self.widget_providers
    }

    /// Tier 1: sync dispatch on UI thread. Iterates `WidgetSync` providers
    /// only (built-in, <1 ms); first `Some` wins.
    #[must_use]
    pub fn evaluate_widget_sync(&self, query: &str) -> Option<WidgetDescriptor> {
        self.evaluate_widget_sync_where(query, |_| true)
    }

    /// Like [`Self::evaluate_widget_sync`] for the plugins that `allows` accepts.
    #[must_use]
    pub fn evaluate_widget_sync_where(
        &self,
        query: &str,
        allows: impl Fn(&str) -> bool,
    ) -> Option<WidgetDescriptor> {
        for w in &self.widget_providers {
            if w.mode != WidgetMode::Sync || !allows(&w.plugin_id) {
                continue;
            }
            if let Some(desc) = w.provider.evaluate_sync(query) {
                return Some(desc);
            }
        }
        None
    }

    /// Tell the provider that answers `query` that one of its actions ran.
    pub fn widget_action_ran(&self, query: &str, action_id: &str) {
        let answering = self.widget_providers.iter().find(|widget| {
            widget.mode == WidgetMode::Sync && widget.provider.evaluate_sync(query).is_some()
        });
        if let Some(widget) = answering {
            widget.provider.action_ran(query, action_id);
        }
    }

    /// Tier 2: async dispatch on widget thread pool, keyword-gated.
    /// Only called when query contains any indexed keyword at word boundary.
    /// If multiple providers match, first one that returns `Some` wins.
    /// `timeout_ms` is respected per-provider; providers that exceed it are
    /// treated as `None` (Phase 3a providers are in-process and synchronous,
    /// so the caller only needs to enforce timeouts once native plugins land).
    #[must_use]
    pub fn evaluate_widget_async(&self, query: &str) -> Option<WidgetDescriptor> {
        let candidates = self.matching_widget_indices(query);
        if candidates.is_empty() {
            return None;
        }
        for idx in candidates {
            if let Some(w) = self.widget_providers.get(idx) {
                if w.mode != WidgetMode::Async {
                    continue;
                }
                if let Some(desc) = w.provider.evaluate(query) {
                    return Some(desc);
                }
            }
        }
        None
    }

    /// Word-boundary keyword matching (ASCII case-folded, Unicode-safe boundaries).
    /// A keyword `"play"` matches `"play the weeknd"`, `"let's play"`, and `"play"`,
    /// but not `"display"`, `"playback"`, or `"caféplay"`.
    ///
    /// Allocates one lowercased query string per call plus the result `Vec`;
    /// there is no `HashSet`/`Vec` for tokenization. `k` is the total keyword
    /// count (expected < 100), so the `O(k·n)` scan plus `O(m²)` dedup
    /// (`m` = matches) is negligible off the UI thread.
    fn matching_widget_indices(&self, query: &str) -> Vec<usize> {
        if query.is_empty() || self.widget_keyword_index.is_empty() {
            return Vec::new();
        }
        let lower = query.to_ascii_lowercase();
        let mut result = Vec::new();

        for (kw, indices) in &self.widget_keyword_index {
            if Self::contains_word_boundary(&lower, kw) {
                for &idx in indices {
                    if !result.contains(&idx) {
                        result.push(idx);
                    }
                }
            }
        }
        result
    }

    fn contains_word_boundary(haystack: &str, needle: &str) -> bool {
        if needle.is_empty() || needle.len() > haystack.len() {
            return false;
        }

        let ndl_len = needle.len();
        for (start, _) in haystack.match_indices(needle) {
            let end = start + ndl_len;

            let before_ok = if start == 0 {
                true
            } else {
                haystack[..start]
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_alphanumeric())
            };

            let after_ok = if end == haystack.len() {
                true
            } else {
                haystack[end..]
                    .chars()
                    .next()
                    .is_some_and(|c| !c.is_alphanumeric())
            };

            if before_ok && after_ok {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::{CommandMode, Icon, PluginManifest, PluginSource, WidgetMode};

    struct DummyProvider;
    impl CommandProvider for DummyProvider {
        fn id(&self) -> &'static str {
            "dummy"
        }
        fn name(&self) -> &'static str {
            "Dummy"
        }
        fn query(&self, _text: &str, _max_results: usize) -> Vec<api::Command> {
            Vec::new()
        }
        fn execute(&self, _command_id: &str) -> Result<(), api::ApiError> {
            Ok(())
        }
    }

    fn split_panel(query: &str) -> WidgetDescriptor {
        WidgetDescriptor {
            source_label: "Calc".into(),
            layout: api::WidgetLayout::SplitPanel {
                left_value: query.to_string(),
                left_label: "in".into(),
                right_value: "42".into(),
                right_label: "out".into(),
            },
            primary_action: api::WidgetAction {
                id: "copy".into(),
                title: "Copy".into(),
                icon: None,
                shortcut: None,
                target: api::ActionTarget::CopyToClipboard("42".into()),
            },
            actions: Vec::new(),
        }
    }

    struct SyncWidget;
    impl WidgetProvider for SyncWidget {
        fn evaluate_sync(&self, query: &str) -> Option<WidgetDescriptor> {
            if query.is_empty() {
                return None;
            }
            Some(split_panel(query))
        }
    }

    struct AsyncWidget;
    impl WidgetProvider for AsyncWidget {
        fn evaluate(&self, _query: &str) -> Option<WidgetDescriptor> {
            Some(WidgetDescriptor {
                source_label: "Async".into(),
                layout: api::WidgetLayout::RichCard {
                    thumbnail: None,
                    title: "Async Card".into(),
                    subtitle: None,
                    lines: Vec::new(),
                },
                primary_action: api::WidgetAction {
                    id: "open".into(),
                    title: "Open".into(),
                    icon: None,
                    shortcut: None,
                    target: api::ActionTarget::OpenUrl("https://example.com".into()),
                },
                actions: Vec::new(),
            })
        }
    }

    /// Answers on both dispatch tiers; used to prove the sync tier skips
    /// `WidgetMode::Async` providers entirely.
    struct BothWidget;
    impl WidgetProvider for BothWidget {
        fn evaluate_sync(&self, query: &str) -> Option<WidgetDescriptor> {
            Some(split_panel(query))
        }

        fn evaluate(&self, _query: &str) -> Option<WidgetDescriptor> {
            Some(split_panel("async"))
        }
    }

    #[test]
    fn register_and_fallback() {
        let mut reg = PluginRegistry::new();
        let manifest = PluginManifest {
            id: "lumos.web-searches".into(),
            name: "Web Searches".into(),
            description: None,
            author: "lumos".into(),
            version: "1.0.0".into(),
            icon: Some(Icon::Globe.into()),
            source: PluginSource::Builtin,
            capabilities: Vec::new(),
            commands: vec![api::CommandManifest {
                id: "google".into(),
                title: "Google Search".into(),
                description: None,
                mode: CommandMode::WebSearch,
                icon: None,
                keyword: None,
                filters: Vec::new(),
                remembers_filter: false,
                accepts_fallback_query: true,
                settings: None,
            }],
            tools: Vec::new(),
            settings: None,
            widget: None,
        };
        reg.register(manifest, Box::new(DummyProvider));
        assert_eq!(reg.fallback_commands().len(), 1);
        assert_eq!(reg.fallback_commands()[0].title, "Google Search");
    }

    #[test]
    fn sync_widget_dispatch() {
        let mut reg = PluginRegistry::new();
        reg.register_widget(RegisteredWidget {
            plugin_id: String::new(),
            mode: WidgetMode::Sync,
            source: PluginSource::Builtin,
            keywords: Vec::new(),
            timeout_ms: 0,
            provider: Box::new(SyncWidget),
        });
        assert!(reg.evaluate_widget_sync("2+2").is_some());
        assert!(reg.evaluate_widget_sync("").is_none());
    }

    #[test]
    fn async_provider_skipped_by_sync_dispatch() {
        // An async-mode provider that also implements evaluate_sync must NOT
        // fire on the UI thread (sync dispatch is WidgetSync-only per §7/§8).
        let mut reg = PluginRegistry::new();
        reg.register_widget(RegisteredWidget {
            plugin_id: String::new(),
            mode: WidgetMode::Async,
            source: PluginSource::Builtin,
            keywords: vec!["play".into()],
            timeout_ms: 200,
            provider: Box::new(BothWidget),
        });
        assert!(reg.evaluate_widget_sync("2+2").is_none());
        assert!(reg.evaluate_widget_async("play").is_some());
    }

    #[test]
    fn async_keyword_gated() {
        let mut reg = PluginRegistry::new();
        reg.register_widget(RegisteredWidget {
            plugin_id: String::new(),
            mode: WidgetMode::Async,
            source: PluginSource::Builtin,
            keywords: vec!["play".into(), "spotify".into()],
            timeout_ms: 200,
            provider: Box::new(AsyncWidget),
        });
        assert!(reg.evaluate_widget_async("play the weeknd").is_some());
        assert!(reg.evaluate_widget_async("play").is_some());
        assert!(reg.evaluate_widget_async("display").is_none());
        assert!(reg.evaluate_widget_async("").is_none());
    }

    #[test]
    fn keyword_index_case_insensitive() {
        let mut reg = PluginRegistry::new();
        reg.register_widget(RegisteredWidget {
            plugin_id: String::new(),
            mode: WidgetMode::Async,
            source: PluginSource::Builtin,
            keywords: vec!["Play".into()],
            timeout_ms: 200,
            provider: Box::new(AsyncWidget),
        });
        assert!(reg.evaluate_widget_async("PLAY song").is_some());
    }

    #[test]
    fn keyword_index_unicode_and_punctuation() {
        let mut reg = PluginRegistry::new();
        reg.register_widget(RegisteredWidget {
            plugin_id: String::new(),
            mode: WidgetMode::Async,
            source: PluginSource::Builtin,
            keywords: vec!["play".into(), "wi-fi".into(), "c++".into()],
            timeout_ms: 200,
            provider: Box::new(AsyncWidget),
        });
        // Unicode boundaries
        assert!(reg.evaluate_widget_async("café play").is_some());
        assert!(reg.evaluate_widget_async("caféplay").is_none());
        assert!(reg.evaluate_widget_async("playcafé").is_none());

        // Punctuation keywords
        assert!(
            reg.evaluate_widget_async("connect to wi-fi please")
                .is_some()
        );
        assert!(reg.evaluate_widget_async("learn c++ today").is_some());
    }

    #[test]
    fn duplicate_plugin_id_panics() {
        let mut reg = PluginRegistry::new();
        let manifest = PluginManifest {
            id: "lumos.web-searches".into(),
            name: "Web Searches".into(),
            description: None,
            author: "lumos".into(),
            version: "1.0.0".into(),
            icon: Some(Icon::Globe.into()),
            source: PluginSource::Builtin,
            capabilities: Vec::new(),
            commands: Vec::new(),
            tools: Vec::new(),
            settings: None,
            widget: None,
        };
        reg.register(manifest.clone(), Box::new(DummyProvider));
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                reg.register(manifest, Box::new(DummyProvider));
            }))
            .is_err()
        );
    }
}

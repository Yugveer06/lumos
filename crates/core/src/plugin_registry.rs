//! `PluginRegistry` per `docs/plugin-system.md §7`.

use std::collections::HashMap;

use api::{
    CommandProvider, IconSource, PluginManifest, PluginSource, WidgetDescriptor, WidgetProvider,
};

/// Host-side plugin entry.
pub struct RegisteredPlugin {
    pub manifest: PluginManifest,
    pub provider: Box<dyn CommandProvider>,
}

/// Widget provider entry with keyword index metadata.
pub struct RegisteredWidget {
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
    pub fn register(&mut self, manifest: PluginManifest, provider: Box<dyn CommandProvider>) {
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
            let key = kw.to_ascii_lowercase();
            self.widget_keyword_index.entry(key).or_default().push(idx);
        }
        self.widget_providers.push(widget);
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

    /// Tier 1: sync dispatch on UI thread. Iterates all `WidgetSync` providers;
    /// first `Some` wins. Must complete in <1 ms total (built-in only).
    #[must_use]
    pub fn evaluate_widget_sync(&self, query: &str) -> Option<WidgetDescriptor> {
        for w in &self.widget_providers {
            // Only built-in sync widgets fire unconditionally; spec says empty
            // keywords = fires on every query (Sync only). For now treat any
            // provider with `evaluate_sync` returning Some as sync-capable.
            // We call `evaluate_sync` and skip Async-only providers that return
            // None here.
            if let Some(desc) = w.provider.evaluate_sync(query) {
                return Some(desc);
            }
        }
        None
    }

    /// Tier 2: async dispatch on widget thread pool, keyword-gated.
    /// Only called when query contains any indexed keyword at word boundary.
    /// If multiple providers match, first one that returns `Some` wins.
    /// `timeout_ms` is respected per-provider; providers that exceed it are
    /// treated as `None` (caller should enforce with a thread pool timeout;
    /// this method is synchronous for Phase 3a built-ins where evaluate is
    /// instantaneous).
    #[must_use]
    pub fn evaluate_widget_async(&self, query: &str) -> Option<WidgetDescriptor> {
        let candidates = self.matching_widget_indices(query);
        if candidates.is_empty() {
            return None;
        }
        for idx in candidates {
            if let Some(w) = self.widget_providers.get(idx) {
                // In Phase 3a providers are in-process and synchronous, so
                // timeout is moot; external native plugins (3b) will enforce it
                // via IPC with `timeout_ms`.
                if let Some(desc) = w.provider.evaluate(query) {
                    return Some(desc);
                }
            }
        }
        None
    }

    /// Word-boundary keyword matching (case-insensitive).
    /// A keyword `"play"` matches `"play the weeknd"` and `"play"` but not `"display"`.
    fn matching_widget_indices(&self, query: &str) -> Vec<usize> {
        if query.is_empty() {
            return Vec::new();
        }
        let lower = query.to_ascii_lowercase();
        // Tokenize query into words split by whitespace.
        let words: Vec<&str> = lower.split_whitespace().collect();
        let mut result = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for word in words {
            if let Some(indices) = self.widget_keyword_index.get(word) {
                for &idx in indices {
                    if seen.insert(idx) {
                        result.push(idx);
                    }
                }
            }
        }
        // Also handle keywords that are multi-word? Spec says keywords are
        // single words matched at word boundary. We match single-word only.
        // Additionally check full-query word-boundary for phrase keywords
        // (contains space) by scanning.
        for (kw, indices) in &self.widget_keyword_index {
            if kw.contains(' ') && Self::contains_word_boundary(&lower, kw) {
                for &idx in indices {
                    if seen.insert(idx) {
                        result.push(idx);
                    }
                }
            }
        }
        result
    }

    fn contains_word_boundary(haystack: &str, needle: &str) -> bool {
        if needle.is_empty() {
            return false;
        }
        let hay = haystack.as_bytes();
        let ndl = needle.as_bytes();
        if ndl.len() > hay.len() {
            return false;
        }
        for i in 0..=hay.len() - ndl.len() {
            if &hay[i..i + ndl.len()] == ndl {
                let before_ok = i == 0 || hay[i - 1] == b' ';
                let after_ok = i + ndl.len() == hay.len() || hay[i + ndl.len()] == b' ';
                if before_ok && after_ok {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::{CommandMode, Icon, PluginManifest, PluginSource};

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

    struct SyncWidget {
        label: &'static str,
    }
    impl WidgetProvider for SyncWidget {
        fn evaluate_sync(&self, query: &str) -> Option<WidgetDescriptor> {
            if query.is_empty() {
                return None;
            }
            Some(WidgetDescriptor {
                source_label: self.label.to_string(),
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
                },
                actions: Vec::new(),
            })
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
                },
                actions: Vec::new(),
            })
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
            source: PluginSource::Builtin,
            keywords: Vec::new(),
            timeout_ms: 0,
            provider: Box::new(SyncWidget { label: "Calc" }),
        });
        assert!(reg.evaluate_widget_sync("2+2").is_some());
        assert!(reg.evaluate_widget_sync("").is_none());
    }

    #[test]
    fn async_keyword_gated() {
        let mut reg = PluginRegistry::new();
        reg.register_widget(RegisteredWidget {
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
            source: PluginSource::Builtin,
            keywords: vec!["Play".into()],
            timeout_ms: 200,
            provider: Box::new(AsyncWidget),
        });
        assert!(reg.evaluate_widget_async("PLAY song").is_some());
    }
}

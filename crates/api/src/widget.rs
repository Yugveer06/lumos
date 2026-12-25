//! Widget descriptor types and provider trait per `docs/plugin-system.md §6`.

use serde::{Deserialize, Serialize};

use crate::icon::IconSource;
use crate::navigation::ActionTarget;

/// Host-rendered inline card above root results.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetDescriptor {
    pub source_label: String,
    pub layout: WidgetLayout,
    pub primary_action: WidgetAction,
    #[serde(default)]
    pub actions: Vec<WidgetAction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum WidgetLayout {
    SplitPanel {
        left_value: String,
        left_label: String,
        right_value: String,
        right_label: String,
    },
    RichCard {
        thumbnail: Option<IconSource>,
        title: String,
        subtitle: Option<String>,
        #[serde(default)]
        lines: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetAction {
    pub id: String,
    pub title: String,
    pub icon: Option<IconSource>,
    pub shortcut: Option<String>,
    pub target: ActionTarget,
}

/// Sync = built-in only <1 ms (`evaluate_sync` on UI thread).
/// Async = any plugin, keyword-gated, `timeout_ms` bounded.
pub trait WidgetProvider: Send + Sync {
    fn evaluate_sync(&self, _query: &str) -> Option<WidgetDescriptor> {
        None
    }

    fn evaluate(&self, _query: &str) -> Option<WidgetDescriptor> {
        None
    }

    /// Called after the user ran one of the actions offered for `query`.
    fn action_ran(&self, _query: &str, _action: &WidgetAction) {}
}

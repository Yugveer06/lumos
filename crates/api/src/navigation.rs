//! Navigation stack types per `docs/plugin-system.md §6`.

use serde::{Deserialize, Serialize};

/// What an action does when invoked.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ActionTarget {
    OpenUrl(String),
    Push(ViewDescriptor),
    Pop,
    CopyToClipboard(String),
    PasteToActiveApp(String),
    RunCommand(String),
}

/// View pushed onto the navigation stack.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ViewDescriptor {
    List {
        title: String,
        provider_id: String,
    },
    Detail {
        title: String,
        markdown: String,
        metadata: Vec<MetadataItem>,
    },
    Form {
        title: String,
        fields: Vec<FormField>,
    },
    Grid {
        title: String,
        provider_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetadataItem {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormField {
    pub id: String,
    pub label: String,
    pub placeholder: Option<String>,
    pub field_type: crate::settings::SettingsFieldType,
}

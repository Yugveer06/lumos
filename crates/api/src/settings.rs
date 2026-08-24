//! Settings schema types per `docs/plugin-system.md §6, §10`.

use serde::{Deserialize, Serialize};

/// Whole schema rendered by host; plugins never paint settings UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsSchema {
    #[serde(default)]
    pub fields: Vec<SettingsField>,
    #[serde(default)]
    pub has_reset: bool,
}

/// One configurable field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsField {
    pub key: String,
    pub field_type: SettingsFieldType,
    pub label: String,
    pub description: Option<String>,
    /// JSON value so `String`, `Boolean`, `Integer`, `Select`, etc. share one map.
    pub default: serde_json::Value,
}

/// Field type variants.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "type", rename_all = "PascalCase")]
pub enum SettingsFieldType {
    Boolean,
    String,
    Integer { min: Option<i64>, max: Option<i64> },
    Float,
    Select { options: Vec<SelectOption> },
    PathList,
    StringList,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

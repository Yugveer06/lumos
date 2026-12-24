//! Navigation stack types per `docs/plugin-system.md §6`.

use serde::{Deserialize, Serialize};

/// What an action does when invoked.
///
/// Wire form is adjacently tagged (`{"type":"open-url","value":"https://..."}`):
/// `content = "value"` is required because most variants carry data.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum ActionTarget {
    OpenUrl(String),
    Push(ViewDescriptor),
    Pop,
    CopyToClipboard(String),
    PasteToActiveApp(String),
    RunCommand(String),
}

/// View pushed onto the navigation stack.
///
/// Uses `kind` (not `type`) as the serde tag so a `Push(ViewDescriptor)` value
/// does not nest two `"type"` discriminators
/// (`{"type":"push","value":{"kind":"list",...}}` instead of
/// `{"type":"push","value":{"type":"list",...}}`).

#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "kind", rename_all = "kebab-case")]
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
    pub description: Option<String>,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub is_multiline: bool,
    #[serde(rename = "type")]
    pub field_type: crate::settings::SettingsFieldType,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_target_wire_form() {
        let action = ActionTarget::OpenUrl("https://example.com".into());
        let json = serde_json::to_string(&action).unwrap();
        assert_eq!(json, r#"{"type":"open-url","value":"https://example.com"}"#);
        let back: ActionTarget = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, ActionTarget::OpenUrl(url) if url == "https://example.com"));
    }

    #[test]
    fn view_descriptor_uses_kind_tag() {
        let view = ViewDescriptor::List {
            title: "Apps".into(),
            provider_id: "lumos.applications".into(),
        };
        let json = serde_json::to_string(&view).unwrap();
        assert!(
            json.contains(r#""kind":"list""#),
            "ViewDescriptor must tag with kind, got {json}"
        );
        // Nested inside Push must not produce two adjacent "type" discriminators
        // at the same level.
        let push = ActionTarget::Push(view);
        let json = serde_json::to_string(&push).unwrap();
        assert!(json.contains(r#""type":"push""#));
        assert!(json.contains(r#""kind":"list""#));
    }
}

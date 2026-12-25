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
///
/// Wire form is the flattened shape
/// (`{"key":..,"type":"Select","options":[...]}`), shared with `plugin.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsField {
    pub key: String,
    /// `type` on the wire; named `field_type` because `type` is reserved.
    #[serde(flatten)]
    pub field_type: SettingsFieldType,
    pub label: String,
    pub description: Option<String>,
    /// JSON value so `String`, `Boolean`, `Integer`, `Select`, etc. share one map.
    pub default: serde_json::Value,
}

/// Field type variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
#[non_exhaustive]
pub enum SettingsFieldType {
    Boolean,
    String,
    /// Hidden while it is typed, and encrypted where it is stored.
    Password,
    Integer {
        min: Option<i64>,
        max: Option<i64>,
    },
    Float,
    Select {
        #[serde(default)]
        options: Vec<SelectOption>,
    },
    PathList,
    StringList,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn select_field() -> SettingsField {
        SettingsField {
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
                ],
            },
            label: "Default Fallback".into(),
            description: None,
            default: serde_json::Value::String("google".into()),
        }
    }

    #[test]
    fn serializes_to_flat_spec_shape() {
        let value = serde_json::to_value(select_field()).unwrap();
        assert_eq!(value["type"], json!("Select"));
        assert_eq!(value["options"][0]["value"], json!("google"));
    }

    #[test]
    fn flat_round_trip() {
        let field = select_field();
        let json = serde_json::to_string(&field).unwrap();
        let back: SettingsField = serde_json::from_str(&json).unwrap();
        assert_eq!(back, field);
    }

    #[test]
    fn unknown_type_rejected() {
        let bad = json!({
            "key": "k",
            "type": "Nope",
            "label": "L",
            "description": None::<String>,
            "default": "x",
        });
        assert!(serde_json::from_value::<SettingsField>(bad).is_err());
    }

    #[test]
    fn a_missing_key_is_named() {
        let unlabelled = json!({"key": "k", "type": "Boolean", "default": true});
        let error = serde_json::from_value::<SettingsField>(unlabelled).unwrap_err();
        assert!(error.to_string().contains("`label`"), "{error}");
    }

    #[test]
    fn integer_min_max_preserved() {
        let field = SettingsField {
            key: "max_history_items".into(),
            field_type: SettingsFieldType::Integer {
                min: Some(100),
                max: Some(10_000),
            },
            label: "Maximum History Items".into(),
            description: None,
            default: json!(1000),
        };
        let json = serde_json::to_string(&field).unwrap();
        let back: SettingsField = serde_json::from_str(&json).unwrap();
        assert_eq!(back, field);
    }
}

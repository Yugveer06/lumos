//! Settings schema types per `docs/plugin-system.md §6, §10`.

use serde::de::Error as _;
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
/// Wire form is the flattened spec §2 shape
/// (`{"key":..,"type":"Select","options":[...]}`), shared with `plugin.toml`.
/// Deserialization additionally accepts the legacy nested form
/// (`{"key":..,"type":{"type":"Select","options":[...]}}`) for back-compat.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsField {
    pub key: String,
    /// `type` on the wire (spec §2); named `field_type` because `type` is reserved.
    pub field_type: SettingsFieldType,
    pub label: String,
    pub description: Option<String>,
    /// JSON value so `String`, `Boolean`, `Integer`, `Select`, etc. share one map.
    pub default: serde_json::Value,
}

impl Serialize for SettingsField {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct as _;
        let extra = match &self.field_type {
            SettingsFieldType::Integer { .. } => 2,
            SettingsFieldType::Select { .. } => 1,
            _ => 0,
        };
        let mut state = serializer.serialize_struct("SettingsField", 5 + extra)?;
        state.serialize_field("key", &self.key)?;
        state.serialize_field("type", self.field_type.variant_name())?;
        state.serialize_field("label", &self.label)?;
        state.serialize_field("description", &self.description)?;
        state.serialize_field("default", &self.default)?;
        match &self.field_type {
            SettingsFieldType::Integer { min, max } => {
                state.serialize_field("min", min)?;
                state.serialize_field("max", max)?;
            }
            SettingsFieldType::Select { options } => {
                state.serialize_field("options", options)?;
            }
            _ => {}
        }
        state.end()
    }
}

impl<'de> Deserialize<'de> for SettingsField {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        /// Spec §2 shape: `type = "Select"` names a variant and the variant's
        /// data (`options`, `min`, `max`) sits in the same table.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Named {
                key: String,
                #[serde(rename = "type")]
                variant: String,
                label: String,
                description: Option<String>,
                default: serde_json::Value,
                #[serde(default)]
                options: Option<Vec<SelectOption>>,
                #[serde(default)]
                min: Option<i64>,
                #[serde(default)]
                max: Option<i64>,
            },
            /// Wire shape: a nested internally-tagged `SettingsFieldType` value.
            Nested {
                key: String,
                #[serde(rename = "type")]
                field_type: SettingsFieldType,
                label: String,
                description: Option<String>,
                default: serde_json::Value,
            },
        }

        Ok(match Repr::deserialize(deserializer)? {
            Repr::Nested {
                key,
                field_type,
                label,
                description,
                default,
            } => Self {
                key,
                field_type,
                label,
                description,
                default,
            },
            Repr::Named {
                key,
                variant,
                label,
                description,
                default,
                options,
                min,
                max,
            } => {
                let field_type = SettingsFieldType::from_name(&variant, options, min, max)
                    .map_err(D::Error::custom)?;
                Self {
                    key,
                    field_type,
                    label,
                    description,
                    default,
                }
            }
        })
    }
}

/// Field type variants.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum SettingsFieldType {
    Boolean,
    String,
    Integer { min: Option<i64>, max: Option<i64> },
    Float,
    Select { options: Vec<SelectOption> },
    PathList,
    StringList,
}

impl Serialize for SettingsFieldType {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap as _;
        match self {
            Self::Boolean | Self::String | Self::Float | Self::PathList | Self::StringList => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("type", self.variant_name())?;
                map.end()
            }
            Self::Integer { min, max } => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("type", self.variant_name())?;
                map.serialize_entry("min", min)?;
                map.serialize_entry("max", max)?;
                map.end()
            }
            Self::Select { options } => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("type", self.variant_name())?;
                map.serialize_entry("options", options)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for SettingsFieldType {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(rename = "type")]
            variant: String,
            #[serde(default)]
            options: Option<Vec<SelectOption>>,
            #[serde(default)]
            min: Option<i64>,
            #[serde(default)]
            max: Option<i64>,
        }
        let raw = Raw::deserialize(deserializer)?;
        Self::from_name(&raw.variant, raw.options, raw.min, raw.max)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

impl SettingsFieldType {
    /// Wire variant name (`"Select"`, `"Integer"`, …) per spec §2.
    #[must_use]
    pub const fn variant_name(&self) -> &'static str {
        match self {
            Self::Boolean => "Boolean",
            Self::String => "String",
            Self::Integer { .. } => "Integer",
            Self::Float => "Float",
            Self::Select { .. } => "Select",
            Self::PathList => "PathList",
            Self::StringList => "StringList",
        }
    }
    /// Build a variant from the spec §2 toml name (`type = "Select"`) plus the
    /// sibling keys that carry the variant's data.
    fn from_name(
        name: &str,
        options: Option<Vec<SelectOption>>,
        min: Option<i64>,
        max: Option<i64>,
    ) -> Result<Self, String> {
        Ok(match name {
            "Boolean" => Self::Boolean,
            "String" => Self::String,
            "Integer" => Self::Integer { min, max },
            "Float" => Self::Float,
            "Select" => Self::Select {
                options: options.unwrap_or_default(),
            },
            "PathList" => Self::PathList,
            "StringList" => Self::StringList,
            other => return Err(format!("unknown settings field type '{other}'")),
        })
    }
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
        // Flat shape must not contain the legacy doubly-nested object.
        assert!(
            value["type"].is_string(),
            "wire type must be a string, got {value}"
        );
    }

    #[test]
    fn flat_round_trip() {
        let field = select_field();
        let json = serde_json::to_string(&field).unwrap();
        let back: SettingsField = serde_json::from_str(&json).unwrap();
        assert_eq!(back, field);
    }

    #[test]
    fn legacy_nested_form_still_reads() {
        let nested = json!({
            "key": "default_fallback",
            "type": {"type": "Select", "options": [{"value": "google", "label": "Google"}]},
            "label": "Default Fallback",
            "description": None::<String>,
            "default": "google",
        });
        let field: SettingsField = serde_json::from_value(nested).unwrap();
        assert_eq!(
            field.field_type,
            SettingsFieldType::Select {
                options: vec![SelectOption {
                    value: "google".into(),
                    label: "Google".into(),
                }],
            }
        );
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

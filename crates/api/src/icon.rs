//! Wire-safety: no `PathBuf`, no handles — plain `String`/`Vec<u8>` so the
//! crate stays `wasm32-wasip1`-compatible.

use serde::{Deserialize, Serialize};

/// Supported image formats for inline icons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    Png,
    Svg,
}

macro_rules! icons {
    ($($variant:ident => $name:literal,)*) => {
        /// Curated built-in icon identifiers.
        ///
        /// Serialized by stable kebab-case name, never discriminant, and
        /// `#[non_exhaustive]` so newer SDKs can add icons without breaking older
        /// plugins (host renders placeholder for unknown variants).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
        #[non_exhaustive]
        pub enum Icon {
            $(#[serde(rename = $name)] $variant,)*
            #[doc(hidden)]
            #[serde(rename = "unknown")]
            Unknown,
        }

        impl Icon {
            /// Every icon that has a drawing.
            pub const ALL: &[Self] = &[$(Self::$variant),*];

            /// Look up an icon variant by its kebab-case string name.
            #[must_use]
            pub fn from_kebab_case(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$variant),)*
                    "unknown" => Some(Self::Unknown),
                    _ => None,
                }
            }

            /// The serde `kebab-case` representation for one icon.
            #[must_use]
            pub const fn serialized_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                    Self::Unknown => "unknown",
                }
            }
        }
    };
}

icons! {
    Search => "search",
    Settings => "settings",
    Play => "play",
    Pause => "pause",
    Github => "github",
    Terminal => "terminal",
    File => "file",
    Folder => "folder",
    Globe => "globe",
    Calculator => "calculator",
    Clipboard => "clipboard",
    Clock => "clock",
    Star => "star",
    Trash => "trash",
    Download => "download",
    Upload => "upload",
    Check => "check",
    X => "x",
    Plus => "plus",
    Minus => "minus",
    ArrowUp => "arrow-up",
    ArrowDown => "arrow-down",
    ArrowLeft => "arrow-left",
    ArrowRight => "arrow-right",
    Home => "home",
    Mail => "mail",
    Bell => "bell",
    Zap => "zap",
    Package => "package",
    Wifi => "wifi",
    Monitor => "monitor",
    Keyboard => "keyboard",
    Camera => "camera",
    Image => "image",
    Link => "link",
    MapPin => "map-pin",
    Lock => "lock",
    Eye => "eye",
    Heart => "heart",
    App => "app",
    Archive => "archive",
    Audio => "audio",
    Code => "code",
    Color => "color",
    Command => "command",
    Emoji => "emoji",
    FileSearch => "file-search",
    Pdf => "pdf",
    Microphone => "microphone",
    Moon => "moon",
    Power => "power",
    Puzzle => "puzzle",
    Restart => "restart",
    Sheet => "sheet",
    SkipBack => "skip-back",
    SkipForward => "skip-forward",
    Slides => "slides",
    Snippet => "snippet",
    Sort => "sort",
    TextFile => "text-file",
    Video => "video",
    Volume => "volume",
    VolumeOff => "volume-off",
    Web => "web",
    Window => "window",
}

impl<'de> Deserialize<'de> for Icon {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Ok(Self::from_kebab_case(&name).unwrap_or(Self::Unknown))
    }
}

/// What a plugin puts in a result item's icon field.
///
/// Host renders the icon; plugins only describe it.
///
/// Serializes as the tagged wire form (`{"type":"builtin","value":"package"}`).
/// Deserialization also accepts the `plugin.toml` shorthand `icon = "package"`
/// (a bare icon name, or a path relative to the plugin root for bundled
/// files).
///
/// Bare-string heuristic: a value containing `/`, `\`, or a known image
/// extension (`png`/`svg`/`ico`/`jpg`/`jpeg`) is treated as a bundled-file
/// path; anything else is looked up as an icon name (unknown names fall back
/// to `Builtin(Unknown)`). An extensionless bare filename without a separator
/// (e.g. `"readme"`) therefore classifies as a builtin name, not a file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[non_exhaustive]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum IconSource {
    Builtin(Icon),
    BundledFile(String),
    Inline { data: Vec<u8>, format: ImageFormat },
}

impl<'de> Deserialize<'de> for IconSource {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Bare(String),
            Tagged(Tagged),
        }

        #[derive(Deserialize)]
        #[serde(tag = "type", content = "value", rename_all = "kebab-case")]
        enum Tagged {
            Builtin(Icon),
            BundledFile(String),
            Inline { data: Vec<u8>, format: ImageFormat },
        }

        Ok(match Repr::deserialize(deserializer)? {
            Repr::Bare(name) => {
                let is_path = name.contains('/')
                    || name.contains('\\')
                    || std::path::Path::new(&name).extension().is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("png")
                            || ext.eq_ignore_ascii_case("svg")
                            || ext.eq_ignore_ascii_case("ico")
                            || ext.eq_ignore_ascii_case("jpg")
                            || ext.eq_ignore_ascii_case("jpeg")
                    });
                if is_path {
                    Self::BundledFile(name)
                } else {
                    Self::Builtin(Icon::from_kebab_case(&name).unwrap_or(Icon::Unknown))
                }
            }
            Repr::Tagged(tagged) => match tagged {
                Tagged::Builtin(icon) => Self::Builtin(icon),
                Tagged::BundledFile(path) => Self::BundledFile(path),
                Tagged::Inline { data, format } => Self::Inline { data, format },
            },
        })
    }
}

impl IconSource {
    /// The name results use for this icon, if Lumos has it.
    #[must_use]
    pub fn name(&self) -> Option<&'static str> {
        match self {
            Self::Builtin(icon) if *icon != Icon::Unknown => Some(icon.serialized_name()),
            _ => None,
        }
    }
}

impl From<Icon> for IconSource {
    fn from(icon: Icon) -> Self {
        Self::Builtin(icon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_newer_versions_are_unknown() {
        let icon_unknown: Icon = serde_json::from_str("\"nonexistent-icon\"").unwrap();
        assert_eq!(icon_unknown, Icon::Unknown);
    }

    #[test]
    fn test_icon_source_bare_strings() {
        // Known icon name
        let source: IconSource = serde_json::from_str("\"package\"").unwrap();
        assert_eq!(source, IconSource::Builtin(Icon::Package));

        // Future or unknown icon name falls back to Builtin(Unknown)
        let source_unknown: IconSource = serde_json::from_str("\"sparkles\"").unwrap();
        assert_eq!(source_unknown, IconSource::Builtin(Icon::Unknown));

        // Relative file path
        let source_file: IconSource = serde_json::from_str("\"icons/app.png\"").unwrap();
        assert_eq!(source_file, IconSource::BundledFile("icons/app.png".into()));

        let source_svg: IconSource = serde_json::from_str("\"custom.svg\"").unwrap();
        assert_eq!(source_svg, IconSource::BundledFile("custom.svg".into()));
    }

    #[test]
    fn test_icon_source_tagged() {
        let json = r#"{"type":"builtin","value":"globe"}"#;
        let source: IconSource = serde_json::from_str(json).unwrap();
        assert_eq!(source, IconSource::Builtin(Icon::Globe));

        let json_file = r#"{"type":"bundled-file","value":"assets/icon.png"}"#;
        let source_f: IconSource = serde_json::from_str(json_file).unwrap();
        assert_eq!(source_f, IconSource::BundledFile("assets/icon.png".into()));
    }

    #[test]
    fn icon_serde_matches_serialized_name() {
        for &icon in Icon::ALL {
            let name = icon.serialized_name();
            assert_eq!(Icon::from_kebab_case(name), Some(icon));
            let json = serde_json::to_string(&icon).unwrap();
            assert_eq!(json, format!("\"{name}\""));
            let back: Icon = serde_json::from_str(&json).unwrap();
            assert_eq!(back, icon);
        }
    }
}

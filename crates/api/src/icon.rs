//! Icon system types (plan §8.4.4, plugin-system §6).
//!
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

/// Curated built-in icon identifiers (Lucide subset).
///
/// Serialized by stable kebab-case name, never discriminant, and
/// `#[non_exhaustive]` so newer SDKs can add icons without breaking older
/// plugins (host renders placeholder for unknown variants).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[non_exhaustive]
#[serde(rename_all = "kebab-case")]
pub enum Icon {
    Search,
    Settings,
    Play,
    Pause,
    Github,
    Terminal,
    File,
    Folder,
    Globe,
    Calculator,
    Clipboard,
    Clock,
    Star,
    Trash,
    Download,
    Upload,
    Check,
    X,
    Plus,
    Minus,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    Mail,
    Bell,
    Zap,
    Package,
    Wifi,
    Monitor,
    Keyboard,
    Camera,
    Image,
    Link,
    MapPin,
    Lock,
    Eye,
    Heart,
    App,
    Archive,
    Audio,
    Code,
    Color,
    Command,
    Emoji,
    FileSearch,
    Pdf,
    Puzzle,
    Sheet,
    Slides,
    Snippet,
    Sort,
    TextFile,
    Video,
    Web,
    Window,
    #[doc(hidden)]
    Unknown,
}

impl Icon {
    /// Look up an icon variant by its kebab-case string name.
    #[must_use]
    pub fn from_kebab_case(name: &str) -> Option<Self> {
        Some(match name {
            "search" => Self::Search,
            "settings" => Self::Settings,
            "play" => Self::Play,
            "pause" => Self::Pause,
            "github" => Self::Github,
            "terminal" => Self::Terminal,
            "file" => Self::File,
            "folder" => Self::Folder,
            "globe" => Self::Globe,
            "calculator" => Self::Calculator,
            "clipboard" => Self::Clipboard,
            "clock" => Self::Clock,
            "star" => Self::Star,
            "trash" => Self::Trash,
            "download" => Self::Download,
            "upload" => Self::Upload,
            "check" => Self::Check,
            "x" => Self::X,
            "plus" => Self::Plus,
            "minus" => Self::Minus,
            "arrow-up" => Self::ArrowUp,
            "arrow-down" => Self::ArrowDown,
            "arrow-left" => Self::ArrowLeft,
            "arrow-right" => Self::ArrowRight,
            "home" => Self::Home,
            "mail" => Self::Mail,
            "bell" => Self::Bell,
            "zap" => Self::Zap,
            "package" => Self::Package,
            "wifi" => Self::Wifi,
            "monitor" => Self::Monitor,
            "keyboard" => Self::Keyboard,
            "camera" => Self::Camera,
            "image" => Self::Image,
            "link" => Self::Link,
            "map-pin" => Self::MapPin,
            "lock" => Self::Lock,
            "eye" => Self::Eye,
            "heart" => Self::Heart,
            "app" => Self::App,
            "archive" => Self::Archive,
            "audio" => Self::Audio,
            "code" => Self::Code,
            "color" => Self::Color,
            "command" => Self::Command,
            "emoji" => Self::Emoji,
            "file-search" => Self::FileSearch,
            "pdf" => Self::Pdf,
            "puzzle" => Self::Puzzle,
            "sheet" => Self::Sheet,
            "slides" => Self::Slides,
            "snippet" => Self::Snippet,
            "sort" => Self::Sort,
            "text-file" => Self::TextFile,
            "video" => Self::Video,
            "web" => Self::Web,
            "window" => Self::Window,
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }

    /// The serde `kebab-case` representation for one icon.
    #[must_use]
    pub const fn serialized_name(self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::Settings => "settings",
            Self::Play => "play",
            Self::Pause => "pause",
            Self::Github => "github",
            Self::Terminal => "terminal",
            Self::File => "file",
            Self::Folder => "folder",
            Self::Globe => "globe",
            Self::Calculator => "calculator",
            Self::Clipboard => "clipboard",
            Self::Clock => "clock",
            Self::Star => "star",
            Self::Trash => "trash",
            Self::Download => "download",
            Self::Upload => "upload",
            Self::Check => "check",
            Self::X => "x",
            Self::Plus => "plus",
            Self::Minus => "minus",
            Self::ArrowUp => "arrow-up",
            Self::ArrowDown => "arrow-down",
            Self::ArrowLeft => "arrow-left",
            Self::ArrowRight => "arrow-right",
            Self::Home => "home",
            Self::Mail => "mail",
            Self::Bell => "bell",
            Self::Zap => "zap",
            Self::Package => "package",
            Self::Wifi => "wifi",
            Self::Monitor => "monitor",
            Self::Keyboard => "keyboard",
            Self::Camera => "camera",
            Self::Image => "image",
            Self::Link => "link",
            Self::MapPin => "map-pin",
            Self::Lock => "lock",
            Self::Eye => "eye",
            Self::Heart => "heart",
            Self::App => "app",
            Self::Archive => "archive",
            Self::Audio => "audio",
            Self::Code => "code",
            Self::Color => "color",
            Self::Command => "command",
            Self::Emoji => "emoji",
            Self::FileSearch => "file-search",
            Self::Pdf => "pdf",
            Self::Puzzle => "puzzle",
            Self::Sheet => "sheet",
            Self::Slides => "slides",
            Self::Snippet => "snippet",
            Self::Sort => "sort",
            Self::TextFile => "text-file",
            Self::Video => "video",
            Self::Web => "web",
            Self::Window => "window",
            Self::Unknown => "unknown",
        }
    }
}

struct IconVisitor;

impl serde::de::Visitor<'_> for IconVisitor {
    type Value = Icon;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a kebab-case icon name")
    }

    fn visit_str<E>(self, value: &str) -> Result<Icon, E>
    where
        E: serde::de::Error,
    {
        Ok(Icon::from_kebab_case(value).unwrap_or(Icon::Unknown))
    }
}

impl<'de> Deserialize<'de> for Icon {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_str(IconVisitor)
    }
}

/// What a plugin puts in a result item's icon field.
///
/// Host renders the icon; plugins only describe it (plan §8.4.1).
///
/// Serializes as the tagged wire form (`{"type":"builtin","value":"package"}`).
/// Deserialization also accepts the `plugin.toml` shorthand `icon = "package"`
/// (a bare Lucide name, or a path relative to the plugin root for bundled
/// files), per spec §2.
///
/// Bare-string heuristic: a value containing `/`, `\`, or a known image
/// extension (`png`/`svg`/`ico`/`jpg`/`jpeg`) is treated as a bundled-file
/// path; anything else is looked up as a Lucide name (unknown names fall back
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
                    match Icon::from_kebab_case(&name) {
                        Some(icon) => Self::Builtin(icon),
                        None => Self::Builtin(Icon::Unknown),
                    }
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
    #[must_use]
    pub fn builtin(icon: Icon) -> Self {
        Self::Builtin(icon)
    }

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
    fn test_icon_deserialization_known_and_unknown() {
        let icon: Icon = serde_json::from_str("\"package\"").unwrap();
        assert_eq!(icon, Icon::Package);

        let icon_unknown: Icon = serde_json::from_str("\"nonexistent-icon\"").unwrap();
        assert_eq!(icon_unknown, Icon::Unknown);

        let icon_explicit_unknown: Icon = serde_json::from_str("\"unknown\"").unwrap();
        assert_eq!(icon_explicit_unknown, Icon::Unknown);
    }

    #[test]
    fn test_icon_source_bare_strings() {
        // Known Lucide identifier
        let source: IconSource = serde_json::from_str("\"package\"").unwrap();
        assert_eq!(source, IconSource::Builtin(Icon::Package));

        // Future / unknown Lucide identifier falls back to Builtin(Unknown)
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
        // `serialized_name` duplicates the derived `Serialize` output by design
        // (custom `Deserialize` needs the table anyway). This test pins them
        // together so a new variant cannot drift.
        let all = [
            Icon::Search,
            Icon::Settings,
            Icon::Play,
            Icon::Pause,
            Icon::Github,
            Icon::Terminal,
            Icon::File,
            Icon::Folder,
            Icon::Globe,
            Icon::Calculator,
            Icon::Clipboard,
            Icon::Clock,
            Icon::Star,
            Icon::Trash,
            Icon::Download,
            Icon::Upload,
            Icon::Check,
            Icon::X,
            Icon::Plus,
            Icon::Minus,
            Icon::ArrowUp,
            Icon::ArrowDown,
            Icon::ArrowLeft,
            Icon::ArrowRight,
            Icon::Home,
            Icon::Mail,
            Icon::Bell,
            Icon::Zap,
            Icon::Package,
            Icon::Wifi,
            Icon::Monitor,
            Icon::Keyboard,
            Icon::Camera,
            Icon::Image,
            Icon::Link,
            Icon::MapPin,
            Icon::Lock,
            Icon::Eye,
            Icon::Heart,
            Icon::App,
            Icon::Archive,
            Icon::Audio,
            Icon::Code,
            Icon::Color,
            Icon::Command,
            Icon::Emoji,
            Icon::FileSearch,
            Icon::Pdf,
            Icon::Puzzle,
            Icon::Sheet,
            Icon::Slides,
            Icon::Snippet,
            Icon::Sort,
            Icon::TextFile,
            Icon::Video,
            Icon::Web,
            Icon::Window,
            Icon::Unknown,
        ];
        for icon in all {
            let name = icon.serialized_name();
            assert_eq!(Icon::from_kebab_case(name), Some(icon));
            let json = serde_json::to_string(&icon).unwrap();
            assert_eq!(json, format!("\"{name}\""));
            let back: Icon = serde_json::from_str(&json).unwrap();
            assert_eq!(back, icon);
        }
    }
}

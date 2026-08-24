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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
}

/// What a plugin puts in a result item's icon field.
///
/// Host renders the icon; plugins only describe it (plan §8.4.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum IconSource {
    Builtin(Icon),
    BundledFile(String),
    Inline { data: Vec<u8>, format: ImageFormat },
}

impl IconSource {
    #[must_use]
    pub fn builtin(icon: Icon) -> Self {
        Self::Builtin(icon)
    }
}

impl From<Icon> for IconSource {
    fn from(icon: Icon) -> Self {
        Self::Builtin(icon)
    }
}

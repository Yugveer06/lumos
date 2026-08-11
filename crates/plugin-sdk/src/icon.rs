//! Icon types for the Lumos icon system (plan §8.4.4).
//!
//! Wire-safety rules per plan §7: no `PathBuf`, no raw OS handles — every
//! icon type carries plain `String`/`Vec<u8>` payloads so the SDK keeps
//! compiling for `wasm32-wasip1`.

use serde::{Deserialize, Serialize};

/// Supported image formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    Png,
    Svg,
}

/// Built-in Lumos icon identifiers.
///
/// The host resolves these to rendered glyphs. Curated subset of Lucide
/// icons (plan §8.4.1). Serialized by stable kebab-case name, never by
/// discriminant (plan §8.4.1.2), and `#[non_exhaustive]` so newer SDK
/// versions can add icons without breaking plugins compiled against older
/// ones; the host renders a placeholder glyph for unknown variants.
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
/// The plugin only describes the icon; the host renders it (plan §8.4.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "type", content = "value")]
pub enum IconSource {
    /// A built-in icon from the curated Lumos set.
    Builtin(Icon),
    /// Plugin-bundled image, path relative to the plugin's install
    /// directory. Available for native process plugins only (not WASM).
    /// `String` (never `PathBuf`) per the WASM-readiness rule in plan §7.
    BundledFile(String),
    /// Inline image bytes. Works for both native and WASM plugins.
    Inline { data: Vec<u8>, format: ImageFormat },
}

impl IconSource {
    /// Build a `Builtin` source from a curated icon.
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

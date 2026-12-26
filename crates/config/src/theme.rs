//! Themes: small files that say how Lumos looks. They hold no code, so a
//! shared one can neither slow Lumos down nor break it.

use serde::{Deserialize, Deserializer, de::Error as _};
use std::fs;
use std::path::Path;
use toml::Table;

pub const DEFAULT_THEME: &str = "Glass";
/// Also shown to people who want to write a theme.
pub const GLASS: &str = include_str!("../themes/glass.toml");
const BUILT_IN: [&str; 3] = [
    GLASS,
    include_str!("../themes/slate.toml"),
    include_str!("../themes/ember.toml"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layout {
    SideView,
    BestMatch,
    Columns,
}

/// What shows how far something is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProgressSign {
    Circle,
    Outline,
    Rays,
    Number,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowCorners {
    Square,
    Small,
    Round,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accent {
    System,
    Fixed(Rgba),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub name: String,
    pub layout: Layout,
    pub progress: ProgressSign,
    pub window_corners: WindowCorners,
    pub radius: u8,
    pub row_height: u8,
    pub font_size: u8,
    pub selection_bar: bool,
    /// A picture behind everything, by the name of its file.
    #[serde(default)]
    pub glow: Option<String>,
    pub font: String,
    pub heading_font: String,
    pub code_font: String,
    pub dark: Palette,
    pub light: Palette,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Palette {
    pub accent: Accent,
    pub background: Rgba,
    pub layer: Rgba,
    pub raised: Rgba,
    pub line: Rgba,
    pub text: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub selection: Rgba,
    pub selection_edge: Vec<Rgba>,
    pub menu: Rgba,
    pub error: Rgba,
}

impl Theme {
    /// Anything `text` leaves out is taken from the default theme.
    pub fn parse(text: &str) -> Result<Self, String> {
        let reason = |e: toml::de::Error| e.message().to_string();
        let own: Table = toml::from_str(text).map_err(reason)?;
        if !own.contains_key("name") {
            return Err("it has no name".to_string());
        }
        let mut merged: Table = toml::from_str(GLASS).map_err(reason)?;
        merge(&mut merged, own);
        let theme: Self = merged.try_into().map_err(reason)?;
        if !(20..=48).contains(&theme.row_height) || theme.radius > 16 {
            return Err("row_height must be 20 to 48 and radius at most 16".to_string());
        }
        Ok(theme)
    }

    /// The theme with this name, reading `folder` only if it is not built in.
    pub fn named(name: &str, folder: &Path) -> Option<Self> {
        let is_wanted = |theme: &Self| theme.name == name;
        let mut built_in = BUILT_IN.iter().filter_map(|text| Self::parse(text).ok());
        let own = || Self::all(folder).0.into_iter().find(is_wanted);
        built_in.find(is_wanted).or_else(own)
    }

    /// The built-in themes, then those in `folder`. A file that cannot be used
    /// is described instead.
    pub fn all(folder: &Path) -> (Vec<Self>, Vec<String>) {
        let mut themes: Vec<Self> = BUILT_IN
            .iter()
            .filter_map(|text| Self::parse(text).ok())
            .collect();
        let mut problems = Vec::new();
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let mut files: Vec<_> = entries
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
            .collect();
        files.sort();
        for file in files {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let theme = fs::read_to_string(&file)
                .map_err(|e| e.to_string())
                .and_then(|text| Self::parse(&text));
            match theme {
                Ok(theme) if themes.iter().any(|other| other.name == theme.name) => {
                    problems.push(format!("{name}: there already is a theme {}", theme.name));
                }
                Ok(theme) => themes.push(theme),
                Err(e) => problems.push(format!("{name}: {e}")),
            }
        }
        (themes, problems)
    }
}

fn merge(base: &mut Table, changes: Table) {
    for (key, value) in changes {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(base)), toml::Value::Table(changes)) => merge(base, changes),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

impl Rgba {
    fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        let value = match digits.len() {
            6 => value << 8 | 0xFF,
            8 => value,
            _ => return None,
        };
        let [red, green, blue, alpha] = value.to_be_bytes();
        Some(Self {
            red,
            green,
            blue,
            alpha,
        })
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom(format!("{text} is not a colour")))
    }
}

impl<'de> Deserialize<'de> for Accent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        if text == "system" {
            return Ok(Self::System);
        }
        Rgba::parse(&text)
            .map(Self::Fixed)
            .ok_or_else(|| D::Error::custom(format!("{text} is not a colour")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_themes_are_valid() {
        for text in BUILT_IN {
            Theme::parse(text).unwrap();
        }
        assert_eq!(Theme::parse(GLASS).unwrap().name, DEFAULT_THEME);
    }

    #[test]
    fn a_short_theme_keeps_everything_else() {
        let glass = Theme::parse(GLASS).unwrap();
        let theme = Theme::parse("name = 'Mine'\n[dark]\ntext = '#01020304'").unwrap();
        let text = Rgba {
            red: 1,
            green: 2,
            blue: 3,
            alpha: 4,
        };
        assert_eq!(theme.dark.text, text);
        assert_eq!(theme.dark.line, glass.dark.line);
        assert_eq!(theme.light, glass.light);
    }

    #[test]
    fn mistakes_are_explained() {
        for (text, reason) in [
            ("radius = 3", "no name"),
            ("name = 'a'\n[dark]\ntext = 'red'", "red is not a colour"),
            ("name = 'a'\nradios = 3", "radios"),
            ("name = 'a'\nlayout = 'grid'", "grid"),
            ("name = 'a'\nprogress = 'bar'", "bar"),
            ("name = 'a'\nrow_height = 5", "row_height"),
        ] {
            let error = Theme::parse(text).unwrap_err();
            assert!(error.contains(reason), "{error}");
        }
    }

    #[test]
    fn a_broken_file_does_not_hide_the_others() {
        let folder = std::env::temp_dir().join(format!("lumos-themes-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.toml"), "oops").unwrap();
        fs::write(folder.join("b.toml"), "name = 'Mine'").unwrap();
        fs::write(folder.join("c.toml"), "name = 'Glass'").unwrap();
        let (themes, problems) = Theme::all(&folder);
        fs::remove_dir_all(&folder).unwrap();
        let names: Vec<_> = themes.iter().map(|theme| theme.name.as_str()).collect();
        assert_eq!(names, ["Glass", "Slate", "Ember", "Mine"]);
        assert_eq!(problems.len(), 2, "{problems:?}");
    }
}

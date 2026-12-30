//! Themes: small files that say how Lumos looks. They hold no code, so a
//! shared one can neither slow Lumos down nor break it.

use crate::skin::Skin;
use serde::{Deserialize, Deserializer, de::Error as _};
use std::fs;
use std::path::Path;
use toml::Table;

const COLOR_NAMES: [&str; 12] = [
    "accent",
    "on-accent",
    "background",
    "layer",
    "raised",
    "line",
    "text",
    "text-secondary",
    "text-muted",
    "selection",
    "menu",
    "error",
];
pub const DEFAULT_THEME: &str = "Windows";
/// For people who want to write a theme.
pub const GUIDE: &str = include_str!("../themes/README.md");
const GLASS: &str = include_str!("../themes/glass.toml");
const BUILT_IN: [&str; 10] = [
    include_str!("../themes/windows.toml"),
    include_str!("../themes/fluent.toml"),
    GLASS,
    include_str!("../themes/beam.toml"),
    include_str!("../themes/ink.toml"),
    include_str!("../themes/islands.toml"),
    include_str!("../themes/terminal.toml"),
    include_str!("../themes/paper.toml"),
    include_str!("../themes/block.toml"),
    include_str!("../themes/classic.toml"),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Dark,
    Light,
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
    pub font: String,
    pub heading_font: String,
    pub code_font: String,
    /// Its file only has colours for this one.
    #[serde(skip)]
    pub only: Option<Mode>,
    /// Arranges the launcher in place of a layout.
    #[serde(default)]
    pub skin: Option<Skin>,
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
        let only = match (own.contains_key("dark"), own.contains_key("light")) {
            (true, false) => Some(Mode::Dark),
            (false, true) => Some(Mode::Light),
            _ => None,
        };
        let mut merged: Table = toml::from_str(GLASS).map_err(reason)?;
        merge(&mut merged, own);
        super::skin::complete(&mut merged);
        let theme = Self {
            only,
            ..merged.try_into().map_err(reason)?
        };
        if !(20..=48).contains(&theme.row_height) || theme.radius > 16 {
            return Err("row_height must be 20 to 48 and radius at most 16".to_string());
        }
        if let Some(problem) = theme.skin.as_ref().and_then(Skin::problem) {
            return Err(problem);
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

/// Name and percentage of a colour such as `menu 60%`.
fn opacity_of(text: &str) -> (&str, u16) {
    let parts = text.strip_suffix('%').and_then(|text| text.split_once(' '));
    let parts = parts.and_then(|(name, percent)| Some((name, percent.parse().ok()?)));
    parts.unwrap_or((text, 100))
}

/// Whether a skin can use this name or number.
pub(crate) fn is_color(text: &str) -> bool {
    let (name, opacity) = opacity_of(text);
    COLOR_NAMES.contains(&name) && opacity <= 100 || Rgba::parse(text).is_some()
}

impl Palette {
    /// The colour that a skin calls so.
    #[must_use]
    pub fn color(&self, name: &str, accent: Rgba, on_accent: Rgba) -> Option<Rgba> {
        let (name, opacity) = opacity_of(name);
        let color = match name {
            "accent" => accent,
            "on-accent" => on_accent,
            "background" => self.background,
            "layer" => self.layer,
            "raised" => self.raised,
            "line" => self.line,
            "text" => self.text,
            "text-secondary" => self.text_secondary,
            "text-muted" => self.text_muted,
            "selection" => self.selection,
            "menu" => self.menu,
            "error" => self.error,
            number => return Rgba::parse(number),
        };
        let alpha = u16::from(color.alpha) * opacity / 100;
        Some(Rgba {
            alpha: alpha.min(255) as u8,
            ..color
        })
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
        assert_eq!(Theme::parse(BUILT_IN[0]).unwrap().name, DEFAULT_THEME);
    }

    #[test]
    fn examples_in_the_guide_work() {
        let examples = GUIDE.split("```toml").skip(1);
        let themes: Vec<Theme> = examples
            .map(|rest| Theme::parse(rest.split("```").next().unwrap()).unwrap())
            .collect();
        assert_eq!(themes.len(), 2);
        assert!(themes[0].skin.is_none());
        assert!(themes[1].skin.is_some());
    }

    #[test]
    fn places_need_a_width() {
        let theme = |more: &str| {
            Theme::parse(&format!(
                "name = 'Mine'\n[skin]\nwidth = 400\nheight = 300\n\
                 [skin.results]\nrow_height = 30\nplaces = [{{ x = 1, y = 2 }}]\n{more}"
            ))
        };
        assert!(theme("").unwrap_err().contains("row_width"));
        assert!(theme("row_width = 50").is_ok());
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
    fn a_theme_with_one_set_of_colors_always_uses_it() {
        let only = |more: &str| {
            Theme::parse(&format!("name = 'Mine'\n{more}"))
                .unwrap()
                .only
        };
        assert_eq!(only("[dark]\ntext = '#ffffff'"), Some(Mode::Dark));
        assert_eq!(only("[light]\ntext = '#000000'"), Some(Mode::Light));
        assert_eq!(
            only("[dark]\ntext = '#ffffff'\n[light]\ntext = '#000000'"),
            None
        );
        assert_eq!(only(""), None);
    }

    #[test]
    fn colors_of_a_skin_can_be_see_through() {
        let palette = Theme::parse(GLASS).unwrap().dark;
        let color = |name| palette.color(name, palette.text, palette.text);
        assert_eq!(color("menu").unwrap().alpha, palette.menu.alpha);
        let half = color("menu 50%").unwrap();
        assert_eq!(
            (half.red, half.alpha),
            (palette.menu.red, palette.menu.alpha / 2)
        );
        assert!(is_color("menu 50%") && is_color("#102030"));
        assert!(!is_color("menu 101%") && !is_color("menus 50%") && !is_color("menu x%"));
    }

    #[test]
    fn a_selected_part_keeps_what_it_does_not_change() {
        let theme = Theme::parse(
            "name = 'a'\n[skin]\nwidth = 400\nheight = 300\n[skin.results]\nrow_height = 30\n\
             parts = [{ show = 'title', x = 7, size = 12, selected = { size = 20 } }]",
        );
        let skin = theme.unwrap().skin.unwrap();
        let part = &skin.results.parts[0];
        let selected = part.selected.as_ref().unwrap();
        let of = |part: &crate::skin::Part| (part.show, part.x.to_string(), part.size.to_string());
        assert_eq!(of(part).2, "12");
        assert_eq!(of(selected), (part.show, "7".to_string(), "20".to_string()));
    }

    #[test]
    fn calculations_in_place_of_a_result_need_a_height() {
        let theme = |parts, calculation| {
            Theme::parse(&format!(
                "name = 'a'\n[skin]\nwidth = 400\nheight = 300\nparts = [{parts}]\n\
                 [skin.results]\nrow_height = 30\n[skin.calculation]\n{calculation}"
            ))
        };
        let preview = "{ show = 'preview' }";
        assert!(theme("", "height = 80").is_ok());
        assert!(theme(preview, "").is_ok());
        for calculation in ["", "height = -100", "height = nan"] {
            let error = theme("", calculation).unwrap_err();
            assert!(error.contains("14 to 600"), "{error}");
        }
        let error = theme(preview, "parts = [{ color = 'red' }]").unwrap_err();
        assert_eq!(error, "red is not a colour");
    }

    #[test]
    fn a_scrollbar_is_checked_and_completed() {
        let theme = |scrollbar| {
            Theme::parse(&format!(
                "name = 'a'\n[skin]\nwidth = 400\nheight = 300\n[skin.results]\nrow_height = 30\n\
                 [skin.scrollbar]\n{scrollbar}"
            ))
        };
        let good = theme("width = 14\nthumb = { x = 9, width = 2, selected = { width = 6 } }");
        let thumb = good.unwrap().skin.unwrap().scrollbar.unwrap().thumb;
        let selected = thumb.selected.unwrap();
        assert_eq!((selected.x as i32, selected.width as i32), (9, 6));
        for (scrollbar, reason) in [
            ("width = 2", "4 to 40"),
            ("width = 14\nthumb = { background = 'red' }", "red"),
            (
                "width = 14\nthumb = { selected = { color = 'red' } }",
                "red",
            ),
            ("width = 14\ntrack = { color = 'red' }", "red"),
            ("width = 14\nbutton = { color = 'red' }", "red"),
        ] {
            let error = theme(scrollbar).unwrap_err();
            assert!(error.contains(reason), "{error}");
        }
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
            (
                "name = 'a'\n[skin]\nwidth = 400\nheight = 300\n[skin.results]\nrow_height = 30\n\
                 section = { color = 'red' }",
                "red is not a colour",
            ),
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
        assert_eq!(names[0], DEFAULT_THEME);
        assert_eq!(names.len(), BUILT_IN.len() + 1);
        assert_eq!(names.last(), Some(&"Mine"));
        assert_eq!(problems.len(), 2, "{problems:?}");
    }
}

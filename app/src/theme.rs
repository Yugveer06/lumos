//! Applies the chosen theme, and follows Windows where the theme does.

use crate::palette;
use crate::skin;
use crate::{LauncherWindow, LayoutKind, LumosTheme, ProgressSign, SettingsWindow};
use api::SettingsApi;
use platform::{Corners, PlatformServices, SystemAccent};
use raw_window_handle::HasWindowHandle;
use runtime::skin::Skin;
use runtime::theme::{
    self as themes, Accent, DEFAULT_THEME, GUIDE, Layout, Mode, Palette, Rgba, Theme, WindowCorners,
};
use serde_json::{Value, json};
use slint::{Color, ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

const SECTION: &str = "appearance";
const THEME: &str = "theme";
const MODE: &str = "mode";
const CHECK_EVERY: Duration = Duration::from_millis(400);
const MOTION: &str = "animations";
const PROGRESS: &str = "progress";
const QUICK_MS: i64 = 90;
const CALM_MS: i64 = 140;

/// Stored value and name; the first follows Windows.
pub const MODES: [(&str, &str); 3] = [
    ("system", "Match Windows"),
    ("light", "Light"),
    ("dark", "Dark"),
];

/// Like [`MODES`], for animations.
pub const MOTIONS: [(&str, &str); 3] = [("system", "Match Windows"), ("on", "On"), ("off", "Off")];

/// Like [`MODES`], for how far something is; the first follows the theme.
pub const PROGRESS_SIGNS: [(&str, &str); 5] = [
    ("theme", "Match Theme"),
    ("circle", "Circle"),
    ("outline", "Outline"),
    ("rays", "Rays"),
    ("number", "Number"),
];

/// Everything that decides how the windows look right now.
#[derive(Clone, PartialEq)]
pub struct Look {
    pub theme: Theme,
    progress: ProgressSign,
    pub is_dark: bool,
    pub has_motion: bool,
    pub has_transparency: bool,
    system_accent: Option<SystemAccent>,
}

thread_local! {
    static APPLIED: RefCell<Option<Look>> = const { RefCell::new(None) };
}

/// Where people put their own themes.
pub fn folder() -> PathBuf {
    runtime::data_folder().join("themes")
}

/// Creates the folder with an explanation, for someone about to look into it.
pub fn prepare_folder() -> std::io::Result<PathBuf> {
    let folder = folder();
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("README.md"), GUIDE)?;
    Ok(folder)
}

pub fn look(settings: &dyn SettingsApi, platform: &dyn PlatformServices) -> Look {
    let text = |key| {
        let value = settings.value(SECTION, key);
        value.and_then(|value| value.as_str().map(String::from))
    };
    let chosen = text(THEME).unwrap_or_else(|| DEFAULT_THEME.to_string());
    let theme = Theme::named(&chosen, &folder())
        .or_else(|| Theme::named(DEFAULT_THEME, &folder()))
        .expect("the default theme is built in");
    let system = platform.appearance();
    Look {
        progress: match text(PROGRESS).as_deref() {
            Some("circle") => ProgressSign::Circle,
            Some("outline") => ProgressSign::Outline,
            Some("rays") => ProgressSign::Rays,
            Some("number") => ProgressSign::Number,
            _ => match theme.progress {
                themes::ProgressSign::Circle => ProgressSign::Circle,
                themes::ProgressSign::Outline => ProgressSign::Outline,
                themes::ProgressSign::Rays => ProgressSign::Rays,
                themes::ProgressSign::Number => ProgressSign::Number,
            },
        },
        is_dark: match (theme.only, text(MODE).as_deref()) {
            (Some(only), _) => only == Mode::Dark,
            (None, Some("light")) => false,
            (None, Some("dark")) => true,
            _ => system.is_dark,
        },
        has_motion: match text(MOTION).as_deref() {
            Some("on") => true,
            Some("off") => false,
            _ => system.has_motion,
        },
        has_transparency: system.has_transparency,
        system_accent: system.accent,
        theme,
    }
}

/// Says so if the chosen theme is not among `themes`.
pub fn missing(settings: &dyn SettingsApi, themes: &[Theme]) -> Option<String> {
    let chosen = settings.value(SECTION, THEME)?;
    missing_among(chosen.as_str()?, themes)
}

fn missing_among(chosen: &str, themes: &[Theme]) -> Option<String> {
    let is_there = themes.iter().any(|theme| theme.name == chosen);
    (!is_there)
        .then(|| format!("There is no theme {chosen} any more. {DEFAULT_THEME} is used instead"))
}

pub fn choose_theme(settings: &dyn SettingsApi, name: &str) {
    let value = (name != DEFAULT_THEME).then(|| json!(name));
    settings.set_value(SECTION, THEME, value);
}

/// Position of the stored value among `choices`, whose first is the default.
pub fn choice(
    settings: &dyn SettingsApi,
    section: &str,
    key: &str,
    choices: &[(&str, &str)],
) -> usize {
    let stored = settings.value(section, key);
    let stored = stored.as_ref().and_then(Value::as_str);
    let position = choices.iter().position(|(id, _)| Some(*id) == stored);
    position.unwrap_or(0)
}

pub fn choose(
    settings: &dyn SettingsApi,
    section: &str,
    key: &str,
    choices: &[(&str, &str)],
    index: usize,
) {
    let value = choices.get(index).filter(|_| index > 0);
    settings.set_value(section, key, value.map(|(id, _)| json!(id)));
}

pub fn mode(settings: &dyn SettingsApi) -> usize {
    choice(settings, SECTION, MODE, &MODES)
}

pub fn choose_mode(settings: &dyn SettingsApi, index: usize) {
    choose(settings, SECTION, MODE, &MODES, index);
}

pub fn motion(settings: &dyn SettingsApi) -> usize {
    choice(settings, SECTION, MOTION, &MOTIONS)
}

pub fn choose_motion(settings: &dyn SettingsApi, index: usize) {
    choose(settings, SECTION, MOTION, &MOTIONS, index);
}

pub fn progress(settings: &dyn SettingsApi) -> usize {
    choice(settings, SECTION, PROGRESS, &PROGRESS_SIGNS)
}

pub fn choose_progress(settings: &dyn SettingsApi, index: usize) {
    choose(settings, SECTION, PROGRESS, &PROGRESS_SIGNS, index);
}

/// The window that the look was applied to has changed underneath.
pub fn forget_applied() {
    APPLIED.set(None);
}

/// Shows what was changed in the file of a theme, while the launcher is open.
pub fn follow_changes(palette: palette::Palette) -> slint::Timer {
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, CHECK_EVERY, move || {
        if palette.is_visible.load(Ordering::SeqCst) {
            follow(&palette);
        }
    });
    timer
}

/// Follows a theme that somebody is writing, as long as the launcher is open.
fn follow(palette: &palette::Palette) {
    thread_local! {
        static CHANGED: RefCell<Option<std::time::SystemTime>> = const { RefCell::new(None) };
    }
    let entries = std::fs::read_dir(folder()).into_iter().flatten().flatten();
    let times = entries.filter_map(|entry| entry.metadata().ok()?.modified().ok());
    let latest = times.max();
    if CHANGED.replace(latest) == latest {
        return;
    }
    let settings = crate::SETTINGS.with_borrow(Clone::clone);
    if let (Some(window), Some(settings)) = (palette.window.upgrade(), settings)
        && refresh(&window, settings.as_ref(), palette.platform.as_ref())
    {
        palette::update_in_place(&window, &palette.core, false);
    }
}

/// Brings the launcher up to date. Returns whether anything looks different.
pub fn refresh(
    window: &LauncherWindow,
    settings: &dyn SettingsApi,
    platform: &dyn PlatformServices,
) -> bool {
    let look = look(settings, platform);
    if APPLIED.with_borrow(|applied| applied.as_ref() == Some(&look)) {
        return false;
    }
    set_tokens(&window.global::<LumosTheme>(), &look);
    let window_handle = window.window().window_handle();
    let handle = window_handle.window_handle().ok();
    let (panes, motion) = skin::glass(&look);
    let has_glass = handle.is_some_and(|handle| {
        let made = platform.set_glass(handle.as_raw(), &panes, motion);
        if let Err(e) = &made {
            eprintln!("Failed to blur what is behind Lumos: {e}");
        }
        made.is_ok() && !panes.is_empty()
    });
    skin::apply(&window.global(), &look, &folder(), has_glass);
    if let Some(handle) = handle {
        platform.style_window(handle.as_raw(), look.corners(), look.is_dark);
        let is_clear = look.skin().is_some_and(|skin| skin.is_clear);
        platform.set_window_clear(handle.as_raw(), is_clear);
        APPLIED.set(Some(look));
    }
    true
}

pub fn apply_to_settings(window: &SettingsWindow, look: &Look, platform: &dyn PlatformServices) {
    set_tokens(&window.global::<LumosTheme>(), look);
    if let Ok(handle) = window.window().window_handle().window_handle() {
        platform.style_window(handle.as_raw(), Corners::Round, look.is_dark);
    }
}

impl Look {
    pub fn skin(&self) -> Option<&Skin> {
        self.theme.skin.as_ref()
    }

    /// The colour that a skin calls so.
    pub fn color(&self, name: &str) -> Option<Rgba> {
        let accent = self.accent_of(&self.theme);
        let palette = self.palette_of(&self.theme);
        palette.color(name, accent, on_accent(accent))
    }

    pub fn corners(&self) -> Corners {
        match self.theme.window_corners {
            WindowCorners::Square => Corners::Square,
            WindowCorners::Small => Corners::Small,
            WindowCorners::Round => Corners::Round,
        }
    }

    fn is_dark_in(&self, theme: &Theme) -> bool {
        theme.only.map_or(self.is_dark, |only| only == Mode::Dark)
    }

    /// The same with another theme.
    pub fn with(&self, theme: &Theme) -> Self {
        Self {
            is_dark: self.is_dark_in(theme),
            theme: theme.clone(),
            ..self.clone()
        }
    }

    pub fn palette_of<'a>(&self, theme: &'a Theme) -> &'a Palette {
        if self.is_dark_in(theme) {
            &theme.dark
        } else {
            &theme.light
        }
    }

    /// The colour a theme fills its main button with.
    pub fn accent_of(&self, theme: &Theme) -> Rgba {
        match self.palette_of(theme).accent {
            Accent::Fixed(color) => color,
            Accent::System => {
                let is_dark = self.is_dark_in(theme);
                let shade = self.system_accent.map(|accent| {
                    if is_dark {
                        accent.on_dark
                    } else {
                        accent.on_light
                    }
                });
                let [red, green, blue] = shade.unwrap_or([0x5B, 0x6B, 0xE8]);
                let accent = Rgba {
                    red,
                    green,
                    blue,
                    alpha: 0xFF,
                };
                // Even the darker shade can be too pale to stand out on white.
                if is_dark {
                    accent
                } else {
                    readable(accent, WHITE, false)
                }
            }
        }
    }
}

fn layout_kind(layout: Layout) -> LayoutKind {
    match layout {
        Layout::SideView => LayoutKind::SideView,
        Layout::BestMatch => LayoutKind::BestMatch,
        Layout::Columns => LayoutKind::Columns,
    }
}

pub fn set_tokens(tokens: &LumosTheme, look: &Look) {
    let theme = &look.theme;
    let palette = look.palette_of(theme);
    let accent = look.accent_of(theme);
    tokens.set_is_dark(look.is_dark);
    tokens.set_layout(layout_kind(theme.layout));
    tokens.set_progress(look.progress);
    tokens.set_background(color(palette.background));
    tokens.set_layer(color(palette.layer));
    tokens.set_raised(color(palette.raised));
    tokens.set_line(color(palette.line));
    tokens.set_text(color(palette.text));
    tokens.set_text_secondary(color(palette.text_secondary));
    tokens.set_text_muted(color(palette.text_muted));
    tokens.set_accent(color(readable(accent, palette.background, look.is_dark)));
    tokens.set_accent_fill(color(accent));
    tokens.set_on_accent(color(on_accent(accent)));
    tokens.set_selection(color(palette.selection));
    tokens.set_edge(edge(&palette.selection_edge));
    tokens.set_menu(color(palette.menu));
    tokens.set_error(color(palette.error));
    tokens.set_font(theme.font.as_str().into());
    tokens.set_heading_font(theme.heading_font.as_str().into());
    tokens.set_code_font(theme.code_font.as_str().into());
    let (quick, calm) = if look.has_motion {
        (QUICK_MS, CALM_MS)
    } else {
        (0, 0)
    };
    tokens.set_quick(quick);
    tokens.set_calm(calm);
    tokens.set_radius(f32::from(theme.radius));
    tokens.set_row_height(f32::from(theme.row_height));
    tokens.set_body(f32::from(theme.font_size));
    tokens.set_selection_bar(theme.selection_bar);
}

pub fn color(color: Rgba) -> Color {
    Color::from_argb_u8(color.alpha, color.red, color.green, color.blue)
}

const WHITE: Rgba = Rgba {
    red: 0xFF,
    green: 0xFF,
    blue: 0xFF,
    alpha: 0xFF,
};
const EDGE_STOPS: usize = 6;

/// As many colours as the gradient in the interface has stops.
pub fn edge(colors: &[Rgba]) -> ModelRc<Color> {
    let last = colors.len().saturating_sub(1);
    let stops: Vec<Color> = (0..EDGE_STOPS)
        .filter_map(|stop| colors.get((stop * last + (EDGE_STOPS - 1) / 2) / (EDGE_STOPS - 1)))
        .map(|stop| color(*stop))
        .collect();
    ModelRc::new(VecModel::from(stops))
}

fn mixed(color: Rgba, target: u8, share: f32) -> Rgba {
    let mix = |channel: u8| {
        let channel = f32::from(channel);
        (channel + (f32::from(target) - channel) * share).round() as u8
    };
    Rgba {
        red: mix(color.red),
        green: mix(color.green),
        blue: mix(color.blue),
        alpha: color.alpha,
    }
}

/// Contrast ratio as WCAG defines it, ignoring transparency.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let luminance = |color: Rgba| {
        let linear = |channel: u8| {
            let channel = f32::from(channel) / 255.0;
            if channel <= 0.040_45 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.red) + 0.7152 * linear(color.green) + 0.0722 * linear(color.blue)
    };
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    if a > b { a / b } else { b / a }
}

/// `color`, moved towards white or black until it can be read on `background`.
fn readable(color: Rgba, background: Rgba, is_dark: bool) -> Rgba {
    let target = if is_dark { 0xFF } else { 0 };
    let steps = (0..=10u8).map(|step| mixed(color, target, f32::from(step) / 10.0));
    let mut readable = steps.filter(|color| contrast(*color, background) >= 4.5);
    readable.next().unwrap_or(color)
}

/// White as long as it can be read, which suits most colours better.
fn on_accent(accent: Rgba) -> Rgba {
    if contrast(accent, WHITE) >= 4.0 {
        WHITE
    } else {
        mixed(accent, 0, 0.85)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(value: u32) -> Rgba {
        let [_, red, green, blue] = value.to_be_bytes();
        Rgba {
            red,
            green,
            blue,
            alpha: 0xFF,
        }
    }

    #[test]
    fn a_theme_that_is_gone_is_named() {
        let (themes, _) = Theme::all(std::path::Path::new("no such folder"));
        let message = missing_among("Ember", &themes).unwrap();
        assert!(message.contains("Ember") && message.contains(DEFAULT_THEME));
        assert_eq!(missing_among("Glass", &themes), None);
    }

    #[test]
    fn the_accent_of_windows_suits_the_mode_of_the_theme() {
        let look = |is_dark| Look {
            theme: Theme::parse("name = 'Mine'").unwrap(),
            progress: ProgressSign::Circle,
            is_dark,
            has_motion: true,
            has_transparency: true,
            system_accent: Some(SystemAccent {
                on_dark: [0xF2, 0x88, 0x80],
                on_light: [0xC9, 0x1E, 0x23],
            }),
        };
        let both = Theme::parse("name = 'Mine'").unwrap();
        let only_dark = Theme::parse("name = 'Mine'\n[dark]\naccent = 'system'").unwrap();
        assert_eq!(look(true).accent_of(&both), rgb(0x00F2_8880));
        assert_eq!(look(false).accent_of(&both), rgb(0x00C9_1E23));
        assert_eq!(look(false).accent_of(&only_dark), rgb(0x00F2_8880));
    }

    #[test]
    fn any_accent_stays_readable() {
        let (dark, light) = (rgb(0x001B_1C22), rgb(0x00F6_F7FB));
        for accent in [
            0x0075_86FF,
            0x0000_0040,
            0x00FF_FF00,
            0x0000_78D4,
            0x0080_8080,
        ] {
            let accent = rgb(accent);
            assert!(contrast(readable(accent, dark, true), dark) >= 4.5);
            assert!(contrast(readable(accent, light, false), light) >= 4.5);
            assert!(contrast(on_accent(accent), accent) >= 3.9, "{accent:?}");
        }
        assert_eq!(readable(rgb(0x0075_86FF), dark, true), rgb(0x0075_86FF));
    }
}

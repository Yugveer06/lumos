//! The coloured icons, drawn by `scripts/draw-icons.py`.

use crate::{Drawing, Icons};
use slint::Image;
use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::fmt::Write;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_bytes!(concat!("../assets/icons/", $name, ".svg")).as_slice())),*]
    };
}

const ICONS: &[(&str, &[u8])] = &icons![
    "app",
    "archive",
    "arrow-down",
    "arrow-left",
    "arrow-right",
    "arrow-up",
    "audio",
    "bell",
    "calculator",
    "camera",
    "check",
    "clipboard",
    "clock",
    "code",
    "color",
    "command",
    "download",
    "emoji",
    "eye",
    "file",
    "file-search",
    "folder",
    "github",
    "globe",
    "heart",
    "home",
    "image",
    "keyboard",
    "link",
    "lock",
    "lumos",
    "mail",
    "map-pin",
    "microphone",
    "minus",
    "monitor",
    "moon",
    "package",
    "pause",
    "pdf",
    "pencil",
    "play",
    "plus",
    "power",
    "puzzle",
    "restart",
    "search",
    "settings",
    "shield",
    "sheet",
    "skip-back",
    "skip-forward",
    "slides",
    "snippet",
    "sort",
    "star",
    "terminal",
    "text-file",
    "trash",
    "upload",
    "video",
    "volume",
    "volume-off",
    "web",
    "wifi",
    "window",
    "x",
    "zap"
];
const FALLBACK: &str = "file";

thread_local! {
    static LOADED: RefCell<HashMap<&'static str, Image>> = RefCell::default();
}

/// Every window has its own copy of the global that asks for icons.
pub fn provide(icons: &Icons<'_>) {
    icons.on_picture(|name| picture(&name));
    icons.on_symbol(|name| symbol(&name));
}

pub fn provide_drawing(drawing: &Drawing<'_>) {
    drawing.on_trace(|is_round, from, to| trace(is_round, from, to).into());
}

/// Path commands along a circle or a rounded square of the size 100.
fn trace(is_round: bool, from: f32, to: f32) -> String {
    const STEPS: f32 = 48.0;
    // Leaves room for half the line.
    const RADIUS: f32 = 44.0;
    const CORNER: f32 = 30.0;
    let count = ((to - from) * STEPS).ceil().max(1.0);
    let mut commands = String::new();
    let mut step = 0.0;
    while step <= count {
        let part = from + (to - from) * step / count;
        let (x, y) = if is_round {
            let angle = part * TAU;
            (RADIUS * angle.sin(), -RADIUS * angle.cos())
        } else {
            on_square(part, RADIUS, CORNER)
        };
        let command = if step == 0.0 { 'M' } else { 'L' };
        let _ = write!(commands, "{command} {:.2} {:.2} ", 50.0 + x, 50.0 + y);
        step += 1.0;
    }
    commands
}

/// The point after this part of the way around a rounded square with its
/// middle at 0, clockwise from the middle of its top.
fn on_square(part: f32, half: f32, corner: f32) -> (f32, f32) {
    let straight = half - corner;
    let arc = corner * FRAC_PI_2;
    let side = 2.0 * straight + arc;
    let sides = part.rem_euclid(1.0) * 4.0;
    let along = sides.fract() * side;
    let (x, y) = if along < straight {
        (along, -half)
    } else if along < straight + arc {
        let angle = (along - straight) / corner;
        (
            straight + corner * angle.sin(),
            -straight - corner * angle.cos(),
        )
    } else {
        (half, along - arc - 2.0 * straight)
    };
    match sides as u8 {
        0 => (x, y),
        1 => (-y, x),
        2 => (-x, -y),
        _ => (y, -x),
    }
}

/// Only what is drawn on the tile of an icon.
fn symbol(name: &str) -> Image {
    thread_local! {
        static SYMBOLS: RefCell<HashMap<String, Image>> = RefCell::default();
    }
    let draw = || {
        let (_, drawing) = ICONS.iter().find(|(known, _)| *known == name)?;
        let drawing = std::str::from_utf8(drawing).ok()?;
        let start = drawing.find("<g transform")?;
        let end = drawing.rfind("</g>")? + "</g>".len();
        let symbol = &drawing[start..end];
        let symbol = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"14 14 36 36\">{symbol}</svg>"
        );
        Image::load_from_svg_data(symbol.as_bytes()).ok()
    };
    SYMBOLS.with_borrow_mut(|symbols| {
        let image = symbols.entry(name.to_string());
        image.or_insert_with(|| draw().unwrap_or_default()).clone()
    })
}

fn picture(name: &str) -> Image {
    let find = |name: &str| ICONS.iter().find(|(known, _)| *known == name);
    let Some((name, drawing)) = find(name).or_else(|| find(FALLBACK)) else {
        return Image::default();
    };
    LOADED.with_borrow_mut(|loaded| {
        let image = loaded
            .entry(name)
            .or_insert_with(|| Image::load_from_svg_data(drawing).unwrap_or_default());
        image.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outlines_go_around_clockwise() {
        for (part, x, y) in [
            (0.0, 0.0, -44.0),
            (0.25, 44.0, 0.0),
            (0.5, 0.0, 44.0),
            (0.75, -44.0, 0.0),
            (1.0, 0.0, -44.0),
        ] {
            let found = on_square(part, 44.0, 30.0);
            assert!((found.0 - x).abs() < 0.01, "{part}: {found:?}");
            assert!((found.1 - y).abs() < 0.01, "{part}: {found:?}");
        }
        let points = (0..=400_u16).map(|step| on_square(f32::from(step) / 400.0, 44.0, 30.0));
        let points: Vec<_> = points.collect();
        for pair in points.windows(2) {
            let step = (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1);
            assert!((0.5..0.9).contains(&step), "{pair:?}");
        }
    }

    #[test]
    fn every_icon_can_be_drawn() {
        for (name, drawing) in ICONS {
            let image = Image::load_from_svg_data(drawing).unwrap();
            assert_eq!(image.size().width, 64, "{name}");
            assert!(symbol(name).size().width > 0, "{name}");
            let source = api::Icon::from_kebab_case(name);
            assert!(
                source.is_some() || *name == "lumos",
                "plugins cannot ask for {name}"
            );
        }
        for icon in api::Icon::ALL {
            let name = icon.serialized_name();
            assert!(ICONS.iter().any(|(known, _)| *known == name), "{name}");
        }
    }
}

//! The coloured icons, drawn by `scripts/draw-icons.py`.

use crate::Icons;
use slint::Image;
use std::cell::RefCell;
use std::collections::HashMap;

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
    "minus",
    "monitor",
    "package",
    "pause",
    "pdf",
    "play",
    "plus",
    "puzzle",
    "search",
    "settings",
    "sheet",
    "slides",
    "snippet",
    "sort",
    "star",
    "terminal",
    "text-file",
    "trash",
    "upload",
    "video",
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
    fn every_icon_can_be_drawn() {
        for (name, drawing) in ICONS {
            let image = Image::load_from_svg_data(drawing).unwrap();
            assert_eq!(image.size().width, 64, "{name}");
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

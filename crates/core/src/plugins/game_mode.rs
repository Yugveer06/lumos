//! `lumos.game-mode` built-in plugin: knows when Lumos should keep out of the way.

use crate::PluginSettings;
use crate::plugins::builtin_manifest;
use api::{CommandProvider, PluginManifest};
use std::path::Path;

pub const ID: &str = "lumos.game-mode";

/// Folders that shops put games into. Other programs are there as well.
const GAME_FOLDERS: [&str; 7] = [
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\xboxgames\\",
    "\\riot games\\",
    "\\gog galaxy\\games\\",
    "\\ubisoft game launcher\\games\\",
    "\\ea games\\",
];

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("game_mode/plugin.toml"))
}

pub struct GameModePlugin;

impl CommandProvider for GameModePlugin {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Game Mode"
    }
}

/// The program that the user is in.
#[derive(Debug, Clone, Copy)]
pub struct Foreground<'a> {
    pub program: &'a Path,
    /// Its window covers a whole screen.
    pub covers_screen: bool,
    /// It draws to the screen without Windows in between, as only games do.
    pub owns_screen: bool,
    /// Windows itself has seen it as a game.
    pub is_known_game: bool,
}

/// Whether Lumos should use no shortcuts now.
#[must_use]
pub fn applies(settings: &PluginSettings, foreground: Foreground) -> bool {
    if !settings.is_enabled() {
        return false;
    }
    let path = foreground.program.to_string_lossy().to_lowercase();
    let file = path.rsplit('\\').next().unwrap_or_default();
    let is_listed = |key| {
        let mut names = settings.list(key).into_iter();
        names.any(|name| {
            let name = name.trim().to_lowercase();
            name == file || name == file.trim_end_matches(".exe") || name == path
        })
    };
    if is_listed("not_games") {
        return false;
    }
    let is_from_shop = || GAME_FOLDERS.iter().any(|folder| path.contains(folder));
    is_listed("games")
        || foreground.is_known_game
        || foreground.owns_screen
        || (foreground.covers_screen && is_from_shop())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::MemorySettings;
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn recognizes_games_and_leaves_other_programs_alone() {
        let settings = PluginSettings::new(Arc::new(MemorySettings::default()), &manifest());
        let window = |program: &'static str| Foreground {
            program: Path::new(program),
            covers_screen: false,
            owns_screen: false,
            is_known_game: false,
        };
        let full = |program| Foreground {
            covers_screen: true,
            ..window(program)
        };
        let puck = "F:\\SteamLibrary\\steamapps\\common\\Puck\\Puck.exe";
        let blender = "C:\\Steam\\steamapps\\common\\Blender\\blender.exe";
        let browser = "C:\\Program Files\\Browser\\browser.exe";
        assert!(applies(&settings, full(puck)));
        assert!(!applies(&settings, window(puck)));
        assert!(!applies(&settings, full(browser)));
        let known = Foreground {
            is_known_game: true,
            ..window(browser)
        };
        let owning = Foreground {
            owns_screen: true,
            ..window(browser)
        };
        assert!(applies(&settings, known) && applies(&settings, owning));

        assert!(applies(&settings, full(blender)));
        settings.set("not_games", json!(["Blender"]));
        assert!(!applies(&settings, full(blender)));
        assert!(applies(&settings, full(puck)));
        settings.set("games", json!(["browser.exe"]));
        assert!(applies(&settings, window(browser)));

        settings.set_enabled(false);
        assert!(!applies(&settings, known));
    }
}

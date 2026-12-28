//! `lumos.windows-settings` built-in plugin: finds settings of Windows.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::plugins::builtin_manifest;
use api::{
    ApiError, Command, CommandProvider, PluginManifest, Source, WINDOWS_SETTING_ID, WindowsSetting,
    WindowsSettingsApi,
};

pub const ID: &str = "lumos.windows-settings";

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("windows_settings/plugin.toml"))
}

pub struct WindowsSettingsPlugin {
    runtime: Rc<dyn WindowsSettingsApi>,
    searched: RefCell<Option<Searched>>,
}

/// One list of settings, and what it takes to search it.
struct Searched {
    settings: Arc<[WindowsSetting]>,
    /// In the order of their names.
    texts: Vec<Text>,
}

struct Text {
    /// Of the setting in the list.
    position: usize,
    names: Vec<String>,
    words: Vec<String>,
}

/// How a setting matches; the best comes first.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    StartOfName,
    WordsOfName,
    SearchWord,
}

impl Text {
    fn matches(&self, text: &str) -> Option<Match> {
        if self.names.iter().any(|name| name.starts_with(text)) {
            return Some(Match::StartOfName);
        }
        let is_named = |typed: &str| {
            let mut words = self.names.iter().flat_map(|name| name.split(' '));
            words.any(|word| word.starts_with(typed))
        };
        if text.split(' ').all(is_named) {
            return Some(Match::WordsOfName);
        }
        let is_found = self.words.iter().any(|word| word.starts_with(text));
        is_found.then_some(Match::SearchWord)
    }
}

/// Its words in small letters. With a hyphen in it, once with the parts as
/// words and once as one, so that `Wi-Fi` is both `wi fi` and `wifi`.
fn spellings(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let words = |text: &str| {
        let words = text.split(|c: char| !c.is_alphanumeric());
        let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
        words.join(" ")
    };
    let mut spellings = vec![words(&text)];
    if text.contains('-') {
        spellings.push(words(&text.replace('-', "")));
    }
    spellings.retain(|spelling| !spelling.is_empty());
    spellings
}

impl Searched {
    fn new(settings: Arc<[WindowsSetting]>) -> Self {
        let mut texts: Vec<Text> = settings
            .iter()
            .enumerate()
            .map(|(position, setting)| Text {
                position,
                names: spellings(&setting.name),
                words: setting.words.split(';').flat_map(spellings).collect(),
            })
            .collect();
        texts.sort_by(|a, b| a.names.cmp(&b.names));
        Self { settings, texts }
    }

    /// All of them by name if there is no `text`.
    fn find(&self, text: &str, max_results: usize) -> Vec<&WindowsSetting> {
        let mut typed = spellings(text);
        if text.trim().is_empty() {
            typed.push(String::new());
        }
        let mut found: Vec<(Match, usize)> = self
            .texts
            .iter()
            .filter_map(|it| {
                let matches = typed.iter().filter_map(|text| it.matches(text));
                Some((matches.min()?, it.position))
            })
            .collect();
        found.sort_by(|(a, _), (b, _)| a.cmp(b));
        found
            .into_iter()
            .take(max_results)
            .map(|(_, position)| &self.settings[position])
            .collect()
    }
}

impl WindowsSettingsPlugin {
    #[must_use]
    pub fn new(runtime: Rc<dyn WindowsSettingsApi>) -> Self {
        Self {
            runtime,
            searched: RefCell::default(),
        }
    }
}

fn command(setting: &WindowsSetting) -> Command {
    Command {
        id: setting.id.clone(),
        title: setting.name.clone(),
        subtitle: setting.area.clone(),
        source: Source::WindowsSetting,
        kind: "Setting".to_string(),
        icon: Some("settings".to_string()),
        ..Command::default()
    }
}

impl CommandProvider for WindowsSettingsPlugin {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Windows Settings"
    }

    fn query(&self, text: &str, max_results: usize) -> Vec<Command> {
        let settings = self.runtime.windows_settings();
        if settings.is_empty() {
            return Vec::new();
        }
        let mut searched = self.searched.borrow_mut();
        if searched
            .as_ref()
            .is_some_and(|searched| !Arc::ptr_eq(&searched.settings, &settings))
        {
            *searched = None;
        }
        let searched = searched.get_or_insert_with(|| Searched::new(settings));
        let found = searched.find(text, max_results).into_iter();
        found.map(command).collect()
    }

    fn execute(&self, command_id: &str) -> Result<(), ApiError> {
        let settings = self.runtime.windows_settings();
        let not_found = || ApiError::ItemNotFound(command_id.to_string());
        match settings.iter().find(|setting| setting.id == command_id) {
            Some(setting) => self.runtime.open_windows_setting(&setting.target),
            // It would be forgotten as gone if it was only not read yet.
            None if settings.is_empty() && command_id.starts_with(WINDOWS_SETTING_ID) => Err(
                ApiError::Plugin("Windows settings are still being read".to_string()),
            ),
            None => Err(not_found()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemorySettings, MockWindowsSettings, results};
    use crate::tests::services;
    use crate::{CoreError, HostServices, LauncherCore, MAX_SETTINGS_AMONG_ALL, Scope};
    use api::{AppInfo, ApplicationsApi, FileInfo, FileSearchApi, SettingTarget, Uses};

    struct Apps;
    impl ApplicationsApi for Apps {
        fn list_apps(&self) -> Result<Vec<AppInfo>, ApiError> {
            Ok(vec![AppInfo {
                id: "app".to_string(),
                name: "Mouse Without Borders".to_string(),
                subtitle: String::new(),
                exec_path: String::new(),
                icon_path: None,
            }])
        }
        fn app(&self, _app_id: &str) -> Option<AppInfo> {
            None
        }
        fn search_apps(&self, query: &str, max: usize, _: &Uses) -> Result<Vec<AppInfo>, ApiError> {
            let mut apps = self.list_apps()?;
            apps.retain(|app| app.name.to_lowercase().contains(query));
            apps.truncate(max);
            Ok(apps)
        }
        fn launch_app(&self, app_id: &str) -> Result<(), ApiError> {
            Err(ApiError::ItemNotFound(app_id.to_string()))
        }
    }

    struct Files;
    impl FileSearchApi for Files {
        fn search_files(
            &self,
            query: &str,
            max: usize,
            _: &Uses,
        ) -> Result<Vec<FileInfo>, ApiError> {
            let names = ["animation.gif", "mouse.txt", "my sound.wav"];
            let names = names.into_iter().filter(|name| name.contains(query));
            Ok(names
                .take(max)
                .map(|name| FileInfo {
                    path: format!("C:\\{name}"),
                    name: name.to_string(),
                    size: 0,
                    modified_secs: 0,
                })
                .collect())
        }
        fn open_file(&self, path: &str) -> Result<(), ApiError> {
            Err(ApiError::ItemNotFound(path.to_string()))
        }
        fn indexed_file_count(&self) -> usize {
            0
        }
    }

    fn setting(name: &str, words: &str) -> WindowsSetting {
        WindowsSetting {
            id: format!("{WINDOWS_SETTING_ID}{name}"),
            name: name.to_string(),
            area: "Area".to_string(),
            words: words.to_string(),
            target: SettingTarget::Settings(name.to_string()),
        }
    }

    fn usual() -> Vec<WindowsSetting> {
        vec![
            setting("Turn off unnecessary animations", ""),
            setting("Bluetooth", "wireless;a nice mation;pairing"),
            setting("Transparency effects", "animation;blur"),
            setting("Animation effects", "motion;reanimate;animations"),
            setting("Sound", ""),
            setting("Mouse", ""),
        ]
    }

    fn core_of(
        settings: Vec<WindowsSetting>,
    ) -> (LauncherCore, Rc<MockWindowsSettings>, Arc<MemorySettings>) {
        let windows_settings = Rc::new(MockWindowsSettings::default());
        windows_settings.settings.replace(settings.into());
        let stored = Arc::new(MemorySettings::default());
        let core = LauncherCore::new(HostServices {
            applications: Rc::new(Apps),
            file_search: Rc::new(Files),
            windows_settings: windows_settings.clone(),
            settings: stored.clone(),
            ..services()
        });
        (core, windows_settings, stored)
    }

    fn titles(commands: &[Command]) -> Vec<&str> {
        commands.iter().map(|c| c.title.as_str()).collect()
    }

    #[test]
    fn names_stand_above_search_words_and_files() {
        let (core, ..) = core_of(usual());
        let found = results(&core, "animation", 50);
        let expected = [
            "Animation effects",
            "Turn off unnecessary animations",
            "Transparency effects",
            "animation.gif",
        ];
        assert_eq!(titles(&found), expected);
        assert_eq!(found[0].kind, "Setting");
        assert_eq!(found[0].subtitle, "Area");
        assert_eq!(found[0].icon.as_deref(), Some("settings"));
    }

    #[test]
    fn a_search_word_matches_only_from_its_beginning() {
        let (core, ..) = core_of(usual());
        let found = |text| core.query_in(Scope::Settings, text, 50);
        assert_eq!(titles(&found("Pair")), ["Bluetooth"]);
        assert_eq!(titles(&found("a nice m")), ["Bluetooth"]);
        assert!(found("airing").is_empty());
        assert!(found("nice").is_empty());
        // Letters scattered over the words.
        assert!(found("wls").is_empty());
    }

    #[test]
    fn a_name_matches_where_its_words_begin() {
        let (core, ..) = core_of(vec![
            setting("Restore your files with File History", ""),
            setting("Manage Wi-Fi", ""),
            setting("Wi-Fi settings", ""),
            setting("Mouse pointer speed", ""),
            setting("Double-click speed", ""),
        ]);
        let found = |text| core.query_in(Scope::Settings, text, 50);
        for text in ["wifi", "Wi-Fi", "wi fi"] {
            assert_eq!(titles(&found(text))[0], "Wi-Fi settings", "{text}");
            assert!(titles(&found(text)).contains(&"Manage Wi-Fi"), "{text}");
        }
        assert_eq!(found("wifi").len(), 2);
        assert_eq!(titles(&found("click sp")), ["Double-click speed"]);
        assert_eq!(titles(&found("mouse-pointer")), ["Mouse pointer speed"]);
        assert!(found("-").is_empty());
        assert!(found("&").is_empty());
        assert_eq!(titles(&found("mouse sp")), ["Mouse pointer speed"]);
        assert!(found("ointer").is_empty());
    }

    #[test]
    fn apps_and_commands_keep_their_places() {
        let (core, ..) = core_of(usual());
        let found = results(&core, "mouse", 50);
        assert_eq!(
            titles(&found),
            ["Mouse Without Borders", "Mouse", "mouse.txt"]
        );
        // Found by its other name, "Sound Off".
        let found = results(&core, "sound", 50);
        assert_eq!(
            titles(&found)[..3],
            ["Toggle Mute", "Sound", "my sound.wav"]
        );
    }

    #[test]
    fn only_a_few_stand_among_all_results() {
        let many = (10..30).map(|number| setting(&format!("animation {number}"), ""));
        let (core, ..) = core_of(many.collect());
        let found = results(&core, "animation", 50);
        assert_eq!(found.len(), MAX_SETTINGS_AMONG_ALL + 1);
        assert_eq!(found[MAX_SETTINGS_AMONG_ALL].title, "animation.gif");
        assert_eq!(core.query_in(Scope::Settings, "animation", 50).len(), 20);
        assert_eq!(results(&core, "animation", 3).len(), 3);
    }

    #[test]
    fn their_filter_lists_them_by_name() {
        let (core, ..) = core_of(usual());
        let found = core.query_in(Scope::Settings, "", 50);
        let expected = [
            "Animation effects",
            "Bluetooth",
            "Mouse",
            "Sound",
            "Transparency effects",
            "Turn off unnecessary animations",
        ];
        assert_eq!(titles(&found), expected);
        let all = core.query("", 50);
        assert!(!all.iter().any(|c| c.kind == "Setting"));
        for scope in [Scope::Apps, Scope::Files, Scope::Commands] {
            let found = core.query_in(scope, "animation", 50);
            assert!(!found.iter().any(|c| c.kind == "Setting"));
        }
    }

    #[test]
    fn a_list_that_arrives_later_is_searched() {
        let (core, runtime, _) = core_of(Vec::new());
        assert!(core.query_in(Scope::Settings, "", 50).is_empty());
        runtime.settings.replace(vec![setting("Old", "")].into());
        assert_eq!(titles(&core.query_in(Scope::Settings, "", 50)), ["Old"]);
        runtime.settings.replace(vec![setting("New", "")].into());
        assert_eq!(titles(&core.query_in(Scope::Settings, "", 50)), ["New"]);
    }

    #[test]
    fn turned_off_it_finds_nothing() {
        let (core, _, stored) = core_of(usual());
        core.settings_of(&manifest()).set_enabled(false);
        assert!(!stored.is_empty());
        assert_eq!(titles(&results(&core, "animation", 50)), ["animation.gif"]);
        assert!(core.query_in(Scope::Settings, "", 50).is_empty());
    }

    #[test]
    fn an_opened_one_is_recent() {
        let (core, runtime, _) = core_of(usual());
        let id = results(&core, "animation", 50)[0].id.clone();
        core.run_item(&id).unwrap();
        let opened = SettingTarget::Settings("Animation effects".to_string());
        assert_eq!(*runtime.opened.borrow(), [opened]);
        assert_eq!(core.query("", 50)[0].id, id);

        // Right after a start nothing was read yet.
        runtime.settings.replace(Vec::new().into());
        assert!(core.run_item(&id).is_err());
        assert_eq!(core.query("", 50)[0].id, id);
        let other = core.execute_item("win32:gone");
        assert!(
            matches!(other, Err(CoreError::ItemNotFound(_))),
            "{other:?}"
        );

        runtime.settings.replace(vec![setting("Sound", "")].into());
        assert!(core.run_item(&id).is_err());
        assert_ne!(core.query("", 50)[0].id, id);
    }
}

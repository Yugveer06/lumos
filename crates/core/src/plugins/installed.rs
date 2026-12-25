//! `lumos.plugins` built-in plugin, and finding the plugins that others wrote.

use crate::plugins::user_items::{field, rejected};
use crate::plugins::{builtin_manifest, plugin_manifest_from_toml};
use crate::settings::PluginSettings;
use api::{
    AfterAction, ApiError, BrowserApi, CommandMode, CommandProvider, Form, FormError, MetadataItem,
    PluginManifest, PluginSource, SettingsApi,
};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const TEMPLATE_MANIFEST: &str = include_str!("installed/template.toml");
const TEMPLATE_SCRIPT: &str = include_str!("installed/template.luau");

const ID: &str = "lumos.plugins";
const MANIFEST_FILE: &str = "plugin.toml";

#[must_use]
pub fn manifest() -> PluginManifest {
    builtin_manifest(include_str!("installed/plugin.toml"))
}

/// A folder that should hold a plugin, and what became of it.
pub struct Installed {
    pub folder: PathBuf,
    pub manifest: Result<PluginManifest, String>,
}

/// Says what is wrong with the permissions a plugin asks for.
pub type CheckPermissions = fn(&[String]) -> Result<(), String>;

/// Every folder with a `plugin.toml`, by name.
#[must_use]
pub fn scan(folder: &Path, check: CheckPermissions) -> Vec<Installed> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut folders: Vec<PathBuf> = entries
        .map(|entry| entry.path())
        .filter(|path| path.join(MANIFEST_FILE).is_file())
        .collect();
    folders.sort();
    let mut ids: Vec<String> = Vec::new();
    folders
        .into_iter()
        .map(|folder| {
            let manifest = read(&folder).and_then(|manifest| {
                if ids.contains(&manifest.id) {
                    return Err(format!("another plugin already is {}", manifest.id));
                }
                check(&manifest.capabilities)?;
                ids.push(manifest.id.clone());
                Ok(manifest)
            });
            Installed { folder, manifest }
        })
        .collect()
}

fn read(folder: &Path) -> Result<PluginManifest, String> {
    let text = fs::read_to_string(folder.join(MANIFEST_FILE)).map_err(|e| e.to_string())?;
    let mut manifest =
        plugin_manifest_from_toml(&text).map_err(|e| e.message().trim().to_string())?;
    let is_name = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    let is_valid = manifest
        .id
        .split_once('.')
        .is_some_and(|(author, name)| is_name(author) && is_name(name) && author != "lumos");
    if !is_valid {
        return Err(format!(
            "\"{}\" is no valid id; write author.name in small letters",
            manifest.id
        ));
    }
    if manifest.commands.is_empty() {
        return Err("it has no commands".to_string());
    }
    for (index, command) in manifest.commands.iter().enumerate() {
        if !is_name(&command.id) {
            return Err(format!(
                "\"{}\" is no valid command id; use small letters",
                command.id
            ));
        }
        if manifest.commands[..index]
            .iter()
            .any(|c| c.id == command.id)
        {
            return Err(format!("it has two commands \"{}\"", command.id));
        }
        if command
            .keyword
            .as_ref()
            .is_some_and(|keyword| keyword.is_empty() || keyword.contains(char::is_whitespace))
        {
            return Err(format!(
                "the keyword of \"{}\" must be one word",
                command.id
            ));
        }
        let is_supported = matches!(
            command.mode,
            CommandMode::ListView | CommandMode::GridView | CommandMode::NoView
        );
        if !is_supported {
            return Err(format!(
                "\"{}\" must be a ListView, GridView or NoView",
                command.id
            ));
        }
    }
    manifest.widget = None;
    manifest.source = PluginSource::Script {
        folder: folder.to_string_lossy().into_owned(),
    };
    Ok(manifest)
}

pub struct PluginsPlugin {
    folder: PathBuf,
    browser: Rc<dyn BrowserApi>,
    settings: Arc<dyn SettingsApi>,
    check: CheckPermissions,
}

impl PluginsPlugin {
    #[must_use]
    pub fn new(
        folder: PathBuf,
        browser: Rc<dyn BrowserApi>,
        settings: Arc<dyn SettingsApi>,
        check: CheckPermissions,
    ) -> Self {
        Self {
            folder,
            browser,
            settings,
            check,
        }
    }

    fn create(&self, name: &str) -> Result<(), FormError> {
        if name.is_empty() {
            return Err(rejected("name", "Enter a name"));
        }
        if name.contains(['"', '\\', '{', '}']) || name.contains(char::is_control) {
            return Err(rejected("name", "Use letters, numbers and spaces"));
        }
        let words: Vec<String> = name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        if words.is_empty() {
            return Err(rejected("name", "Use at least one letter from a to z"));
        }
        let keyword = words
            .iter()
            .max_by_key(|word| word.len())
            .unwrap_or(&words[0]);
        let short = words.join("-");
        let folder = self.folder.join(&short);
        if folder.exists() {
            return Err(rejected("name", "There already is a plugin with this name"));
        }
        let manifest = TEMPLATE_MANIFEST
            .replace("{id}", &format!("my.{short}"))
            .replace("{keyword}", keyword)
            .replace("{name}", name);
        fs::create_dir_all(&folder)
            .and_then(|()| fs::write(folder.join("main.luau"), TEMPLATE_SCRIPT))
            .and_then(|()| fs::write(folder.join(MANIFEST_FILE), manifest))
            .map_err(|e| rejected("name", &format!("Could not create it: {e}")))?;
        if let Ok(manifest) = read(&folder) {
            // Whoever makes a plugin need not be asked whether to trust it.
            PluginSettings::new(self.settings.clone(), &manifest).set_enabled(true);
        }
        Ok(())
    }
}

impl CommandProvider for PluginsPlugin {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Plugins"
    }

    fn run(&self, command_id: &str) -> Result<AfterAction, ApiError> {
        if command_id.strip_prefix(ID) != Some("/open-folder") {
            return Err(ApiError::ItemNotFound(command_id.to_string()));
        }
        fs::create_dir_all(&self.folder).map_err(|e| ApiError::Platform(e.to_string()))?;
        self.browser.open_url(&self.folder.to_string_lossy())?;
        Ok(AfterAction::Close)
    }

    fn form(&self, _command_id: &str, _item_id: Option<&str>) -> Option<Form> {
        Some(Form {
            title: "Create Plugin".to_string(),
            submit_title: "Create Plugin".to_string(),
            fields: vec![field(
                "name",
                "Name",
                "My Plugin",
                "Its files go into a new folder. \"Open Plugins Folder\" takes you there",
                String::new(),
            )],
        })
    }

    fn submit_form(
        &self,
        _command_id: &str,
        _item_id: Option<&str>,
        values: &HashMap<String, String>,
    ) -> Result<String, FormError> {
        let name = values.get("name").map_or("", |name| name.trim());
        self.create(name)?;
        Ok(name.to_string())
    }

    /// Folders that hold no working plugin, and why.
    fn statistics(&self) -> Vec<MetadataItem> {
        scan(&self.folder, self.check)
            .into_iter()
            .filter_map(|installed| {
                Some(MetadataItem {
                    label: installed.folder.file_name()?.to_string_lossy().into_owned(),
                    value: installed.manifest.err()?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemoryBrowser, MemorySettings};
    use std::sync::atomic::{AtomicU32, Ordering};

    fn check(names: &[String]) -> Result<(), String> {
        let wrong = names.iter().find(|name| name.starts_with("net:"));
        wrong.map_or(Ok(()), |name| Err(format!("unknown permission \"{name}\"")))
    }

    fn plugin(folder: &Folder, settings: Arc<MemorySettings>) -> PluginsPlugin {
        let browser = Rc::new(MemoryBrowser::default());
        PluginsPlugin::new(folder.0.clone(), browser, settings, check)
    }

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            static COUNT: AtomicU32 = AtomicU32::new(0);
            let number = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("lumos-plugins-{}-{number}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }
        fn add(&self, name: &str, manifest: &str) {
            fs::create_dir_all(self.0.join(name)).unwrap();
            fs::write(self.0.join(name).join(MANIFEST_FILE), manifest).unwrap();
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn manifest_of(id: &str, mode: &str) -> String {
        format!(
            "[plugin]\nid = \"{id}\"\nname = \"X\"\nauthor = \"a\"\nversion = \"1\"\n\
             [[commands]]\nid = \"go\"\ntitle = \"Go\"\nmode = \"{mode}\"\n"
        )
    }

    #[test]
    fn a_created_plugin_is_found_and_allowed() {
        let folder = Folder::new();
        let settings = Arc::new(MemorySettings::default());
        let plugin = plugin(&folder, settings.clone());
        plugin.create("Müller's Notes 2").unwrap();
        assert_eq!(
            plugin.create("müller s notes 2").unwrap_err().field_id,
            "name"
        );
        for name in ["", "\u{1F525}", "a\"b"] {
            assert!(plugin.create(name).is_err(), "{name}");
        }
        let found = scan(&folder.0, check);
        assert_eq!(found.len(), 1);
        let manifest = found[0].manifest.as_ref().unwrap();
        assert_eq!(manifest.id, "my.m-ller-s-notes-2");
        assert_eq!(manifest.commands[0].title, "Müller's Notes 2");
        assert!(PluginSettings::new(settings, manifest).is_enabled());
        assert!(plugin.statistics().is_empty());
    }

    #[test]
    fn broken_plugins_say_what_is_wrong() {
        let folder = Folder::new();
        folder.add("a", &manifest_of("me.fine", "ListView"));
        folder.add("b", &manifest_of("me.fine", "ListView"));
        folder.add("c", &manifest_of("lumos.calculator", "ListView"));
        folder.add("d", &manifest_of("me.form", "FormView"));
        folder.add("e", "not toml");
        let asks = "[capabilities]\nrequired = [\"net:a.example\"]\n";
        folder.add("f", &(manifest_of("me.mistyped", "ListView") + asks));
        fs::create_dir_all(folder.0.join("empty")).unwrap();
        let found = scan(&folder.0, check);
        let is_fine: Vec<bool> = found.iter().map(|f| f.manifest.is_ok()).collect();
        assert_eq!(is_fine, [true, false, false, false, false, false]);
        let problems = plugin(&folder, Arc::default()).statistics();
        assert_eq!(problems.len(), 5);
        assert_eq!(problems[4].value, "unknown permission \"net:a.example\"");
        assert_eq!(problems[0].value, "another plugin already is me.fine");
    }

    #[test]
    fn the_examples_are_valid() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins");
        let found = scan(&examples, check);
        assert!(found.len() >= 2);
        for installed in found {
            assert_eq!(installed.manifest.err(), None);
        }
    }
}

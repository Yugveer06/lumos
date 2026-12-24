//! User settings in a TOML file people can also edit by hand.

pub mod theme;

use api::SettingsApi;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

type Sections = BTreeMap<String, Map<String, Value>>;

/// One table per section: `general`, and one for each plugin id.
pub struct SettingsFile {
    path: PathBuf,
    sections: Mutex<Sections>,
}

impl SettingsFile {
    pub fn open_default() -> Self {
        let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
        Self::open(&base.join("Lumos").join("settings.toml"))
    }

    pub fn open(path: &Path) -> Self {
        let sections = match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|e| {
                // The next change would otherwise overwrite what the user wrote.
                let kept = path.with_extension("invalid.toml");
                let _ = fs::copy(path, &kept);
                eprintln!("Ignoring settings, kept as {}: {e}", kept.display());
                Sections::new()
            }),
            Err(_) => Sections::new(),
        };
        Self {
            path: path.to_path_buf(),
            sections: Mutex::new(sections),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Sections> {
        self.sections.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, sections: &Sections) -> io::Result<()> {
        let text = toml::to_string_pretty(sections).map_err(io::Error::other)?;
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder)?;
        }
        let partial = self.path.with_extension("tmp");
        fs::write(&partial, text)?;
        fs::rename(&partial, &self.path)
    }
}

impl SettingsApi for SettingsFile {
    fn value(&self, section: &str, key: &str) -> Option<Value> {
        self.lock().get(section)?.get(key).cloned()
    }

    fn set_value(&self, section: &str, key: &str, value: Option<Value>) {
        let mut sections = self.lock();
        let table = sections.entry(section.to_string()).or_default();
        match value {
            Some(value) => table.insert(key.to_string(), value),
            None => table.remove(key),
        };
        sections.retain(|_, table| !table.is_empty());
        if let Err(e) = self.write(&sections) {
            eprintln!("Failed to save settings: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_file(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("lumos-config-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder.join("settings.toml")
    }

    #[test]
    fn values_survive_reopening_and_removal_restores_the_default() {
        let path = temp_file("reopen");
        let settings = SettingsFile::open(&path);
        settings.set_value("general", "hotkey", Some(json!("Ctrl+Space")));
        settings.set_value(
            "lumos.file-search",
            "folders",
            Some(json!(["C:\\Docs", "D:\\"])),
        );
        settings.set_value("lumos.file-search", "aliases", Some(json!({"open": "f"})));
        settings.set_value("general", "gone", Some(json!(1)));
        settings.set_value("general", "gone", None);

        let reopened = SettingsFile::open(&path);
        assert_eq!(
            reopened.value("general", "hotkey"),
            Some(json!("Ctrl+Space"))
        );
        assert_eq!(
            reopened.value("lumos.file-search", "folders"),
            Some(json!(["C:\\Docs", "D:\\"]))
        );
        assert_eq!(
            reopened.value("lumos.file-search", "aliases"),
            Some(json!({"open": "f"}))
        );
        assert_eq!(reopened.value("general", "gone"), None);
        assert_eq!(reopened.value("other", "hotkey"), None);
    }

    #[test]
    fn an_unreadable_file_is_kept_aside() {
        let path = temp_file("invalid");
        fs::write(&path, "hotkey = = oops").unwrap();
        let settings = SettingsFile::open(&path);
        settings.set_value("general", "tray", Some(json!(false)));
        assert_eq!(
            fs::read_to_string(path.with_extension("invalid.toml")).unwrap(),
            "hotkey = = oops"
        );
        assert_eq!(
            SettingsFile::open(&path).value("general", "tray"),
            Some(json!(false))
        );
    }
}

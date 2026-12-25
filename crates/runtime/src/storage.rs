//! Small per-feature documents in the Lumos data folder.

use api::{ApiError, StorageApi};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

/// Where Lumos keeps everything it stores.
pub fn data_folder() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join("Lumos")
}

pub struct FileStorage {
    folder: PathBuf,
}

impl FileStorage {
    pub fn open_default() -> Self {
        Self {
            folder: data_folder().join("storage"),
        }
    }

    fn path(&self, key: &str) -> PathBuf {
        self.folder.join(key).with_extension("json")
    }
}

impl StorageApi for FileStorage {
    fn load(&self, key: &str) -> Option<String> {
        let path = self.path(key);
        fs::read_to_string(&path)
            .inspect_err(|e| {
                if e.kind() != ErrorKind::NotFound {
                    // The next save would otherwise replace what only the user can repair.
                    eprintln!("{key} is unreadable, keeping a copy: {e}");
                    let _ = fs::copy(&path, self.path(&format!("{key}-unreadable")));
                }
            })
            .ok()
    }

    fn save(&self, key: &str, text: &str) -> Result<(), ApiError> {
        // Written beside the target and renamed so a crash cannot truncate it.
        let path = self.path(key);
        let partial = path.with_extension("tmp");
        fs::create_dir_all(&self.folder)
            .and_then(|()| fs::write(&partial, text))
            .and_then(|()| fs::rename(&partial, &path))
            .map_err(|e| ApiError::Platform(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_replace_and_load_back() {
        let folder = std::env::temp_dir().join(format!("lumos-storage-{}", std::process::id()));
        let storage = FileStorage {
            folder: folder.clone(),
        };
        assert_eq!(storage.load("notes"), None);
        storage.save("notes", "first").unwrap();
        storage.save("notes", "second").unwrap();
        assert_eq!(storage.load("notes").as_deref(), Some("second"));

        let utf16 = b"\xFF\xFE[\0]\0";
        fs::write(folder.join("notes.json"), utf16).unwrap();
        assert_eq!(storage.load("notes"), None);
        storage.save("notes", "third").unwrap();
        let kept = fs::read(folder.join("notes-unreadable.json")).unwrap();
        assert_eq!(kept, utf16);
        fs::remove_dir_all(folder).unwrap();
    }
}

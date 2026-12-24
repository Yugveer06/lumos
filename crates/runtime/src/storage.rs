//! Small per-feature documents in the Lumos data folder.

use api::{ApiError, StorageApi};
use std::fs;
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
        fs::read_to_string(self.path(key)).ok()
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
        fs::remove_dir_all(folder).unwrap();
    }
}

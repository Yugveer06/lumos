//! Files that Windows encrypts for the user who is signed in.

use crate::data_folder;
use api::{ApiError, SecretFilesApi};
use platform::PlatformServices;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::sync::Arc;

const UNFINISHED: &str = "tmp";

pub struct SecretFiles {
    folder: PathBuf,
    platform: Arc<dyn PlatformServices>,
}

impl SecretFiles {
    pub fn open(name: &str, platform: Arc<dyn PlatformServices>) -> Self {
        Self {
            folder: data_folder().join(name),
            platform,
        }
    }
}

impl SecretFilesApi for SecretFiles {
    fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        entries
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect()
    }

    fn load(&self, name: &str) -> Option<Vec<u8>> {
        let encrypted = fs::read(self.folder.join(name)).ok()?;
        self.platform.unprotect(&encrypted)
    }

    fn save(&self, name: &str, bytes: &[u8]) -> Result<(), ApiError> {
        let failed = |e: io::Error| ApiError::Platform(e.to_string());
        let encrypted = self.platform.protect(bytes);
        let encrypted = encrypted
            .ok_or_else(|| ApiError::Platform("Windows could not encrypt it".to_string()))?;
        // Written beside the target and renamed so a crash cannot truncate it.
        let path = self.folder.join(name);
        let partial = self.folder.join(format!("{name}.{UNFINISHED}"));
        fs::create_dir_all(&self.folder)
            .and_then(|()| fs::write(&partial, encrypted))
            .and_then(|()| fs::rename(&partial, &path))
            .map_err(|e| {
                let _ = fs::remove_file(&partial);
                failed(e)
            })
    }

    fn remove(&self, name: &str) -> Result<(), ApiError> {
        match fs::remove_file(self.folder.join(name)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(ApiError::Platform(e.to_string())),
            _ => Ok(()),
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn nobody_can_read_what_is_in_the_files() {
        let folder = std::env::temp_dir().join(format!("lumos-secret-{}", std::process::id()));
        let files = SecretFiles {
            folder: folder.clone(),
            platform: Arc::from(platform::create_platform_services()),
        };
        assert!(files.names().is_empty());
        assert_eq!(files.load("1.entry"), None);
        files.remove("1.entry").unwrap();

        let secret = b"correct horse battery staple".repeat(1000);
        files.save("1.entry", &secret).unwrap();
        files.save("1.entry", &secret).unwrap();
        assert_eq!(files.names(), ["1.entry"]);
        assert_eq!(files.load("1.entry").as_deref(), Some(&secret[..]));
        let stored = fs::read(folder.join("1.entry")).unwrap();
        assert!(!stored.windows(5).any(|part| part == b"horse"));
        fs::write(folder.join("2.entry"), b"damaged").unwrap();
        assert_eq!(files.load("2.entry"), None);

        files.remove("1.entry").unwrap();
        assert_eq!(files.names(), ["2.entry"]);
        let _ = fs::remove_dir_all(folder);
    }
}

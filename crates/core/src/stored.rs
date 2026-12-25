//! Reading documents that hold the user's own data.

use api::StorageApi;
use serde::de::DeserializeOwned;

/// `None` if there is no document. An unreadable one is copied aside first:
/// the next save replaces it, and only the user can repair it.
pub fn load<T: DeserializeOwned>(storage: &dyn StorageApi, key: &str) -> Option<T> {
    let text = storage.load(key)?;
    serde_json::from_str(&text)
        .inspect_err(|e| {
            eprintln!("{key} is unreadable, keeping a copy: {e}");
            let _ = storage.save(&format!("{key}-unreadable"), &text);
        })
        .ok()
}

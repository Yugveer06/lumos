//! Persistent app-cache backed by `redb`.
//!
//! Stores `api::AppInfo` (wasm-safe DTOs) so the runtime can warm-start
//! without calling the platform. The cache also prunes stale keys on save.

use api::AppInfo;
use redb::{Database, ReadableTable, TableDefinition};
use std::fs;
use std::path::{Path, PathBuf};

const APP_CACHE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("app_cache_v3");

#[derive(Debug, thiserror::Error)]
pub enum IndexerError {
    #[error("redb database error: {0}")]
    Database(#[from] redb::DatabaseError),
    #[error("redb error: {0}")]
    Redb(Box<redb::Error>),
    #[error("redb transaction error: {0}")]
    Transaction(Box<redb::TransactionError>),
    #[error("redb commit error: {0}")]
    Commit(Box<redb::CommitError>),
    #[error("redb table error: {0}")]
    Table(Box<redb::TableError>),
    #[error("redb storage error: {0}")]
    Storage(Box<redb::StorageError>),
    #[error("MessagePack encode error: {0}")]
    Encode(#[from] rmp_serde::encode::Error),
    #[error("MessagePack decode error: {0}")]
    Decode(#[from] rmp_serde::decode::Error),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<redb::Error> for IndexerError {
    fn from(e: redb::Error) -> Self {
        Self::Redb(Box::new(e))
    }
}

impl From<redb::TransactionError> for IndexerError {
    fn from(e: redb::TransactionError) -> Self {
        Self::Transaction(Box::new(e))
    }
}

impl From<redb::CommitError> for IndexerError {
    fn from(e: redb::CommitError) -> Self {
        Self::Commit(Box::new(e))
    }
}

impl From<redb::TableError> for IndexerError {
    fn from(e: redb::TableError) -> Self {
        Self::Table(Box::new(e))
    }
}

impl From<redb::StorageError> for IndexerError {
    fn from(e: redb::StorageError) -> Self {
        Self::Storage(Box::new(e))
    }
}

pub struct AppCache {
    db: Database,
}

impl AppCache {
    pub fn open_default() -> Result<Self, IndexerError> {
        let mut dir = if let Ok(local) = std::env::var("LOCALAPPDATA") {
            PathBuf::from(local).join("Lumos")
        } else {
            std::env::temp_dir().join("Lumos")
        };
        fs::create_dir_all(&dir)?;
        dir.push("app_cache.redb");
        Self::open(&dir)
    }

    pub fn open(path: &Path) -> Result<Self, IndexerError> {
        let db = Database::create(path)?;
        let write_txn = db.begin_write()?;
        {
            let _table = write_txn.open_table(APP_CACHE_TABLE)?;
        }
        write_txn.commit()?;
        Ok(Self { db })
    }

    pub fn load_apps(&self) -> Result<Vec<AppInfo>, IndexerError> {
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(APP_CACHE_TABLE)?;
        let mut apps = Vec::new();
        for result in table.iter()? {
            let (_key, value) = result?;
            let bytes = value.value();
            if let Ok(app) = rmp_serde::from_slice::<AppInfo>(bytes) {
                apps.push(app);
            }
        }
        Ok(apps)
    }

    pub fn save_apps(&self, apps: &[AppInfo]) -> Result<(), IndexerError> {
        let write_txn = self.db.begin_write()?;
        {
            let mut table = write_txn.open_table(APP_CACHE_TABLE)?;

            // Prune stale keys: remove entries whose ids are not in the new set.
            let current_keys: Vec<String> = table
                .iter()?
                .filter_map(std::result::Result::ok)
                .map(|(k, _)| k.value().to_string())
                .collect();
            for key in current_keys {
                if !apps.iter().any(|a| a.id == key) {
                    table.remove(key.as_str())?;
                }
            }

            for app in apps {
                let bytes = rmp_serde::to_vec(app)?;
                table.insert(app.id.as_str(), bytes.as_slice())?;
            }
        }
        write_txn.commit()?;
        Ok(())
    }
}

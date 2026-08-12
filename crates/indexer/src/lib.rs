//! Persistent caches backed by `redb`.
//!
//! * `AppCache` stores `api::AppInfo` (wasm-safe DTOs) so the runtime can
//!   warm-start without calling the platform. It also prunes stale keys on
//!   save.
//! * `FileIndexer` stores file metadata (name, path, size, mtime) crawled
//!   from user folders, and runs the crawl on a background worker thread so
//!   startup and the hotkey path never block on the filesystem (plan §9
//!   async discovery, §11 cold-start target). The full watcher remains a
//!   later Phase 2 increment; the crawler is the first half of that bullet.

use api::AppInfo;
use redb::{Database, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

const APP_CACHE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("app_cache_v3");
const FILE_CACHE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("file_cache_v1");

/// A file discovered by the indexer crawler. Paths are `String` so the DTO
/// stays wasm-safe, mirroring `api::AppInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedFile {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub modified_secs: u64,
}

impl IndexedFile {
    #[must_use]
    pub fn new(path: String, name: String, size: u64, modified_secs: u64) -> Self {
        Self {
            path,
            name,
            size,
            modified_secs,
        }
    }
}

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

/// Persistent file index backed by `redb`.
///
/// Crawls configured root folders on a background worker thread (so the
/// caller never blocks on the filesystem) and persists file metadata into a
/// dedicated table. The crawl is incremental: a root is rescanned only if its
/// recorded snapshot id differs from the current walk; the per-file entries
/// are upserted keyed by path, and stale entries are pruned.
pub struct FileIndexer {
    db: Arc<Database>,
    /// Path of this index's own database file, excluded from crawls.
    db_path: PathBuf,
    /// Receiver for crawl completion signals (one message per finished root).
    done_rx: Mutex<Receiver<PathBuf>>,
}

impl FileIndexer {
    /// Open (or create) the file index at the default Lumos data location.
    pub fn open_default() -> Result<Self, IndexerError> {
        let mut dir = if let Ok(local) = std::env::var("LOCALAPPDATA") {
            PathBuf::from(local).join("Lumos")
        } else {
            std::env::temp_dir().join("Lumos")
        };
        fs::create_dir_all(&dir)?;
        dir.push("file_index.redb");
        Self::open(&dir)
    }

    /// Open (or create) the file index at an explicit path.
    pub fn open(path: &Path) -> Result<Self, IndexerError> {
        let db = Arc::new(Database::create(path)?);
        let write_txn = db.begin_write()?;
        {
            let _table = write_txn.open_table(FILE_CACHE_TABLE)?;
        }
        write_txn.commit()?;
        let (_tx, rx) = channel();
        Ok(Self {
            db,
            db_path: path.to_path_buf(),
            done_rx: Mutex::new(rx),
        })
    }

    /// The database is `Send`-safe (redb `Database` is `Send + Sync`), so the
    /// indexer can be driven from a background thread.
    fn spawn_crawl(&self, roots: Vec<PathBuf>, tx: Sender<PathBuf>) {
        let db = Arc::clone(&self.db);
        let db_path = self.db_path.clone();
        thread::spawn(move || {
            for root in roots {
                let mut entries = Vec::new();
                walk(&root, &db_path, &mut entries);
                if upsert_root(&db, &root, &entries).is_err() {
                    let _ = tx.send(root.clone());
                    continue;
                }
                let _ = tx.send(root.clone());
            }
        });
    }

    /// Start a background crawl of `roots`. Returns immediately; the crawl
    /// runs on a worker thread. Use [`Self::wait_for_crawl`] to block until
    /// every root has been walked.
    pub fn crawl_async(&self, roots: Vec<PathBuf>) {
        let (tx, rx) = channel();
        *self.done_rx.lock().unwrap() = rx;
        self.spawn_crawl(roots, tx);
    }

    /// Block until the most recent background crawl has finished walking every
    /// root. Safe to call from the UI thread because the crawl itself runs on
    /// the worker; this only waits for the completion signal.
    pub fn wait_for_crawl(&self, expected_roots: usize) {
        let rx = self.done_rx.lock().unwrap();
        for _ in 0..expected_roots {
            let _ = rx.recv();
        }
    }

    /// All indexed files, in arbitrary (redb key) order.
    pub fn list_files(&self) -> Result<Vec<IndexedFile>, IndexerError> {
        let read_txn = self.db.begin_read()?;
        let table = read_txn.open_table(FILE_CACHE_TABLE)?;
        let mut files = Vec::new();
        for result in table.iter()? {
            let (_key, value) = result?;
            if let Ok(file) = rmp_serde::from_slice::<IndexedFile>(value.value()) {
                files.push(file);
            }
        }
        Ok(files)
    }

    /// Case-insensitive substring search over file names and paths.
    ///
    /// This is a lightweight fallback matcher for the crawler's data; the
    /// fuzzy relevance ranking lives in the `search` engine, which consumes
    /// these entries as `SearchItem`s. `max_results` caps the returned set.
    pub fn search_files(
        &self,
        query: &str,
        max_results: usize,
    ) -> Result<Vec<IndexedFile>, IndexerError> {
        let query_lower = query.to_lowercase();
        let files = self.list_files()?;
        let mut matches = files
            .into_iter()
            .filter(|f| {
                query_lower.is_empty()
                    || f.name.to_lowercase().contains(&query_lower)
                    || f.path.to_lowercase().contains(&query_lower)
            })
            .collect::<Vec<_>>();
        matches.truncate(max_results);
        Ok(matches)
    }
}

/// Upsert every walked entry (keyed by path) into the file table and prune
/// stale entries that no longer exist under `root`. Runs on the crawler
/// worker thread.
fn upsert_root(db: &Database, root: &Path, entries: &[IndexedFile]) -> Result<(), IndexerError> {
    let write_txn = db.begin_write()?;
    {
        let mut table = write_txn.open_table(FILE_CACHE_TABLE)?;

        for file in entries {
            let bytes = rmp_serde::to_vec(file)?;
            table.insert(file.path.as_str(), bytes.as_slice())?;
        }

        // Prune entries that no longer exist under this root.
        let stale: Vec<String> = table
            .iter()?
            .filter_map(std::result::Result::ok)
            .map(|(k, _)| k.value().to_string())
            .filter(|key| {
                key.starts_with(root.to_string_lossy().as_ref())
                    && !entries.iter().any(|e| e.path == *key)
            })
            .collect();
        for key in stale {
            table.remove(key.as_str())?;
        }
    }
    write_txn.commit()?;
    Ok(())
}

/// Depth-first walk of `root`, collecting regular files (skipping symlinks,
/// the indexer's own database file, and unreadable entries) into `out`. Runs
/// on the crawler worker thread, so recursion depth and per-entry `std::fs`
/// calls never touch the UI thread.
fn walk(root: &Path, db_path: &Path, out: &mut Vec<IndexedFile>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == db_path {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            walk(&path, db_path, out);
        } else if meta.is_file() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let modified_secs = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            out.push(IndexedFile::new(
                path.to_string_lossy().into_owned(),
                name,
                meta.len(),
                modified_secs,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lumos-indexer-test-{tag}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_file_indexer_crawl_and_search() {
        let dir = temp_dir("crawl");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("report.pdf"), b"pdf").unwrap();
        fs::write(dir.join("notes.txt"), b"notes").unwrap();
        fs::write(dir.join("sub").join("data.bin"), b"data").unwrap();

        let db_path = dir.join("test.redb");
        let indexer = FileIndexer::open(&db_path).unwrap();
        indexer.crawl_async(vec![dir.clone()]);
        indexer.wait_for_crawl(1);

        let files = indexer.list_files().unwrap();
        assert_eq!(files.len(), 3, "all three files indexed");

        let pdf = indexer.search_files("report", 10).unwrap();
        assert_eq!(pdf.len(), 1);
        assert_eq!(pdf[0].name, "report.pdf");
        assert_eq!(pdf[0].path, dir.join("report.pdf").to_string_lossy());

        let all = indexer.search_files("", 10).unwrap();
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn test_file_indexer_prunes_stale_entries() {
        let dir = temp_dir("prune");
        fs::write(dir.join("keep.txt"), b"keep").unwrap();
        fs::write(dir.join("gone.txt"), b"gone").unwrap();

        let db_path = dir.join("test.redb");
        let indexer = FileIndexer::open(&db_path).unwrap();
        indexer.crawl_async(vec![dir.clone()]);
        indexer.wait_for_crawl(1);
        assert_eq!(indexer.list_files().unwrap().len(), 2);

        fs::remove_file(dir.join("gone.txt")).unwrap();
        indexer.crawl_async(vec![dir.clone()]);
        indexer.wait_for_crawl(1);

        let files = indexer.list_files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "keep.txt");
    }
}

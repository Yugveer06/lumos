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
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

const APP_CACHE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("app_cache_v3");
/// redb defaults to 1 GiB, which would keep the whole index in memory twice:
/// both tables are read once into the search engines and rarely touched again.
const DATABASE_CACHE_BYTES: usize = 1024 * 1024;
const FILE_CACHE_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("file_cache_v1");

/// A file discovered by the indexer crawler. Paths are `String` so the DTO
/// stays wasm-safe, mirroring `api::AppInfo`. Usage fields feed the central
/// ranker (plan Phase 2 "usage frequency ranking").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedFile {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub modified_secs: u64,
    pub usage_count: u32,
    pub last_used_timestamp: u64,
}

impl IndexedFile {
    #[must_use]
    pub fn new(path: String, name: String, size: u64, modified_secs: u64) -> Self {
        Self {
            path,
            name,
            size,
            modified_secs,
            usage_count: 0,
            last_used_timestamp: 0,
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

fn open_database(path: &Path) -> Result<Database, redb::DatabaseError> {
    Database::builder()
        .set_cache_size(DATABASE_CACHE_BYTES)
        .create(path)
}

/// A commit waits for the disk, which would be most of the startup time.
fn create_table_if_missing(
    db: &Database,
    table: TableDefinition<&str, &[u8]>,
) -> Result<(), IndexerError> {
    match db.begin_read()?.open_table(table) {
        Ok(_) => return Ok(()),
        Err(redb::TableError::TableDoesNotExist(_)) => {}
        Err(e) => return Err(e.into()),
    }
    let write_txn = db.begin_write()?;
    write_txn.open_table(table)?;
    write_txn.commit()?;
    Ok(())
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
        let db = open_database(path)?;
        create_table_if_missing(&db, APP_CACHE_TABLE)?;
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

/// Which files to index.
#[derive(Debug, Clone, Default)]
pub struct CrawlScope {
    pub roots: Vec<PathBuf>,
    /// Folders with these names are skipped at any depth, ignoring case.
    pub ignored_names: Vec<String>,
    pub include_hidden: bool,
}

impl CrawlScope {
    fn skips_folder(&self, name: &str, metadata: &fs::Metadata) -> bool {
        let is_hidden = name.starts_with('.') || has_hidden_attribute(metadata);
        (is_hidden && !self.include_hidden)
            || self
                .ignored_names
                .iter()
                .any(|ignored| ignored.trim().eq_ignore_ascii_case(name))
    }
}

#[cfg(windows)]
fn has_hidden_attribute(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}

#[cfg(not(windows))]
fn has_hidden_attribute(_metadata: &fs::Metadata) -> bool {
    false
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
    /// Number of the latest crawl; older ones stop when they notice it moved.
    latest_crawl: Arc<AtomicU64>,
    /// Path of this index's own database file, excluded from crawls.
    db_path: PathBuf,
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
        let db = Arc::new(open_database(path)?);
        create_table_if_missing(&db, FILE_CACHE_TABLE)?;
        Ok(Self {
            db,
            latest_crawl: Arc::default(),
            db_path: path.to_path_buf(),
        })
    }

    /// Start a background crawl, replacing any that still runs. The returned
    /// receiver says per step whether the index changed, and then disconnects.
    pub fn crawl_async(&self, scope: CrawlScope) -> Receiver<bool> {
        let (tx, rx) = channel();
        let db = Arc::clone(&self.db);
        let db_path = self.db_path.clone();
        let latest = Arc::clone(&self.latest_crawl);
        let this = latest.fetch_add(1, Ordering::SeqCst) + 1;
        thread::spawn(move || {
            let is_current = || latest.load(Ordering::SeqCst) == this;
            for root in &scope.roots {
                let mut entries = Vec::new();
                walk(root, &scope, &db_path, &is_current, &mut entries);
                if !is_current() {
                    return;
                }
                let _ = tx.send(upsert_root(&db, root, &entries).unwrap_or(false));
            }
            let _ = tx.send(remove_outside(&db, &scope.roots).unwrap_or(false));
        });
        rx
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

    /// Like [`Self::record_file_usage`], without waiting for the disk.
    pub fn record_file_usage_in_background(&self, path: String) {
        let db = Arc::clone(&self.db);
        thread::spawn(move || {
            let _ = record_usage(&db, &path);
        });
    }

    /// Bump the usage counter for the file at `path` and persist it. Returns
    /// `false` when the path is not indexed.
    pub fn record_file_usage(&self, path: &str) -> Result<bool, IndexerError> {
        record_usage(&self.db, path)
    }
}

fn record_usage(db: &Database, path: &str) -> Result<bool, IndexerError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let write_txn = db.begin_write()?;
    let previous = {
        let table = write_txn.open_table(FILE_CACHE_TABLE)?;
        table
            .get(path)?
            .and_then(|guard| rmp_serde::from_slice::<IndexedFile>(guard.value()).ok())
    };
    let Some(mut file) = previous else {
        return Ok(false);
    };
    file.usage_count = file.usage_count.saturating_add(1);
    file.last_used_timestamp = now;
    let bytes = rmp_serde::to_vec(&file)?;
    {
        let mut table = write_txn.open_table(FILE_CACHE_TABLE)?;
        table.insert(path, bytes.as_slice())?;
    }
    write_txn.commit()?;
    Ok(true)
}

/// Upsert every walked entry (keyed by path) into the file table and prune
/// stale entries that no longer exist under `root`. Existing usage counts are
/// preserved across crawls. Returns whether anything changed. Runs on the
/// crawler worker thread.
fn upsert_root(db: &Database, root: &Path, entries: &[IndexedFile]) -> Result<bool, IndexerError> {
    let write_txn = db.begin_write()?;
    let mut changed = false;
    {
        let mut table = write_txn.open_table(FILE_CACHE_TABLE)?;

        for file in entries {
            let mut stored = file.clone();
            // Preserve accumulated usage stats from previous crawls.
            if let Ok(Some(existing)) = table.get(file.path.as_str())
                && let Ok(prev) = rmp_serde::from_slice::<IndexedFile>(existing.value())
            {
                stored.usage_count = prev.usage_count;
                stored.last_used_timestamp = prev.last_used_timestamp;
                if stored == prev {
                    continue;
                }
            }
            changed = true;
            let bytes = rmp_serde::to_vec(&stored)?;
            table.insert(stored.path.as_str(), bytes.as_slice())?;
        }

        // Prune entries that no longer exist under this root.
        let present: HashSet<&str> = entries.iter().map(|file| file.path.as_str()).collect();
        let stale: Vec<String> = table
            .iter()?
            .filter_map(std::result::Result::ok)
            .filter(|(key, _)| {
                !present.contains(key.value()) && Path::new(key.value()).starts_with(root)
            })
            .map(|(key, _)| key.value().to_string())
            .collect();
        changed |= !stale.is_empty();
        for key in stale {
            table.remove(key.as_str())?;
        }
    }
    if changed {
        write_txn.commit()?;
    } else {
        write_txn.abort()?;
    }
    Ok(changed)
}

/// Drop files of folders that are no longer indexed.
fn remove_outside(db: &Database, roots: &[PathBuf]) -> Result<bool, IndexerError> {
    let write_txn = db.begin_write()?;
    let outside: Vec<String> = {
        let table = write_txn.open_table(FILE_CACHE_TABLE)?;
        table
            .iter()?
            .filter_map(std::result::Result::ok)
            .map(|(key, _)| key.value().to_string())
            .filter(|path| !roots.iter().any(|root| Path::new(path).starts_with(root)))
            .collect()
    };
    if outside.is_empty() {
        write_txn.abort()?;
        return Ok(false);
    }
    {
        let mut table = write_txn.open_table(FILE_CACHE_TABLE)?;
        for path in &outside {
            table.remove(path.as_str())?;
        }
    }
    write_txn.commit()?;
    Ok(true)
}

/// Depth-first walk of `root`, collecting regular files (skipping symlinks,
/// the indexer's own database file, and unreadable entries) into `out`. Runs
/// on the crawler worker thread, so recursion depth and per-entry `std::fs`
/// calls never touch the UI thread.
fn walk(
    folder: &Path,
    scope: &CrawlScope,
    db_path: &Path,
    is_current: &impl Fn() -> bool,
    out: &mut Vec<IndexedFile>,
) {
    if !is_current() {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == db_path {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if !scope.skips_folder(&entry.file_name().to_string_lossy(), &meta) {
                walk(&path, scope, db_path, is_current, out);
            }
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

    fn scope<'a>(roots: impl IntoIterator<Item = &'a PathBuf>) -> CrawlScope {
        CrawlScope {
            roots: roots.into_iter().cloned().collect(),
            ..CrawlScope::default()
        }
    }

    #[test]
    fn follows_changes_to_the_scope() {
        let parent = temp_dir("scope");
        let database = temp_dir("scope-db").join("test.redb");
        let (one, two) = (parent.join("one"), parent.join("two"));
        for file in [
            "one/a.txt",
            "one/Cache/b.txt",
            "one/deep/cache/c.txt",
            "one/.git/d.txt",
            "two/e.txt",
        ] {
            let path = parent.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"x").unwrap();
        }
        let indexer = FileIndexer::open(&database).unwrap();
        let names = |scope: CrawlScope| {
            for _ in indexer.crawl_async(scope) {}
            let mut names: Vec<String> = indexer
                .list_files()
                .unwrap()
                .into_iter()
                .map(|file| file.name)
                .collect();
            names.sort();
            names
        };
        assert_eq!(
            names(scope([&one, &two])),
            ["a.txt", "b.txt", "c.txt", "e.txt"]
        );
        let mut narrowed = scope([&one]);
        narrowed.ignored_names = vec!["cache ".into()];
        assert_eq!(names(narrowed.clone()), ["a.txt"]);
        narrowed.include_hidden = true;
        assert_eq!(names(narrowed), ["a.txt", "d.txt"]);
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
        let rx = indexer.crawl_async(scope([&dir]));
        assert_eq!(rx.iter().collect::<Vec<_>>(), [true, false]);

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
        let rx = indexer.crawl_async(scope([&dir]));
        assert_eq!(rx.iter().collect::<Vec<_>>(), [true, false]);
        assert_eq!(indexer.list_files().unwrap().len(), 2);

        fs::remove_file(dir.join("gone.txt")).unwrap();
        let rx = indexer.crawl_async(scope([&dir]));
        assert_eq!(rx.iter().collect::<Vec<_>>(), [true, false]);

        let files = indexer.list_files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "keep.txt");
    }

    #[test]
    fn test_file_indexer_preserves_usage_across_crawls() {
        let dir = temp_dir("usage");
        fs::write(dir.join("report.pdf"), b"pdf").unwrap();

        let db_path = dir.join("test.redb");
        let indexer = FileIndexer::open(&db_path).unwrap();
        let rx = indexer.crawl_async(scope([&dir]));
        assert_eq!(rx.iter().collect::<Vec<_>>(), [true, false]);

        let path = dir.join("report.pdf").to_string_lossy().into_owned();
        assert!(indexer.record_file_usage(&path).unwrap());
        assert!(indexer.record_file_usage(&path).unwrap());

        // Re-crawl: usage stats must survive the upsert.
        fs::write(dir.join("report.pdf"), b"longer pdf").unwrap();
        let rx = indexer.crawl_async(scope([&dir]));
        assert_eq!(rx.iter().collect::<Vec<_>>(), [true, false]);

        let files = indexer.list_files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].usage_count, 2);
        assert!(files[0].last_used_timestamp > 0);

        // Unknown paths report false.
        assert!(
            !indexer
                .record_file_usage(&dir.join("missing.txt").to_string_lossy())
                .unwrap()
        );
    }

    #[test]
    fn unchanged_files_are_not_rewritten() {
        let dir = temp_dir("unchanged");
        let database = temp_dir("unchanged-db").join("test.redb");
        fs::write(dir.join("a.txt"), b"a").unwrap();
        let indexer = FileIndexer::open(&database).unwrap();
        let crawl = || {
            indexer
                .crawl_async(scope([&dir]))
                .iter()
                .collect::<Vec<_>>()
        };
        assert_eq!(crawl(), [true, false]);
        assert_eq!(crawl(), [false, false]);
        fs::write(dir.join("a.txt"), b"longer").unwrap();
        assert_eq!(crawl(), [true, false]);
        assert_eq!(indexer.list_files().unwrap()[0].size, 6);
    }

    #[test]
    fn crawling_a_root_keeps_files_of_a_similarly_named_folder() {
        let parent = temp_dir("siblings");
        let database = temp_dir("siblings-db").join("test.redb");
        let (docs, docs_old) = (parent.join("docs"), parent.join("docs-old"));
        for folder in [&docs, &docs_old] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join("a.txt"), b"a").unwrap();
        }
        let indexer = FileIndexer::open(&database).unwrap();
        for _ in indexer.crawl_async(scope([&docs_old, &docs])) {}
        assert_eq!(indexer.list_files().unwrap().len(), 2);
    }
}

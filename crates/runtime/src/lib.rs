//! Lumos Runtime: the bridge between the raw OS layer (`platform`) and the
//! semantic API surface that core and (future) plugins consume.
//!
//! Ownership per plan §3.2: the runtime owns `PlatformServices`, the search
//! engine, and the persistent app cache. Nothing below or above reaches past
//! it — core calls the API trait methods, the runtime translates between
//! platform DTOs (`DiscoveredApp` with `PathBuf`) and wasm-safe DTOs
//! (`api::AppInfo` with `String`), and persists the index via `indexer`.
//!
//! Phase 1 is single-threaded (UI thread), so `RefCell` interior mutability
//! is acceptable; the api traits are `Send`-only for that reason.

use api::{
    ApiError, BrowserApi, ClipboardApi, ClipboardContent, ClipboardImage, FileInfo, FileSearchApi,
    LauncherSystemApi, WindowInfo, WindowsApi,
};
pub use api::{AppInfo, ApplicationsApi, StorageApi};
pub use config::{SettingsFile, theme};
use indexer::{AppCache, CrawlScope, FileIndexer};
use platform::image::RgbaImage;
use platform::{
    ClipboardData, DiscoveredApp, KnownFolder, PlatformServices, create_platform_services,
};
use search::{SearchEngine, SearchItem};
use std::{
    cell::{LazyCell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
pub use storage::{FileStorage, data_folder};

mod storage;

/// Twice the preview pane, for high-density screens.
const MAX_THUMBNAIL_WIDTH: u32 = 760;
const MAX_THUMBNAIL_HEIGHT: u32 = 360;

/// Opening a database waits for the disk, so each is opened on a thread of its
/// own. Whoever needs it first waits for the rest of that.
type Loading<T> = LazyCell<T, Box<dyn FnOnce() -> T + Send>>;

fn load_in_background<T: Send + 'static>(load: fn() -> T) -> Loading<T> {
    let thread = std::thread::spawn(load);
    LazyCell::new(Box::new(move || {
        thread
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }))
}

/// The Lumos runtime instance. All `ApplicationsApi` methods are `&self`;
/// the search engines and app table live behind `RefCell`.
pub struct LumosRuntime {
    platform: Arc<dyn PlatformServices>,
    apps: Loading<Apps>,
    files: Loading<Files>,
}

struct Apps {
    /// Best-effort persistent app cache; `None` when the DB cannot be opened.
    cache: Option<AppCache>,
    /// Current app table, warmed from cache on startup.
    table: RefCell<Vec<AppInfo>>,
    search: RefCell<SearchEngine>,
}

struct Files {
    /// Persistent file index; `None` when the DB cannot be opened.
    index: Option<FileIndexer>,
    search: RefCell<SearchEngine>,
}

impl Apps {
    fn load() -> Self {
        let apps = Self {
            cache: AppCache::open_default().ok(),
            table: RefCell::default(),
            search: RefCell::new(SearchEngine::with_workers(1)),
        };
        if let Some(Ok(known)) = apps.cache.as_ref().map(AppCache::load_apps) {
            apps.replace(&known);
        }
        apps
    }

    fn save(&self, apps: &[AppInfo]) {
        if let Some(cache) = &self.cache
            && !has_same_apps(&self.table.borrow(), apps)
        {
            let _ = cache.save_apps(apps);
        }
    }

    /// Rebuild the in-memory app table and the search index.
    fn replace(&self, apps: &[AppInfo]) {
        self.search.borrow_mut().set_items(apps.iter().map(|app| {
            (
                SearchItem::new(app.id.clone(), app.name.clone()),
                format!("{} {}", app.name, app.subtitle),
            )
        }));
        *self.table.borrow_mut() = apps.to_vec();
    }

    /// O(n) id lookup; app counts are small enough that this is fine.
    fn find(&self, app_id: &str) -> Option<AppInfo> {
        let table = self.table.borrow();
        table.iter().find(|app| app.id == app_id).cloned()
    }
}

impl Files {
    fn load() -> Self {
        let files = Self {
            index: FileIndexer::open_default().ok(),
            search: RefCell::new(SearchEngine::new()),
        };
        files.reload();
        files
    }

    fn reload(&self) {
        let Some(Ok(files)) = self.index.as_ref().map(FileIndexer::list_files) else {
            return;
        };
        self.search
            .borrow_mut()
            .set_items(files.into_iter().map(|file| {
                let match_text = format!("{} {}", file.name, file.path);
                let item = SearchItem::new(file.path, file.name)
                    .with_usage(file.usage_count, file.last_used_timestamp);
                (item, match_text)
            }));
    }
}

impl LumosRuntime {
    /// Construct the runtime: create platform services, and start to load the
    /// known apps and files.
    pub fn new() -> Self {
        Self {
            platform: Arc::from(create_platform_services()),
            apps: load_in_background(Apps::load),
            files: load_in_background(Files::load),
        }
    }

    /// Full re-discovery: ask the platform for apps, translate to wasm-safe
    /// DTOs, persist to cache, and swap the search index. On platform error
    /// the previous table is left untouched.
    pub fn refresh(&self) {
        let Ok(discovered) = self.platform.discover_applications() else {
            return;
        };
        let apps: Vec<AppInfo> = discovered.iter().map(Self::to_app_info).collect();
        self.apps.save(&apps);
        self.apps.replace(&apps);
    }

    /// Re-discover applications on a worker thread, then marshal the result
    /// back to the UI thread via `invoke_from_event_loop`. The heavy OS work
    /// (Start Menu crawl, COM `.lnk` resolution) must not block startup or the
    /// hotkey path (plan §9 async discovery, §11 cold-start target).
    ///
    /// The runtime is UI-thread-bound (`RefCell` interior mutability), so the
    /// worker only collects results and hands them back; the caller (UI
    /// thread) applies them via [`Self::apply_discovered`].
    ///
    /// Returns the receiver for the discovered apps.
    pub fn refresh_async(&self) -> std::sync::mpsc::Receiver<Vec<AppInfo>> {
        let platform = self.platform.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let apps = match platform.discover_applications() {
                Ok(discovered) => discovered
                    .iter()
                    .map(Self::to_app_info)
                    .collect::<Vec<AppInfo>>(),
                Err(_) => Vec::new(),
            };
            let _ = tx.send(apps);
        });
        rx
    }

    /// Apply discovered apps (from [`Self::refresh_async`]) to the index and
    /// cache. Must run on the UI thread where the runtime lives.
    pub fn apply_discovered(&self, apps: &[AppInfo]) {
        if apps.is_empty() {
            return;
        }
        self.apps.save(apps);
        self.apps.replace(apps);
    }

    /// Bring the file index in line with `selection` on a background thread.
    ///
    /// Returns a receiver yielding whether each step changed the index. The
    /// caller drains it off-thread and marshals [`Self::warm_file_search`]
    /// back onto the UI thread if anything did. Returns `None` when the index
    /// is unavailable.
    pub fn crawl_files_async(
        &self,
        selection: FileSelection,
    ) -> Option<std::sync::mpsc::Receiver<bool>> {
        let indexer = self.files.index.as_ref()?;
        Some(indexer.crawl_async(CrawlScope {
            roots: self.searched_folders(selection.folders),
            ignored_names: selection.ignored_names,
            include_hidden: selection.include_hidden,
        }))
    }

    /// The chosen folders, or the usual ones as long as none are chosen.
    pub fn searched_folders(&self, chosen: Vec<PathBuf>) -> Vec<PathBuf> {
        if !chosen.is_empty() {
            return chosen;
        }
        [
            KnownFolder::Documents,
            KnownFolder::Desktop,
            KnownFolder::Downloads,
        ]
        .into_iter()
        .filter_map(|folder| self.platform.known_folder_path(folder).ok().flatten())
        .collect()
    }

    /// Load the indexed files into the search engine again, after a crawl.
    pub fn warm_file_search(&self) {
        self.files.reload();
    }

    /// Host-level access to the single platform-services instance.
    ///
    /// Plan §4 exempts host-level concerns (hotkey registration, window
    /// lifecycle, Slint integration) from the API-passing rule. The app uses
    /// this accessor instead of constructing a second platform instance, so
    /// all OS access flows through the one runtime-owned instance.
    pub fn platform_services(&self) -> &Arc<dyn PlatformServices> {
        &self.platform
    }

    /// Translates a platform DTO into the wasm-safe API DTO.
    /// Subtitle convention: `sys:`-prefixed ids are "System Action".
    fn to_app_info(app: &DiscoveredApp) -> AppInfo {
        AppInfo {
            id: app.id.clone(),
            name: app.name.clone(),
            subtitle: if app.id.starts_with("sys:") {
                "System Action"
            } else {
                "Application"
            }
            .into(),
            exec_path: app.exec_path.to_string_lossy().into_owned(),
            icon_path: app
                .icon_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
        }
    }
}

/// The cache returns applications in another order than Windows lists them.
fn has_same_apps(known: &[AppInfo], found: &[AppInfo]) -> bool {
    let by_id = |apps: &[AppInfo]| -> HashMap<String, AppInfo> {
        apps.iter()
            .map(|app| (app.id.clone(), app.clone()))
            .collect()
    };
    by_id(known) == by_id(found)
}

impl ApplicationsApi for LumosRuntime {
    fn list_apps(&self) -> Result<Vec<AppInfo>, ApiError> {
        Ok(self.apps.table.borrow().clone())
    }

    /// Query the search engine; results keep relevance order and are mapped
    /// back to `AppInfo` by id.
    fn search_apps(&self, query: &str, max_results: usize) -> Result<Vec<AppInfo>, ApiError> {
        let results = self.apps.search.borrow_mut().search(query, max_results);
        Ok(results
            .into_iter()
            .filter_map(|r| self.apps.find(&r.item.id))
            .collect())
    }

    /// Launch by id; records the hit for usage-based ranking.
    fn launch_app(&self, app_id: &str) -> Result<(), ApiError> {
        let app = self
            .apps
            .find(app_id)
            .ok_or_else(|| ApiError::ItemNotFound(app_id.to_string()))?;
        self.apps.search.borrow_mut().record_item_usage(app_id);
        self.platform
            .launch_path(&PathBuf::from(&app.exec_path))
            .map_err(|e| ApiError::Platform(e.to_string()))
    }
}

impl FileSearchApi for LumosRuntime {
    fn search_files(&self, query: &str, max_results: usize) -> Result<Vec<FileInfo>, ApiError> {
        // Fuzzy match through nucleo, boosted by usage (plan Phase 2).
        let results = self.files.search.borrow_mut().search(query, max_results);
        Ok(results
            .into_iter()
            .map(|r| FileInfo {
                path: r.item.id,
                name: r.item.title,
                size: 0,
                modified_secs: 0,
            })
            .collect())
    }

    fn indexed_file_count(&self) -> usize {
        self.files.search.borrow().len()
    }

    fn open_file(&self, path: &str) -> Result<(), ApiError> {
        self.platform
            .launch_path(&PathBuf::from(path))
            .map_err(|e| ApiError::Platform(e.to_string()))?;
        if let Some(indexer) = &self.files.index {
            indexer.record_file_usage_in_background(path.to_string());
            self.files.search.borrow_mut().record_item_usage(path);
        }
        Ok(())
    }
}

impl ClipboardApi for LumosRuntime {
    fn text(&self) -> Option<String> {
        self.platform.get_clipboard_text().ok().flatten()
    }

    fn set_content(&self, content: &ClipboardContent) -> Result<(), ApiError> {
        let data = match content {
            ClipboardContent::Text(text) => ClipboardData::Text(text.clone()),
            ClipboardContent::Files(files) => {
                ClipboardData::Files(files.iter().map(PathBuf::from).collect())
            }
            ClipboardContent::Image(image) => {
                let image = RgbaImage::from_png(&image.png)
                    .ok_or_else(|| ApiError::Platform("unreadable image".to_string()))?;
                ClipboardData::Image(image)
            }
        };
        self.platform
            .set_clipboard(&data)
            .map_err(|e| ApiError::Platform(e.to_string()))
    }
}

impl LumosRuntime {
    /// Calls back on a background thread with everything copied that is not
    /// private, and the name of the program it came from.
    pub fn watch_clipboard(
        &self,
        on_change: impl Fn(ClipboardContent, Option<String>) + Send + 'static,
    ) {
        self.platform.watch_clipboard(Box::new(move |capture| {
            let source = capture.source.as_deref().and_then(Path::file_stem);
            let source = source.map(|name| name.to_string_lossy().into_owned());
            if let Some(content) = to_clipboard_content(capture.data) {
                on_change(content, source);
            }
        }));
    }
}

fn to_clipboard_content(data: ClipboardData) -> Option<ClipboardContent> {
    Some(match data {
        ClipboardData::Text(text) => ClipboardContent::Text(text),
        ClipboardData::Files(files) => ClipboardContent::Files(
            files
                .iter()
                .map(|file| file.to_string_lossy().into_owned())
                .collect(),
        ),
        ClipboardData::Image(image) => ClipboardContent::Image(ClipboardImage {
            png: image.to_png()?.into(),
            thumbnail: image
                .fitted(MAX_THUMBNAIL_WIDTH, MAX_THUMBNAIL_HEIGHT)
                .to_png()?
                .into(),
            width: image.width,
            height: image.height,
        }),
    })
}

impl BrowserApi for LumosRuntime {
    fn open_url(&self, url: &str) -> Result<(), ApiError> {
        self.platform
            .launch_path(Path::new(url))
            .map_err(|e| ApiError::Platform(e.to_string()))
    }
}

impl WindowsApi for LumosRuntime {
    fn list_windows(&self) -> Result<Vec<WindowInfo>, ApiError> {
        let windows = self
            .platform
            .list_open_windows()
            .map_err(|e| ApiError::Platform(e.to_string()))?;
        Ok(windows
            .into_iter()
            .map(|window| WindowInfo {
                id: window.hwnd_id,
                title: window.title,
                app_name: window
                    .exec_path
                    .file_stem()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                exec_path: window.exec_path.to_string_lossy().into_owned(),
            })
            .collect())
    }

    fn activate_window(&self, id: u64) -> Result<(), ApiError> {
        self.platform
            .activate_window(id)
            .map_err(|e| ApiError::Platform(e.to_string()))
    }
}

/// Files the user wants to find.
#[derive(Debug, Clone, Default)]
pub struct FileSelection {
    pub folders: Vec<PathBuf>,
    pub ignored_names: Vec<String>,
    pub include_hidden: bool,
}

impl LauncherSystemApi for LumosRuntime {
    /// Phase 1 no-op; window lifecycle lives in the app (bootstrap exception).
    fn hide_palette(&self) {}
    /// Phase 1 no-op; toast surface is reserved for later phases.
    fn show_toast(&self, _message: &str) {}
}

impl Default for LumosRuntime {
    fn default() -> Self {
        Self::new()
    }
}

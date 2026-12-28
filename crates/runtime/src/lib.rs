//! Lumos Runtime: the bridge between the raw OS layer (`platform`) and the
//! semantic API surface that core and (future) plugins consume.
//!
//! The runtime owns `PlatformServices`, the search
//! engine, and the persistent app cache. Nothing below or above reaches past
//! it — core calls the API trait methods, the runtime translates between
//! platform DTOs (`DiscoveredApp` with `PathBuf`) and wasm-safe DTOs
//! (`api::AppInfo` with `String`), and persists the index via `indexer`.
//!
//! It is used from the UI thread only, so `RefCell` interior mutability
//! is acceptable; the api traits are `Send`-only for that reason.

use api::{
    ApiError, BrowserApi, ClipboardApi, ClipboardContent, ClipboardImage, ComputerApi, FileInfo,
    FileSearchApi, FormerUse, LauncherSystemApi, SettingTarget, SystemAction, Uses, WindowInfo,
    WindowsApi, WindowsSetting, WindowsSettingsApi,
};
pub use api::{AppInfo, ApplicationsApi, StorageApi};
pub use config::{SettingsFile, skin, theme};
pub use indexer::CrawlScope;
use indexer::{AppCache, FileIndexer};
use platform::image::RgbaImage;
use platform::{
    ClipboardCapture, ClipboardData, DiscoveredApp, KnownFolder, PlatformServices,
    create_platform_services, launch_target,
};
use search::{SearchEngine, SearchItem};
pub use secret_files::SecretFiles;
use std::{
    cell::{LazyCell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
pub use storage::{FileStorage, data_folder};

mod secret_files;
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
    windows_settings: RefCell<Arc<[WindowsSetting]>>,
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
    former_uses: RefCell<Vec<FormerUse>>,
}

impl Apps {
    fn load() -> Self {
        let apps = Self {
            cache: AppCache::open(&data_folder().join("app_cache.redb")).ok(),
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
            index: FileIndexer::open(&data_folder().join("file_index.redb")).ok(),
            search: RefCell::new(SearchEngine::new()),
            former_uses: RefCell::default(),
        };
        files.former_uses.replace(files.reload());
        files
    }

    /// Returns what was counted before the index stopped to.
    fn reload(&self) -> Vec<FormerUse> {
        let Some(Ok(files)) = self.index.as_ref().map(FileIndexer::list_files) else {
            return Vec::new();
        };
        let used = files.iter().filter(|file| file.usage_count > 0);
        let former_uses = used
            .map(|file| FormerUse {
                path: file.path.clone(),
                count: file.usage_count,
                last_used: file.last_used_timestamp,
            })
            .collect();
        self.search
            .borrow_mut()
            .set_items(files.into_iter().map(|file| {
                let match_text = format!("{} {}", file.name, file.path);
                (SearchItem::new(file.path, file.name), match_text)
            }));
        former_uses
    }
}

impl LumosRuntime {
    /// Construct the runtime: create platform services, and start to load the
    /// known apps and files.
    pub fn new() -> Self {
        let _ = std::fs::create_dir_all(data_folder());
        Self {
            platform: Arc::from(create_platform_services()),
            apps: load_in_background(Apps::load),
            files: load_in_background(Files::load),
            windows_settings: RefCell::default(),
        }
    }

    /// Looks for applications on a thread of its own, because that takes long.
    /// The UI thread hands the result to [`Self::apply_discovered`].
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

    /// Reads the settings of Windows on a thread of its own, because that takes
    /// seconds. The UI thread hands them to [`Self::apply_windows_settings`].
    pub fn read_windows_settings_async(&self) -> std::sync::mpsc::Receiver<Vec<WindowsSetting>> {
        let platform = self.platform.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(platform.windows_settings());
        });
        rx
    }

    pub fn apply_windows_settings(&self, settings: Vec<WindowsSetting>) {
        *self.windows_settings.borrow_mut() = settings.into();
    }

    /// What the file index counted up to 0.9, once. Ask before the first crawl,
    /// which drops it.
    pub fn take_former_uses(&self) -> Vec<FormerUse> {
        self.files.former_uses.take()
    }

    /// Bring the file index in line with `scope` on a background thread.
    ///
    /// Returns a receiver saying whether the index changed. The
    /// caller drains it off-thread and marshals [`Self::warm_file_search`]
    /// back onto the UI thread if anything did. Returns `None` when the index
    /// is unavailable.
    pub fn crawl_files_async(
        &self,
        mut scope: CrawlScope,
    ) -> Option<std::sync::mpsc::Receiver<bool>> {
        let indexer = self.files.index.as_ref()?;
        scope.roots = self.searched_folders(scope.roots);
        Some(indexer.crawl_async(scope))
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
        .filter_map(|folder| self.platform.known_folder_path(folder))
        .collect()
    }

    /// Load the indexed files into the search engine again, after a crawl.
    pub fn warm_file_search(&self) {
        self.files.reload();
    }

    /// Host-level access to the single platform-services instance.
    ///
    /// Host-level concerns (hotkey registration, window lifecycle, Slint
    /// integration) do not go through the API traits. The app uses
    /// this accessor instead of constructing a second platform instance, so
    /// all OS access flows through the one runtime-owned instance.
    pub fn computer(&self) -> Computer {
        Computer(self.platform.clone())
    }

    pub fn platform_services(&self) -> &Arc<dyn PlatformServices> {
        &self.platform
    }

    fn open(&self, path: &Path) -> Result<(), ApiError> {
        self.platform.launch_path(path).map_err(|e| {
            if is_deleted(path) {
                ApiError::ItemNotFound(path.to_string_lossy().into_owned())
            } else {
                ApiError::Platform(e.to_string())
            }
        })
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
    fn by_id(apps: &[AppInfo]) -> HashMap<&str, &AppInfo> {
        apps.iter().map(|app| (app.id.as_str(), app)).collect()
    }
    by_id(known) == by_id(found)
}

impl ApplicationsApi for LumosRuntime {
    fn list_apps(&self) -> Result<Vec<AppInfo>, ApiError> {
        Ok(self.apps.table.borrow().clone())
    }

    fn app(&self, app_id: &str) -> Option<AppInfo> {
        self.apps.find(app_id)
    }

    fn search_apps(
        &self,
        query: &str,
        max_results: usize,
        uses: &Uses,
    ) -> Result<Vec<AppInfo>, ApiError> {
        let mut engine = self.apps.search.borrow_mut();
        let results = engine.search(query, max_results, uses);
        Ok(results
            .into_iter()
            .filter_map(|r| self.apps.find(&r.item.id))
            .collect())
    }

    fn launch_app(&self, app_id: &str) -> Result<(), ApiError> {
        let app = self
            .apps
            .find(app_id)
            .ok_or_else(|| ApiError::ItemNotFound(app_id.to_string()))?;
        self.open(launch_target(app_id, &app.exec_path))
    }
}

/// A file on a drive that is not connected may come back.
fn is_deleted(path: &Path) -> bool {
    let is_gone = |path: &Path| matches!(path.try_exists(), Ok(false));
    is_gone(path) && path.ancestors().last().is_some_and(Path::exists)
}

impl FileSearchApi for LumosRuntime {
    fn search_files(
        &self,
        query: &str,
        max_results: usize,
        uses: &Uses,
    ) -> Result<Vec<FileInfo>, ApiError> {
        let mut engine = self.files.search.borrow_mut();
        let results = engine.search(query, max_results, uses);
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
        self.open(Path::new(path))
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
    /// private, and the name of the program it came from. Reads nothing while
    /// it is not wanted.
    pub fn watch_clipboard(
        &self,
        is_wanted: impl Fn() -> bool + Send + 'static,
        on_change: impl Fn(ClipboardContent, Option<String>) + Send + 'static,
    ) {
        let on_capture = move |capture: ClipboardCapture| {
            let source = capture.source.as_deref().and_then(Path::file_stem);
            let source = source.map(|name| name.to_string_lossy().into_owned());
            if let Some(content) = to_clipboard_content(capture.data) {
                on_change(content, source);
            }
        };
        self.platform
            .watch_clipboard(Box::new(is_wanted), Box::new(on_capture));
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

impl WindowsSettingsApi for LumosRuntime {
    fn windows_settings(&self) -> Arc<[WindowsSetting]> {
        self.windows_settings.borrow().clone()
    }

    fn open_windows_setting(&self, target: &SettingTarget) -> Result<(), ApiError> {
        self.platform
            .open_windows_setting(target)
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

/// What the computer itself can do, for any thread.
pub struct Computer(Arc<dyn PlatformServices>);

impl ComputerApi for Computer {
    fn perform(&self, action: SystemAction) -> Result<String, ApiError> {
        self.0
            .perform(action)
            .map_err(|e| ApiError::Plugin(e.to_string()))
    }

    fn recycle_bin(&self) -> (u64, u64) {
        self.0.recycle_bin()
    }
}

impl LauncherSystemApi for LumosRuntime {
    /// Does nothing: the app owns the window.
    fn hide_palette(&self) {}
    /// Does nothing yet.
    fn show_toast(&self, _message: &str) {}
}

impl Default for LumosRuntime {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_deleted_only_if_its_drive_is_there() {
        let folder = std::env::temp_dir();
        assert!(!is_deleted(&folder));
        assert!(is_deleted(&folder.join("lumos-no-such-file")));
        assert!(!is_deleted(Path::new("shell:AppsFolder\\App!Id")));
        #[cfg(windows)]
        {
            let mut letters = ('D'..='Z').map(|letter| PathBuf::from(format!("{letter}:\\")));
            if let Some(drive) = letters.find(|drive| !drive.exists()) {
                assert!(!is_deleted(&drive.join("report.pdf")));
            }
        }
    }
}

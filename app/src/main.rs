//! Lumos application binary main entry point.

// A console program opened from Explorer gets a terminal window of its own.
#![windows_subsystem = "windows"]

slint::include_modules!();

mod exchange_rates;
mod hotkeys;
mod page;
mod settings_window;

use api::{ActionTarget, AfterAction, SettingsApi, WidgetAction, WidgetDescriptor, WidgetLayout};
use hotkeys::Hotkeys;
use launcher::plugins::calculator::ExchangeRates;
use launcher::plugins::clipboard::{ClipboardHistory, ClipboardRecorder};
use launcher::{Activation, HostServices, LauncherCore, ListView, PluginSettings};
use platform::PlatformServices;
use raw_window_handle::HasWindowHandle;
use runtime::{FileSelection, FileStorage, LumosRuntime, SettingsFile};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::collections::HashMap;
use std::path::PathBuf;

// The core lives on the UI thread only: Slint callbacks and the marshalled
// hotkey/tray/focus closures all run their bodies via
// `slint::invoke_from_event_loop`, which executes on this thread. Reads of
// CORE_STATE therefore always happen on the UI thread, never on the
// notifying threads directly (thread-locals are not shared across threads).
thread_local! {
    static CORE_STATE: RefCell<Option<Rc<RefCell<LauncherCore>>>> = const { RefCell::new(None) };
    static RUNTIME_STATE: RefCell<Option<Rc<LumosRuntime>>> = const { RefCell::new(None) };
    static ICON_CACHE: RefCell<HashMap<PathBuf, Option<Image>>> = RefCell::new(HashMap::new());
    static ICON_TX: RefCell<Option<Sender<PathBuf>>> = const { RefCell::new(None) };
    static UNFILTERED_POPOVER_ITEMS: RefCell<Vec<PopoverItem>> = const { RefCell::new(Vec::new()) };
    static POPOVER_ACTION_SOURCE: RefCell<Option<PopoverActionSource>> = const { RefCell::new(None) };
    static HOTKEYS: RefCell<Option<Rc<Hotkeys>>> = const { RefCell::new(None) };
    static SETTINGS: RefCell<Option<Arc<dyn SettingsApi>>> = const { RefCell::new(None) };
    static OPEN_PAGES: RefCell<Vec<OpenPage>> = const { RefCell::new(Vec::new()) };
    static ACTIVE_WIDGET: RefCell<Option<WidgetDescriptor>> = const { RefCell::new(None) };
    #[cfg(target_os = "windows")]
    static TRAY_ICON: RefCell<Option<platform::windows::tray::SystemTrayIcon>> = const { RefCell::new(None) };
}

struct OpenPage {
    view: ListView,
    parent_query: SharedString,
    filter: usize,
    form: Option<page::FormTarget>,
}

#[derive(Clone)]
enum PopoverActionSource {
    Item {
        id: SharedString,
        icon_key: SharedString,
        title: SharedString,
    },
    Widget(Vec<WidgetAction>),
    Page {
        item_id: SharedString,
    },
}

struct SingleInstanceGuard {
    #[cfg(target_os = "windows")]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

impl SingleInstanceGuard {
    #[cfg(target_os = "windows")]
    fn acquire() -> Result<Self, String> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{
            CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
        };
        use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

        let name: Vec<u16> = std::ffi::OsStr::new("Local\\LumosSingleInstanceMutex")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: Create or open named Windows Mutex for single-instance check.
        // bInitialOwner = FALSE: ownership is taken via WaitForSingleObject
        // below, which also distinguishes "another live instance" (WAIT_TIMEOUT)
        // from "previous owner died" (WAIT_ABANDONED).
        let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err("Failed to create single-instance mutex".into());
        }
        // SAFETY: 0 ms wait: either we own the mutex now, or a live
        // instance does (or an abandoned mutex was handed to us).
        let wait = unsafe { WaitForSingleObject(handle, 0) };
        match wait {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self { handle }),
            WAIT_TIMEOUT => {
                // SAFETY: Release the mutex handle we never came to own.
                unsafe {
                    CloseHandle(handle);
                }
                Err("Another instance of Lumos is already running.".into())
            }
            _ => {
                // WAIT_FAILED (or any unknown status): treat as fatal and
                // release the handle; the debug_assert below documents the
                // unexpected state in debug builds.
                debug_assert!(false, "unexpected WaitForSingleObject status: {wait:#x}");
                // SAFETY: Release the mutex handle we failed to acquire.
                unsafe {
                    CloseHandle(handle);
                }
                Err("Failed to acquire single-instance mutex".into())
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn acquire() -> Self {
        Self {}
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if !self.handle.is_null() {
            use windows_sys::Win32::Foundation::CloseHandle;
            // SAFETY: Close single-instance mutex handle on exit.
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

/// Lets messages and Ctrl+C work when Lumos is started from a terminal.
#[cfg(target_os = "windows")]
fn use_terminal_of_parent() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: Fails without effect when the parent has no console.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "windows")]
    use_terminal_of_parent();
    #[cfg(target_os = "windows")]
    let _instance_guard = match SingleInstanceGuard::acquire() {
        Ok(guard) => guard,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(0);
        }
    };
    #[cfg(not(target_os = "windows"))]
    let _instance_guard = SingleInstanceGuard::acquire();

    println!("Starting Lumos Command Palette...");

    let runtime = Rc::new(LumosRuntime::new());
    let storage = Arc::new(FileStorage::open_default());
    let rates = Arc::new(ExchangeRates::default());
    let clipboard_history = Arc::new(ClipboardHistory::open(storage.clone()));
    let settings: Arc<dyn SettingsApi> = Arc::new(SettingsFile::open_default());
    let core = Rc::new(RefCell::new(LauncherCore::new(HostServices {
        applications: runtime.clone(),
        file_search: runtime.clone(),
        windows: runtime.clone(),
        browser: runtime.clone(),
        clipboard: runtime.clone(),
        storage: storage.clone(),
        exchange_rates: rates.clone(),
        clipboard_history: clipboard_history.clone(),
        settings: settings.clone(),
    })));
    let recorder = ClipboardRecorder::new(clipboard_history, settings.clone());
    runtime.watch_clipboard(move |content, source| recorder.copied(content, source));
    let calculator = launcher::plugins::calculator::manifest();
    let calculator = PluginSettings::new(settings.clone(), &calculator);
    exchange_rates::keep_current(rates, storage, move || {
        calculator.is_enabled() && calculator.boolean("update_exchange_rates")
    });
    CORE_STATE.set(Some(core.clone()));
    RUNTIME_STATE.set(Some(runtime.clone()));

    let window = LauncherWindow::new()?;

    rediscover_applications(&runtime, &window);
    refresh_file_index(&runtime, &core.borrow());

    // Single runtime-owned platform instance (plan §3.2, §4 bootstrap
    // exception: host-level window lifecycle and hotkey concerns).
    let platform = runtime.platform_services().clone();
    let is_visible = Arc::new(AtomicBool::new(false));

    init_icon_worker(&window);
    init_updater();

    setup_backdrop_and_handlers(&window, &platform, &is_visible)?;

    // Populate initial search results.
    update_results(&window, &core, "");

    // Set up window callbacks and register activation hotkey.
    setup_window_callbacks(&window, &core, &platform, &is_visible);
    let hotkeys = Rc::new(Hotkeys::new(
        platform.clone(),
        settings.clone(),
        core.clone(),
        window.as_weak(),
        is_visible.clone(),
    ));
    hotkeys.reload();
    println!("Lumos is running. Shortcut: {}", hotkeys.palette_hotkey());
    HOTKEYS.set(Some(hotkeys));
    SETTINGS.set(Some(settings));

    slint::run_event_loop_until_quit()?;
    #[cfg(target_os = "windows")]
    TRAY_ICON.take();
    check_and_spawn_updater_helper_on_exit();
    Ok(())
}

/// Index what the user wants to find, then reload the search engine if the
/// files changed. The crawl never blocks the UI thread.
fn refresh_file_index(runtime: &LumosRuntime, core: &LauncherCore) {
    let Some(manifest) = core.manifest("lumos.file-search") else {
        return;
    };
    let settings = core.settings_of(manifest);
    if !settings.is_enabled() {
        return;
    }
    let selection = FileSelection {
        folders: settings.list("folders").iter().map(PathBuf::from).collect(),
        ignored_names: settings.list("ignored_names"),
        include_hidden: settings.boolean("include_hidden"),
    };
    let Some(changes) = runtime.crawl_files_async(selection) else {
        return;
    };
    std::thread::spawn(move || {
        if !changes.iter().fold(false, |any, changed| any | changed) {
            return;
        }
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(runtime) = RUNTIME_STATE.with_borrow(Clone::clone) {
                runtime.warm_file_search();
                settings_window::refresh();
            }
        });
    });
}

#[cfg(target_os = "windows")]
fn set_tray_icon(window: &LauncherWindow, shown: bool) {
    TRAY_ICON.take();
    if !shown {
        return;
    }
    let window_handle = window.window().window_handle();
    let Ok(handle) = window_handle.window_handle() else {
        return;
    };
    match platform::windows::tray::SystemTrayIcon::create(handle.as_raw(), "Lumos") {
        Ok(icon) => TRAY_ICON.set(Some(icon)),
        Err(e) => eprintln!("Failed to create tray icon: {e}"),
    }
}

#[cfg(not(target_os = "windows"))]
fn set_tray_icon(_window: &LauncherWindow, _shown: bool) {}

fn open_settings(window: &LauncherWindow) {
    let (Some(core), Some(runtime), Some(hotkeys), Some(settings)) = (
        CORE_STATE.with_borrow(Clone::clone),
        RUNTIME_STATE.with_borrow(Clone::clone),
        HOTKEYS.with_borrow(Clone::clone),
        SETTINGS.with_borrow(Clone::clone),
    ) else {
        return;
    };
    let weak = window.as_weak();
    let opened = settings_window::open(move || settings_window::Host {
        core: core.clone(),
        runtime: runtime.clone(),
        settings,
        hotkeys,
        set_tray_icon: Box::new(move |shown| {
            if let Some(window) = weak.upgrade() {
                set_tray_icon(&window, shown);
            }
        }),
        refresh_files: Box::new(move || refresh_file_index(&runtime, &core.borrow())),
    });
    if let Err(e) = opened {
        eprintln!("Failed to open settings: {e}");
    }
}

/// Asks GitHub on a background thread; `on_done` runs on the UI thread.
fn check_for_updates(on_done: impl FnOnce(String) + Send + 'static) {
    std::thread::spawn(move || {
        let version = env!("CARGO_PKG_VERSION");
        let channel = updater::Channel::for_version(version);
        let result = match updater::UpdateChecker::new(updater::REPOSITORY, channel, version) {
            Ok(checker) => match checker.check_for_updates() {
                Ok(Some(release)) => format!("Update available: {}", release.tag_name),
                Ok(None) => format!("Lumos v{version} is up to date"),
                Err(e) => format!("Update check error: {e}"),
            },
            Err(e) => format!("Init error: {e}"),
        };
        let _ = slint::invoke_from_event_loop(move || on_done(result));
    });
}

fn init_updater() {
    std::thread::spawn(move || {
        let channel = updater::Channel::for_version(env!("CARGO_PKG_VERSION"));
        let version = env!("CARGO_PKG_VERSION");
        let repo = updater::REPOSITORY;

        let Ok(checker) = updater::UpdateChecker::new(repo, channel, version) else {
            eprintln!("[updater] Failed to initialize update checker");
            return;
        };

        // Check immediately at launch (Zed-style), then on the poll interval.
        loop {
            match checker.check_for_updates() {
                Ok(Some(release)) => {
                    println!("[updater] Found new update: {}", release.tag_name);
                    if let Ok(local_appdata) = std::env::var("LOCALAPPDATA") {
                        let base_dir = PathBuf::from(local_appdata).join("lumos").join("updates");
                        match checker.download_and_stage(&release, &base_dir) {
                            Ok(staged) => {
                                println!("[updater] Update staged to {}", staged.display());
                            }
                            Err(e) => eprintln!("[updater] Staging update failed: {e}"),
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => eprintln!("[updater] Check for updates failed: {e}"),
            }
            std::thread::sleep(std::time::Duration::from_secs(channel.poll_interval_secs()));
        }
    });
}

fn check_and_spawn_updater_helper_on_exit() {
    let Ok(local_appdata) = std::env::var("LOCALAPPDATA") else {
        return;
    };
    let Ok(exe_path) = std::env::current_exe() else {
        return;
    };
    let Some(target_dir) = exe_path.parent() else {
        return;
    };
    let Ok(current_version) = updater::UpdateChecker::new(
        updater::REPOSITORY,
        updater::Channel::for_version(env!("CARGO_PKG_VERSION")),
        env!("CARGO_PKG_VERSION"),
    ) else {
        return;
    };

    let staged_dir = PathBuf::from(local_appdata)
        .join("lumos")
        .join("updates")
        .join("install");

    // Swap only a complete stage for a version actually newer than the one
    // running, and only when both binaries are present (the helper refuses
    // anything else, but checking here avoids a pointless spawn).
    let Some(staged_version) = updater::staged_version(&staged_dir) else {
        return;
    };
    if staged_version <= *current_version.current_version() {
        return;
    }
    if !staged_dir.join("lumos.exe").is_file()
        || !staged_dir.join("auto-update-helper.exe").is_file()
    {
        return;
    }

    let helper_bin = target_dir.join("auto-update-helper.exe");
    if !helper_bin.is_file() {
        return;
    }

    let pid = std::process::id();
    println!("[updater] Spawning auto-update-helper.exe for swap...");
    let _ = std::process::Command::new(helper_bin)
        .arg("--target-dir")
        .arg(target_dir)
        .arg("--staged-dir")
        .arg(&staged_dir)
        .arg("--parent-pid")
        .arg(pid.to_string())
        .arg("--launch")
        .spawn();
}

/// Crawling the Start Menu and resolving shortcuts is too slow for the UI
/// thread; only the result is applied there.
fn rediscover_applications(runtime: &LumosRuntime, window: &LauncherWindow) {
    let discovered = runtime.refresh_async();
    let window = window.as_weak();
    std::thread::spawn(move || {
        if let Ok(apps) = discovered.recv() {
            let _ = slint::invoke_from_event_loop(move || drain_discovery(&window, &apps));
        }
    });
}

fn drain_discovery(window: &slint::Weak<LauncherWindow>, apps: &[runtime::AppInfo]) {
    // Runs on the UI thread (marshalled via invoke_from_event_loop): apply the
    // discovered apps to the runtime and refresh the visible results.
    RUNTIME_STATE.with(|runtime_cell| {
        if let Some(runtime) = runtime_cell.borrow().as_ref() {
            runtime.apply_discovered(apps);
        }
    });
    if let Some(w) = window.upgrade() {
        CORE_STATE.with(|core_cell| {
            if let Some(core) = core_cell.borrow().as_ref() {
                update_results(&w, core, w.get_search_text().as_str());
            }
        });
    }
}

fn init_icon_worker(window: &LauncherWindow) {
    let (icon_tx, icon_rx) = channel::<PathBuf>();
    ICON_TX.set(Some(icon_tx));

    let window_weak_icon = window.as_weak();
    std::thread::spawn(move || {
        // COM is required by the icon extractor on Windows; guard it so
        // CoUninitialize only runs when CoInitializeEx succeeded.
        #[cfg(target_os = "windows")]
        let _com_guard = platform::windows::icon_extractor::ComGuard::new();

        while let Ok(path) = icon_rx.recv() {
            #[cfg(target_os = "windows")]
            let icon_opt = platform::windows::icon_extractor::extract_app_icon_rgba(&path)
                .map(|i| (i.width, i.height, i.rgba));
            #[cfg(not(target_os = "windows"))]
            let icon_opt: Option<(u32, u32, Vec<u8>)> = None;

            if let Some((w, h, rgba)) = icon_opt
                && (w * h * 4) as usize == rgba.len()
            {
                let window_weak = window_weak_icon.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let pix = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, w, h);
                    let img = Image::from_rgba8(pix);
                    ICON_CACHE.with(|cache_cell| {
                        cache_cell.borrow_mut().insert(path, Some(img.clone()));
                    });

                    // Update icon directly in Slint model without full re-search cascade
                    if let Some(w) = window_weak.upgrade() {
                        let results = w.get_results();
                        for i in 0..results.row_count() {
                            if let Some(mut item) = results.row_data(i) {
                                if item.has_icon {
                                    continue;
                                }
                                let key = PathBuf::from(item.icon_key.as_str());
                                ICON_CACHE.with(|cache_cell| {
                                    if let Some(Some(cached_img)) = cache_cell.borrow().get(&key) {
                                        item.icon = cached_img.clone();
                                        item.has_icon = true;
                                        results.set_row_data(i, item);
                                    }
                                });
                            }
                        }
                    }
                });
            }
        }
    });
}

/// Slint only draws windows it believes are shown, so show it once while
/// cloaked. From then on visibility is driven through Win32 alone.
#[cfg(target_os = "windows")]
fn realize_hidden_window(
    window: &LauncherWindow,
    handle: raw_window_handle::RawWindowHandle,
) -> Result<(), Box<dyn std::error::Error>> {
    use platform::windows::window as native;

    native::cloak_window(handle)?;
    native::setup_tool_window_style(handle)?;
    window.show()?;
    native::hide_window(handle)?;
    Ok(())
}

fn setup_backdrop_and_handlers(
    window: &LauncherWindow,
    platform: &Arc<dyn PlatformServices>,
    is_visible: &Arc<AtomicBool>,
) -> Result<(), Box<dyn std::error::Error>> {
    let window_weak = window.as_weak();
    let platform_vibrancy = platform.clone();
    #[cfg(target_os = "windows")]
    let is_visible_focus = is_visible.clone();
    #[cfg(target_os = "windows")]
    let is_visible_tray = is_visible.clone();
    #[cfg(not(target_os = "windows"))]
    let _ = is_visible;

    slint::invoke_from_event_loop(move || {
        if let Some(w) = window_weak.upgrade()
            && let Ok(handle) = w.window().window_handle().window_handle()
        {
            #[cfg(target_os = "windows")]
            {
                if let Err(e) = realize_hidden_window(&w, handle.as_raw()) {
                    eprintln!("Failed to prepare window: {e}");
                }
                let settings = SETTINGS.with_borrow(Clone::clone);
                if settings.is_none_or(|s| settings_window::shows_tray_icon(s.as_ref())) {
                    set_tray_icon(&w, true);
                }
            }

            match platform_vibrancy.apply_window_vibrancy(handle.as_raw()) {
                Ok(backdrop) => {
                    w.set_backdrop_active(backdrop != platform::WindowBackdrop::Solid);
                }
                Err(e) => {
                    eprintln!("Failed to apply window vibrancy: {e}");
                    w.set_backdrop_active(false);
                }
            }

            #[cfg(target_os = "windows")]
            {
                let window_weak_focus = w.as_weak();
                let is_visible_inner = is_visible_focus.clone();
                let _ = platform::windows::window::setup_focus_loss_handler(
                    handle.as_raw(),
                    Box::new(move || {
                        let window_weak = window_weak_focus.clone();
                        let is_visible = is_visible_inner.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = window_weak.upgrade() {
                                hide_window(&w, &is_visible);
                            }
                        });
                    }),
                );

                let window_weak_tray = w.as_weak();
                let is_visible_tray_inner = is_visible_tray.clone();
                let _ = platform::windows::window::setup_tray_click_handler(
                    handle.as_raw(),
                    Box::new(move || {
                        let window_weak = window_weak_tray.clone();
                        let is_visible = is_visible_tray_inner.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = window_weak.upgrade() {
                                let core = CORE_STATE.with(|cell| cell.borrow().clone());
                                if let Some(core) = core {
                                    if is_visible.load(Ordering::SeqCst) {
                                        hide_window(&w, &is_visible);
                                    } else {
                                        show_window(&w, &core, &is_visible);
                                    }
                                }
                            }
                        });
                    }),
                );
            }
        }
    })?;
    Ok(())
}

fn setup_window_callbacks(
    window: &LauncherWindow,
    core: &Rc<RefCell<LauncherCore>>,
    platform: &Arc<dyn PlatformServices>,
    is_visible: &Arc<AtomicBool>,
) {
    // Query changed callback.
    let core_clone = core.clone();
    let window_weak = window.as_weak();
    window.on_query_changed(move |query| {
        if let Some(w) = window_weak.upgrade() {
            update_results(&w, &core_clone, query.as_str());
        }
    });

    // Item activated callback.
    page::setup_callbacks(window, core, platform, is_visible);

    let core_clone = core.clone();
    let platform_clone = platform.clone();
    let window_weak = window.as_weak();
    let is_visible_clone = is_visible.clone();
    window.on_item_activated(move |idx| {
        if let Some(w) = window_weak.upgrade() {
            let results = w.get_results();
            if let Some(item) = results.row_data(idx as usize) {
                activate_item(
                    &w,
                    &core_clone,
                    &platform_clone,
                    &is_visible_clone,
                    &item.id,
                    &item.title,
                );
            }
        }
    });

    let core_clone = core.clone();
    let platform_clone = platform.clone();
    let window_weak = window.as_weak();
    let is_visible_clone = is_visible.clone();
    window.on_widget_activated(move || {
        let action = ACTIVE_WIDGET.with_borrow(|widget| {
            widget
                .as_ref()
                .map(|descriptor| descriptor.primary_action.clone())
        });
        if let (Some(w), Some(action)) = (window_weak.upgrade(), action) {
            run_action(&core_clone, &platform_clone, &action.target);
            core_clone
                .borrow()
                .widget_action_ran(&w.get_search_text(), &action.id);
            hide_window(&w, &is_visible_clone);
        }
    });

    // Escape pressed callback.
    let core_clone = core.clone();
    let window_weak = window.as_weak();
    let is_visible_clone = is_visible.clone();
    window.on_escape_pressed(move || {
        if let Some(w) = window_weak.upgrade()
            && !leave_page(&w, &core_clone)
        {
            hide_window(&w, &is_visible_clone);
        }
    });

    // Window drag callback.
    #[cfg(target_os = "windows")]
    let window_weak_drag = window.as_weak();
    window.on_drag_window(move || {
        #[cfg(target_os = "windows")]
        if let Some(w) = window_weak_drag.upgrade()
            && let Ok(handle) = w.window().window_handle().window_handle()
        {
            let _ = platform::windows::window::begin_drag_move(handle.as_raw());
        }
    });

    // Open Lumos popover callback.
    let window_weak = window.as_weak();
    window.on_open_lumos_popover(move || {
        if let Some(w) = window_weak.upgrade() {
            handle_open_lumos_popover(&w);
        }
    });

    // Open Actions popover callback.
    let core_clone = core.clone();
    let window_weak = window.as_weak();
    window.on_open_actions_popover(move || {
        if let Some(w) = window_weak.upgrade() {
            handle_open_actions_popover(&w, &core_clone);
        }
    });

    // Popover action triggered callback.
    let core_clone = core.clone();
    let platform_clone = platform.clone();
    let window_weak = window.as_weak();
    let is_visible_clone = is_visible.clone();
    window.on_popover_action_triggered(move |mode, action_id| {
        if let Some(w) = window_weak.upgrade() {
            handle_popover_action_triggered(
                &w,
                &core_clone,
                &platform_clone,
                &is_visible_clone,
                mode,
                action_id.as_str(),
            );
        }
    });

    // Popover search changed callback.
    let window_weak = window.as_weak();
    window.on_popover_search_changed(move |_mode, query| {
        if let Some(w) = window_weak.upgrade() {
            handle_popover_search_changed(&w, query.as_str());
        }
    });
}

fn parse_shortcut_keys(shortcut: &str) -> ModelRc<SharedString> {
    let keys: Vec<SharedString> = shortcut
        .split_whitespace()
        .map(SharedString::from)
        .collect();
    ModelRc::new(VecModel::from(keys))
}

fn handle_open_lumos_popover(window: &LauncherWindow) {
    let current_version = env!("CARGO_PKG_VERSION");
    let items = vec![
        PopoverItem {
            id: SharedString::from("settings"),
            title: SharedString::from("Settings"),
            shortcut: SharedString::from("Ctrl ,"),
            shortcut_keys: parse_shortcut_keys("Ctrl ,"),
            ..PopoverItem::default()
        },
        PopoverItem {
            id: SharedString::from("check-updates"),
            title: SharedString::from("Check for Updates"),
            subtitle: SharedString::from("Poll latest release on GitHub"),
            shortcut: SharedString::default(),
            shortcut_keys: ModelRc::default(),
            has_icon: false,
            icon: Image::default(),
        },
        PopoverItem {
            id: SharedString::from("copy-version"),
            title: SharedString::from("Copy Version Info"),
            subtitle: SharedString::from("Copy version string to clipboard"),
            shortcut: SharedString::from("Ctrl C"),
            shortcut_keys: parse_shortcut_keys("Ctrl C"),
            has_icon: false,
            icon: Image::default(),
        },
        PopoverItem {
            id: SharedString::from("quit"),
            title: SharedString::from("Quit Lumos"),
            subtitle: SharedString::from("Exit command palette"),
            shortcut: SharedString::from("Ctrl Q"),
            shortcut_keys: parse_shortcut_keys("Ctrl Q"),
            has_icon: false,
            icon: Image::default(),
        },
    ];

    UNFILTERED_POPOVER_ITEMS.with(|cell| {
        (*cell.borrow_mut()).clone_from(&items);
    });
    POPOVER_ACTION_SOURCE.with(|cell| {
        *cell.borrow_mut() = None;
    });
    window.set_popover_primary_title(SharedString::from(""));
    window.set_popover_primary_shortcut(SharedString::from(""));
    window.set_popover_primary_shortcut_keys(ModelRc::new(VecModel::default()));
    window.set_popover_primary_id(SharedString::from(""));

    let model = VecModel::default();
    for item in items {
        model.push(item);
    }

    window.set_popover_header_title(SharedString::from(format!("Lumos v{current_version}")));
    window.set_popover_mode(1);
    window.set_popover_items(ModelRc::new(model));
    window.set_popover_selected_index(0);
    window.set_popover_search_text(SharedString::from(""));
    window.set_popover_open(true);
}

/// Opens the item's page, or runs the item and closes the palette.
fn activate_item(
    window: &LauncherWindow,
    core: &Rc<RefCell<LauncherCore>>,
    platform: &Arc<dyn PlatformServices>,
    is_visible: &AtomicBool,
    id: &str,
    title: &str,
) {
    let page = current_page();
    if page.is_none() && run_host_command(window, is_visible, id) {
        return;
    }
    let activation = match page {
        Some(_) => Activation::Run,
        None => core.borrow().activation(id),
    };
    match activation {
        Activation::Page(view) => {
            open_page(window, core, view);
            return;
        }
        Activation::Form(view) => {
            page::open_form(window, core, view, None);
            return;
        }
        Activation::Complete(text) => {
            search_for(window, core, &text);
            return;
        }
        Activation::Run => {}
    }
    if let Some(view) = &page {
        let actions = core.borrow().view_actions(view, id);
        if let Some(primary) = actions.first() {
            page::run_action(window, core, platform, is_visible, view, id, &primary.id);
            return;
        }
    }

    let result = match page {
        Some(view) => {
            let ran = core.borrow().execute_view_item(&view, id);
            ran.map(|()| AfterAction::Close)
        }
        None => core.borrow().execute_item(id),
    };
    let after = result.unwrap_or_else(|e| {
        eprintln!("Failed to run {title}: {e}");
        AfterAction::Close
    });
    page::close_and_paste(window, platform, is_visible, &after);
}

fn open_page(window: &LauncherWindow, core: &Rc<RefCell<LauncherCore>>, view: ListView) {
    window.set_page_title(SharedString::from(view.title.as_str()));
    OPEN_PAGES.with_borrow_mut(|pages| {
        pages.push(OpenPage {
            view,
            parent_query: window.get_search_text(),
            filter: 0,
            form: None,
        });
    });
    window.set_search_text(SharedString::default());
    update_results(window, core, "");
}

/// Replaces the text of the search box, as if the user had typed it.
fn search_for(window: &LauncherWindow, core: &Rc<RefCell<LauncherCore>>, text: &str) {
    window.set_search_text(text.into());
    update_results(window, core, text);
    window.invoke_move_cursor_to_end();
}

fn close_pages(window: &LauncherWindow) {
    OPEN_PAGES.take();
    window.set_page_title(SharedString::default());
    window.set_form_open(false);
}

/// Commands that concern the application itself rather than a plugin.
fn run_host_command(window: &LauncherWindow, is_visible: &AtomicBool, id: &str) -> bool {
    match id {
        "lumos.system/settings" => {
            hide_window(window, is_visible);
            open_settings(window);
        }
        "lumos.system/quit" => {
            hide_window(window, is_visible);
            let _ = slint::quit_event_loop();
        }
        "lumos.applications/reindex-applications" => {
            hide_window(window, is_visible);
            if let Some(runtime) = RUNTIME_STATE.with_borrow(Clone::clone) {
                rediscover_applications(&runtime, window);
            }
        }
        _ => return false,
    }
    true
}

fn current_page() -> Option<ListView> {
    OPEN_PAGES.with_borrow(|pages| pages.last().map(|page| page.view.clone()))
}

/// Returns to the previous page and its query. `false` at the root.
fn leave_page(window: &LauncherWindow, core: &Rc<RefCell<LauncherCore>>) -> bool {
    let Some(left) = OPEN_PAGES.with_borrow_mut(Vec::pop) else {
        return false;
    };
    let title = current_page().map(|view| view.title).unwrap_or_default();
    window.set_page_title(SharedString::from(title));
    window.set_form_open(false);
    update_results(window, core, left.parent_query.as_str());
    window.set_search_text(left.parent_query);
    window.invoke_move_cursor_to_end();
    true
}

fn run_action(
    core: &Rc<RefCell<LauncherCore>>,
    platform: &Arc<dyn PlatformServices>,
    target: &ActionTarget,
) {
    let result = match target {
        ActionTarget::CopyToClipboard(text) => {
            platform.set_clipboard_text(text).map_err(|e| e.to_string())
        }
        ActionTarget::OpenUrl(url) => platform
            .launch_path(std::path::Path::new(url))
            .map_err(|e| e.to_string()),
        ActionTarget::RunCommand(id) => {
            let ran = core.borrow().execute_item(id);
            ran.map(drop).map_err(|e| e.to_string())
        }
        other => Err(format!("unsupported action {other:?}")),
    };
    if let Err(e) = result {
        eprintln!("Action failed: {e}");
    }
}

fn handle_open_actions_popover(window: &LauncherWindow, core: &Rc<RefCell<LauncherCore>>) {
    if page::open_actions_popover(window, core) {
        return;
    }
    let Ok(selected_idx) = usize::try_from(window.get_selected_index()) else {
        open_widget_actions_popover(window);
        return;
    };
    let results = window.get_results();
    let Some(item) = results.row_data(selected_idx) else {
        return;
    };

    POPOVER_ACTION_SOURCE.set(Some(PopoverActionSource::Item {
        id: item.id.clone(),
        icon_key: item.icon_key.clone(),
        title: item.title.clone(),
    }));

    let mut items = vec![
        PopoverItem {
            id: SharedString::from("open"),
            title: SharedString::from("Open Command"),
            subtitle: item.subtitle.clone(),
            shortcut: SharedString::from("Enter"),
            shortcut_keys: parse_shortcut_keys("Enter"),
            has_icon: item.has_icon,
            icon: item.icon.clone(),
        },
        PopoverItem {
            id: SharedString::from("copy-action"),
            title: SharedString::from("Copy Action Path"),
            subtitle: item.icon_key.clone(),
            shortcut: SharedString::from("Ctrl C"),
            shortcut_keys: parse_shortcut_keys("Ctrl C"),
            has_icon: false,
            icon: Image::default(),
        },
        PopoverItem {
            id: SharedString::from("copy-title"),
            title: SharedString::from("Copy Title"),
            subtitle: item.title.clone(),
            shortcut: SharedString::from("Ctrl Shift C"),
            shortcut_keys: parse_shortcut_keys("Ctrl Shift C"),
            has_icon: false,
            icon: Image::default(),
        },
    ];

    let path = std::path::Path::new(item.icon_key.as_str());
    if path.exists() {
        items.push(PopoverItem {
            id: SharedString::from("open-location"),
            title: SharedString::from("Open File Location"),
            subtitle: SharedString::from("Reveal in file manager"),
            shortcut: SharedString::from("Ctrl O"),
            shortcut_keys: parse_shortcut_keys("Ctrl O"),
            has_icon: false,
            icon: Image::default(),
        });
    }

    show_actions_popover(window, item.title.as_str(), items);
}

fn open_widget_actions_popover(window: &LauncherWindow) {
    let Some(descriptor) = ACTIVE_WIDGET.with_borrow(Clone::clone) else {
        return;
    };
    let mut actions = vec![descriptor.primary_action];
    actions.extend(descriptor.actions);

    let items = actions
        .iter()
        .map(|action| {
            let shortcut = action.shortcut.as_deref().unwrap_or_default();
            PopoverItem {
                id: SharedString::from(action.id.as_str()),
                title: SharedString::from(action.title.as_str()),
                subtitle: SharedString::default(),
                shortcut: SharedString::from(shortcut),
                shortcut_keys: parse_shortcut_keys(shortcut),
                has_icon: false,
                icon: Image::default(),
            }
        })
        .collect();

    POPOVER_ACTION_SOURCE.set(Some(PopoverActionSource::Widget(actions)));
    show_actions_popover(window, &descriptor.source_label, items);
}

fn show_actions_popover(window: &LauncherWindow, subject: &str, items: Vec<PopoverItem>) {
    if let Some(primary) = items.first() {
        window.set_popover_primary_title(primary.title.clone());
        window.set_popover_primary_shortcut(primary.shortcut.clone());
        window.set_popover_primary_shortcut_keys(primary.shortcut_keys.clone());
        window.set_popover_primary_id(primary.id.clone());
    }

    UNFILTERED_POPOVER_ITEMS.with(|cell| {
        (*cell.borrow_mut()).clone_from(&items);
    });

    let model = VecModel::default();
    for pop_item in items {
        model.push(pop_item);
    }

    window.set_popover_header_title(SharedString::from(format!("Actions for {subject}")));
    window.set_popover_mode(2);
    window.set_popover_items(ModelRc::new(model));
    window.set_popover_selected_index(0);
    window.set_popover_search_text(SharedString::from(""));
    window.set_popover_open(true);
}

fn handle_popover_search_changed(window: &LauncherWindow, query: &str) {
    let query_lower = query.to_lowercase();
    UNFILTERED_POPOVER_ITEMS.with(|cell| {
        let all_items = cell.borrow();
        let filtered: Vec<PopoverItem> = all_items
            .iter()
            .filter(|item| {
                query_lower.is_empty()
                    || item.title.as_str().to_lowercase().contains(&query_lower)
                    || item.subtitle.as_str().to_lowercase().contains(&query_lower)
            })
            .cloned()
            .collect();

        let model = VecModel::default();
        for item in filtered {
            model.push(item);
        }
        window.set_popover_items(ModelRc::new(model));
        window.set_popover_selected_index(0);
    });
}

fn handle_popover_action_triggered(
    window: &LauncherWindow,
    core: &Rc<RefCell<LauncherCore>>,
    platform: &Arc<dyn PlatformServices>,
    is_visible: &Arc<AtomicBool>,
    mode: i32,
    action_id: &str,
) {
    if mode == 1 {
        match action_id {
            "check-updates" => {
                let window_weak = window.as_weak();
                check_for_updates(move |result| {
                    if let Some(w) = window_weak.upgrade()
                        && w.get_popover_open()
                        && w.get_popover_mode() == 1
                    {
                        w.set_popover_header_title(SharedString::from(format!("Lumos — {result}")));
                    }
                });
            }
            "settings" => {
                hide_window(window, is_visible);
                open_settings(window);
            }
            "copy-version" => {
                let version_str = format!("Lumos v{}", env!("CARGO_PKG_VERSION"));
                if let Err(e) = platform.set_clipboard_text(&version_str) {
                    eprintln!("Failed to copy version info: {e}");
                }
                hide_window(window, is_visible);
            }
            "quit" => {
                hide_window(window, is_visible);
                let _ = slint::quit_event_loop();
            }
            _ => {}
        }
    } else if mode == page::FILTER_POPOVER {
        page::choose_filter(window, core, action_id);
    } else if mode == 2 {
        let Some(source) = POPOVER_ACTION_SOURCE.with(|cell| cell.borrow().clone()) else {
            return;
        };
        let (id, icon_key, title) = match source {
            PopoverActionSource::Item {
                id,
                icon_key,
                title,
            } => (id, icon_key, title),
            PopoverActionSource::Page { item_id } => {
                if let Some(view) = current_page() {
                    page::run_action(
                        window, core, platform, is_visible, &view, &item_id, action_id,
                    );
                }
                return;
            }
            PopoverActionSource::Widget(actions) => {
                if let Some(action) = actions.iter().find(|action| action.id == action_id) {
                    run_action(core, platform, &action.target);
                    core.borrow()
                        .widget_action_ran(&window.get_search_text(), &action.id);
                    hide_window(window, is_visible);
                }
                return;
            }
        };
        match action_id {
            "open" => {
                activate_item(window, core, platform, is_visible, &id, &title);
            }
            "copy-action" => {
                if let Err(e) = platform.set_clipboard_text(icon_key.as_str()) {
                    eprintln!("Failed to copy action path: {e}");
                }
                hide_window(window, is_visible);
            }
            "copy-title" => {
                if let Err(e) = platform.set_clipboard_text(title.as_str()) {
                    eprintln!("Failed to copy title: {e}");
                }
                hide_window(window, is_visible);
            }
            "open-location" => {
                let path = std::path::Path::new(icon_key.as_str());
                if path.exists()
                    && let Err(e) = platform.reveal_in_file_manager(path)
                {
                    eprintln!("Failed to reveal file location: {e}");
                }
                hide_window(window, is_visible);
            }
            _ => {}
        }
    }
}

const MAX_PAGE_ITEMS: usize = 200;

fn update_results(window: &LauncherWindow, core: &Rc<RefCell<LauncherCore>>, query: &str) {
    let (search_results, widget) = {
        let c = core.borrow();
        match current_page() {
            Some(_) if page::is_form_open() => (Vec::new(), None),
            Some(view) => {
                let filter = page::current_filter();
                (c.query_view(&view, query, filter, MAX_PAGE_ITEMS), None)
            }
            None => (c.query(query, 50), c.widget_sync(query)),
        }
    };
    let card = widget.as_ref().and_then(widget_card);
    let has_widget = card.is_some();
    window.set_has_widget(has_widget);
    window.set_widget(card.unwrap_or_default());
    ACTIVE_WIDGET.set(widget.filter(|_| has_widget));

    let mut pending_icon_paths = Vec::new();

    let mut slint_items: Vec<ResultItem> = ICON_CACHE.with(|cache_cell| {
        let mut cache = cache_cell.borrow_mut();
        search_results
            .into_iter()
            .map(|cmd| {
                let is_url =
                    cmd.action.starts_with("http://") || cmd.action.starts_with("https://");
                let exec_path = PathBuf::from(&cmd.action);
                let (icon, has_icon) = if cmd.action.is_empty() || is_url {
                    (Image::default(), false)
                } else if let Some(cached) = cache.get(&exec_path) {
                    if let Some(img) = cached {
                        (img.clone(), true)
                    } else {
                        (Image::default(), false)
                    }
                } else {
                    cache.insert(exec_path.clone(), None);
                    pending_icon_paths.push(exec_path);
                    (Image::default(), false)
                };

                ResultItem {
                    id: SharedString::from(cmd.id.as_str()),
                    title: SharedString::from(cmd.title.as_str()),
                    subtitle: SharedString::from(cmd.subtitle.as_str()),
                    icon_key: SharedString::from(cmd.action.as_str()),
                    icon,
                    has_icon,
                    icon_name: cmd.icon.unwrap_or_default().into(),
                    section: cmd.section.unwrap_or_default().into(),
                    top: 0.0,
                }
            })
            .collect()
    });

    page::lay_out_sections(window, &mut slint_items);
    let model = VecModel::default();
    for item in slint_items {
        model.push(item);
    }
    window.set_results(ModelRc::new(model));
    window.set_selected_index(if has_widget { -1 } else { 0 });
    page::refresh(window, core);

    // Send pending icon requests to worker thread queue
    if !pending_icon_paths.is_empty() {
        ICON_TX.with(|tx_cell| {
            if let Some(ref tx) = *tx_cell.borrow() {
                for path in pending_icon_paths {
                    let _ = tx.send(path);
                }
            }
        });
    }
}

fn widget_card(descriptor: &WidgetDescriptor) -> Option<WidgetCardData> {
    let WidgetLayout::SplitPanel {
        left_value,
        left_label,
        right_value,
        right_label,
    } = &descriptor.layout
    else {
        return None;
    };
    Some(WidgetCardData {
        source_label: SharedString::from(descriptor.source_label.as_str()),
        left_value: SharedString::from(left_value.as_str()),
        left_label: SharedString::from(left_label.as_str()),
        right_value: SharedString::from(right_value.as_str()),
        right_label: SharedString::from(right_label.as_str()),
        primary_title: SharedString::from(descriptor.primary_action.title.as_str()),
    })
}

fn hide_window(window: &LauncherWindow, is_visible: &AtomicBool) {
    window.set_popover_open(false);
    window.set_popover_search_text(SharedString::from(""));
    #[cfg(target_os = "windows")]
    if let Ok(handle) = window.window().window_handle().window_handle() {
        let _ = platform::windows::window::hide_window(handle.as_raw());
    } else {
        let _ = window.hide();
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window.hide();
    is_visible.store(false, Ordering::SeqCst);
}

fn show_window(window: &LauncherWindow, core: &Rc<RefCell<LauncherCore>>, is_visible: &AtomicBool) {
    window.set_popover_open(false);
    window.set_popover_search_text(SharedString::from(""));
    // Filling in a form often means going to another window to copy something.
    if !page::is_form_open() {
        close_pages(window);
        window.set_search_text(SharedString::default());
        update_results(window, core, "");
    }
    window.window().request_redraw();

    #[cfg(target_os = "windows")]
    if let Ok(handle) = window.window().window_handle().window_handle() {
        let _ = platform::windows::window::show_and_focus_window(handle.as_raw());
    } else {
        let _ = window.show();
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window.show();
    is_visible.store(true, Ordering::SeqCst);
}

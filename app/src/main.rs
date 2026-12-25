//! Lumos application binary main entry point.

// A console program opened from Explorer gets a terminal window of its own.
#![windows_subsystem = "windows"]

slint::include_modules!();

mod exchange_rates;
mod grid;
mod home_row;
mod hotkeys;
mod icons;
mod page;
mod palette;
mod plugins;
mod settings_window;
mod theme;

use api::SettingsApi;
use hotkeys::Hotkeys;
use launcher::plugins::calculator::ExchangeRates;
use launcher::plugins::clipboard::{ClipboardHistory, ClipboardRecorder};
use launcher::{HostServices, LauncherCore, PluginSettings};
use palette::{Palette, update_results};
use raw_window_handle::HasWindowHandle;
use runtime::{FileSelection, FileStorage, LumosRuntime, SettingsFile};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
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
    static ICON_CACHE: RefCell<HashMap<IconRequest, Option<Image>>> = RefCell::new(HashMap::new());
    static ICON_TX: RefCell<Option<Sender<IconRequest>>> = const { RefCell::new(None) };
    static HOTKEYS: RefCell<Option<Rc<Hotkeys>>> = const { RefCell::new(None) };
    static SETTINGS: RefCell<Option<Arc<dyn SettingsApi>>> = const { RefCell::new(None) };
    #[cfg(target_os = "windows")]
    static TRAY_ICON: RefCell<Option<platform::windows::tray::SystemTrayIcon>> = const { RefCell::new(None) };
}

const SMALL_ICON_SIZE: i32 = 32;
const LARGE_ICON_SIZE: i32 = 96;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct IconRequest {
    path: PathBuf,
    size: i32,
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
    if std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == plugin_host::WORKER_ARGUMENT)
    {
        plugin_host::run_worker()?;
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    use_terminal_of_parent();
    // Slint 1.17 decides this before it has a surface to ask, and then draws
    // the whole window for every change unless told here.
    // SAFETY: No other thread runs yet that could read the environment.
    unsafe { std::env::set_var("SLINT_SKIA_PARTIAL_RENDERING", "1") };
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
        plugins_folder: plugins::folder(),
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
    icons::provide(&window.global());

    rediscover_applications(&runtime, &window);
    refresh_file_index(&runtime, &core.borrow());

    // Single runtime-owned platform instance (plan §3.2, §4 bootstrap
    // exception: host-level window lifecycle and hotkey concerns).
    let platform = runtime.platform_services().clone();
    let is_visible = Arc::new(AtomicBool::new(false));

    init_icon_worker(&window);
    init_updater();

    SETTINGS.set(Some(settings.clone()));
    theme::refresh(&window, settings.as_ref(), platform.as_ref());
    let palette = Palette {
        window: window.as_weak(),
        core: core.clone(),
        platform: platform.clone(),
        is_visible: is_visible.clone(),
    };
    plugins::prepare(&window, &platform, &is_visible);
    setup_backdrop_and_handlers(&window, &palette)?;
    update_results(&window, &core, "");
    palette::setup_callbacks(&window, &palette);
    let hotkeys = Rc::new(Hotkeys::new(platform, settings, palette));
    hotkeys.reload();
    println!("Lumos is running. Shortcut: {}", hotkeys.palette_hotkey());
    HOTKEYS.set(Some(hotkeys));
    slint::invoke_from_event_loop(plugins::rescan)?;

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
    let themed = window.as_weak();
    let platform = runtime.platform_services().clone();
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
        apply_theme: Box::new(move || {
            let settings = SETTINGS.with_borrow(Clone::clone);
            if let (Some(window), Some(settings)) = (themed.upgrade(), settings) {
                theme::refresh(&window, settings.as_ref(), platform.as_ref());
            }
        }),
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
    let (icon_tx, icon_rx) = channel::<IconRequest>();
    ICON_TX.set(Some(icon_tx));

    let weak = window.as_weak();
    std::thread::spawn(move || {
        // COM is required by the icon extractor on Windows; guard it so
        // CoUninitialize only runs when CoInitializeEx succeeded.
        #[cfg(target_os = "windows")]
        let _com_guard = platform::windows::icon_extractor::ComGuard::new();

        while let Ok(request) = icon_rx.recv() {
            #[cfg(target_os = "windows")]
            let icon = platform::windows::icon_extractor::extract_app_icon_rgba(
                &request.path,
                request.size,
            )
            .map(|icon| (icon.width, icon.height, icon.rgba));
            #[cfg(not(target_os = "windows"))]
            let icon: Option<(u32, u32, Vec<u8>)> = None;

            if let Some((width, height, rgba)) = icon
                && (width * height * 4) as usize == rgba.len()
            {
                let _ = weak.upgrade_in_event_loop(move |window| {
                    let image = Image::from_rgba8(
                        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, width, height),
                    );
                    palette::icon_arrived(&window, &request, &image);
                    ICON_CACHE.with_borrow_mut(|cache| cache.insert(request, Some(image)));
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
    palette: &Palette,
) -> Result<(), slint::EventLoopError> {
    let (platform, is_visible) = (palette.platform.clone(), palette.is_visible.clone());
    window.as_weak().upgrade_in_event_loop(move |window| {
        let Some(palette) = Palette::on_event_loop(&window, platform, is_visible) else {
            return;
        };
        let window_handle = window.window().window_handle();
        let Ok(handle) = window_handle.window_handle() else {
            return;
        };
        let handle = handle.as_raw();

        #[cfg(target_os = "windows")]
        {
            if let Err(e) = realize_hidden_window(&window, handle) {
                eprintln!("Failed to prepare window: {e}");
            }
            let settings = SETTINGS.with_borrow(Clone::clone);
            if settings.is_none_or(|s| settings_window::shows_tray_icon(s.as_ref())) {
                set_tray_icon(&window, true);
            }
        }

        let backdrop = palette.platform.apply_window_vibrancy(handle);
        if let Err(e) = &backdrop {
            eprintln!("Failed to apply window vibrancy: {e}");
        }
        let has_backdrop = backdrop.is_ok_and(|b| b != platform::WindowBackdrop::Solid);
        window.set_backdrop_active(has_backdrop);
        if let Some(settings) = SETTINGS.with_borrow(Clone::clone) {
            theme::forget_applied();
            theme::refresh(&window, settings.as_ref(), palette.platform.as_ref());
        }

        #[cfg(target_os = "windows")]
        connect_native_events(handle, &window, &palette);
    })
}

/// Windows calls these on its own terms, so they hand over to the event loop.
#[cfg(target_os = "windows")]
fn connect_native_events(
    handle: raw_window_handle::RawWindowHandle,
    window: &LauncherWindow,
    palette: &Palette,
) {
    // The callbacks must be shareable between threads, which the core is not.
    let on_event = |action: fn(&Palette, &LauncherWindow)| {
        let weak = window.as_weak();
        let (platform, is_visible) = (palette.platform.clone(), palette.is_visible.clone());
        Box::new(move || {
            let (platform, is_visible) = (platform.clone(), is_visible.clone());
            let _ = weak.upgrade_in_event_loop(move |window| {
                if let Some(palette) = Palette::on_event_loop(&window, platform, is_visible) {
                    action(&palette, &window);
                }
            });
        })
    };
    let hide = on_event(Palette::hide);
    let toggle = on_event(|palette, window| {
        if palette.is_visible.load(std::sync::atomic::Ordering::SeqCst) {
            palette.hide(window);
        } else {
            palette.show(window);
        }
    });
    let _ = platform::windows::window::setup_focus_loss_handler(handle, hide);
    let _ = platform::windows::window::setup_tray_click_handler(handle, toggle);
}

// A console program opened from Explorer gets a terminal window of its own.
#![windows_subsystem = "windows"]

slint::include_modules!();

mod exchange_rates;
mod grid;
mod home_row;
mod hotkeys;
mod icons;
#[cfg(target_os = "windows")]
mod instance;
#[cfg(target_os = "windows")]
mod little_window;
#[cfg(target_os = "windows")]
mod messages;
mod page;
mod palette;
mod place;
mod plugins;
mod progress;
mod settings_window;
mod skin;
mod theme;
#[cfg(target_os = "windows")]
mod tray_menu;
mod updates;

use api::SettingsApi;
use hotkeys::Hotkeys;
use launcher::plugins::calculator::ExchangeRates;
use launcher::plugins::clipboard::{self, ClipboardHistory, ClipboardRecorder, Limits};
use launcher::{HostServices, LauncherCore, PluginSettings};
use palette::{Palette, update_in_place, update_results};
use raw_window_handle::HasWindowHandle;
use runtime::{CrawlScope, FileStorage, LumosRuntime, SecretFiles, SettingsFile, data_folder};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use updates::Updates;

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::collections::HashMap;
use std::path::PathBuf;

thread_local! {
    static CORE_STATE: RefCell<Option<Rc<RefCell<LauncherCore>>>> = const { RefCell::new(None) };
    static RUNTIME_STATE: RefCell<Option<Rc<LumosRuntime>>> = const { RefCell::new(None) };
    static ICON_CACHE: RefCell<HashMap<IconRequest, Option<Image>>> = RefCell::new(HashMap::new());
    static ICON_TX: RefCell<Option<Sender<IconRequest>>> = const { RefCell::new(None) };
    static HOTKEYS: RefCell<Option<Rc<Hotkeys>>> = const { RefCell::new(None) };
    static SETTINGS: RefCell<Option<Arc<dyn SettingsApi>>> = const { RefCell::new(None) };
    static UPDATES: RefCell<Option<Rc<Updates>>> = const { RefCell::new(None) };
    #[cfg(target_os = "windows")]
    static TRAY_ICON: RefCell<Option<platform::windows::tray::SystemTrayIcon>> = const { RefCell::new(None) };
}

const TIDY_INTERVAL: Duration = Duration::from_secs(10 * 60);
const SMALL_ICON_SIZE: i32 = 32;
const LARGE_ICON_SIZE: i32 = 96;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct IconRequest {
    path: PathBuf,
    size: i32,
}

/// Lets messages and Ctrl+C work when Lumos is started from a terminal.
#[cfg(target_os = "windows")]
fn use_terminal_of_parent() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: Fails without effect when the parent has no console.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

fn keep_rates_current(
    rates: Arc<ExchangeRates>,
    storage: Arc<FileStorage>,
    settings: Arc<dyn SettingsApi>,
) {
    let calculator = launcher::plugins::calculator::manifest();
    let calculator = PluginSettings::new(settings, &calculator);
    exchange_rates::keep_current(rates, storage, move || {
        calculator.is_enabled() && calculator.boolean("update_exchange_rates")
    });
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
    let opens = !std::env::args_os().any(|argument| argument == platform::BACKGROUND_ARGUMENT);
    #[cfg(target_os = "windows")]
    let Some(_instance) = instance::Instance::acquire() else {
        if opens {
            instance::request_open();
        }
        return Ok(());
    };

    println!("Starting Lumos Command Palette...");

    let runtime = Rc::new(LumosRuntime::new());
    let storage = Arc::new(FileStorage::open_default());
    let rates = Arc::new(ExchangeRates::at_home(
        runtime.platform_services().currency(),
    ));
    let settings: Arc<dyn SettingsApi> =
        Arc::new(SettingsFile::open(&data_folder().join("settings.toml")));
    let clipboard_history = open_clipboard_history(&runtime, storage.clone(), &settings);
    let updates = Rc::new(Updates::start());
    let core = Rc::new(RefCell::new(LauncherCore::new(HostServices {
        applications: runtime.clone(),
        file_search: runtime.clone(),
        windows: runtime.clone(),
        windows_settings: runtime.clone(),
        browser: runtime.clone(),
        clipboard: runtime.clone(),
        storage: storage.clone(),
        exchange_rates: rates.clone(),
        clipboard_history: clipboard_history.clone(),
        settings: settings.clone(),
        updates: updates.clone(),
        computer: Arc::new(runtime.computer()),
        wake: Arc::new(|| {
            let _ = slint::invoke_from_event_loop(plugins::tell_news);
        }),
        plugins_folder: plugins::folder(),
        check_permissions: plugins::check_permissions,
    })));
    record_clipboard(&runtime, clipboard_history, settings.clone());
    keep_rates_current(rates, storage, settings.clone());
    CORE_STATE.set(Some(core.clone()));
    UPDATES.set(Some(updates));
    RUNTIME_STATE.set(Some(runtime.clone()));

    // A new window must not take the focus from what the user is doing; those
    // that may ask for it.
    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|attributes| attributes.with_active(false))
        .select()?;
    let window = LauncherWindow::new()?;
    icons::provide(&window.global());
    icons::provide_drawing(&window.global());

    rediscover_applications(&runtime, &window);
    refresh_file_index(&runtime, &core.borrow());
    read_windows_settings(&runtime, &core.borrow(), &window);

    let platform = runtime.platform_services().clone();
    let is_visible = Arc::new(AtomicBool::new(false));

    init_icon_worker(&window);

    SETTINGS.set(Some(settings.clone()));
    theme::refresh(&window, settings.as_ref(), platform.as_ref());
    let palette = Palette {
        window: window.as_weak(),
        core: core.clone(),
        platform: platform.clone(),
        is_visible: is_visible.clone(),
    };
    plugins::prepare(&window, &platform, &is_visible);
    if platform.launches_at_login() {
        // The entry of an older version does not keep Lumos in the background.
        let _ = platform.set_launch_at_login(true);
    }
    setup_backdrop_and_handlers(&window, &palette, opens)?;
    update_results(&window, &core, "");
    palette::setup_callbacks(&window, &palette);
    let _theme_timer = theme::follow_changes(palette.clone());
    let hotkeys = Rc::new(Hotkeys::new(platform.clone(), settings, palette));
    hotkeys.reload();
    println!("Lumos is running. Shortcut: {}", hotkeys.palette_hotkey());
    HOTKEYS.set(Some(hotkeys));
    platform.watch_foreground(Box::new(|foreground| {
        let _ = slint::invoke_from_event_loop(|| {
            if let Some(hotkeys) = HOTKEYS.with_borrow(Clone::clone) {
                hotkeys.follow_foreground(foreground);
            }
        });
    }));
    slint::invoke_from_event_loop(plugins::rescan)?;

    slint::run_event_loop_until_quit()?;
    #[cfg(target_os = "windows")]
    TRAY_ICON.take();
    if let Some(hotkeys) = HOTKEYS.take() {
        hotkeys.release();
    }
    updates::install_on_exit();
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
    core.take_over_uses(runtime.take_former_uses());
    let scope = CrawlScope {
        roots: settings.list("folders").iter().map(PathBuf::from).collect(),
        ignored_names: settings.list("ignored_names"),
        include_hidden: settings.boolean("include_hidden"),
    };
    let Some(changes) = runtime.crawl_files_async(scope) else {
        return;
    };
    std::thread::spawn(move || {
        if changes.recv() != Ok(true) {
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
    match platform::windows::tray::SystemTrayIcon::create(handle.as_raw()) {
        Ok(icon) => TRAY_ICON.set(Some(icon)),
        Err(e) => eprintln!("Failed to create tray icon: {e}"),
    }
}

#[cfg(not(target_os = "windows"))]
fn set_tray_icon(_window: &LauncherWindow, _shown: bool) {}

fn open_settings(window: &LauncherWindow) {
    let (Some(core), Some(runtime), Some(hotkeys), Some(settings), Some(updates)) = (
        CORE_STATE.with_borrow(Clone::clone),
        RUNTIME_STATE.with_borrow(Clone::clone),
        HOTKEYS.with_borrow(Clone::clone),
        SETTINGS.with_borrow(Clone::clone),
        UPDATES.with_borrow(Clone::clone),
    ) else {
        return;
    };
    let weak = window.as_weak();
    let themed = window.as_weak();
    let platform = runtime.platform_services().clone();
    let opened = settings_window::open(move || settings_window::Host {
        updates,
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

/// Reads what was kept in the background, for which the page waits, and then
/// takes out what gets too old even if nobody uses Lumos.
fn open_clipboard_history(
    runtime: &LumosRuntime,
    storage: Arc<FileStorage>,
    settings: &Arc<dyn SettingsApi>,
) -> Arc<ClipboardHistory> {
    let files = SecretFiles::open("clipboard", runtime.platform_services().clone());
    let limits = Limits::of(&PluginSettings::new(
        settings.clone(),
        &clipboard::manifest(),
    ));
    let history = Arc::new(ClipboardHistory::new(Arc::new(files), limits));
    let (started, has_started) = channel();
    let loading = history.clone();
    std::thread::spawn(move || {
        loading.load(storage.as_ref(), || {
            let _ = started.send(());
        });
        loop {
            std::thread::sleep(TIDY_INTERVAL);
            loading.tidy();
        }
    });
    let _ = has_started.recv();
    history
}

fn record_clipboard(
    runtime: &LumosRuntime,
    history: Arc<ClipboardHistory>,
    settings: Arc<dyn SettingsApi>,
) {
    let recorder = Arc::new(ClipboardRecorder::new(history, settings));
    let recording = recorder.clone();
    runtime.watch_clipboard(
        move || recording.is_recording(),
        move |content, source| recorder.copied(content, source),
    );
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
    RUNTIME_STATE.with(|runtime_cell| {
        if let Some(runtime) = runtime_cell.borrow().as_ref() {
            runtime.apply_discovered(apps);
        }
    });
    // An application can have a shortcut, which was unknown until now.
    if let Some(hotkeys) = HOTKEYS.with_borrow(Clone::clone) {
        hotkeys.follow_commands();
    }
    if let Some(w) = window.upgrade() {
        CORE_STATE.with(|core_cell| {
            if let Some(core) = core_cell.borrow().as_ref() {
                update_in_place(&w, core, true);
            }
        });
    }
}

fn read_windows_settings(runtime: &LumosRuntime, core: &LauncherCore, window: &LauncherWindow) {
    let manifest = core.manifest(launcher::plugins::windows_settings::ID);
    if !manifest.is_some_and(|manifest| core.settings_of(manifest).is_enabled()) {
        return;
    }
    let read = runtime.read_windows_settings_async();
    let window = window.as_weak();
    std::thread::spawn(move || {
        if let Ok(settings) = read.recv() {
            let _ =
                slint::invoke_from_event_loop(move || apply_windows_settings(&window, settings));
        }
    });
}

fn apply_windows_settings(
    window: &slint::Weak<LauncherWindow>,
    settings: Vec<api::WindowsSetting>,
) {
    if let Some(runtime) = RUNTIME_STATE.with_borrow(Clone::clone) {
        runtime.apply_windows_settings(settings);
    }
    if let (Some(window), Some(core)) = (window.upgrade(), CORE_STATE.with_borrow(Clone::clone)) {
        update_in_place(&window, &core, true);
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
            let icon =
                platform::windows::icon_extractor::extract_app_icon(&request.path, request.size)
                    .map(|icon| (icon.width, icon.height, icon.pixels));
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
    opens: bool,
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
            platform::windows::hotkey::stop_raw_input();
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
        if opens {
            palette.show(&window);
        }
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
    instance::on_open_request(on_event(Palette::show));
    let leave = on_event(Palette::leave);
    let toggle = on_event(Palette::toggle_from_tray);
    let _ = platform::windows::window::setup_focus_loss_handler(handle, leave);
    let menu = on_event(tray_menu::open);
    let _ = platform::windows::window::setup_tray_click_handlers(handle, toggle, menu);
}

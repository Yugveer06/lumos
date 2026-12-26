//! Brings installed plugins into Lumos, and what they report into the palette.

use crate::palette::Palette;
use crate::{CORE_STATE, HOTKEYS, LauncherWindow, RUNTIME_STATE, SETTINGS, settings_window};
use api::{BrowserApi, ClipboardApi, PluginManifest, SettingsApi, SettingsFieldType};
use launcher::PluginSettings;
use launcher::plugin_registry::RegisteredPlugin;
use launcher::plugins::installed::scan;
use platform::PlatformServices;
use plugin_host::{HostActions, Permissions, ScriptPlugin};
use serde_json::json;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

type Stamp = Vec<(PathBuf, Option<SystemTime>)>;

thread_local! {
    static FOLDERS: RefCell<HashMap<String, PathBuf>> = RefCell::new(HashMap::new());
    static HOST: RefCell<Option<Rc<HostActions>>> = const { RefCell::new(None) };
    /// The plugin folders as they were when they were read last.
    static KNOWN: RefCell<Option<Stamp>> = const { RefCell::new(None) };
}

pub fn folder() -> PathBuf {
    runtime::data_folder().join("plugins")
}

/// Of an installed plugin.
pub fn folder_of(plugin_id: &str) -> Option<PathBuf> {
    FOLDERS.with_borrow(|folders| folders.get(plugin_id).cloned())
}

pub fn check_permissions(names: &[String]) -> Result<(), String> {
    Permissions::parse(names).map(drop)
}

/// Call once, before [`rescan`].
pub fn prepare(
    window: &LauncherWindow,
    platform: &Arc<dyn PlatformServices>,
    is_visible: &Arc<AtomicBool>,
) {
    let Some(runtime) = RUNTIME_STATE.with_borrow(Clone::clone) else {
        return;
    };
    let Ok(worker) = std::env::current_exe() else {
        return;
    };
    let explained = |e: &dyn std::fmt::Display| e.to_string();
    let (browser, clipboard) = (runtime.clone(), runtime);
    let files = platform.clone();
    let (weak, platform, is_visible) = (window.as_weak(), platform.clone(), is_visible.clone());
    let host = HostActions {
        open_url: Box::new(move |url| browser.open_url(url).map_err(|e| explained(&e))),
        copy: Box::new(move |text| clipboard.set_text(text).map_err(|e| explained(&e))),
        reveal: Box::new(move |path| {
            let shown = files.reveal_in_file_manager(path);
            shown.map_err(|e| explained(&e))
        }),
        launch: Box::new(launch),
        on_news: Arc::new(move || {
            let (platform, is_visible) = (platform.clone(), is_visible.clone());
            let _ = weak.upgrade_in_event_loop(move |window| {
                if let Some(palette) = Palette::on_event_loop(&window, platform, is_visible) {
                    palette.show_news(&window);
                }
            });
        }),
        worker,
    };
    HOST.set(Some(Rc::new(host)));
}

/// Shows what providers have to say, as after an answer of a plugin.
pub fn tell_news() {
    if let Some(host) = HOST.with_borrow(Clone::clone) {
        (host.on_news)();
    }
}

fn launch(program: &Path, arguments: &[String]) -> Result<(), String> {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(home) = std::env::var_os("USERPROFILE") {
        command.current_dir(home);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map(drop)
        .map_err(|e| format!("{} could not be started: {e}", program.display()))
}

fn stamp() -> Stamp {
    let entries = std::fs::read_dir(folder()).into_iter().flatten().flatten();
    let mut stamp: Stamp = entries
        .map(|entry| {
            let manifest = entry.path().join("plugin.toml");
            let changed = manifest.metadata().and_then(|file| file.modified()).ok();
            (entry.path(), changed)
        })
        .collect();
    stamp.sort();
    stamp
}

/// Notices plugins that were added, changed or removed.
pub fn rescan() {
    let stamp = stamp();
    if KNOWN.with_borrow(|known| known.as_ref() == Some(&stamp)) {
        return;
    }
    KNOWN.set(Some(stamp));
    let (Some(core), Some(settings), Some(host), Some(runtime)) = (
        CORE_STATE.with_borrow(Clone::clone),
        SETTINGS.with_borrow(Clone::clone),
        HOST.with_borrow(Clone::clone),
        RUNTIME_STATE.with_borrow(Clone::clone),
    ) else {
        return;
    };
    let platform = runtime.platform_services();
    let found = scan(&folder(), check_permissions);
    let plugins = found
        .into_iter()
        .filter_map(|installed| {
            let manifest = installed
                .manifest
                .inspect_err(|e| eprintln!("{}: {e}", installed.folder.display()))
                .ok()?;
            FOLDERS.with_borrow_mut(|folders| {
                folders.insert(manifest.id.clone(), installed.folder.clone());
            });
            let storage = format!("plugin-{}.json", manifest.id);
            let provider = ScriptPlugin::new(
                manifest.clone(),
                installed.folder,
                runtime::data_folder().join("storage").join(storage),
                Box::new(values(&settings, platform.clone(), &manifest)),
                host.clone(),
            );
            let provider = provider
                .inspect_err(|e| eprintln!("{}: {e}", manifest.id))
                .ok()?;
            Some(RegisteredPlugin {
                manifest,
                provider: Box::new(provider),
            })
        })
        .collect();
    core.borrow_mut().replace_installed(plugins);
    if let Some(hotkeys) = HOTKEYS.with_borrow(Clone::clone) {
        hotkeys.follow_commands();
    }
    settings_window::refresh();
}

/// The plugin's settings as they are at the time of asking.
fn values(
    settings: &Arc<dyn SettingsApi>,
    platform: Arc<dyn PlatformServices>,
    manifest: &PluginManifest,
) -> impl Fn() -> serde_json::Map<String, serde_json::Value> + use<> {
    let fields = manifest.settings.iter().flat_map(|schema| &schema.fields);
    let fields: Vec<_> = fields
        .map(|field| {
            let is_secret = field.field_type == SettingsFieldType::Password;
            (field.key.clone(), is_secret)
        })
        .collect();
    let settings = PluginSettings::new(settings.clone(), manifest);
    move || {
        let entries = fields.iter().map(|(key, is_secret)| {
            let value = if *is_secret {
                json!(platform.decrypt(&settings.text(key)).unwrap_or_default())
            } else {
                settings.value(key)
            };
            (key.clone(), value)
        });
        entries.collect()
    }
}

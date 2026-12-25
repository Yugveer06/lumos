//! Windows Start Menu application indexer & `.lnk` shortcut crawler.

use super::icon_extractor::{ComGuard, resolve_lnk_target};
use super::{APPS_FOLDER, wide};
use crate::{AppType, DiscoveredApp, START_MENU_ID};
use std::env;
use std::path::{Path, PathBuf};

pub fn discover_start_menu_apps() -> Vec<DiscoveredApp> {
    let mut apps = Vec::new();
    let mut search_dirs = Vec::new();

    if let Ok(appdata) = env::var("APPDATA") {
        search_dirs.push(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(programdata) = env::var("PROGRAMDATA") {
        search_dirs.push(PathBuf::from(programdata).join(r"Microsoft\Windows\Start Menu\Programs"));
    }

    for dir in search_dirs {
        scan_dir_for_shortcuts(&dir, &mut apps);
    }

    add_store_apps(&mut apps);
    add_system_tools(&mut apps);

    // Deduplicate apps by name after sorting. Name-based (not id-based)
    // deliberately: the same app appears under %APPDATA% and %PROGRAMDATA%
    // shortcuts and again as a hard-coded UWP entry. Sorting first keeps the
    // user-scope (%APPDATA%) entry as the survivor. Cost: two distinct apps
    // that share a name (e.g. two "Calculator"s) collapse to one.
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));

    apps
}

fn scan_dir_for_shortcuts(dir: &Path, apps: &mut Vec<DiscoveredApp>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_dir_for_shortcuts(&path, apps);
        } else if matches!(path.extension(), Some(ext) if ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("exe"))
        {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();

            // Skip uninstallers and helpers
            let lower_stem = stem.to_lowercase();
            if lower_stem.contains("uninstall")
                || lower_stem.contains("help")
                || lower_stem.contains("readme")
            {
                continue;
            }

            let exec_path = if matches!(path.extension(), Some(ext) if ext.eq_ignore_ascii_case("lnk"))
            {
                resolve_lnk_target(&path).unwrap_or_else(|| path.clone())
            } else {
                path.clone()
            };

            let id = format!("{START_MENU_ID}{}", path.to_string_lossy());
            apps.push(DiscoveredApp {
                id,
                name: stem.to_string(),
                exec_path,
                icon_path: None,
                app_type: AppType::Win32,
            });
        }
    }
}

fn add_system_tools(apps: &mut Vec<DiscoveredApp>) {
    let system_apps = [
        ("Command Prompt", r"C:\Windows\System32\cmd.exe"),
        (
            "PowerShell",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        ),
        ("Notepad", r"C:\Windows\System32\notepad.exe"),
        ("Calculator", r"C:\Windows\System32\calc.exe"),
        ("Task Manager", r"C:\Windows\System32\Taskmgr.exe"),
        ("Control Panel", r"C:\Windows\System32\control.exe"),
        ("Registry Editor", r"C:\Windows\regedit.exe"),
    ];

    for (name, path_str) in system_apps {
        let path = PathBuf::from(path_str);
        if path.exists() {
            apps.push(DiscoveredApp {
                id: format!("sys:{name}"),
                name: name.to_string(),
                exec_path: path,
                icon_path: None,
                app_type: AppType::Win32,
            });
        }
    }
}

/// Whether Windows finds this app of the Store.
fn is_installed(aumid: &str) -> bool {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHParseDisplayName;

    let name = wide(format!("{APPS_FOLDER}{aumid}"));
    let mut found = std::ptr::null_mut();
    // SAFETY: The name is null-terminated, and the list written is freed once.
    unsafe {
        let result = SHParseDisplayName(
            name.as_ptr(),
            std::ptr::null_mut(),
            &raw mut found,
            0,
            std::ptr::null_mut(),
        );
        CoTaskMemFree(found.cast_const().cast());
        result >= 0
    }
}

fn add_store_apps(apps: &mut Vec<DiscoveredApp>) {
    let default_uwps = [
        (
            "Windows Terminal",
            "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
        ),
        (
            "Settings",
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
        ),
        (
            "Calculator",
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
        ),
        ("Snipping Tool", "Microsoft.ScreenSketch_8wekyb3d8bbwe!App"),
        (
            "Microsoft Store",
            "Microsoft.WindowsStore_8wekyb3d8bbwe!App",
        ),
        (
            "Windows Photos",
            "Microsoft.Windows.Photos_8wekyb3d8bbwe!App",
        ),
        (
            "Windows Camera",
            "Microsoft.WindowsCamera_8wekyb3d8bbwe!App",
        ),
        (
            "Clock & Alarms",
            "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App",
        ),
    ];

    let _com = ComGuard::new();
    for (name, aumid) in default_uwps {
        if is_installed(aumid) {
            apps.push(DiscoveredApp {
                id: format!("uwp:{aumid}"),
                name: name.to_string(),
                // `launch_path` hands such an address to Explorer.
                exec_path: PathBuf::from(format!("{APPS_FOLDER}{aumid}")),
                icon_path: None,
                app_type: AppType::Uwp,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_installed_store_apps_are_found() {
        let _com = ComGuard::new();
        let settings =
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
        assert!(is_installed(settings));
        assert!(!is_installed("Lumos.NoSuchApp_8wekyb3d8bbwe!App"));
    }
}

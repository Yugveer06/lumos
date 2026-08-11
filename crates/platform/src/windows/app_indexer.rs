//! Windows Start Menu application indexer & `.lnk` shortcut crawler.

use crate::{AppType, DiscoveredApp};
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
    if let Ok(allusers) = env::var("ALLUSERSPROFILE") {
        let p = PathBuf::from(allusers).join(r"Microsoft\Windows\Start Menu\Programs");
        if !search_dirs.contains(&p) {
            search_dirs.push(p);
        }
    }

    for dir in search_dirs {
        if dir.exists() {
            scan_dir_for_shortcuts(&dir, &mut apps);
        }
    }

    // Scan for UWP / MSIX applications
    scan_uwp_apps(&mut apps);

    // Also add system tools if available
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
                super::icon_extractor::resolve_lnk_target(&path).unwrap_or_else(|| path.clone())
            } else {
                path.clone()
            };

            let id = format!("win32:{}", path.to_string_lossy());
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

fn scan_uwp_apps(apps: &mut Vec<DiscoveredApp>) {
    add_default_uwp_apps(apps);
}

fn add_default_uwp_apps(apps: &mut Vec<DiscoveredApp>) {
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

    for (name, aumid) in default_uwps {
        let id = format!("uwp:{aumid}");
        if !apps
            .iter()
            .any(|a| a.id == id || a.name.eq_ignore_ascii_case(name))
        {
            apps.push(DiscoveredApp {
                id,
                name: name.to_string(),
                // Stored as a shell: URI, not an executable path. `launch_path`
                // handles the `shell:AppsFolder\` prefix by launching through
                // `explorer.exe` (see platform/src/windows/mod.rs).
                exec_path: PathBuf::from(format!("shell:AppsFolder\\{aumid}")),
                icon_path: None,
                app_type: AppType::Uwp,
            });
        }
    }
}

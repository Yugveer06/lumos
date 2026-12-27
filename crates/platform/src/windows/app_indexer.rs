//! Windows Start Menu application indexer & `.lnk` shortcut crawler.

use super::com::Object;
use super::icon_extractor::{ComGuard, resolve_lnk_target};
use super::{APPS_FOLDER, wide};
use crate::{AppType, DiscoveredApp, START_MENU_ID};
use std::env;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr;
use windows_sys::Win32::Foundation::S_OK;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    SHCreateItemFromParsingName, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows_sys::core::{GUID, HRESULT};

static IID_SHELL_ITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
static IID_ENUM_SHELL_ITEMS: GUID = GUID::from_u128(0x70629033_e363_4a28_a567_0db78006e6d7);
static BHID_ENUM_ITEMS: GUID = GUID::from_u128(0x94f60519_2850_4924_aa5a_d15e84868039);

/// Positions in the tables of the interfaces.
const NEXT: usize = 3;
const BIND_TO_HANDLER: usize = 3;
const GET_DISPLAY_NAME: usize = 5;

type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT;
type BindToHandler = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    *const GUID,
    *const GUID,
    *mut *mut c_void,
) -> HRESULT;
type GetDisplayName = unsafe extern "system" fn(*mut c_void, SIGDN, *mut *mut u16) -> HRESULT;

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
    // shortcuts and again as an app of the Store. Sorting first keeps the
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

/// Everything that Windows lists as an app. Those of the Store have no shortcut
/// in the Start Menu.
fn add_store_apps(apps: &mut Vec<DiscoveredApp>) {
    let _com = ComGuard::new();
    apps.extend(store_apps().into_iter().map(|(name, aumid)| DiscoveredApp {
        id: format!("uwp:{aumid}"),
        name,
        // `launch_path` hands such an address to Explorer.
        exec_path: PathBuf::from(format!("{APPS_FOLDER}{aumid}")),
        icon_path: None,
        app_type: AppType::Uwp,
    }));
}

/// Name and id of each.
fn store_apps() -> Vec<(String, String)> {
    folder_items(APPS_FOLDER.trim_end_matches('\\'))
        .filter_map(|item| {
            // The others are shortcuts, which were found in their folders.
            let id = shown_name(&item, SIGDN_PARENTRELATIVEPARSING);
            let id = id.filter(|id| id.contains('!'))?;
            Some((shown_name(&item, SIGDN_NORMALDISPLAY)?, id))
        })
        .collect()
}

/// What a folder of the shell holds; nothing if there is no such folder.
pub(super) fn folder_items(path: &str) -> impl Iterator<Item = Object> {
    let list = item_list(path);
    std::iter::from_fn(move || {
        let list = list.as_ref()?;
        let mut found = ptr::null_mut();
        // SAFETY: `list` is an `IEnumShellItems`, which writes one item or none.
        let result =
            unsafe { list.method::<Next>(NEXT)(list.0, 1, &raw mut found, ptr::null_mut()) };
        (result == S_OK && !found.is_null()).then(|| Object(found))
    })
}

fn item_list(path: &str) -> Option<Object> {
    let path = wide(path);
    let mut folder = ptr::null_mut();
    let mut list = ptr::null_mut();
    // SAFETY: The path is null-terminated, and each object is only used if the
    // call that made it succeeded.
    unsafe {
        let result = SHCreateItemFromParsingName(
            path.as_ptr(),
            ptr::null_mut(),
            &raw const IID_SHELL_ITEM,
            &raw mut folder,
        );
        if result < 0 || folder.is_null() {
            return None;
        }
        let folder = Object(folder);
        let bind = folder.method::<BindToHandler>(BIND_TO_HANDLER);
        let result = bind(
            folder.0,
            ptr::null_mut(),
            &raw const BHID_ENUM_ITEMS,
            &raw const IID_ENUM_SHELL_ITEMS,
            &raw mut list,
        );
        (result >= 0 && !list.is_null()).then(|| Object(list))
    }
}

pub(super) fn shown_name(item: &Object, kind: SIGDN) -> Option<String> {
    let mut text = ptr::null_mut();
    // SAFETY: `item` is an `IShellItem`. The text it writes is null-terminated
    // and freed once, after it was copied.
    unsafe {
        let result = item.method::<GetDisplayName>(GET_DISPLAY_NAME)(item.0, kind, &raw mut text);
        if result < 0 || text.is_null() {
            return None;
        }
        Some(take_text(text))
    }
}

/// Copies a text that the shell allocated, and frees it.
///
/// # Safety
/// `text` must be null-terminated, allocated by the shell and not used again.
pub(super) unsafe fn take_text(text: *mut u16) -> String {
    // SAFETY: As this function requires.
    unsafe {
        let mut length = 0;
        while *text.add(length) != 0 {
            length += 1;
        }
        let copy = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        CoTaskMemFree(text.cast_const().cast());
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_apps_of_the_store_with_their_names() {
        let _com = ComGuard::new();
        let apps = store_apps();
        let settings =
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
        assert!(apps.iter().any(|(_, id)| id == settings), "{apps:?}");
        assert!(apps.iter().all(|(name, id)| !name.is_empty() && name != id));
    }
}

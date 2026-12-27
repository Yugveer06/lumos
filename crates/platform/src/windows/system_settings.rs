//! What Windows Settings and Control Panel can open on its own.

use super::app_indexer::{folder_items, shown_name, take_text};
use super::com::Object;
use super::icon_extractor::ComGuard;
use super::wide;
use crate::PlatformError;
use api::{SettingTarget, WINDOWS_SETTING_ID, WindowsSetting};
use std::collections::{HashMap, HashSet, hash_map};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;
use windows_sys::Win32::Foundation::PROPERTYKEY;
use windows_sys::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, CoAllowSetForegroundWindow, CoCreateInstance, CoTaskMemFree,
};
use windows_sys::Win32::UI::Shell::{
    ILGetSize, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW,
    SHGetIDListFromObject, SHLoadIndirectString, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY,
    ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_sys::core::{GUID, HRESULT};

const CONTROL_PANEL_TASKS: &str = "shell:::{ED7BA470-8E54-465E-825C-99712043E01C}";
const SETTINGS_APP: &str =
    "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
/// Starts the pages that are part of Settings. Others belong to Control Panel
/// or Windows Security.
const SETTINGS_PAGE: &str = "SettingsPage";

/// The properties `System.ApplicationName` and `System.Keywords`.
const APPLICATION_NAME: PROPERTYKEY = summary_property(18);
const KEYWORDS: PROPERTYKEY = summary_property(5);

const fn summary_property(pid: u32) -> PROPERTYKEY {
    PROPERTYKEY {
        fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
        pid,
    }
}

static IID_SHELL_ITEM_2: GUID = GUID::from_u128(0x7e9fb0d3_919f_4307_ab2e_9b1860310c93);
static CLSID_ACTIVATION_MANAGER: GUID = GUID::from_u128(0x45ba127d_10a8_46ea_8ab7_56ea9078943c);
static IID_ACTIVATION_MANAGER: GUID = GUID::from_u128(0x2e941141_7f97_4756_ba1d_9decde894a3d);

/// Positions in the tables of the interfaces.
const QUERY_INTERFACE: usize = 0;
const GET_STRING: usize = 17;
const ACTIVATE_APPLICATION: usize = 3;
/// Fail without a dialog of its own.
const NO_ERROR_DIALOG: u32 = 2;

type QueryInterface =
    unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type GetString =
    unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut *mut u16) -> HRESULT;
type ActivateApplication =
    unsafe extern "system" fn(*mut c_void, *const u16, *const u16, u32, *mut u32) -> HRESULT;

pub fn read() -> Vec<WindowsSetting> {
    let _com = ComGuard::new();
    let mut settings = settings_pages(&settings_lists(), load_text);
    settings.extend(control_panel_tasks());
    settings
}

/// The lists of everything in Settings that are there.
fn settings_lists() -> Vec<String> {
    let Some(windows) = std::env::var_os("WINDIR") else {
        return Vec::new();
    };
    let folder = PathBuf::from(windows).join(r"ImmersiveControlPanel\Settings");
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("AllSystemSettings_") && name.ends_with(".xml")
        })
        .collect();
    // They order the pages of an entry differently; always take the same.
    paths.sort();
    paths
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .collect()
}

/// One `SearchableContent` of a list.
struct Entry {
    file_name: String,
    /// A reference to the name, in the language of Windows.
    name: String,
    words: Option<String>,
    /// Missing for what is not part of Settings.
    place: Option<Place>,
}

#[derive(Clone, PartialEq, Debug)]
struct Place {
    page: String,
    /// The setting, or else the group. Neither for the page itself.
    target: Option<String>,
}

impl Place {
    fn arguments(&self) -> String {
        let page = &self.page;
        match &self.target {
            Some(target) => format!("page={page}&target={target}&ActivationType=Search"),
            None => format!("page={page}"),
        }
    }
}

fn entries(list: &str) -> Vec<Entry> {
    let Ok(document) = roxmltree::Document::parse(list) else {
        return Vec::new();
    };
    let contents = document
        .descendants()
        .filter(|node| node.tag_name().name() == "SearchableContent");
    contents
        .filter_map(|content| {
            let text = |tag: &str| {
                let mut nodes = content.descendants();
                let node = nodes.find(|node| node.tag_name().name() == tag)?;
                node.text().map(str::trim)
            };
            let mut paths = content
                .descendants()
                .filter(|node| node.tag_name().name() == "Path");
            Some(Entry {
                file_name: text("Filename")?.to_string(),
                name: text("Description")?.to_string(),
                words: text("HighKeywords").map(str::to_string),
                place: paths.find_map(place),
            })
        })
        .collect()
}

/// Reads a `Path`, which is written in one of two ways.
fn place(path: roxmltree::Node) -> Option<Place> {
    let (mut page, mut setting, mut group) = (None, None, None);
    for node in path.children().filter(roxmltree::Node::is_element) {
        let kind = match node.tag_name().name() {
            "Node" => node.attribute("Type"),
            "PageID" => Some("Page"),
            "SettingID" => Some("Setting"),
            "GroupID" => Some("Group"),
            _ => None,
        };
        let value = node.text().map(str::trim).filter(|text| !text.is_empty());
        // Of nested ones, the last is the one meant.
        match kind {
            Some("Page") => page = value,
            Some("Setting") => setting = value.or(setting),
            Some("Group") => group = value.or(group),
            _ => {}
        }
    }
    let page = page.filter(|page| page.starts_with(SETTINGS_PAGE))?;
    Some(Place {
        page: page.to_string(),
        target: setting.or(group).map(str::to_string),
    })
}

/// What is in all of `lists`; the others belong to features that may be
/// missing. `load` turns a reference into text.
fn settings_pages(lists: &[String], load: impl Fn(&str) -> Option<String>) -> Vec<WindowsSetting> {
    let mut lists = lists.iter().map(|list| entries(list));
    let Some(mut first) = lists.next() else {
        return Vec::new();
    };
    let others: Vec<HashSet<String>> = lists
        .map(|list| list.into_iter().map(|entry| entry.file_name).collect())
        .collect();
    // So that of those with the same name, the one without `-2` stays.
    first.sort_by(|a, b| a.file_name.cmp(&b.file_name));

    let names: HashMap<&str, &str> = first
        .iter()
        .map(|entry| (entry.file_name.as_str(), entry.name.as_str()))
        .collect();
    let mut areas: HashMap<&str, String> = HashMap::new();
    // Where in `settings` each name of a page is.
    let mut seen: HashMap<(&str, String), usize> = HashMap::new();
    let mut settings: Vec<WindowsSetting> = Vec::new();
    for entry in &first {
        let Some(place) = &entry.place else {
            continue;
        };
        if !others.iter().all(|list| list.contains(&entry.file_name)) {
            continue;
        }
        let Some(name) = load(&entry.name) else {
            continue;
        };
        let words = entry.words.as_deref().and_then(&load);
        let words = words.unwrap_or_default().to_lowercase();
        match seen.entry((place.page.as_str(), name.to_lowercase())) {
            hash_map::Entry::Occupied(same) => {
                let known = &mut settings[*same.get()].words;
                known.push(';');
                known.push_str(&words);
                continue;
            }
            hash_map::Entry::Vacant(new) => new.insert(settings.len()),
        };
        let area = areas.entry(&place.page).or_insert_with(|| {
            let page = &place.page;
            let entry = names.get(format!("AAA_{page}").as_str());
            let reference = entry.map_or_else(
                || {
                    format!(
                        "@{{windows?ms-resource://Windows.UI.SettingsAppThreshold/SearchResources/{page}/Description}}"
                    )
                },
                ToString::to_string,
            );
            load(&reference).unwrap_or_default()
        });
        settings.push(WindowsSetting {
            id: format!("{WINDOWS_SETTING_ID}{}", entry.file_name),
            name,
            area: area.clone(),
            words,
            target: SettingTarget::Settings(place.arguments()),
        });
    }
    settings
}

/// The text behind a reference such as `@{package?ms-resource://…}`.
fn load_text(reference: &str) -> Option<String> {
    let reference = wide(reference);
    let mut text = [0_u16; 8192];
    // SAFETY: The reference is null-terminated, and the length is that of `text`.
    let result = unsafe {
        SHLoadIndirectString(
            reference.as_ptr(),
            text.as_mut_ptr(),
            text.len() as u32,
            ptr::null(),
        )
    };
    let length = text.iter().position(|&unit| unit == 0)?;
    let text = String::from_utf16_lossy(&text[..length]);
    let text = text.trim();
    (result >= 0 && !text.is_empty()).then(|| text.to_string())
}

fn control_panel_tasks() -> impl Iterator<Item = WindowsSetting> {
    folder_items(CONTROL_PANEL_TASKS).filter_map(|item| {
        let id = shown_name(&item, SIGDN_DESKTOPABSOLUTEPARSING)?;
        let name = shown_name(&item, SIGDN_NORMALDISPLAY)?;
        let properties = query_interface(&item, &IID_SHELL_ITEM_2);
        let property = |key| properties.as_ref().and_then(|item| property(item, &key));
        Some(WindowsSetting {
            id: format!("{WINDOWS_SETTING_ID}{id}"),
            name,
            area: property(APPLICATION_NAME).unwrap_or_default(),
            words: property(KEYWORDS).unwrap_or_default().to_lowercase(),
            target: SettingTarget::ControlPanel(id_list(&item)?),
        })
    })
}

fn query_interface(object: &Object, interface: &GUID) -> Option<Object> {
    let mut found = ptr::null_mut();
    // SAFETY: Every interface has this function first, and `found` is only
    // used if it succeeded.
    let result = unsafe {
        object.method::<QueryInterface>(QUERY_INTERFACE)(object.0, interface, &raw mut found)
    };
    (result >= 0 && !found.is_null()).then(|| Object(found))
}

fn property(item: &Object, key: &PROPERTYKEY) -> Option<String> {
    let mut text = ptr::null_mut();
    // SAFETY: `item` is an `IShellItem2`. The text it writes on success is
    // null-terminated, and taken only once.
    unsafe {
        let result = item.method::<GetString>(GET_STRING)(item.0, key, &raw mut text);
        (result >= 0 && !text.is_null()).then(|| take_text(text))
    }
}

/// What the shell finds the item by again; it takes no parsing name of a task.
fn id_list(item: &Object) -> Option<Vec<u8>> {
    let mut list = ptr::null_mut();
    // SAFETY: `item` is a COM object. The list is copied for its whole size and
    // freed once.
    unsafe {
        if SHGetIDListFromObject(item.0, &raw mut list) < 0 || list.is_null() {
            return None;
        }
        let size = ILGetSize(list) as usize;
        let bytes = std::slice::from_raw_parts(list.cast::<u8>(), size).to_vec();
        CoTaskMemFree(list.cast_const().cast());
        Some(bytes)
    }
}

pub fn open(target: &SettingTarget) -> Result<(), PlatformError> {
    let _com = ComGuard::new();
    match target {
        SettingTarget::Settings(arguments) => open_settings(arguments),
        SettingTarget::ControlPanel(id_list) => open_task(id_list),
    }
}

fn open_settings(arguments: &str) -> Result<(), PlatformError> {
    let failed = |result: HRESULT| {
        PlatformError::LaunchFailed(format!("Windows could not open Settings ({result:#010x})"))
    };
    let mut manager = ptr::null_mut();
    // SAFETY: `manager` is only used if the call succeeded.
    let result = unsafe {
        CoCreateInstance(
            &raw const CLSID_ACTIVATION_MANAGER,
            ptr::null_mut(),
            CLSCTX_LOCAL_SERVER,
            &raw const IID_ACTIVATION_MANAGER,
            &raw mut manager,
        )
    };
    if result < 0 || manager.is_null() {
        return Err(failed(result));
    }
    let manager = Object(manager);
    let app = wide(SETTINGS_APP);
    let arguments = wide(arguments);
    let mut process = 0;
    // SAFETY: `manager` is an `IApplicationActivationManager`, and both texts
    // are null-terminated.
    let result = unsafe {
        // Without it, Settings may open behind other windows. It opens anyway.
        CoAllowSetForegroundWindow(manager.0, ptr::null());
        manager.method::<ActivateApplication>(ACTIVATE_APPLICATION)(
            manager.0,
            app.as_ptr(),
            arguments.as_ptr(),
            NO_ERROR_DIALOG,
            &raw mut process,
        )
    };
    if result < 0 {
        return Err(failed(result));
    }
    Ok(())
}

fn open_task(id_list: &[u8]) -> Result<(), PlatformError> {
    let verb = wide("open");
    // SAFETY: A structure of numbers and pointers, for which zero means unset.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI;
    info.lpVerb = verb.as_ptr();
    info.lpIDList = id_list.as_ptr().cast_mut().cast();
    info.nShow = SW_SHOWNORMAL;
    // SAFETY: The verb is null-terminated, the id list is a whole one that the
    // shell made, which it only reads, and both outlive the call.
    if unsafe { ShellExecuteExW(&raw mut info) } == 0 {
        return Err(PlatformError::LaunchFailed(
            "Windows could not open this task of Control Panel".to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(file_name: &str, path: &str) -> String {
        format!(
            "<SearchableContent><Filename>{file_name}</Filename>\
             <SettingIdentity><SettingPaths>{path}</SettingPaths></SettingIdentity>\
             <SettingInformation><Description>name of {file_name}</Description>\
             <HighKeywords>words of {file_name}</HighKeywords></SettingInformation>\
             </SearchableContent>"
        )
    }

    fn list(contents: &[String]) -> String {
        format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\
             <PCSettings xmlns=\"urn:settings\">{}</PCSettings>",
            contents.concat()
        )
    }

    fn nodes(page: &str, rest: &[(&str, &str)]) -> String {
        let rest: String = rest
            .iter()
            .map(|(kind, id)| ["<Node Type=\"", kind, "\">", id, "</Node>"].concat())
            .collect();
        format!("<Path><Node Type=\"Page\">{page}</Node>{rest}</Path>")
    }

    fn ids(page: &str, rest: &str) -> String {
        format!("<Path><PageID>{page}</PageID>{rest}</Path>")
    }

    fn arguments(setting: &WindowsSetting) -> &str {
        match &setting.target {
            SettingTarget::Settings(arguments) => arguments,
            SettingTarget::ControlPanel(_) => panic!("{setting:?}"),
        }
    }

    fn read_from(lists: &[String]) -> Vec<WindowsSetting> {
        settings_pages(lists, |reference| {
            // As if Windows had no text for one of them.
            (!reference.ends_with("of Unnamed")).then(|| reference.to_string())
        })
    }

    #[test]
    fn reads_both_forms_of_a_path() {
        let both = [
            content(
                "A",
                &nodes("SettingsPageA", &[("Group", "G"), ("Setting", "S")]),
            ),
            content(
                "B",
                &ids(
                    "SettingsPageB",
                    "<SettingID>T</SettingID><GroupID>H</GroupID>",
                ),
            ),
            content(
                "C",
                &nodes("SettingsPageC", &[("Group", "Outer"), ("Group", "Inner")]),
            ),
            content("D", &ids("SettingsPageD", "<GroupID>J</GroupID>")),
            content("E", &nodes("SettingsPageE", &[])),
        ];
        let found = read_from(&[list(&both)]);
        let found: Vec<&str> = found.iter().map(arguments).collect();
        assert_eq!(
            found,
            [
                "page=SettingsPageA&target=S&ActivationType=Search",
                "page=SettingsPageB&target=T&ActivationType=Search",
                "page=SettingsPageC&target=Inner&ActivationType=Search",
                "page=SettingsPageD&target=J&ActivationType=Search",
                "page=SettingsPageE",
            ]
        );
    }

    #[test]
    fn takes_only_what_is_in_every_list() {
        let page = nodes("SettingsPageA", &[]);
        let other = nodes("SettingsPageB", &[]);
        let found = read_from(&[
            list(&[content("Both", &page), content("Feature", &other)]),
            list(&[content("Both", &page)]),
        ]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "windows-setting:Both");
        assert!(read_from(&[]).is_empty());
    }

    #[test]
    fn skips_what_is_not_part_of_settings() {
        let found = read_from(&[list(&[
            content("Defender", "<PageID>{6E6D}</PageID><HostID>{6E6D}</HostID>"),
            content("Panel", &nodes("Microsoft.Sound", &[])),
            content("Unnamed", &nodes("SettingsPageA", &[])),
            content(
                "Second",
                &(ids("{6E6D}", "") + &nodes("SettingsPageA", &[])),
            ),
        ])]);
        let found: Vec<&str> = found.iter().map(|setting| setting.id.as_str()).collect();
        assert_eq!(found, ["windows-setting:Second"]);
    }

    #[test]
    fn shows_a_name_once_on_each_page() {
        let mut lists = [list(&[
            content("Sound-2", &nodes("SettingsPageA", &[("Setting", "Two")])),
            content("Sound", &nodes("SettingsPageA", &[("Setting", "One")])),
            content("Sound-3", &nodes("SettingsPageB", &[])),
        ])];
        for (name, words) in [("Sound-2", "loud"), ("Sound", "quiet")] {
            let start = format!("<Filename>{name}</Filename>");
            let words = format!("{start}<HighKeywords>{words}</HighKeywords>");
            lists[0] = lists[0].replace(&start, &words);
        }
        let found = settings_pages(&lists, |text| {
            let is_word = ["loud", "quiet"].contains(&text);
            Some(if is_word { text } else { "Sound" }.to_string())
        });
        // Windows gives each of them words of its own.
        assert_eq!(found[0].words, "quiet;loud");
        let found: Vec<&str> = found.iter().map(|setting| setting.id.as_str()).collect();
        assert_eq!(found, ["windows-setting:Sound", "windows-setting:Sound-3"]);
    }

    #[test]
    fn names_the_area_after_the_page() {
        let found = read_from(&[list(&[
            content("AAA_SettingsPageA", &nodes("SettingsPageA", &[])),
            content("Switch", &nodes("SettingsPageA", &[("Setting", "S")])),
            content("Alone", &nodes("SettingsPageB", &[("Setting", "T")])),
        ])]);
        let areas: Vec<(&str, &str, &str)> = found
            .iter()
            .map(|s| (s.name.as_str(), s.area.as_str(), s.words.as_str()))
            .collect();
        assert_eq!(
            areas[1..],
            [
                (
                    "name of Alone",
                    "@{windows?ms-resource://Windows.UI.SettingsAppThreshold/SearchResources/SettingsPageB/Description}",
                    "words of alone"
                ),
                (
                    "name of Switch",
                    "name of AAA_SettingsPageA",
                    "words of switch"
                ),
            ]
        );
    }

    #[test]
    fn reads_what_this_windows_has() {
        let _com = ComGuard::new();
        let started = std::time::Instant::now();
        let found = read();
        let pages = found
            .iter()
            .filter(|setting| matches!(setting.target, SettingTarget::Settings(_)))
            .count();
        println!(
            "{pages} of Settings and {} of Control Panel in {:?}",
            found.len() - pages,
            started.elapsed()
        );
        assert!(
            found
                .iter()
                .all(|s| !s.name.is_empty() && !s.name.starts_with('@'))
        );
        let ids: HashSet<&str> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids.len(), found.len());
    }
}

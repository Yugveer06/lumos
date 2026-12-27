//! Quicklinks that everyone starts with, and can change or delete.

use crate::plugins::quicklinks;
use crate::plugins::user_items::UserItem;
use crate::settings::PluginSettings;
use crate::{fallbacks, space_keys, stored};
use api::{SettingsApi, StorageApi};
use serde_json::{Value, json};
use std::sync::Arc;

const ADDED: &str = "has_ready_made";

struct Search {
    name: &'static str,
    link: &'static str,
    /// Its command in the plugin that Lumos had for searches until 0.8.
    former_id: &'static str,
}

/// In the order they are offered.
const SEARCHES: [Search; 3] = [
    Search {
        name: "DuckDuckGo",
        link: "https://duckduckgo.com/?q={Query}",
        former_id: "lumos.web-searches/duckduckgo",
    },
    Search {
        name: "Google",
        link: "https://www.google.com/search?q={Query}",
        former_id: "lumos.web-searches/google",
    },
    Search {
        name: "Bing",
        link: "https://www.bing.com/search?q={Query}",
        former_id: "lumos.web-searches/bing",
    },
];

const FORMER_PLUGIN: &str = "lumos.web-searches";
const FORMER_FALLBACKS: [&str; 3] = [
    "lumos.web-searches/google",
    "lumos.web-searches/bing",
    "lumos.web-searches/duckduckgo",
];

/// Only once, so that those deleted do not come back.
pub fn add(storage: &dyn StorageApi, settings: &Arc<dyn SettingsApi>) {
    if settings.value(quicklinks::ID, ADDED).is_some() {
        return;
    }
    let mut items: Vec<UserItem> =
        stored::load(storage, quicklinks::STORAGE_KEY).unwrap_or_default();
    let keys = SEARCHES.map(|search| key_of(&search, &mut items));
    let saved = serde_json::to_string_pretty(&items)
        .map_err(|e| e.to_string())
        .and_then(|text| {
            let saved = storage.save(quicklinks::STORAGE_KEY, &text);
            saved.map_err(|e| e.to_string())
        });
    if let Err(e) = saved {
        eprintln!("Could not add quicklinks: {e}");
        return;
    }
    take_over(settings, &keys);
    settings.set_value(quicklinks::ID, ADDED, Some(json!(true)));
}

/// That of the user's own quicklink with this name, if there is one.
fn key_of(search: &Search, items: &mut Vec<UserItem>) -> String {
    let mut known = items.iter();
    if let Some(item) = known.find(|item| item.name.eq_ignore_ascii_case(search.name)) {
        return item.key();
    }
    let item = UserItem {
        id: items.iter().map(|item| item.id).max().unwrap_or(0) + 1,
        name: search.name.to_string(),
        text: search.link.to_string(),
    };
    let key = item.key();
    items.push(item);
    key
}

/// What the user chose for the searches when they were a plugin.
fn take_over(settings: &Arc<dyn SettingsApi>, keys: &[String; 3]) {
    let of_quicklinks = PluginSettings::new(settings.clone(), &quicklinks::manifest());
    let former = |key: &str| settings.value(FORMER_PLUGIN, key).unwrap_or_default();
    let (aliases, hotkeys) = (former("aliases"), former("hotkeys"));
    let disabled = former("disabled_commands");
    for (search, key) in SEARCHES.iter().zip(keys) {
        let id = &search.former_id[FORMER_PLUGIN.len() + 1..];
        if let Some(alias) = aliases.get(id).and_then(Value::as_str) {
            of_quicklinks.set_alias(key, alias);
        }
        if let Some(hotkey) = hotkeys.get(id).and_then(Value::as_str) {
            of_quicklinks.set_hotkey(key, hotkey);
        }
        if disabled
            .as_array()
            .is_some_and(|ids| ids.contains(&json!(id)))
        {
            of_quicklinks.set_command_enabled(key, false);
        }
    }

    let present_id = |former: &str| {
        let place = SEARCHES
            .iter()
            .position(|search| search.former_id == former);
        place.map(|place| format!("{}/{}", quicklinks::ID, keys[place]))
    };
    if let Some(Value::Object(letters)) = settings.value(space_keys::SECTION, space_keys::LETTERS) {
        let letters = letters.into_iter();
        let letters = letters.map(|(id, letter)| (present_id(&id).unwrap_or(id), letter));
        let letters = Some(Value::Object(letters.collect()));
        settings.set_value(space_keys::SECTION, space_keys::LETTERS, letters);
    }

    let chosen = settings.value(fallbacks::SECTION, fallbacks::COMMANDS);
    let chosen = chosen.filter(|ids| *ids != json!(FORMER_FALLBACKS));
    let chosen = chosen.unwrap_or_else(|| {
        let first = format!(
            "{FORMER_PLUGIN}/{}",
            former("default_fallback").as_str().unwrap_or_default()
        );
        let mut ids = SEARCHES.map(|search| search.former_id);
        ids.sort_by_key(|id| *id != first);
        json!(ids)
    });
    let ids = chosen.as_array().map(Vec::as_slice).unwrap_or_default();
    let ids = ids.iter().filter_map(Value::as_str);
    let ids: Vec<String> = ids
        .map(|id| present_id(id).unwrap_or_else(|| id.to_string()))
        .collect();
    settings.set_value(fallbacks::SECTION, fallbacks::COMMANDS, Some(json!(ids)));

    for key in [
        "enabled",
        "disabled_commands",
        "aliases",
        "hotkeys",
        "default_fallback",
    ] {
        settings.set_value(FORMER_PLUGIN, key, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemorySettings, MemoryStorage};
    use crate::tests::services;
    use crate::{HostServices, LauncherCore};

    fn start(settings: &Arc<MemorySettings>, storage: &Arc<MemoryStorage>) -> LauncherCore {
        LauncherCore::new(HostServices {
            settings: settings.clone(),
            storage: storage.clone(),
            ..services()
        })
    }

    fn fallbacks(core: &LauncherCore) -> Vec<(String, bool)> {
        let fallbacks = core.fallbacks().into_iter();
        fallbacks
            .map(|fallback| (fallback.command.title, fallback.is_on))
            .collect()
    }

    fn names(core: &LauncherCore) -> Vec<String> {
        let made = core.user_commands(quicklinks::ID).into_iter();
        made.map(|command| command.title).collect()
    }

    fn on(names: [&str; 3]) -> Vec<(String, bool)> {
        names.map(|name| (name.to_string(), true)).to_vec()
    }

    #[test]
    fn everyone_starts_with_three_searches_that_can_be_deleted_for_good() {
        let (settings, storage) = (Arc::default(), Arc::default());
        let core = start(&settings, &storage);
        assert_eq!(names(&core), ["DuckDuckGo", "Google", "Bing"]);
        assert_eq!(fallbacks(&core), on(["DuckDuckGo", "Google", "Bing"]));

        let (page, item) = core.page_of_user_command("lumos.quicklinks/3").unwrap();
        core.run_view_action(&page, &item, "delete").unwrap();
        let core = start(&settings, &storage);
        assert_eq!(names(&core), ["DuckDuckGo", "Google"]);
        assert_eq!(fallbacks(&core).len(), 2);
    }

    #[test]
    fn what_was_chosen_for_the_former_plugin_is_kept() {
        let settings: Arc<MemorySettings> = Arc::default();
        let storage: Arc<MemoryStorage> = Arc::default();
        let own = json!([
            {"id": 4, "name": "bing", "text": "https://own.example/{Query}"},
            {"id": 7, "name": "Docs", "text": "https://docs.example"},
        ]);
        storage
            .save(quicklinks::STORAGE_KEY, &own.to_string())
            .unwrap();
        for (section, key, value) in [
            (FORMER_PLUGIN, "enabled", json!(false)),
            (FORMER_PLUGIN, "aliases", json!({"google": "g"})),
            (FORMER_PLUGIN, "hotkeys", json!({"google": "Ctrl+Alt+G"})),
            (FORMER_PLUGIN, "disabled_commands", json!(["duckduckgo"])),
            (
                space_keys::SECTION,
                space_keys::LETTERS,
                json!({"lumos.web-searches/google": "g", "lumos.windows/switch-windows": "x"}),
            ),
            (
                fallbacks::SECTION,
                fallbacks::COMMANDS,
                json!([
                    "lumos.web-searches/bing",
                    "lumos.computer/lock-screen",
                    "lumos.web-searches/duckduckgo"
                ]),
            ),
        ] {
            settings.set_value(section, key, Some(value));
        }

        let core = start(&settings, &storage);
        assert_eq!(names(&core), ["bing", "Docs", "DuckDuckGo", "Google"]);
        assert_eq!(
            fallbacks(&core),
            [("bing", true), ("Lock Screen", true), ("DuckDuckGo", false)]
                .map(|(name, is_on)| (name.to_string(), is_on))
        );
        let of_quicklinks = PluginSettings::new(settings.clone(), &quicklinks::manifest());
        assert_eq!(of_quicklinks.alias("9"), "g");
        assert_eq!(of_quicklinks.hotkey("9"), "Ctrl+Alt+G");
        let letters = settings.value(space_keys::SECTION, space_keys::LETTERS);
        let expected = json!({"lumos.quicklinks/9": "g", "lumos.windows/switch-windows": "x"});
        assert_eq!(letters, Some(expected));
        for key in ["enabled", "aliases", "hotkeys", "disabled_commands"] {
            assert_eq!(settings.value(FORMER_PLUGIN, key), None);
        }
    }

    #[test]
    fn a_former_default_order_gives_way_but_a_chosen_first_one_stays() {
        let settings: Arc<MemorySettings> = Arc::default();
        let former = Some(json!(FORMER_FALLBACKS));
        settings.set_value(fallbacks::SECTION, fallbacks::COMMANDS, former);
        let core = start(&settings, &Arc::default());
        assert_eq!(fallbacks(&core), on(["DuckDuckGo", "Google", "Bing"]));

        let settings: Arc<MemorySettings> = Arc::default();
        settings.set_value(FORMER_PLUGIN, "default_fallback", Some(json!("bing")));
        let core = start(&settings, &Arc::default());
        assert_eq!(fallbacks(&core), on(["Bing", "DuckDuckGo", "Google"]));
    }
}

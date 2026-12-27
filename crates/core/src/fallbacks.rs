//! Commands offered below all results, for the words typed so far.

use crate::{Activation, LauncherCore, RootCommand, WORDS, in_section, plugins::web_searches};
use api::Command;
use serde_json::{Value, json};

const SECTION: &str = "fallbacks";
/// Ids in the order of the user.
const COMMANDS: &str = "commands";
/// Of the time when there were only web searches. It named the first one.
const FIRST_SEARCH: &str = "default_fallback";
const SEARCHES: [&str; 3] = ["google", "bing", "duckduckgo"];
const MAX_WORDS_IN_HEADING: usize = 40;

#[derive(Debug, Clone)]
pub struct Fallback {
    pub command: Command,
    /// Those turned off keep their place, but are not offered.
    pub is_on: bool,
}

impl LauncherCore {
    /// In the order they are offered. Leaves out those whose plugin is gone.
    #[must_use]
    pub fn fallbacks(&self) -> Vec<Fallback> {
        let ids = self.fallback_ids();
        let known = ids.iter().filter_map(|id| self.known_command(id));
        known
            .map(|command| Fallback {
                is_on: command.is_on,
                command: command.result,
            })
            .collect()
    }

    /// Commands that can be added. Those that make use of the words come first.
    #[must_use]
    pub fn possible_fallbacks(&self) -> Vec<Command> {
        let chosen = self.fallback_ids();
        let mut commands: Vec<RootCommand> = self
            .root_commands()
            .filter(|command| !chosen.contains(&command.result.id))
            .collect();
        commands.sort_by_cached_key(|command| {
            let ignores_words = self.with_words(command, "words").id == command.result.id;
            (ignores_words, command.result.title.to_lowercase())
        });
        commands.into_iter().map(|command| command.result).collect()
    }

    pub fn add_fallback(&self, id: &str) {
        self.change_fallbacks(|ids| {
            if !ids.iter().any(|known| known == id) {
                ids.push(id.to_string());
            }
        });
    }

    pub fn remove_fallback(&self, id: &str) {
        self.change_fallbacks(|ids| ids.retain(|known| known != id));
    }

    /// Changes places with the next one that is shown above or below.
    pub fn move_fallback(&self, id: &str, is_up: bool) {
        self.change_fallbacks(|ids| {
            let Some(from) = ids.iter().position(|known| known == id) else {
                return;
            };
            let is_shown = |place: &usize| self.known_command(&ids[*place]).is_some();
            let to = if is_up {
                (0..from).rev().find(is_shown)
            } else {
                (from + 1..ids.len()).find(is_shown)
            };
            if let Some(to) = to {
                ids.swap(from, to);
            }
        });
    }

    /// What to offer for `text`, unless it is among `shown` already.
    pub(crate) fn fallbacks_for(&self, text: &str, shown: &[Command]) -> Vec<Command> {
        let words = text.trim();
        if words.is_empty() {
            return Vec::new();
        }
        let ids = self.fallback_ids();
        let known = ids.iter().filter_map(|id| self.known_command(id));
        let offered = known
            .filter(|command| command.is_on)
            .map(|command| self.with_words(&command, words))
            .filter(|command| shown.iter().all(|other| other.id != command.id))
            .collect();
        in_section(&heading(words), offered).collect()
    }

    fn with_words(&self, command: &RootCommand, words: &str) -> Command {
        let id = &command.result.id;
        let own = self.plugin_of(id).and_then(|plugin_id| {
            let command_id = &id[plugin_id.len() + 1..];
            let provider = &self.plugin(plugin_id)?.provider;
            provider.with_words(command_id, words)
        });
        if let Some(own) = own {
            // The heading says it.
            return Command {
                subtitle: String::new(),
                ..own
            };
        }
        let mut result = command.result.clone();
        if matches!(command.activation, Activation::Page(_)) {
            result.id = format!("{id}/{WORDS}{words}");
        }
        result
    }

    fn known_command(&self, id: &str) -> Option<RootCommand> {
        let plugin = self.plugin(self.plugin_of(id)?)?;
        let mut commands = self.commands_in(plugin).into_iter();
        commands.find(|command| command.result.id == id)
    }

    fn fallback_ids(&self) -> Vec<String> {
        if let Some(Value::Array(ids)) = self.settings.value(SECTION, COMMANDS) {
            let ids = ids.iter().filter_map(Value::as_str);
            return ids.map(String::from).collect();
        }
        let first = self.settings.value(web_searches::ID, FIRST_SEARCH);
        let mut searches = SEARCHES;
        searches.sort_by_key(|search| first.as_ref().and_then(Value::as_str) != Some(search));
        let id = |search| format!("{}/{search}", web_searches::ID);
        searches.map(id).to_vec()
    }

    fn change_fallbacks(&self, change: impl FnOnce(&mut Vec<String>)) {
        let before = self.fallback_ids();
        let mut ids = before.clone();
        change(&mut ids);
        if ids != before {
            self.settings.set_value(SECTION, COMMANDS, Some(json!(ids)));
        }
    }
}

fn heading(words: &str) -> String {
    if words.chars().count() <= MAX_WORDS_IN_HEADING {
        return format!("Use \"{words}\" with");
    }
    let start: String = words.chars().take(MAX_WORDS_IN_HEADING - 1).collect();
    format!("Use \"{}…\" with", start.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{MemoryBrowser, MemorySettings};
    use crate::tests::{add_quicklink, services};
    use crate::{HostServices, Scope};
    use api::SettingsApi as _;
    use std::rc::Rc;
    use std::sync::Arc;

    const LOCK: &str = "lumos.computer/lock-screen";

    fn core_with(settings: &Arc<MemorySettings>) -> (LauncherCore, Rc<MemoryBrowser>) {
        let browser = Rc::new(MemoryBrowser::default());
        let core = LauncherCore::new(HostServices {
            browser: browser.clone(),
            settings: settings.clone(),
            ..services()
        });
        (core, browser)
    }

    fn offered(core: &LauncherCore, text: &str, max_results: usize) -> Vec<Command> {
        let mut found = core.query(text, max_results);
        let heading = format!("Use \"{}\" with", text.trim());
        let is_fallback = |command: &Command| command.section.as_ref() == Some(&heading);
        let first = found.iter().position(is_fallback).unwrap_or(found.len());
        let fallbacks = found.split_off(first);
        assert!(fallbacks.iter().all(is_fallback));
        fallbacks
    }

    fn titles(commands: &[Command]) -> Vec<&str> {
        commands.iter().map(|c| c.title.as_str()).collect()
    }

    fn listed(core: &LauncherCore) -> Vec<String> {
        let fallbacks = core.fallbacks().into_iter();
        fallbacks.map(|fallback| fallback.command.title).collect()
    }

    #[test]
    fn stand_below_all_results_and_take_no_place_of_one() {
        let (core, _) = core_with(&Arc::default());
        let searches = ["Google Search", "Bing", "DuckDuckGo"];
        assert_eq!(titles(&offered(&core, "zzz", 10)), searches);
        assert_eq!(titles(&offered(&core, " only-apps ", 4)), searches);
        assert_eq!(core.query("only-apps", 4).len(), 4 + searches.len());
        assert!(offered(&core, "  ", 10).is_empty());
        for scope in [Scope::Apps, Scope::Commands, Scope::Files] {
            let found = core.query_in(scope, "zzz", 10);
            assert!(!found.iter().any(|command| command.title == "Bing"));
        }
    }

    #[test]
    fn each_takes_the_words_in_its_own_way() {
        let (core, browser) = core_with(&Arc::default());
        add_quicklink(&core, "Docs", "https://docs.example/{Query}");
        add_quicklink(&core, "Mail", "https://mail.example");
        let id_of = |title: &str| {
            let mut possible = core.possible_fallbacks().into_iter();
            possible.find(|command| command.title == title).unwrap().id
        };
        for title in ["Switch Windows", "Docs", "Mail"] {
            core.add_fallback(&id_of(title));
        }
        core.add_fallback(LOCK);

        let found = offered(&core, "a b", 10);
        assert_eq!(
            titles(&found)[3..],
            ["Switch Windows", "Docs", "Mail", "Lock Screen"]
        );
        assert_eq!(found[0].action, "https://www.google.com/search?q=a%20b");
        for command in [&found[4], &found[5]] {
            core.run_item(&command.id).unwrap();
        }
        assert_eq!(
            *browser.0.borrow(),
            ["https://docs.example/a%20b", "https://mail.example"]
        );
        let Activation::PageWith(view, words) = core.activation(&found[3].id) else {
            panic!("it opens no page");
        };
        assert_eq!(
            (view.title.as_str(), words.as_str()),
            ("Switch Windows", "a b")
        );
        assert_eq!(found[6].id, LOCK);
        assert!(
            found
                .iter()
                .all(|command| command.subtitle != "Type your text after the name")
        );
    }

    #[test]
    fn a_command_that_was_found_is_not_offered_again() {
        let (core, _) = core_with(&Arc::default());
        core.add_fallback(LOCK);
        assert!(titles(&offered(&core, "zzz", 10)).contains(&"Lock Screen"));
        assert!(!titles(&offered(&core, "lock", 100)).contains(&"Lock Screen"));
    }

    #[test]
    fn order_is_kept_and_leaves_out_what_is_off_or_gone() {
        let settings = Arc::new(MemorySettings::default());
        let (core, _) = core_with(&settings);
        core.add_fallback("gone.plugin/command");
        core.add_fallback(LOCK);
        core.add_fallback(LOCK);
        assert_eq!(
            listed(&core),
            ["Google Search", "Bing", "DuckDuckGo", "Lock Screen"]
        );
        core.move_fallback(LOCK, true);
        core.move_fallback("lumos.web-searches/google", false);
        core.move_fallback("lumos.web-searches/bing", true);
        assert_eq!(
            listed(&core),
            ["Bing", "Google Search", "Lock Screen", "DuckDuckGo"]
        );

        let (core, _) = core_with(&settings);
        let system = core.settings_of(core.manifest("lumos.computer").unwrap());
        system.set_command_enabled("lock-screen", false);
        assert!(!core.fallbacks()[2].is_on);
        let without_lock = ["Bing", "Google Search", "DuckDuckGo"];
        assert_eq!(titles(&offered(&core, "zzz", 10)), without_lock);
        system.set_command_enabled("lock-screen", true);
        assert_eq!(titles(&offered(&core, "zzz", 10))[2], "Lock Screen");

        for id in ["bing", "google", "duckduckgo"] {
            core.remove_fallback(&format!("lumos.web-searches/{id}"));
        }
        core.remove_fallback(LOCK);
        assert!(core.query("zzz unmatched", 10).is_empty());
    }

    #[test]
    fn those_that_use_the_words_can_be_added_first() {
        let (core, _) = core_with(&Arc::default());
        let possible = core.possible_fallbacks();
        let place = |title| titles(&possible).iter().position(|other| *other == title);
        assert!(place("Switch Windows").unwrap() < place("Lock Screen").unwrap());
        assert_eq!(place("Bing"), None);
    }

    #[test]
    fn search_engine_chosen_before_stays_the_first() {
        let settings = Arc::new(MemorySettings::default());
        let engine = Some(json!("duckduckgo"));
        settings.set_value(web_searches::ID, FIRST_SEARCH, engine);
        let (core, _) = core_with(&settings);
        assert_eq!(listed(&core), ["DuckDuckGo", "Google Search", "Bing"]);
    }

    #[test]
    fn long_words_leave_room_in_the_heading() {
        let words = "word ".repeat(30);
        let heading = heading(words.trim());
        assert!(heading.starts_with("Use \"word word") && heading.ends_with("word…\" with"));
        assert!(heading.chars().count() < 60);
    }
}

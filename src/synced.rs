//! Settings that belong to the account rather than to this computer: they
//! are kept on the server, and here for when it cannot be reached.
//!
//! What the server has is right, unless something was changed here that it
//! has yet to be told of. Nothing is sent that was not changed by hand.

use crate::api::{self, Client};
use crate::sort::Sort;
use crate::store;
use anyhow::{Result, ensure};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Synced {
    /// Shared with Jellyfin's other apps.
    AudioLanguage,
    /// How each library is sorted, in the form of `Sorts`. Jellyfin has no
    /// common place for this, so it is shared between copies of this app.
    LibrarySorts,
    /// Whether seasons also list the episodes there is no file for. Shared
    /// with Jellyfin's other apps; "1" for yes.
    MissingEpisodes,
    /// Whether the next episode starts by itself. Shared with Jellyfin's
    /// other apps; "1" for yes and "0" for no, and yes while not known.
    AutoPlay,
    /// The language subtitles are wanted in, and when they are shown at
    /// all: "Default", "Always", "OnlyForced", "None" or "Smart". Shared
    /// with Jellyfin's other apps, and what the server goes by when it
    /// picks the tracks of a video.
    SubtitleLanguage,
    SubtitleMode,
}

const ALL: [Synced; 6] = [
    Synced::SubtitleLanguage,
    Synced::SubtitleMode,
    Synced::AudioLanguage,
    Synced::LibrarySorts,
    Synced::MissingEpisodes,
    Synced::AutoPlay,
];

/// By the id of the library.
pub type Sorts = BTreeMap<String, Sort>;

/// What this app's sort orders are called among the display preferences.
const SORTS: &str = "librarySorts";

/// Held while asking the server, one request being built on another.
static EXCHANGE: Mutex<()> = Mutex::new(());
/// Held while a value here is replaced, but never while waiting.
static CHANGE: Mutex<()> = Mutex::new(());

fn hold(lock: &'static Mutex<()>) -> MutexGuard<'static, ()> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Saves a value that was chosen here. `send` tells the server.
pub fn change(what: Synced, value: Option<&str>) {
    let _held = hold(&CHANGE);
    store::set_setting(what.key(), value);
    store::set_setting(&what.unsent(), Some("1"));
}

pub fn sorts() -> Sorts {
    parse(store::setting(Synced::LibrarySorts.key()).as_deref())
}

fn parse(sorts: Option<&str>) -> Sorts {
    let sorts = sorts.and_then(|json| serde_json::from_str(json).ok());
    sorts.unwrap_or_default()
}

/// Forgets what the server had, for another account is signed in now.
pub fn forget() {
    let _held = hold(&CHANGE);
    for what in ALL {
        store::set_setting(&what.unsent(), None);
        store::set_setting(&what.seen(), None);
    }
}

/// Tells the server what was changed here, if anything was.
pub fn send(client: &Client) -> Result<bool> {
    exchange(client, |what| store::setting(&what.unsent()).is_some())
}

/// Does what `send` does and takes over what was changed elsewhere. Says
/// whether anything is different here now.
pub fn refresh(client: &Client) -> Result<bool> {
    exchange(client, |_| true)
}

fn exchange(client: &Client, wanted: impl Fn(Synced) -> bool) -> Result<bool> {
    let _held = hold(&EXCHANGE);
    let mut different = false;
    for what in ALL {
        if wanted(what) {
            different |= what.settle(client)?;
        }
    }
    Ok(different)
}

impl Synced {
    /// The name it is saved under here.
    pub fn key(self) -> &'static str {
        match self {
            Synced::AudioLanguage => "audio_language",
            Synced::LibrarySorts => "library_sorts",
            Synced::MissingEpisodes => "missing_episodes",
            Synced::AutoPlay => "autoplay",
            Synced::SubtitleLanguage => "subtitle_language",
            Synced::SubtitleMode => "subtitle_mode",
        }
    }

    /// Says that the server has yet to be told of a change.
    fn unsent(self) -> String {
        format!("{}_unsent", self.key())
    }

    /// What the server had when it was last asked.
    fn seen(self) -> String {
        format!("{}_seen", self.key())
    }

    /// The record on the server that has this setting among others.
    fn record(self, client: &Client) -> Result<Value> {
        match self {
            Synced::LibrarySorts => client.display_preferences(),
            _ => client.user_configuration(),
        }
    }

    fn save_record(self, client: &Client, record: Value) -> Result<()> {
        match self {
            Synced::LibrarySorts => client.save_display_preferences(record),
            _ => client.save_user_configuration(record),
        }
    }

    /// Its place in the record.
    fn place(self, record: &mut Value) -> &mut Value {
        match self {
            Synced::AudioLanguage => &mut record["AudioLanguagePreference"],
            Synced::LibrarySorts => &mut record["CustomPrefs"][SORTS],
            Synced::MissingEpisodes => &mut record["DisplayMissingEpisodes"],
            Synced::AutoPlay => &mut record["EnableNextEpisodeAutoPlay"],
            Synced::SubtitleLanguage => &mut record["SubtitleLanguagePreference"],
            Synced::SubtitleMode => &mut record["SubtitleMode"],
        }
    }

    /// Its value in the record, in the form it is saved in here.
    fn read(self, record: &mut Value) -> Option<String> {
        let value = self.place(record);
        match self {
            Synced::MissingEpisodes => value.as_bool()?.then(|| "1".to_string()),
            Synced::AutoPlay => Some(if value.as_bool()? { "1" } else { "0" }.to_string()),
            _ => value.as_str().map(String::from),
        }
    }

    fn write(self, record: &mut Value, value: Option<&str>) {
        *self.place(record) = match self {
            Synced::MissingEpisodes => value.is_some().into(),
            Synced::AutoPlay => (value != Some("0")).into(),
            _ => value.into(),
        };
    }

    fn settle(self, client: &Client) -> Result<bool> {
        let mut record = self.record(client)?;
        // Saving one that is not whole would undo the account's settings.
        ensure!(record.is_object(), "the server did not send its settings");
        let on_server = self.read(&mut record);
        let on_server = on_server.filter(|value| !value.is_empty());
        let here = store::setting(self.key());
        let unsent = store::setting(&self.unsent()).is_some();
        let seen = store::setting(&self.seen());
        let settled = self.agree(
            here.as_deref(),
            seen.as_deref(),
            on_server.as_deref(),
            unsent,
        );
        let send = unsent && settled != on_server;
        if send {
            // The record is saved whole, with all else as it was.
            self.write(&mut record, settled.as_deref());
            self.save_record(client, record)?;
        }

        let _held = hold(&CHANGE);
        // Changed again meanwhile. That comes with a `send` of its own.
        if store::setting(self.key()) != here {
            return Ok(false);
        }
        let seen = if send { &settled } else { &on_server };
        store::set_setting(&self.seen(), seen.as_deref());
        store::set_setting(&self.unsent(), None);
        store::set_setting(self.key(), settled.as_deref());
        Ok(settled != here)
    }

    /// The value to go by, given that of either side. `seen` is what the
    /// server had before, `unsent` whether it was changed here since.
    fn agree(
        self,
        here: Option<&str>,
        seen: Option<&str>,
        on_server: Option<&str>,
        unsent: bool,
    ) -> Option<String> {
        let here_as_is = || here.map(String::from);
        match self {
            Synced::AudioLanguage | Synced::SubtitleLanguage | Synced::SubtitleMode if unsent => {
                here_as_is()
            }
            Synced::SubtitleMode => on_server.map(String::from).or_else(here_as_is),
            Synced::AudioLanguage | Synced::SubtitleLanguage => match on_server {
                // One this app does not know leaves it as it is.
                Some(code) => match api::language_of(code) {
                    Some(language) => Some(language.code.to_string()),
                    None => here_as_is(),
                },
                // Taken back elsewhere, or never chosen there at all.
                None if seen.is_some() => None,
                None => here_as_is(),
            },
            Synced::MissingEpisodes | Synced::AutoPlay if unsent => here_as_is(),
            // The server always has an answer to these.
            Synced::MissingEpisodes | Synced::AutoPlay => on_server.map(String::from),
            Synced::LibrarySorts => {
                let (mut sorts, seen) = (parse(here), parse(seen));
                for (library, sort) in parse(on_server) {
                    // Changing one library here leaves the others alone.
                    let changed = unsent && sorts.get(&library) != seen.get(&library);
                    if !changed {
                        sorts.insert(library, sort);
                    }
                }
                if sorts.is_empty() {
                    return here_as_is();
                }
                serde_json::to_string(&sorts).ok()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sort::SortBy;
    use serde_json::json;

    #[test]
    fn the_server_has_the_say_unless_changed_here() {
        let agree = |here, seen, on_server, unsent| {
            Synced::AudioLanguage.agree(here, seen, on_server, unsent)
        };
        // The first time: only what the server has counts, if anything.
        assert_eq!(agree(Some("eng"), None, Some("jpn"), false).unwrap(), "jpn");
        assert_eq!(agree(Some("eng"), None, None, false).unwrap(), "eng");
        // Whichever variant of the code it uses.
        let german = api::language_of("deu").unwrap().code;
        assert_eq!(agree(None, None, Some("deu"), false).unwrap(), german);
        assert_eq!(agree(Some("eng"), None, Some("xyz"), false).unwrap(), "eng");
        // Taken back on another device, and here.
        assert_eq!(agree(Some("eng"), Some("eng"), None, false), None);
        assert_eq!(agree(None, Some("eng"), Some("eng"), true), None);
        assert_eq!(
            agree(Some("jpn"), Some("eng"), Some("eng"), true).unwrap(),
            "jpn"
        );
    }

    #[test]
    fn libraries_changed_on_two_devices_both_count() {
        let json = |of: &[(&str, SortBy)]| {
            let sort = |by| Sort {
                by,
                reversed: false,
            };
            let sorts: Sorts = of
                .iter()
                .map(|(id, by)| (id.to_string(), sort(*by)))
                .collect();
            serde_json::to_string(&sorts).unwrap()
        };
        let seen = json(&[("films", SortBy::Name), ("shows", SortBy::Name)]);
        let here = json(&[("films", SortBy::Rating), ("shows", SortBy::Name)]);
        let there = json(&[("films", SortBy::Name), ("shows", SortBy::Added)]);
        let agree = |unsent| {
            let agreed = Synced::LibrarySorts.agree(Some(&here), Some(&seen), Some(&there), unsent);
            agreed.unwrap()
        };
        let both = json(&[("films", SortBy::Rating), ("shows", SortBy::Added)]);
        assert_eq!(agree(true), both);
        assert_eq!(agree(false), there);
        assert_eq!(Synced::LibrarySorts.agree(None, None, None, false), None);
    }

    #[test]
    fn a_switch_is_true_or_false_on_the_server() {
        let missing = Synced::MissingEpisodes;
        let mut record = json!({ "DisplayMissingEpisodes": true, "SubtitleMode": "Default" });
        assert_eq!(missing.read(&mut record).unwrap(), "1");
        missing.write(&mut record, None);
        assert_eq!(record["DisplayMissingEpisodes"], false);
        assert_eq!(record["SubtitleMode"], "Default");
        assert_eq!(missing.read(&mut record), None);
        // Switched on elsewhere, and off here since.
        assert_eq!(missing.agree(None, None, Some("1"), false).unwrap(), "1");
        assert_eq!(missing.agree(None, Some("1"), Some("1"), true), None);
        // One that is on unless switched off.
        let auto = Synced::AutoPlay;
        let mut record = json!({ "EnableNextEpisodeAutoPlay": true });
        assert_eq!(auto.read(&mut record).unwrap(), "1");
        auto.write(&mut record, Some("0"));
        assert_eq!(record["EnableNextEpisodeAutoPlay"], false);
        assert_eq!(auto.read(&mut record).unwrap(), "0");
        auto.write(&mut record, None);
        assert_eq!(record["EnableNextEpisodeAutoPlay"], true);
    }

    #[test]
    fn the_rest_of_a_record_stays() {
        let mut record = json!({ "CustomPrefs": { "other": "1" }, "ShowSidebar": true });
        *Synced::LibrarySorts.place(&mut record) = "{}".into();
        let whole = json!({
            "CustomPrefs": { "other": "1", "librarySorts": "{}" },
            "ShowSidebar": true,
        });
        assert_eq!(record, whole);
    }
}

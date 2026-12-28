//! Local persistence in an embedded redb key-value store
//! (`ferrofin.redb`): the Jellyfin session, settings, the index of
//! finished downloads and the library metadata saved for offline browsing.
//!
//! redb keeps keys sorted, so "all episodes of a series, in order" is a
//! range scan over an index table whose keys are built for that order.

use crate::api::{Item, UserData};
use crate::config::data_dir;
use redb::{
    Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition,
    WriteTransaction,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::OnceLock;

type Table = TableDefinition<'static, &'static str, &'static str>;

const SETTINGS: Table = TableDefinition::new("settings");
/// At most one entry, under `CURRENT`: the signed-in server and account.
const SESSION: Table = TableDefinition::new("session");
/// Item id to a JSON `Download`.
const DOWNLOADS: Table = TableDefinition::new("downloads");
/// Item id to a JSON `Stored`.
const ITEMS: Table = TableDefinition::new("items");
/// Sort key (see `index_keys`) to item id.
const INDEX: Table = TableDefinition::new("item_index");
/// Whole responses that have no natural per-item shape (libraries, Home).
const CACHE: Table = TableDefinition::new("cache");

/// Item id to the position, in seconds, where playback stopped while the
/// server could not be told.
const PENDING: Table = TableDefinition::new("pending_stops");

/// Item id to how far its download had come (JSON, see `downloads::Kept`).
const UNFINISHED: Table = TableDefinition::new("unfinished_downloads");

const ALL_TABLES: [Table; 8] = [
    SETTINGS, SESSION, DOWNLOADS, ITEMS, INDEX, CACHE, PENDING, UNFINISHED,
];
const CURRENT: &str = "current";
/// Setting that asks for the file to be written anew at the next start.
const REWRITE: &str = "rewrite";
/// Separates the parts of an index key; never occurs in ids.
const SEP: char = '\0';

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Session {
    pub server: String,
    pub username: String,
    pub user_id: String,
    /// Only set by early versions, which kept the token here.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token: String,
}

#[derive(Serialize, Deserialize)]
struct Download {
    added: u64,
    item: String,
    path: String,
    /// Files saved next to the media file, such as subtitles.
    #[serde(default)]
    extras: Vec<String>,
}

/// An item as saved for offline browsing, with what the store needs to
/// keep its indexes and the sync's pruning right.
#[derive(PartialEq, Serialize, Deserialize)]
struct Stored {
    item: Item,
    /// The library or folder listing this item appears in, and where.
    list: Option<(String, u64)>,
    /// Set by the background sync: owning library and sync generation.
    view: Option<String>,
    generation: Option<i64>,
}

static STORE: OnceLock<Option<Database>> = OnceLock::new();

fn open() -> Result<Database, redb::Error> {
    let path = data_dir().join("ferrofin.redb");
    let db = Database::create(&path)?;
    owner_only(&path);
    // Create every table up front so reads never meet a missing one.
    let txn = db.begin_write()?;
    for table in ALL_TABLES {
        txn.open_table(table)?;
    }
    txn.commit()?;

    if rewrite_wanted(&db)? {
        let copy = path.with_extension("redb.new");
        match copy_to(&db, &copy) {
            Ok(()) => {
                drop(db);
                let _ = std::fs::rename(&copy, &path);
                return Ok(Database::create(&path)?);
            }
            // The old file still works; the next start tries again.
            Err(error) => eprintln!("ferrofin: cannot rewrite the database: {error}"),
        }
    }
    Ok(db)
}

/// The file tells what its owner watches.
fn owner_only(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn rewrite_wanted(db: &Database) -> Result<bool, redb::Error> {
    let settings = db.begin_read()?.open_table(SETTINGS)?;
    Ok(settings.get(REWRITE)?.is_some())
}

/// Copies everything into a new file. The database leaves removed values in
/// unused parts of its file; the copy has none of them.
fn copy_to(db: &Database, path: &Path) -> Result<(), redb::Error> {
    let _ = std::fs::remove_file(path);
    let new = Database::create(path)?;
    owner_only(path);
    let from = db.begin_read()?;
    let to = new.begin_write()?;
    for table in ALL_TABLES {
        let mut copy = to.open_table(table)?;
        for entry in from.open_table(table)?.iter()? {
            let (key, value) = entry?;
            copy.insert(key.value(), value.value())?;
        }
    }
    to.open_table(SETTINGS)?.remove(REWRITE)?;
    to.commit()?;
    Ok(())
}

fn db() -> Option<&'static Database> {
    STORE
        .get_or_init(|| {
            open()
                .map_err(|error| eprintln!("ferrofin: cannot open the database: {error}"))
                .ok()
        })
        .as_ref()
}

/// Runs `work` in one write transaction and commits it.
fn write(work: impl FnOnce(&WriteTransaction) -> Result<(), redb::Error>) {
    let Some(db) = db() else { return };
    let result = (|| {
        let txn = db.begin_write()?;
        work(&txn)?;
        txn.commit()?;
        Ok::<(), redb::Error>(())
    })();
    if let Err(error) = result {
        eprintln!("ferrofin: database write failed: {error}");
    }
}

fn read<T: Default>(work: impl FnOnce(&redb::ReadTransaction) -> Result<T, redb::Error>) -> T {
    let Some(db) = db() else {
        return T::default();
    };
    let result = (|| work(&db.begin_read()?))();
    result.unwrap_or_else(|error| {
        eprintln!("ferrofin: database read failed: {error}");
        T::default()
    })
}

fn get(table: Table, key: &str) -> Option<String> {
    read(|txn| {
        let table = txn.open_table(table)?;
        Ok(table.get(key)?.map(|value| value.value().to_string()))
    })
}

fn put(table: Table, key: &str, value: Option<&str>) {
    write(|txn| {
        let mut table = txn.open_table(table)?;
        match value {
            Some(value) => table.insert(key, value)?,
            None => table.remove(key)?,
        };
        Ok(())
    });
}

pub fn setting(key: &str) -> Option<String> {
    get(SETTINGS, key)
}

pub fn set_setting(key: &str, value: Option<&str>) {
    put(SETTINGS, key, value);
}

pub fn session() -> Option<Session> {
    serde_json::from_str(&get(SESSION, CURRENT)?).ok()
}

pub fn set_session(session: &Session) {
    if let Ok(json) = serde_json::to_string(session) {
        put(SESSION, CURRENT, Some(&json));
    }
}

/// Removes the token an earlier version saved, once it is kept elsewhere.
pub fn forget_token() {
    let Some(mut session) = session() else { return };
    if !session.token.is_empty() {
        set_setting(REWRITE, Some("1"));
        session.token.clear();
        set_session(&session);
    }
}

/// Finished downloads as (item JSON, file path, extra files), oldest first.
pub fn downloads() -> Vec<(String, String, Vec<String>)> {
    let mut downloads: Vec<Download> = read(|txn| {
        let table = txn.open_table(DOWNLOADS)?;
        let mut out = Vec::new();
        for entry in table.iter()? {
            if let Ok(download) = serde_json::from_str(entry?.1.value()) {
                out.push(download);
            }
        }
        Ok(out)
    });
    downloads.sort_by_key(|download| download.added);
    downloads
        .into_iter()
        .map(|download| (download.item, download.path, download.extras))
        .collect()
}

pub fn put_download(item_id: &str, item_json: &str, path: &str, extras: &[String]) {
    let download = Download {
        added: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        item: item_json.to_string(),
        path: path.to_string(),
        extras: extras.to_vec(),
    };
    if let Ok(json) = serde_json::to_string(&download) {
        put(DOWNLOADS, item_id, Some(&json));
    }
}

pub fn delete_download(item_id: &str) {
    put(DOWNLOADS, item_id, None);
}

/// How far the download of this item had come, if it was begun.
pub fn unfinished(item_id: &str) -> Option<String> {
    get(UNFINISHED, item_id)
}

pub fn set_unfinished(item_id: &str, json: Option<&str>) {
    put(UNFINISHED, item_id, json);
}

/// Ids of all items with a download that was begun but not finished.
pub fn unfinished_ids() -> Vec<String> {
    read(|txn| {
        let table = txn.open_table(UNFINISHED)?;
        let mut out = Vec::new();
        for entry in table.iter()? {
            out.push(entry?.0.value().to_string());
        }
        Ok(out)
    })
}

/// How a batch of items relates to the listing it came from.
#[derive(Clone, Copy, Default)]
pub struct Placement<'a> {
    /// The library or folder whose listing these items are, with the
    /// position of the first one.
    pub list: Option<(&'a str, usize)>,
    /// Set by the background sync: owning library and sync generation.
    pub sync: Option<(&'a str, i64)>,
}

fn order(number: Option<i32>) -> String {
    format!("{:010}", number.unwrap_or(0).max(0))
}

/// The index entries an item should have. Each key sorts its group in
/// display order: listings by position, seasons by number, episodes by
/// season then episode number, tracks by disc then track number.
fn index_keys(stored: &Stored) -> Vec<String> {
    let item = &stored.item;
    let mut keys = Vec::new();
    if let Some((list, position)) = &stored.list {
        keys.push(format!("L{SEP}{list}{SEP}{position:010}"));
    }
    let id = &item.id;
    let major = order(item.parent_index_number);
    let minor = order(item.index_number);
    match (item.kind.as_str(), &item.series_id, &item.album_id) {
        ("Season", Some(series), _) => keys.push(format!("S{SEP}{series}{SEP}{minor}{SEP}{id}")),
        ("Episode", Some(series), _) => {
            keys.push(format!("E{SEP}{series}{SEP}{major}{SEP}{minor}{SEP}{id}"))
        }
        ("Audio", _, Some(album)) => {
            keys.push(format!("T{SEP}{album}{SEP}{major}{SEP}{minor}{SEP}{id}"))
        }
        _ => {}
    }
    keys
}

fn remove_item(txn: &WriteTransaction, id: &str) -> Result<(), redb::Error> {
    let mut items = txn.open_table(ITEMS)?;
    let old = items.remove(id)?.map(|value| value.value().to_string());
    if let Some(old) = old.and_then(|json| serde_json::from_str::<Stored>(&json).ok()) {
        let mut index = txn.open_table(INDEX)?;
        for key in index_keys(&old) {
            // A listing slot may have been taken over by another item.
            let ours = index.get(key.as_str())?.is_some_and(|v| v.value() == id);
            if ours {
                index.remove(key.as_str())?;
            }
        }
    }
    Ok(())
}

/// Inserts or refreshes items in one transaction. An item keeps its
/// listing position and sync stamp when this batch does not set them.
pub fn put_items(new_items: &[Item], placement: Placement) {
    if new_items.is_empty() {
        return;
    }
    // Most of what comes in is already here unchanged. Finding that out
    // only takes reading; writing would also wait for the disk.
    let changed: Vec<Stored> = read(|txn| {
        let items = txn.open_table(ITEMS)?;
        let mut changed = Vec::new();
        for (offset, item) in new_items.iter().enumerate() {
            let previous: Option<Stored> = items
                .get(item.id.as_str())?
                .and_then(|value| serde_json::from_str(value.value()).ok());
            let stored = Stored {
                item: item.clone(),
                list: placement
                    .list
                    .map(|(list, start)| (list.to_string(), (start + offset) as u64))
                    .or(previous.as_ref().and_then(|p| p.list.clone())),
                view: placement
                    .sync
                    .map(|(view, _)| view.to_string())
                    .or(previous.as_ref().and_then(|p| p.view.clone())),
                generation: placement
                    .sync
                    .map(|(_, generation)| generation)
                    .or(previous.as_ref().and_then(|p| p.generation)),
            };
            if previous.as_ref() != Some(&stored) {
                changed.push(stored);
            }
        }
        Ok(changed)
    });
    if changed.is_empty() {
        return;
    }
    write(|txn| {
        for stored in &changed {
            let id = stored.item.id.as_str();
            let Ok(json) = serde_json::to_string(stored) else {
                continue;
            };
            // Drop the old index entries first: its position or episode
            // number may have changed.
            remove_item(txn, id)?;
            txn.open_table(ITEMS)?.insert(id, json.as_str())?;
            let mut index = txn.open_table(INDEX)?;
            for key in index_keys(stored) {
                index.insert(key.as_str(), id)?;
            }
        }
        Ok(())
    });
}

/// Items whose index key starts with `prefix`, in key order. `keep` can
/// reject entries the index points at but that no longer belong there.
fn scan(prefix: &str, keep: impl Fn(&Stored, &str) -> bool) -> Vec<Item> {
    // Everything with this prefix sorts before the prefix followed by the
    // next character after the separator.
    let end = format!("{}\u{1}", prefix.trim_end_matches(SEP));
    read(|txn| {
        let index = txn.open_table(INDEX)?;
        let items = txn.open_table(ITEMS)?;
        let mut out = Vec::new();
        for entry in index.range(prefix..end.as_str())? {
            let (key, id) = entry?;
            let Some(json) = items.get(id.value())? else {
                continue;
            };
            if let Ok(stored) = serde_json::from_str::<Stored>(json.value())
                && keep(&stored, key.value())
            {
                out.push(stored.item);
            }
        }
        Ok(out)
    })
}

/// The saved listing of a library or folder, in server order.
pub fn listed_items(list_id: &str) -> Vec<Item> {
    scan(&format!("L{SEP}{list_id}{SEP}"), |stored, key| {
        // Skip slots whose item has since moved to another position.
        index_keys(stored).first().is_some_and(|own| own == key)
    })
}

/// One saved item by its id.
pub fn item(item_id: &str) -> Option<Item> {
    let stored: Stored = serde_json::from_str(&get(ITEMS, item_id)?).ok()?;
    Some(stored.item)
}

pub fn seasons(series_id: &str) -> Vec<Item> {
    scan(&format!("S{SEP}{series_id}{SEP}"), |_, _| true)
}

pub fn episodes(series_id: &str, season_id: Option<&str>) -> Vec<Item> {
    scan(&format!("E{SEP}{series_id}{SEP}"), |stored, _| {
        season_id.is_none_or(|season| stored.item.season_id.as_deref() == Some(season))
    })
}

pub fn album_tracks(album_id: &str) -> Vec<Item> {
    scan(&format!("T{SEP}{album_id}{SEP}"), |_, _| true)
}

/// Visits every saved item. There is no query language to lean on, so
/// search and pruning are plain scans; fine for a personal library.
fn all_items(mut visit: impl FnMut(&str, &str)) {
    read(|txn| {
        let items = txn.open_table(ITEMS)?;
        for entry in items.iter()? {
            let (id, json) = entry?;
            visit(id.value(), json.value());
        }
        Ok(())
    })
}

pub fn search_items(term: &str) -> Vec<Item> {
    const KINDS: [&str; 5] = ["Movie", "Series", "Episode", "MusicAlbum", "Audio"];
    let needle = term.to_lowercase();
    let mut found = Vec::new();
    all_items(|_, json| {
        // Cheap text check first, so most items are never parsed.
        if json.to_lowercase().contains(&needle)
            && let Ok(stored) = serde_json::from_str::<Stored>(json)
            && KINDS.contains(&stored.item.kind.as_str())
            && stored.item.name.to_lowercase().contains(&needle)
        {
            found.push(stored.item);
        }
    });
    found.sort_by_key(|item| item.name.to_lowercase());
    found.truncate(100);
    found
}

/// Removes a library's items that the sync of `generation` did not see.
pub fn prune_view(view_id: &str, generation: i64) {
    let mut stale = Vec::new();
    all_items(|id, json| {
        if let Ok(stored) = serde_json::from_str::<Stored>(json)
            && stored.view.as_deref() == Some(view_id)
            && stored.generation != Some(generation)
        {
            stale.push(id.to_string());
        }
    });
    if stale.is_empty() {
        return;
    }
    write(|txn| {
        for id in &stale {
            remove_item(txn, id)?;
        }
        Ok(())
    });
}

pub fn item_count() -> usize {
    read(|txn| Ok(txn.open_table(ITEMS)?.len()? as usize))
}

pub fn cache_get(key: &str) -> Option<String> {
    get(CACHE, key)
}

pub fn cache_put(key: &str, value: &str) {
    put(CACHE, key, Some(value));
}

/// Changes a saved item in place, e.g. its watch state. Its place in
/// listings and its index entries are untouched, so `change` must not
/// alter ids or episode numbers. A download keeps a copy of its item,
/// which may be the only one there is; that copy is changed as well.
pub fn update_item(item_id: &str, change: impl Fn(&mut Item)) {
    write(|txn| {
        let mut items = txn.open_table(ITEMS)?;
        let stored: Option<Stored> = items
            .get(item_id)?
            .and_then(|value| serde_json::from_str(value.value()).ok());
        if let Some(mut stored) = stored {
            change(&mut stored.item);
            if let Ok(json) = serde_json::to_string(&stored) {
                items.insert(item_id, json.as_str())?;
            }
        }
        let mut downloads = txn.open_table(DOWNLOADS)?;
        let download: Option<Download> = downloads
            .get(item_id)?
            .and_then(|value| serde_json::from_str(value.value()).ok());
        if let Some(mut download) = download
            && let Ok(mut item) = serde_json::from_str::<Item>(&download.item)
        {
            change(&mut item);
            if let Ok(json) = serde_json::to_string(&item) {
                download.item = json;
            }
            if let Ok(json) = serde_json::to_string(&download) {
                downloads.insert(item_id, json.as_str())?;
            }
        }
        Ok(())
    });
}

/// The watch state last known for an item: that of the saved library,
/// which the server's answers keep fresh, or else that of its download.
pub fn watch_state(item_id: &str) -> Option<UserData> {
    item(item_id)
        .or_else(|| {
            let download: Download = serde_json::from_str(&get(DOWNLOADS, item_id)?).ok()?;
            serde_json::from_str(&download.item).ok()
        })?
        .user_data
}

/// Watch state of one item that the server has not been told yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    /// Where playback stopped, in seconds.
    pub seconds: Option<f64>,
    /// A watched flag to set: finished playing, or marked by hand.
    pub played: Option<bool>,
}

fn pending_change(item_id: &str, change: impl FnOnce(&mut Pending)) {
    write(|txn| {
        let mut table = txn.open_table(PENDING)?;
        let mut pending: Pending = table
            .get(item_id)?
            .and_then(|value| serde_json::from_str(value.value()).ok())
            .unwrap_or_default();
        change(&mut pending);
        if let Ok(json) = serde_json::to_string(&pending) {
            table.insert(item_id, json.as_str())?;
        }
        Ok(())
    });
}

/// Queues a stop position. A watched flag already queued for the item is
/// kept and sent first.
pub fn pending_position(item_id: &str, seconds: f64) {
    pending_change(item_id, |pending| pending.seconds = Some(seconds));
}

/// Queues a watched flag. It replaces any queued position: marking an item
/// says more than where it was last stopped.
pub fn pending_played(item_id: &str, played: bool) {
    pending_change(item_id, |pending| {
        *pending = Pending {
            seconds: None,
            played: Some(played),
        }
    });
}

pub fn pending(item_id: &str) -> Option<Pending> {
    serde_json::from_str(&get(PENDING, item_id)?).ok()
}

pub fn pending_remove(item_id: &str) {
    put(PENDING, item_id, None);
}

pub fn pending_all() -> Vec<(String, Pending)> {
    read(|txn| {
        let table = txn.open_table(PENDING)?;
        let mut out = Vec::new();
        for entry in table.iter()? {
            let (id, value) = entry?;
            if let Ok(pending) = serde_json::from_str(value.value()) {
                out.push((id.value().to_string(), pending));
            }
        }
        Ok(out)
    })
}

/// Forgets the cached library, e.g. when signing in to another account.
pub fn clear_library() {
    write(|txn| {
        for table in [ITEMS, INDEX, CACHE, PENDING] {
            txn.delete_table(table)?;
            txn.open_table(table)?;
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, kind: &str, name: &str) -> Item {
        Item {
            id: id.into(),
            kind: kind.into(),
            name: name.into(),
            ..Item::default()
        }
    }

    #[test]
    fn copy_leaves_removed_values_behind() {
        let dir = std::env::temp_dir().join(format!("ferrofin-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let contains = |path: &Path, text: &str| {
            let bytes = std::fs::read(path).unwrap();
            bytes
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        };
        let (old, new) = (dir.join("old.redb"), dir.join("new.redb"));
        let db = Database::create(&old).unwrap();
        for value in ["the-old-secret", "kept"] {
            let txn = db.begin_write().unwrap();
            for table in ALL_TABLES {
                txn.open_table(table).unwrap();
            }
            let mut session = txn.open_table(SESSION).unwrap();
            session.insert(CURRENT, value).unwrap();
            let mut settings = txn.open_table(SETTINGS).unwrap();
            settings.insert(REWRITE, "1").unwrap();
            drop((session, settings));
            txn.commit().unwrap();
        }
        // Windows lets nobody read the file while the database is open, and
        // closing it can already drop the value.
        #[cfg(not(windows))]
        assert!(contains(&old, "the-old-secret"));
        assert!(rewrite_wanted(&db).unwrap());

        copy_to(&db, &new).unwrap();
        assert!(!contains(&new, "the-old-secret"));
        assert!(contains(&new, "kept"));
        assert!(!rewrite_wanted(&Database::create(&new).unwrap()).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn items_round_trip() {
        let dir = std::env::temp_dir().join(format!("ferrofin-test-{}", std::process::id()));
        // SAFETY: set before the store is first opened; no other test uses it.
        unsafe { std::env::set_var("FERROFIN_CONFIG_DIR", &dir) };

        let movies = [item("m1", "Movie", "Alpha"), item("m2", "Movie", "Beta")];
        put_items(
            &movies,
            Placement {
                list: Some(("view", 0)),
                sync: Some(("view", 1)),
            },
        );
        let mut episode = item("e1", "Episode", "Pilot");
        episode.series_id = Some("s1".into());
        episode.season_id = Some("se1".into());
        episode.index_number = Some(1);
        put_items(&[episode], Placement::default());

        let listed = listed_items("view");
        assert_eq!(
            listed.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["m1", "m2"]
        );
        assert_eq!(episodes("s1", Some("se1")).len(), 1);
        assert_eq!(episodes("s1", None).len(), 1);
        assert_eq!(search_items("alp").len(), 1);

        // A refresh without placement keeps the listing position...
        put_items(&[item("m2", "Movie", "Beta 2")], Placement::default());
        let listed = listed_items("view");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[1].name, "Beta 2");

        // Saving the same again changes nothing, a moved item moves.
        put_items(&[item("m2", "Movie", "Beta 2")], Placement::default());
        assert_eq!(listed_items("view")[1].name, "Beta 2");
        put_items(
            &[item("m2", "Movie", "Beta 2")],
            Placement {
                list: Some(("view", 7)),
                sync: Some(("view", 1)),
            },
        );
        let listed = listed_items("view");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[1].id, "m2");

        // ...and a newer sync that only saw m1 drops m2 but not the episode.
        put_items(
            &movies[..1],
            Placement {
                list: Some(("view", 0)),
                sync: Some(("view", 2)),
            },
        );
        prune_view("view", 2);
        assert_eq!(listed_items("view").len(), 1);
        assert_eq!(item_count(), 2);

        cache_put("views", "[1]");
        cache_put("views", "[2]");
        assert_eq!(cache_get("views").as_deref(), Some("[2]"));

        // Watch progress made offline: saved into the item and queued.
        update_item("m1", |item| item.set_progress(0.0001234, 0.0));
        let resumed = listed_items("view");
        assert_eq!(
            resumed[0]
                .user_data
                .as_ref()
                .map(|d| d.playback_position_ticks),
            Some(1234)
        );
        // A download's own copy of the item follows, also when the
        // library has none.
        for id in ["m1", "gone"] {
            let json = serde_json::to_string(&item(id, "Movie", "Saved")).unwrap();
            put_download(id, &json, "/nowhere", &[]);
            update_item(id, |item| item.set_progress(600.0, 6000.0));
            let state = watch_state(id).unwrap();
            assert_eq!(state.playback_position_ticks, 6_000_000_000);
            let saved: Item = serde_json::from_str(&downloads().pop().unwrap().0).unwrap();
            assert_eq!(saved.user_data, Some(state));
            delete_download(id);
        }
        assert_eq!(watch_state("gone"), None);
        pending_position("m1", 10.0);
        pending_position("m1", 42.5);
        let queued = |seconds, played| vec![("m1".to_string(), Pending { seconds, played })];
        assert_eq!(pending_all(), queued(Some(42.5), None));
        // A mark replaces the position; a later position keeps the mark.
        pending_played("m1", true);
        assert_eq!(pending_all(), queued(None, Some(true)));
        pending_position("m1", 7.0);
        assert_eq!(pending_all(), queued(Some(7.0), Some(true)));
        pending_remove("m1");
        assert!(pending_all().is_empty());

        clear_library();
        assert_eq!(item_count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}

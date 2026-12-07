//! Local persistence in an embedded Turso database (`slap-lipper.db`):
//! the Jellyfin session, settings and the index of finished downloads.
//!
//! Turso's API is async but, for a local file, needs no particular runtime,
//! so the few small statements the app runs are simply blocked on.

use crate::api::Item;
use crate::config::data_dir;
use pollster::block_on;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use turso::{Builder, Connection, Database, Value};

const SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    )",
    // At most one row: the server and account the app is signed in to.
    "CREATE TABLE IF NOT EXISTS session (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        server TEXT NOT NULL,
        username TEXT NOT NULL,
        user_id TEXT NOT NULL,
        token TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS downloads (
        item_id TEXT PRIMARY KEY,
        item TEXT NOT NULL,
        path TEXT NOT NULL
    )",
    // Library metadata for offline browsing. `list_id` and `position` say
    // which library or folder listing an item appears in and where;
    // `view_id` and `generation` are set by the background sync so it can
    // drop what has disappeared from the server.
    "CREATE TABLE IF NOT EXISTS items (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        name TEXT NOT NULL,
        list_id TEXT,
        position INTEGER,
        series_id TEXT,
        season_id TEXT,
        album_id TEXT,
        parent_index INTEGER,
        idx INTEGER,
        view_id TEXT,
        generation INTEGER,
        json TEXT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS items_list ON items (list_id, position)",
    "CREATE INDEX IF NOT EXISTS items_series ON items (series_id, kind)",
    "CREATE INDEX IF NOT EXISTS items_album ON items (album_id, kind)",
    // Whole responses that have no natural row shape (libraries, Home).
    "CREATE TABLE IF NOT EXISTS cache (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    )",
];

#[derive(Clone, Default)]
pub struct Session {
    pub server: String,
    pub username: String,
    pub user_id: String,
    pub token: String,
}

struct Store {
    conn: Connection,
    _db: Database,
}

static STORE: OnceLock<Option<Mutex<Store>>> = OnceLock::new();

fn open(path: &Path) -> turso::Result<Store> {
    block_on(async {
        let db = Builder::new_local(&path.to_string_lossy()).build().await?;
        let conn = db.connect()?;
        for statement in SCHEMA {
            conn.execute(statement, ()).await?;
        }
        Ok(Store { conn, _db: db })
    })
}

fn store() -> Option<&'static Mutex<Store>> {
    STORE
        .get_or_init(|| {
            let path = data_dir().join("slap-lipper.db");
            match open(&path) {
                Ok(store) => {
                    // The database holds the access token: owner-only.
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ =
                            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                    }
                    Some(Mutex::new(store))
                }
                Err(error) => {
                    eprintln!("slap-lipper: cannot open {}: {error}", path.display());
                    None
                }
            }
        })
        .as_ref()
}

fn execute(sql: &str, params: Vec<Value>) {
    let Some(store) = store() else { return };
    let Ok(store) = store.lock() else { return };
    if let Err(error) = block_on(store.conn.execute(sql, params)) {
        eprintln!("slap-lipper: database write failed: {error}");
    }
}

/// Runs a query and returns every row as text columns.
fn query(sql: &str, params: Vec<Value>) -> Vec<Vec<String>> {
    let Some(store) = store() else {
        return Vec::new();
    };
    let Ok(store) = store.lock() else {
        return Vec::new();
    };
    let result: turso::Result<Vec<Vec<String>>> = block_on(async {
        let mut rows = store.conn.query(sql, params).await?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await? {
            let mut columns = Vec::with_capacity(row.column_count());
            for index in 0..row.column_count() {
                columns.push(match row.get_value(index)? {
                    Value::Text(text) => text,
                    Value::Integer(number) => number.to_string(),
                    Value::Real(number) => number.to_string(),
                    _ => String::new(),
                });
            }
            out.push(columns);
        }
        Ok(out)
    });
    result.unwrap_or_else(|error| {
        eprintln!("slap-lipper: database read failed: {error}");
        Vec::new()
    })
}

fn text(value: &str) -> Value {
    Value::Text(value.to_string())
}

pub fn setting(key: &str) -> Option<String> {
    query("SELECT value FROM settings WHERE key = ?1", vec![text(key)])
        .into_iter()
        .next()
        .and_then(|row| row.into_iter().next())
}

pub fn set_setting(key: &str, value: Option<&str>) {
    execute("DELETE FROM settings WHERE key = ?1", vec![text(key)]);
    if let Some(value) = value {
        execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)",
            vec![text(key), text(value)],
        );
    }
}

pub fn session() -> Option<Session> {
    let row = query(
        "SELECT server, username, user_id, token FROM session WHERE id = 1",
        Vec::new(),
    )
    .into_iter()
    .next()?;
    let mut columns = row.into_iter();
    Some(Session {
        server: columns.next()?,
        username: columns.next()?,
        user_id: columns.next()?,
        token: columns.next()?,
    })
}

pub fn set_session(session: &Session) {
    execute("DELETE FROM session", Vec::new());
    execute(
        "INSERT INTO session (id, server, username, user_id, token) VALUES (1, ?1, ?2, ?3, ?4)",
        vec![
            text(&session.server),
            text(&session.username),
            text(&session.user_id),
            text(&session.token),
        ],
    );
}

/// Finished downloads as (item JSON, file path).
pub fn downloads() -> Vec<(String, String)> {
    query(
        "SELECT item, path FROM downloads ORDER BY rowid",
        Vec::new(),
    )
    .into_iter()
    .filter_map(|row| {
        let mut columns = row.into_iter();
        Some((columns.next()?, columns.next()?))
    })
    .collect()
}

pub fn put_download(item_id: &str, item_json: &str, path: &str) {
    delete_download(item_id);
    execute(
        "INSERT INTO downloads (item_id, item, path) VALUES (?1, ?2, ?3)",
        vec![text(item_id), text(item_json), text(path)],
    );
}

pub fn delete_download(item_id: &str) {
    execute(
        "DELETE FROM downloads WHERE item_id = ?1",
        vec![text(item_id)],
    );
}

fn optional_text(value: Option<&str>) -> Value {
    value.map(text).unwrap_or(Value::Null)
}

fn optional_int(value: Option<i64>) -> Value {
    value.map(Value::Integer).unwrap_or(Value::Null)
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

/// Inserts or refreshes items in one transaction. Listing and sync
/// columns keep their previous value when this batch does not set them.
pub fn put_items(items: &[Item], placement: Placement) {
    const UPSERT: &str = "INSERT INTO items
        (id, kind, name, list_id, position, series_id, season_id, album_id,
         parent_index, idx, view_id, generation, json)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
        ON CONFLICT (id) DO UPDATE SET
            kind = excluded.kind,
            name = excluded.name,
            list_id = COALESCE(excluded.list_id, items.list_id),
            position = COALESCE(excluded.position, items.position),
            series_id = excluded.series_id,
            season_id = excluded.season_id,
            album_id = excluded.album_id,
            parent_index = excluded.parent_index,
            idx = excluded.idx,
            view_id = COALESCE(excluded.view_id, items.view_id),
            generation = COALESCE(excluded.generation, items.generation),
            json = excluded.json";
    if items.is_empty() {
        return;
    }
    let Some(store) = store() else { return };
    let Ok(store) = store.lock() else { return };
    let result: turso::Result<()> = block_on(async {
        store.conn.execute("BEGIN", ()).await?;
        for (offset, item) in items.iter().enumerate() {
            let Ok(json) = serde_json::to_string(item) else {
                continue;
            };
            let params = vec![
                text(&item.id),
                text(&item.kind),
                text(&item.name),
                optional_text(placement.list.map(|(id, _)| id)),
                optional_int(placement.list.map(|(_, start)| (start + offset) as i64)),
                optional_text(item.series_id.as_deref()),
                optional_text(item.season_id.as_deref()),
                optional_text(item.album_id.as_deref()),
                optional_int(item.parent_index_number.map(i64::from)),
                optional_int(item.index_number.map(i64::from)),
                optional_text(placement.sync.map(|(view, _)| view)),
                optional_int(placement.sync.map(|(_, generation)| generation)),
                text(&json),
            ];
            store.conn.execute(UPSERT, params).await?;
        }
        store.conn.execute("COMMIT", ()).await?;
        Ok(())
    });
    if let Err(error) = result {
        let _ = block_on(store.conn.execute("ROLLBACK", ()));
        eprintln!("slap-lipper: caching items failed: {error}");
    }
}

fn items_where(condition: &str, params: Vec<Value>) -> Vec<Item> {
    query(&format!("SELECT json FROM items WHERE {condition}"), params)
        .into_iter()
        .filter_map(|row| serde_json::from_str(row.first()?).ok())
        .collect()
}

/// The saved listing of a library or folder, in server order.
pub fn listed_items(list_id: &str) -> Vec<Item> {
    items_where("list_id = ?1 ORDER BY position", vec![text(list_id)])
}

pub fn seasons(series_id: &str) -> Vec<Item> {
    items_where(
        "kind = 'Season' AND series_id = ?1 ORDER BY idx",
        vec![text(series_id)],
    )
}

pub fn episodes(series_id: &str, season_id: Option<&str>) -> Vec<Item> {
    match season_id {
        Some(season_id) => items_where(
            "kind = 'Episode' AND series_id = ?1 AND season_id = ?2 ORDER BY parent_index, idx",
            vec![text(series_id), text(season_id)],
        ),
        None => items_where(
            "kind = 'Episode' AND series_id = ?1 ORDER BY parent_index, idx",
            vec![text(series_id)],
        ),
    }
}

pub fn album_tracks(album_id: &str) -> Vec<Item> {
    items_where(
        "kind = 'Audio' AND album_id = ?1 ORDER BY parent_index, idx",
        vec![text(album_id)],
    )
}

pub fn search_items(term: &str) -> Vec<Item> {
    let pattern = format!("%{}%", term.replace(['%', '_'], ""));
    items_where(
        "name LIKE ?1 AND kind IN ('Movie', 'Series', 'Episode', 'MusicAlbum', 'Audio')
         ORDER BY name LIMIT 100",
        vec![text(&pattern)],
    )
}

/// Removes a library's items that the sync of `generation` did not see.
pub fn prune_view(view_id: &str, generation: i64) {
    execute(
        "DELETE FROM items WHERE view_id = ?1 AND generation <> ?2",
        vec![text(view_id), Value::Integer(generation)],
    );
}

pub fn item_count() -> usize {
    query("SELECT COUNT(*) FROM items", Vec::new())
        .first()
        .and_then(|row| row.first()?.parse().ok())
        .unwrap_or(0)
}

pub fn cache_get(key: &str) -> Option<String> {
    query("SELECT value FROM cache WHERE key = ?1", vec![text(key)])
        .into_iter()
        .next()
        .and_then(|row| row.into_iter().next())
}

pub fn cache_put(key: &str, value: &str) {
    execute("DELETE FROM cache WHERE key = ?1", vec![text(key)]);
    execute(
        "INSERT INTO cache (key, value) VALUES (?1, ?2)",
        vec![text(key), text(value)],
    );
}

/// Forgets the cached library, e.g. when signing in to another account.
pub fn clear_library() {
    execute("DELETE FROM items", Vec::new());
    execute("DELETE FROM cache", Vec::new());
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
    fn items_round_trip() {
        let dir = std::env::temp_dir().join(format!("slap-lipper-test-{}", std::process::id()));
        // SAFETY: set before the store is first opened; this is the only test.
        unsafe { std::env::set_var("SLAP_LIPPER_CONFIG_DIR", &dir) };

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

        clear_library();
        assert_eq!(item_count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}

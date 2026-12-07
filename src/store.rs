//! Local persistence in an embedded Turso database (`slap-lipper.db`):
//! the Jellyfin session, settings and the index of finished downloads.
//!
//! Turso's API is async but, for a local file, needs no particular runtime,
//! so the few small statements the app runs are simply blocked on.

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
                        let _ = std::fs::set_permissions(
                            &path,
                            std::fs::Permissions::from_mode(0o600),
                        );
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
    query("SELECT item, path FROM downloads ORDER BY rowid", Vec::new())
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

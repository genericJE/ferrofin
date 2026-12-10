//! The data layer the UI talks to. Every successful fetch is written
//! through to the local database, and when the server cannot be reached
//! the same request is answered from there, so anything that was synced or
//! seen before can still be browsed offline.

use crate::api::{Client, Item, Unreachable};
use crate::images;
use crate::store::{self, Placement};
use anyhow::Result;
use std::time::{SystemTime, UNIX_EPOCH};

const SYNC_INTERVAL_SECS: i64 = 6 * 60 * 60;
const SYNC_PAGE: usize = 500;

/// A result plus whether it came from the local copy.
pub struct Loaded<T> {
    pub data: T,
    pub offline: bool,
}

pub type Sections = Vec<(String, Vec<Item>)>;

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Stores a live result, or falls back to the saved copy if the request
/// failed only because the server is unreachable.
fn resolve<T>(
    live: Result<T>,
    save: impl FnOnce(&T),
    saved: impl FnOnce() -> Option<T>,
) -> Result<Loaded<T>> {
    match live {
        Ok(data) => {
            save(&data);
            Ok(Loaded {
                data,
                offline: false,
            })
        }
        Err(error) if error.is::<Unreachable>() => match saved() {
            Some(data) => Ok(Loaded {
                data,
                offline: true,
            }),
            None => Err(error),
        },
        Err(error) => Err(error),
    }
}

fn non_empty(items: Vec<Item>) -> Option<Vec<Item>> {
    (!items.is_empty()).then_some(items)
}

fn cached_json<T: serde::de::DeserializeOwned>(key: &str) -> Option<T> {
    serde_json::from_str(&store::cache_get(key)?).ok()
}

fn cache_json<T: serde::Serialize>(key: &str, value: &T) {
    if let Ok(json) = serde_json::to_string(value) {
        store::cache_put(key, &json);
    }
}

pub fn views(client: &Client) -> Result<Loaded<Vec<Item>>> {
    resolve(
        client.views(),
        |views| cache_json("views", views),
        || cached_json("views"),
    )
}

pub fn home(client: &Client) -> Result<Loaded<Sections>> {
    let live = (|| {
        let mut sections = vec![
            ("Continue watching".to_string(), client.resume()?),
            ("Next up".to_string(), client.next_up().unwrap_or_default()),
        ];
        for view in client.views()? {
            if let Ok(latest) = client.latest(&view.id) {
                sections.push((format!("Latest in {}", view.name), latest));
            }
        }
        sections.retain(|(_, items)| !items.is_empty());
        Ok(sections)
    })();
    resolve(
        live,
        |sections| cache_json("home", sections),
        || cached_json("home"),
    )
}

/// One page of a library or folder listing, plus the total. Offline, the
/// whole saved listing is returned as the first page.
pub fn library_page(
    client: &Client,
    view: &Item,
    start: usize,
    limit: usize,
) -> Result<Loaded<(Vec<Item>, usize)>> {
    resolve(
        client.library_page(view, start, limit),
        |(items, _)| {
            store::put_items(
                items,
                Placement {
                    list: Some((&view.id, start)),
                    sync: None,
                },
            )
        },
        || {
            if start > 0 {
                return Some((Vec::new(), start));
            }
            let items = non_empty(store::listed_items(&view.id))?;
            let total = items.len();
            Some((items, total))
        },
    )
}

pub fn seasons(client: &Client, series_id: &str) -> Result<Loaded<Vec<Item>>> {
    resolve(
        client.seasons(series_id),
        |items| store::put_items(items, Placement::default()),
        || non_empty(store::seasons(series_id)),
    )
}

pub fn episodes(
    client: &Client,
    series_id: &str,
    season_id: Option<&str>,
) -> Result<Loaded<Vec<Item>>> {
    resolve(
        client.episodes(series_id, season_id),
        |items| store::put_items(items, Placement::default()),
        || non_empty(store::episodes(series_id, season_id)),
    )
}

pub fn album_tracks(client: &Client, album_id: &str) -> Result<Loaded<Vec<Item>>> {
    resolve(
        client.album_tracks(album_id),
        |items| store::put_items(items, Placement::default()),
        || non_empty(store::album_tracks(album_id)),
    )
}

pub fn search(client: &Client, term: &str) -> Result<Loaded<Vec<Item>>> {
    resolve(
        client.search(term),
        |_| {},
        || Some(store::search_items(term)),
    )
}

/// When the library was last copied completely, in Unix seconds.
pub fn last_sync() -> Option<i64> {
    store::setting("last_sync")?.parse().ok()
}

/// How long ago `timestamp` was, in words.
pub fn ago(timestamp: i64) -> String {
    let seconds = (now() - timestamp).max(0);
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86400 => format!("{} h ago", seconds / 3600),
        _ => format!("{} days ago", seconds / 86400),
    }
}

/// Whether the saved library is missing or older than the sync interval.
pub fn sync_due() -> bool {
    let last = store::setting("last_sync")
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(0);
    store::item_count() == 0 || now() - last > SYNC_INTERVAL_SECS
}

/// Copies the metadata of every library into the database: the listing the
/// grid shows, plus all seasons, episodes and tracks underneath, and the
/// posters of the listed items. Returns the number of items saved.
pub fn sync(client: &Client) -> Result<usize> {
    let generation = now();
    let views = client.views()?;
    cache_json("views", &views);
    let mut saved = 0;
    let mut posters = Vec::new();

    for view in &views {
        // The listing as the grid pages through it, so positions match.
        let mut start = 0;
        loop {
            let (items, total) = client.library_page(view, start, SYNC_PAGE)?;
            let got = items.len();
            store::put_items(
                &items,
                Placement {
                    list: Some((&view.id, start)),
                    sync: Some((&view.id, generation)),
                },
            );
            posters.extend(
                items
                    .iter()
                    .filter_map(|item| client.image_url(item, images::POSTER_WIDTH)),
            );
            saved += got;
            start += got;
            if got == 0 || start >= total {
                break;
            }
        }

        let children = match view.collection_type.as_deref() {
            Some("tvshows") => "Season,Episode",
            Some("music") => "Audio",
            _ => "",
        };
        if !children.is_empty() {
            let mut start = 0;
            loop {
                let (items, total) = client.descendants(&view.id, children, start, SYNC_PAGE)?;
                let got = items.len();
                store::put_items(
                    &items,
                    Placement {
                        list: None,
                        sync: Some((&view.id, generation)),
                    },
                );
                saved += got;
                start += got;
                if got == 0 || start >= total {
                    break;
                }
            }
        }
        // Only reached when the whole library was read without an error.
        store::prune_view(&view.id, generation);
    }

    store::set_setting("last_sync", Some(&generation.to_string()));

    // Posters of everything a library grid shows, so the grids are not
    // blank offline. Episodes and tracks reuse their series or album art.
    for url in posters {
        images::prefetch(&url);
    }
    Ok(saved)
}

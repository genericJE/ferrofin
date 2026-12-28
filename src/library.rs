//! The data layer the UI talks to. Every successful fetch is written
//! through to the local database, and when the server cannot be reached
//! the same request is answered from there, so anything that was synced or
//! seen before can still be browsed offline.

use crate::api::{
    self, Client, Details, FullItem, Item, MediaSource, PlaySession, Unreachable, UserData,
};
use crate::images;
use crate::store::{self, Pending, Placement};
use crate::text::{tr, tr_with};
use anyhow::Result;
use std::time::{SystemTime, UNIX_EPOCH};

const SYNC_INTERVAL_SECS: i64 = 6 * 60 * 60;
const SYNC_PAGE: usize = 500;

/// A result plus whether it came from the local copy.
pub struct Loaded<T> {
    pub data: T,
    pub offline: bool,
}

impl<T> Loaded<T> {
    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> Loaded<U> {
        Loaded {
            data: change(self.data),
            offline: self.offline,
        }
    }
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
            (tr("Continue watching").to_string(), client.resume()?),
            (
                tr("Next up").to_string(),
                client.next_up().unwrap_or_default(),
            ),
        ];
        for view in client.views()? {
            if let Ok(latest) = client.latest(&view.id) {
                sections.push((tr_with("Latest in {0}", &[&view.name]), latest));
            }
        }
        sections.retain(|(_, items)| !items.is_empty());
        Ok(sections)
    })();
    resolve(live, |sections| cache_json("home", sections), saved_home)
}

// What is saved of a page, to show at once while the server is asked.

pub fn saved_views() -> Vec<Item> {
    cached_json("views").unwrap_or_default()
}

pub fn saved_home() -> Option<Sections> {
    cached_json("home")
}

pub fn saved_library(view_id: &str) -> Option<Vec<Item>> {
    non_empty(store::listed_items(view_id))
}

pub fn saved_seasons(series_id: &str) -> Option<Vec<Item>> {
    non_empty(store::seasons(series_id))
}

pub fn saved_episodes(series_id: &str, season_id: Option<&str>) -> Option<Vec<Item>> {
    non_empty(store::episodes(series_id, season_id))
}

pub fn saved_item(item_id: &str) -> Option<Item> {
    store::item(item_id)
}

pub fn saved_album(album_id: &str) -> Option<Vec<Item>> {
    non_empty(store::album_tracks(album_id))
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
            let items = saved_library(&view.id)?;
            let total = items.len();
            Some((items, total))
        },
    )
}

/// One item by its id, with its details. Kept for when the server cannot
/// be reached, apart from the item as it appears in listings.
pub fn full_item(client: &Client, item_id: &str) -> Result<Loaded<FullItem>> {
    resolve(
        client.full_item(item_id),
        |full| cache_json(&format!("item:{item_id}"), full),
        || saved_full_item(item_id),
    )
}

pub fn saved_full_item(item_id: &str) -> Option<FullItem> {
    let listed = store::item(item_id);
    let Some(mut full) = cached_json::<FullItem>(&format!("item:{item_id}")) else {
        // Its page was never opened: there are no details then.
        return listed.map(|item| FullItem {
            item,
            details: Details::default(),
        });
    };
    // Only the listed copy is told what was watched since.
    if let Some(listed) = listed {
        full.item.user_data = listed.user_data;
    }
    Some(full)
}

/// The files of an item. Those looked at before are also known offline.
pub fn media_sources(client: &Client, item_id: &str) -> Result<Loaded<Vec<MediaSource>>> {
    let key = format!("media:{item_id}");
    resolve(
        client.media_sources(item_id),
        |sources| cache_json(&key, sources),
        || cached_json(&key),
    )
}

pub fn seasons(client: &Client, series_id: &str) -> Result<Loaded<Vec<Item>>> {
    resolve(
        client.seasons(series_id),
        |items| store::put_items(items, Placement::default()),
        || saved_seasons(series_id),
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
        || saved_episodes(series_id, season_id),
    )
}

pub fn album_tracks(client: &Client, album_id: &str) -> Result<Loaded<Vec<Item>>> {
    resolve(
        client.album_tracks(album_id),
        |items| store::put_items(items, Placement::default()),
        || saved_album(album_id),
    )
}

pub fn search(client: &Client, term: &str) -> Result<Loaded<Vec<Item>>> {
    resolve(
        client.search(term),
        |_| {},
        || Some(store::search_items(term)),
    )
}

/// Updates the saved copy of an item with a playback position, so the
/// resume point and watched mark are right even offline.
fn save_progress(item_id: &str, seconds: f64, duration: f64) {
    store::update_item(item_id, |item| item.set_progress(seconds, duration));
}

/// Sends one item's watch state: the watched flag first, then the stop
/// position, so that a position recorded after a mark survives it.
/// `session` is that of a playback which just ended.
fn send(
    client: &Client,
    item_id: &str,
    pending: Pending,
    session: Option<&PlaySession>,
) -> Result<()> {
    if let Some(played) = pending.played {
        client.set_played(item_id, played)?;
    }
    if let Some(seconds) = pending.seconds {
        client.report_stop(item_id, seconds, session)?;
    }
    Ok(())
}

/// Sends `pending` now, or queues it if the server cannot be reached.
fn send_or_queue(client: &Client, item_id: &str, pending: Pending, session: Option<&PlaySession>) {
    match send(client, item_id, pending, session) {
        // The server is up to date; nothing older needs sending.
        Ok(()) => store::pending_remove(item_id),
        Err(error) if error.is::<Unreachable>() => queue(item_id, pending),
        Err(_) => {}
    }
}

fn queue(item_id: &str, pending: Pending) {
    if let Some(played) = pending.played {
        store::pending_played(item_id, played);
    }
    if let Some(seconds) = pending.seconds {
        store::pending_position(item_id, seconds);
    }
}

/// What to tell the server when playback stops at `seconds`: the position,
/// and explicitly that the item is watched if it got far enough.
fn stop_state(seconds: f64, duration: f64) -> Pending {
    Pending {
        seconds: Some(seconds),
        played: api::is_watched(seconds, duration).then_some(true),
    }
}

/// Records how far playback has got: in the saved item at once, and on the
/// server. `stopped` says whether playback ended there or is continuing.
/// If the server cannot be told, the state is queued and sent by
/// `flush_pending` once it can be reached.
pub fn record_progress(
    client: &Client,
    item_id: &str,
    seconds: f64,
    duration: f64,
    paused: bool,
    stopped: bool,
    session: Option<&PlaySession>,
) {
    save_progress(item_id, seconds, duration);
    if stopped {
        send_or_queue(client, item_id, stop_state(seconds, duration), session);
        return;
    }
    match client.report_progress(item_id, seconds, paused, session) {
        Ok(()) => {}
        Err(error) if error.is::<Unreachable>() => store::pending_position(item_id, seconds),
        Err(_) => {}
    }
}

/// Records a position without talking to the server, for when the app is
/// closing mid-playback. It is sent on the next launch.
pub fn record_progress_for_later(item_id: &str, seconds: f64, duration: f64) {
    save_progress(item_id, seconds, duration);
    queue(item_id, stop_state(seconds, duration));
}

/// Takes over a watch state that the server has told of, unless it has yet
/// to be told of a newer one.
pub fn take_in(item_id: &str, state: &UserData) {
    if store::pending(item_id).is_none() {
        store::update_item(item_id, |item| item.user_data = Some(state.clone()));
    }
}

/// Marks an item watched or unwatched by hand, locally and on the server.
pub fn set_played(client: &Client, item_id: &str, played: bool) {
    store::update_item(item_id, |item| item.set_played(played));
    let pending = Pending {
        seconds: None,
        played: Some(played),
    };
    send_or_queue(client, item_id, pending, None);
}

/// Sends the watch state that could not be sent when it was recorded.
pub fn flush_pending(client: &Client) {
    for (item_id, pending) in store::pending_all() {
        match send(client, &item_id, pending, None) {
            Err(error) if error.is::<Unreachable>() => break,
            // Sent, or refused for good (the item may be gone): drop it.
            _ => store::pending_remove(&item_id),
        }
    }
}

/// When the library was last copied completely, in Unix seconds.
pub fn last_sync() -> Option<i64> {
    store::setting("last_sync")?.parse().ok()
}

/// How long ago `timestamp` was, in words.
pub fn ago(timestamp: i64) -> String {
    let seconds = (now() - timestamp).max(0);
    match seconds {
        0..60 => tr("just now").into(),
        60..3600 => tr_with("{0} min ago", &[&(seconds / 60)]),
        3600..86400 => tr_with("{0} h ago", &[&(seconds / 3600)]),
        _ => tr_with("{0} days ago", &[&(seconds / 86400)]),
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

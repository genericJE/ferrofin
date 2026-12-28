//! Download manager: saves the original media files for offline playback.

use crate::api::{
    self, Client, Item, Language, MediaStream, Quality, Unauthorized, Unreachable,
    pick_audio_stream,
};
use crate::store;
use anyhow::{Result, anyhow, bail};
use gpui::{AppContext, Context};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Connections one original file is fetched over, each taking its own part
/// of the file, when the server can serve parts. A single connection is
/// often held well below what the line can carry.
const CONNECTIONS: u64 = 4;
/// No part is smaller than this, so small files use fewer connections.
const MIN_PART: u64 = 8 * 1024 * 1024;
/// How often the download speed is measured.
const SAMPLE: Duration = Duration::from_millis(500);
/// Speed measurements kept for the graph: the last minute.
pub const HISTORY: usize = 120;
/// Every byte of media received by any download, for measuring speed.
/// Counting here, not per download, keeps the measure steady when a
/// download finishes or is removed.
static RECEIVED: AtomicU64 = AtomicU64::new(0);

/// Set while the user has paused downloading. A download in parts lets
/// go of its connections and asks for the rest when resumed; one that
/// cannot be fetched in parts holds its connection and waits.
static PAUSED: AtomicBool = AtomicBool::new(false);
/// How often a paused download looks whether it may go on.
const PAUSE_POLL: Duration = Duration::from_millis(200);

/// How often a running download notes how far it is, so that it can go
/// on from there after the app was closed.
const KEEP_INTERVAL: Duration = Duration::from_secs(5);
/// How often to look whether the server is back after losing it.
const RETRY_INTERVAL: Duration = Duration::from_secs(5);
/// Setting name: the items still to be downloaded, in order.
const QUEUE: &str = "download_queue";

/// How often in a row a part may fail without getting any further.
const PART_RETRIES: u32 = 3;

#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    /// `total` is a guess (transcodes have no known size up front).
    estimated: AtomicBool,
    cancel: AtomicBool,
    /// Another download goes first. One in parts stops, keeping its file;
    /// one that cannot be gone on with later holds its connection and
    /// waits, as it does for a pause.
    aside: AtomicBool,
}

/// Why a download stopped that was set aside: not a failure.
#[derive(Debug)]
struct SetAside;

impl std::fmt::Display for SetAside {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Set aside")
    }
}

impl std::error::Error for SetAside {}

#[derive(Clone, PartialEq)]
pub enum State {
    Queued,
    Active,
    Done,
    Failed(String),
}

pub struct Download {
    pub item: Item,
    pub path: Option<PathBuf>,
    /// Subtitle files saved next to the media file.
    pub extras: Vec<PathBuf>,
    pub state: State,
    pub progress: Arc<Progress>,
    /// A thread is fetching it. An active download has none while it
    /// waits to go on: after a restart, or while the server is away.
    running: bool,
}

impl Download {
    pub fn fraction(&self) -> f32 {
        let total = self.progress.total.load(Relaxed);
        if total == 0 {
            0.0
        } else {
            let fraction = self.progress.done.load(Relaxed) as f32 / total as f32;
            // An estimated total can be overshot; never show a full bar
            // for something still running.
            if self.progress.estimated.load(Relaxed) {
                fraction.min(0.99)
            } else {
                fraction
            }
        }
    }
}

pub struct Downloads {
    pub dir: PathBuf,
    pub list: Vec<Download>,
    client: Option<Client>,
    polling: bool,
    /// Resolution and bitrate limits applied to new video downloads.
    quality: Quality,
    /// Preferred audio language for converted downloads.
    audio_language: Option<&'static Language>,
    /// Download speed in bytes per second, one entry per `SAMPLE`, oldest
    /// first, since downloading last started.
    speeds: VecDeque<f64>,
    /// When the last entry was taken, and the byte count at that moment.
    sampled: Option<(Instant, u64)>,
    /// The server could not be reached; nothing starts until it can.
    held: bool,
}

/// What is downloading right now, or would be if it were not paused: for
/// the banner at the bottom and the top of the Downloads page.
pub struct Activity {
    pub item: Item,
    /// Downloads waiting besides this one.
    pub others: usize,
    /// Bytes received and expected.
    pub done: u64,
    pub total: u64,
    pub fraction: f32,
    /// Bytes per second, averaged over the last second.
    pub speed: f64,
    pub peak: f64,
}

/// Moves the waiting download `id` to the place of the waiting download
/// `onto`, which shifts towards where `id` came from. Downloads that are
/// running or finished keep their place. Says whether anything moved.
fn reorder(list: &mut Vec<Download>, id: &str, onto: &str) -> bool {
    let place = |id: &str| {
        list.iter()
            .position(|d| d.item.id == id && d.state == State::Queued)
    };
    match (place(id), place(onto)) {
        (Some(from), Some(to)) if from != to => {
            let download = list.remove(from);
            list.insert(to, download);
            true
        }
        _ => false,
    }
}

/// Puts the waiting download `id` in the place of the active one, which
/// becomes the first of those waiting. Says whether that was possible.
fn promote(list: &mut Vec<Download>, id: &str) -> bool {
    let Some(from) = list
        .iter()
        .position(|d| d.item.id == id && d.state == State::Queued)
    else {
        return false;
    };
    let mut chosen = list.remove(from);
    chosen.state = State::Active;
    let front = list
        .iter()
        .position(|d| matches!(d.state, State::Active | State::Queued))
        .unwrap_or(list.len());
    for download in list.iter_mut().filter(|d| d.state == State::Active) {
        download.state = State::Queued;
        download.progress.aside.store(true, Relaxed);
    }
    list.insert(front, chosen);
    true
}

/// Sort key that puts episodes in season then episode order, and tracks in
/// disc then track order. Items without a number go last.
fn play_order(item: &Item) -> (i32, i32) {
    (
        item.parent_index_number.unwrap_or(i32::MAX),
        item.index_number.unwrap_or(i32::MAX),
    )
}

fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').to_string();
    if cleaned.is_empty() {
        "Unknown".into()
    } else {
        cleaned
    }
}

fn relative_path(item: &Item, extension: &str) -> PathBuf {
    let name = sanitize(&item.name);
    match item.kind.as_str() {
        "Movie" => {
            let file = match item.production_year {
                Some(year) => format!("{name} ({year}).{extension}"),
                None => format!("{name}.{extension}"),
            };
            Path::new("Movies").join(file)
        }
        "Episode" => {
            let series = sanitize(item.series_name.as_deref().unwrap_or("Unknown"));
            let season = item.parent_index_number.unwrap_or(0);
            let episode = item.index_number.unwrap_or(0);
            Path::new("Shows")
                .join(&series)
                .join(format!("Season {season:02}"))
                .join(format!(
                    "{series} S{season:02}E{episode:02} {name}.{extension}"
                ))
        }
        "Audio" => {
            let artist = sanitize(
                item.album_artist
                    .as_deref()
                    .or(item.artists.first().map(|s| s.as_str()))
                    .unwrap_or("Unknown"),
            );
            let album = sanitize(item.album.as_deref().unwrap_or("Unknown"));
            let track = item.index_number.unwrap_or(0);
            Path::new("Music")
                .join(artist)
                .join(album)
                .join(format!("{track:02} {name}.{extension}"))
        }
        // Every film's trailer may just be called "Trailer".
        _ if item.extra_type.is_some() => {
            Path::new("Other").join(format!("{name} {}.{extension}", sanitize(&item.id)))
        }
        _ => Path::new("Other").join(format!("{name}.{extension}")),
    }
}

/// File extension from the server's Content-Disposition header, falling back
/// to the item's container.
fn extension(disposition: Option<&str>, item: &Item) -> String {
    let from_header = disposition.and_then(|header| {
        let name = header.rsplit("filename").next()?;
        let name = name
            .split(';')
            .next()?
            .trim_matches(|c| "*=\"' ".contains(c));
        let ext = name.rsplit_once('.')?.1;
        (ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphanumeric()))
            .then(|| ext.to_ascii_lowercase())
    });
    from_header
        .or_else(|| {
            let container = item.container.as_deref()?.split(',').next()?.trim();
            (!container.is_empty()).then(|| container.to_string())
        })
        .unwrap_or_else(|| "bin".into())
}

/// What a finished download left on disk.
struct Fetched {
    path: PathBuf,
    extras: Vec<PathBuf>,
}

/// Saves a video's subtitle tracks as files next to it, named so that the
/// player picks them up (`Film.eng.srt`). A converted download contains no
/// subtitles, so `all` fetches every text track; an original file already
/// has its embedded ones, so only tracks the server keeps as separate
/// files are fetched. Failures are skipped: subtitles are a bonus and
/// must not fail the download.
fn fetch_subtitles(
    client: &Client,
    item: &Item,
    streams: Vec<MediaStream>,
    video: &Path,
    all: bool,
    progress: &Progress,
) -> Vec<PathBuf> {
    let stem = video.with_extension("").to_string_lossy().into_owned();
    let mut saved = Vec::new();
    let mut used = HashSet::new();
    for stream in streams {
        if progress.cancel.load(Relaxed) {
            break;
        }
        let wanted = stream.kind == "Subtitle"
            && stream.is_text_subtitle_stream
            && (all || stream.is_external);
        if !wanted {
            continue;
        }
        // Keep styled subtitles styled; everything else becomes SRT.
        let format = match stream.codec.as_deref() {
            Some("ass" | "ssa") => "ass",
            _ => "srt",
        };
        let language: String = stream
            .language
            .as_deref()
            .unwrap_or("und")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        let mut label = if language.is_empty() {
            "und".to_string()
        } else {
            language
        };
        if stream.is_forced {
            label.push_str(".forced");
        }
        // Two tracks in the same language must not overwrite each other.
        if !used.insert(label.clone()) {
            label = format!("{label}.{}", stream.index);
        }
        let path = PathBuf::from(format!("{stem}.{label}.{format}"));

        let Ok(response) = client
            .subtitle_request(&item.id, stream.index, format)
            .call()
        else {
            continue;
        };
        let mut text = Vec::new();
        let read = response
            .into_reader()
            .take(32 * 1024 * 1024)
            .read_to_end(&mut text);
        if read.is_ok() && !text.is_empty() && std::fs::write(&path, text).is_ok() {
            saved.push(path);
        }
    }
    saved
}

/// The start and the full size from a "Content-Range: bytes 0-99/100"
/// header, which a server sends when it serves part of a file.
fn content_range(header: Option<&str>) -> Option<(u64, u64)> {
    let (range, total) = header?.strip_prefix("bytes ")?.split_once('/')?;
    let (start, _) = range.split_once('-')?;
    Some((start.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// How many connections to use for a file of this size.
fn part_count(total: u64) -> u64 {
    (total / MIN_PART).clamp(1, CONNECTIONS)
}

/// What is known about a download that was begun, kept in the database so
/// that it can go on after the app was closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    /// Where the finished file goes, and where it is collected until then.
    path: PathBuf,
    partial: PathBuf,
    total: u64,
    /// The server's mark for this version of the file, if it gave one.
    tag: Option<String>,
    /// Each part's position and end. Empty if the download cannot go on
    /// and is only noted so that its file can be cleaned up.
    parts: Vec<(u64, u64)>,
}

impl Kept {
    fn load(item_id: &str) -> Option<Self> {
        serde_json::from_str(&store::unfinished(item_id)?).ok()
    }

    fn save(&self, item_id: &str) {
        if let Ok(json) = serde_json::to_string(self) {
            store::set_unfinished(item_id, Some(&json));
        }
    }

    /// Bytes already in the file.
    fn done(&self) -> u64 {
        let missing: u64 = self.parts.iter().map(|(at, end)| end - at).sum();
        self.total.saturating_sub(missing)
    }

    /// Whether the file is there to go on with.
    fn usable(&self) -> bool {
        !self.parts.is_empty()
            && self.parts.iter().all(|(at, end)| at <= end)
            && std::fs::metadata(&self.partial).is_ok_and(|file| file.len() == self.total)
    }
}

/// Removes what an unfinished download left behind.
fn discard(item_id: &str) {
    if let Some(kept) = Kept::load(item_id) {
        let _ = std::fs::remove_file(kept.partial);
    }
    store::set_unfinished(item_id, None);
}

/// The server's mark for the version of a file it is sending.
fn version_tag(response: &ureq::Response) -> Option<String> {
    response
        .header("ETag")
        .or_else(|| response.header("Last-Modified"))
        .map(String::from)
}

/// Items with a download thread. A cancelled download may take a moment
/// to let go; the same item started again must not share its files.
static BUSY: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// An entry in `BUSY`, for as long as it lives.
struct Turn(String);

impl Turn {
    fn wait(item_id: &str) -> Self {
        loop {
            let mut busy = BUSY.lock().unwrap();
            if !busy.iter().any(|id| id == item_id) {
                busy.push(item_id.to_string());
                return Self(item_id.to_string());
            }
            drop(busy);
            std::thread::sleep(PAUSE_POLL);
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        BUSY.lock().unwrap().retain(|id| *id != self.0);
    }
}

/// Fetches the bytes from `position` up to `end` into their place in
/// `partial`, moving `position` along. `first` is a response already open
/// there. A connection that breaks is reopened where it stopped, a few
/// times.
fn fetch_part(
    client: &Client,
    url: &str,
    partial: &Path,
    (position, end): (&AtomicU64, u64),
    first: Option<ureq::Response>,
    progress: &Progress,
    stop: &AtomicBool,
) -> Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).open(partial)?;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut response = first;
    let mut at = position.load(Relaxed);
    let mut failures = 0;
    while at < end {
        let before = at;
        let attempt = (|| -> Result<()> {
            let response = match response.take() {
                Some(response) => response,
                None => {
                    let response = client
                        .request("GET", url)
                        .set("Range", &format!("bytes={at}-{}", end - 1))
                        .call()
                        .map_err(api::describe)?;
                    let range = content_range(response.header("Content-Range"));
                    if response.status() != 206 || range.map(|(from, _)| from) != Some(at) {
                        bail!("The server did not send the requested part");
                    }
                    response
                }
            };
            let mut reader = response.into_reader().take(end - at);
            file.seek(SeekFrom::Start(at))?;
            loop {
                if progress.cancel.load(Relaxed) || stop.load(Relaxed) {
                    bail!("Cancelled");
                }
                if progress.aside.load(Relaxed) {
                    bail!(SetAside);
                }
                // Paused: let go of the connection. The rest is asked for
                // afresh on resuming.
                if PAUSED.load(Relaxed) {
                    return Ok(());
                }
                let read = reader.read(&mut buffer)?;
                if read == 0 {
                    return Ok(());
                }
                file.write_all(&buffer[..read])?;
                at += read as u64;
                // After the write, so a position read elsewhere never
                // claims bytes that are not in the file.
                position.store(at, Release);
                progress.done.fetch_add(read as u64, Relaxed);
                RECEIVED.fetch_add(read as u64, Relaxed);
            }
        })();
        if at >= end {
            break;
        }
        let mut waited = false;
        while PAUSED.load(Relaxed)
            && !progress.cancel.load(Relaxed)
            && !progress.aside.load(Relaxed)
            && !stop.load(Relaxed)
        {
            std::thread::sleep(PAUSE_POLL);
            waited = true;
        }
        if progress.cancel.load(Relaxed) || stop.load(Relaxed) {
            bail!("Cancelled");
        }
        if progress.aside.load(Relaxed) {
            bail!(SetAside);
        }
        if waited {
            // Stopping for a pause is not a failure.
            continue;
        }
        failures = if at > before { 0 } else { failures + 1 };
        if failures >= PART_RETRIES {
            return Err(attempt
                .err()
                .unwrap_or_else(|| anyhow!("Connection closed early")));
        }
    }
    Ok(())
}

/// Fetches the missing bytes of a file, every part over its own
/// connection. `first` is a response already open where the part with that
/// index goes on. Notes along the way how far it is.
fn fetch_parts(
    client: &Client,
    item_id: &str,
    url: &str,
    kept: &Kept,
    (opened, first): (usize, ureq::Response),
    progress: &Progress,
) -> Result<()> {
    let parts: Vec<(AtomicU64, u64)> = kept
        .parts
        .iter()
        .map(|(at, end)| (AtomicU64::new(*at), *end))
        .collect();
    let stop = AtomicBool::new(false);
    // The first failure is the one worth reporting; it stops the others.
    let failure: Mutex<Option<anyhow::Error>> = Mutex::new(None);
    let run = |part: &(AtomicU64, u64), first: Option<ureq::Response>| {
        let range = (&part.0, part.1);
        if let Err(error) = fetch_part(client, url, &kept.partial, range, first, progress, &stop) {
            failure.lock().unwrap().get_or_insert(error);
            stop.store(true, Relaxed);
        }
    };
    let finished = AtomicBool::new(false);
    let keep = || {
        let mut noted = kept.clone();
        let mut when = Instant::now();
        loop {
            let last = finished.load(Acquire);
            let mut now = kept.clone();
            now.parts = parts
                .iter()
                .map(|(at, end)| (at.load(Acquire), *end))
                .collect();
            // At once when paused: closing the app often comes next.
            let due = last || PAUSED.load(Relaxed) || when.elapsed() >= KEEP_INTERVAL;
            if now != noted && due && !progress.cancel.load(Relaxed) {
                // The bytes go to the disk before the note that counts on
                // them, in case the computer stops rather than the app.
                let synced = std::fs::OpenOptions::new()
                    .write(true)
                    .open(&kept.partial)
                    .and_then(|file| file.sync_data());
                if synced.is_ok() {
                    now.save(item_id);
                    noted = now;
                }
                when = Instant::now();
            }
            if last {
                break;
            }
            std::thread::park_timeout(PAUSE_POLL);
        }
    };
    std::thread::scope(|scope| {
        let keeper = scope.spawn(keep);
        let others: Vec<_> = parts
            .iter()
            .enumerate()
            .filter(|(index, (at, end))| *index != opened && at.load(Relaxed) < *end)
            .map(|(_, part)| {
                let run = &run;
                scope.spawn(move || run(part, None))
            })
            .collect();
        run(&parts[opened], Some(first));
        for other in others {
            let _ = other.join();
        }
        finished.store(true, Release);
        keeper.thread().unpark();
    });
    match failure.into_inner().unwrap() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Goes on with a download begun earlier. `None` if that is not possible,
/// for instance because the file on the server has changed; it then has to
/// start over.
fn resume(
    client: &Client,
    item: &Item,
    url: &str,
    kept: &Kept,
    progress: &Progress,
) -> Result<Option<Fetched>> {
    progress.total.store(kept.total, Relaxed);
    progress.done.store(kept.done(), Relaxed);
    progress.estimated.store(false, Relaxed);
    if let Some(next) = kept.parts.iter().position(|(at, end)| at < end) {
        let (at, end) = kept.parts[next];
        let response = match client
            .request("GET", url)
            .set("Range", &format!("bytes={at}-{}", end - 1))
            .call()
            .map_err(api::describe)
        {
            Ok(response) => response,
            // Says nothing about the file: keep it and try again later.
            Err(error) if error.is::<Unreachable>() || error.is::<Unauthorized>() => {
                return Err(error);
            }
            Err(_) => return Ok(None),
        };
        let same = response.status() == 206
            && content_range(response.header("Content-Range")) == Some((at, kept.total))
            && version_tag(&response) == kept.tag;
        if !same {
            return Ok(None);
        }
        fetch_parts(client, &item.id, url, kept, (next, response), progress)?;
    }
    let streams = if item.is_video() {
        client.media_streams(&item.id).unwrap_or_default()
    } else {
        Vec::new()
    };
    finish(client, item, streams, kept, false, progress).map(Some)
}

/// Adds the subtitles and gives the complete file its name. In that order,
/// so that closing the app in between loses nothing.
fn finish(
    client: &Client,
    item: &Item,
    streams: Vec<MediaStream>,
    kept: &Kept,
    transcode: bool,
    progress: &Progress,
) -> Result<Fetched> {
    let path = kept.path.clone();
    let extras = fetch_subtitles(client, item, streams, &path, transcode, progress);
    if progress.cancel.load(Relaxed) {
        for extra in extras {
            let _ = std::fs::remove_file(extra);
        }
        bail!("Cancelled");
    }
    std::fs::rename(&kept.partial, &path)?;
    Ok(Fetched { path, extras })
}

/// Downloads an item, going on where an earlier attempt stopped if there
/// was one. After a failure the file is kept if it can be gone on with.
fn fetch(
    client: &Client,
    item: &Item,
    dir: &Path,
    progress: &Progress,
    quality: Quality,
    audio_language: Option<&'static Language>,
) -> Result<Fetched> {
    let _turn = Turn::wait(&item.id);
    let result = (|| {
        let url = format!("/Items/{}/Download", item.id);
        if let Some(kept) = Kept::load(&item.id).filter(Kept::usable)
            && let Some(fetched) = resume(client, item, &url, &kept, progress)?
        {
            return Ok(fetched);
        }
        discard(&item.id);
        progress.done.store(0, Relaxed);
        fetch_new(client, item, &url, dir, progress, quality, audio_language)
    })();
    if result.is_err() {
        let keep = !progress.cancel.load(Relaxed)
            && Kept::load(&item.id).is_some_and(|kept| kept.usable());
        if !keep {
            discard(&item.id);
            progress.done.store(0, Relaxed);
        }
    }
    result
}

fn fetch_new(
    client: &Client,
    item: &Item,
    url: &str,
    dir: &Path,
    progress: &Progress,
    quality: Quality,
    audio_language: Option<&'static Language>,
) -> Result<Fetched> {
    // Video with a quality limit is transcoded by the server; everything
    // else, music included, is the original file.
    let transcode = item.is_video() && !quality.is_original();
    // The file's tracks: needed to choose the audio track of a transcode
    // and to fetch subtitles. Not having them is not fatal.
    let streams = if item.is_video() {
        client.media_streams(&item.id).unwrap_or_default()
    } else {
        Vec::new()
    };
    let response = if transcode {
        let audio = audio_language.and_then(|language| pick_audio_stream(&streams, language));
        client.transcode_request(item, quality, audio)
    } else {
        // Asking for a range, even the whole file, shows whether the
        // server can serve parts: it then answers 206 instead of 200.
        client.request("GET", url).set("Range", "bytes=0-")
    }
    .call()
    .map_err(api::describe)?;
    // The file's size, if the server agreed to serve it in parts. A
    // transcode is made on the fly and cannot be split.
    let ranged = (!transcode && response.status() == 206)
        .then(|| content_range(response.header("Content-Range")))
        .flatten()
        .and_then(|(start, total)| (start == 0).then_some(total));

    let length = response
        .header("Content-Length")
        .and_then(|l| l.parse::<u64>().ok());
    match length {
        Some(length) => progress.total.store(length, Relaxed),
        None => {
            // A transcode is produced on the fly, so its size is unknown.
            // Estimate it from the bitrate and runtime for the progress bar.
            let bits = (quality.video_bitrate() + quality.audio_bitrate()) as f64;
            let estimate = bits / 8.0 * item.runtime_secs().unwrap_or(0.0);
            progress.total.store(estimate as u64, Relaxed);
            progress.estimated.store(true, Relaxed);
        }
    }
    let extension = if transcode {
        "mkv".to_string()
    } else {
        extension(response.header("Content-Disposition"), item)
    };
    let path = dir.join(relative_path(item, &extension));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension(format!("{extension}.part"));
    let mut kept = Kept {
        path,
        partial,
        total: 0,
        tag: version_tag(&response),
        parts: Vec::new(),
    };

    // Also for a file small enough for one connection: fetched this way it
    // can be paused, and picks up again after a broken connection.
    if let Some(total) = ranged {
        progress.total.store(total, Relaxed);
        let parts = part_count(total);
        let size = total.div_ceil(parts);
        kept.total = total;
        kept.parts = (0..parts)
            .map(|part| (part * size, ((part + 1) * size).min(total)))
            .collect();
        kept.save(&item.id);
        // Full size up front, so every part can write at its own offset.
        std::fs::File::create(&kept.partial)?.set_len(total)?;
        fetch_parts(client, &item.id, url, &kept, (0, response), progress)?;
    } else {
        kept.save(&item.id);
        let mut reader = response.into_reader();
        let mut file = std::io::BufWriter::new(std::fs::File::create(&kept.partial)?);
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            // This connection cannot be reopened part-way, so a pause, or
            // another download going first, holds it open and waits.
            while (PAUSED.load(Relaxed) || progress.aside.load(Relaxed))
                && !progress.cancel.load(Relaxed)
            {
                std::thread::sleep(PAUSE_POLL);
            }
            if progress.cancel.load(Relaxed) {
                bail!("Cancelled");
            }
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read])?;
            progress.done.fetch_add(read as u64, Relaxed);
            RECEIVED.fetch_add(read as u64, Relaxed);
        }
        file.flush()?;
        let total = progress.total.load(Relaxed);
        let exact = !progress.estimated.load(Relaxed);
        if exact && total > 0 && progress.done.load(Relaxed) < total {
            bail!("Connection closed early");
        }
        if progress.done.load(Relaxed) == 0 {
            bail!("The server sent no data");
        }
    }
    finish(client, item, streams, &kept, transcode, progress)
}

/// The downloads that were running or waiting when the app was closed.
fn restore_queue(finished: &[Download]) -> Vec<Download> {
    let items: Vec<Item> = store::setting(QUEUE)
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    items
        .into_iter()
        .filter(|item| !finished.iter().any(|d| d.item.id == item.id))
        .enumerate()
        .map(|(index, item)| {
            let progress = Progress::default();
            let kept = Kept::load(&item.id);
            if let Some(kept) = kept.as_ref().filter(|kept| kept.usable()) {
                progress.total.store(kept.total, Relaxed);
                progress.done.store(kept.done(), Relaxed);
            }
            // The one that was under way shows as such again. Others that
            // were begun had been set aside for it.
            let state = if index == 0 && kept.is_some() {
                State::Active
            } else {
                State::Queued
            };
            Download {
                item,
                path: None,
                extras: Vec::new(),
                state,
                progress: Arc::new(progress),
                running: false,
            }
        })
        .collect()
}

impl Downloads {
    /// `paused` waits for the user to go on with what was left unfinished;
    /// otherwise that starts as soon as there is a client.
    pub fn new(dir: PathBuf, quality: Quality, paused: bool) -> Self {
        let mut list: Vec<Download> = store::downloads()
            .into_iter()
            .filter_map(|(item, path, extras)| {
                let item: Item = serde_json::from_str(&item).ok()?;
                let path = PathBuf::from(path);
                // Files deleted outside the app drop out of the list.
                if !path.exists() {
                    store::delete_download(&item.id);
                    return None;
                }
                Some(Download {
                    item,
                    extras: extras.into_iter().map(PathBuf::from).collect(),
                    path: Some(path),
                    state: State::Done,
                    progress: Arc::default(),
                    running: false,
                })
            })
            .collect();
        let waiting = restore_queue(&list);
        // Leftovers of downloads that are no longer wanted.
        for id in store::unfinished_ids() {
            if !waiting.iter().any(|d| d.item.id == id) {
                discard(&id);
            }
        }
        // With nothing to go on with there is nothing to hold back, and
        // new downloads should start right away.
        PAUSED.store(paused && !waiting.is_empty(), Relaxed);
        list.extend(waiting);
        Self {
            dir,
            list,
            client: None,
            polling: false,
            quality,
            audio_language: None,
            speeds: VecDeque::new(),
            sampled: None,
            held: false,
        }
    }

    /// Notes what is still to be downloaded, for the next launch. Called
    /// whenever that changes.
    fn save_queue(&self) {
        let items: Vec<&Item> = self
            .list
            .iter()
            .filter(|d| match d.state {
                State::Active | State::Queued => true,
                State::Done => false,
                // Worth another try only if part of it is there.
                State::Failed(_) => store::unfinished(&d.item.id).is_some(),
            })
            .map(|d| &d.item)
            .collect();
        let json = (!items.is_empty())
            .then(|| serde_json::to_string(&items).ok())
            .flatten();
        store::set_setting(QUEUE, json.as_deref());
    }

    /// The speed measurements for the graph, oldest first.
    pub fn speeds(&self) -> &VecDeque<f64> {
        &self.speeds
    }

    /// `None` when there is nothing to download.
    pub fn activity(&self) -> Option<Activity> {
        // Nothing is active when the running download was cancelled during
        // a pause; the next in line then stands in for it.
        let first = [State::Active, State::Queued]
            .iter()
            .find_map(|state| self.list.iter().find(|d| d.state == *state))?;
        let waiting = self
            .list
            .iter()
            .filter(|d| matches!(d.state, State::Active | State::Queued))
            .count();
        let recent = self.speeds.iter().rev().take(2);
        let count = recent.len().max(1) as f64;
        Some(Activity {
            item: first.item.clone(),
            others: waiting - 1,
            done: first.progress.done.load(Relaxed),
            total: first.progress.total.load(Relaxed),
            fraction: first.fraction(),
            // Not `sum`, which gives -0 for no measurements.
            speed: recent.fold(0.0, |sum, speed| sum + speed) / count,
            peak: self.speeds.iter().copied().fold(0.0, f64::max),
        })
    }

    /// Whether the user has paused downloading.
    pub fn paused(&self) -> bool {
        PAUSED.load(Relaxed)
    }

    /// Pauses or resumes all downloading: the running download stops
    /// where it is and nothing waiting starts.
    pub fn set_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        PAUSED.store(paused, Relaxed);
        self.pump(cx);
        cx.notify();
    }

    /// Changes the order in which waiting downloads will start: `id`
    /// takes the place of `onto`.
    pub fn move_queued(&mut self, id: &str, onto: &str, cx: &mut Context<Self>) {
        if reorder(&mut self.list, id, onto) {
            self.save_queue();
            cx.notify();
        }
    }

    /// Downloads a waiting item now. The one that was running waits its
    /// turn again, first in the queue, and keeps what it has.
    pub fn start_now(&mut self, id: &str, cx: &mut Context<Self>) {
        if promote(&mut self.list, id) {
            self.save_queue();
            self.pump(cx);
            cx.notify();
        }
    }

    /// Adds a speed measurement for the time since the last one.
    fn sample(&mut self) {
        let (now, received) = (Instant::now(), RECEIVED.load(Relaxed));
        if let Some((then, before)) = self.sampled {
            let seconds = now.duration_since(then).as_secs_f64();
            if seconds > 0.0 {
                self.speeds
                    .push_back(received.saturating_sub(before) as f64 / seconds);
            }
            while self.speeds.len() > HISTORY {
                self.speeds.pop_front();
            }
        }
        self.sampled = Some((now, received));
    }

    /// The audio language converted downloads should carry, from now on.
    pub fn set_audio_language(&mut self, language: Option<&'static Language>) {
        self.audio_language = language;
    }

    /// Applies to downloads started from now on.
    pub fn set_quality(&mut self, quality: Quality) {
        self.quality = quality;
    }

    /// Where new downloads are saved. Finished ones stay where they are.
    pub fn set_dir(&mut self, dir: PathBuf) {
        self.dir = dir;
    }

    /// Also goes on with what was left to download.
    pub fn set_client(&mut self, client: Option<Client>, cx: &mut Context<Self>) {
        self.client = client;
        self.pump(cx);
    }

    pub fn get(&self, item_id: &str) -> Option<&Download> {
        self.list.iter().find(|d| d.item.id == item_id)
    }

    /// Path of the finished download for this item, if there is one.
    pub fn local_path(&self, item_id: &str) -> Option<PathBuf> {
        let download = self.get(item_id)?;
        (download.state == State::Done)
            .then(|| download.path.clone())
            .flatten()
            .filter(|path| path.exists())
    }

    /// Queue a playable item, or every episode or track inside a series,
    /// season or album.
    pub fn enqueue(&mut self, item: &Item, cx: &mut Context<Self>) {
        if item.is_playable() {
            self.enqueue_items(vec![item.clone()], cx);
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let item = item.clone();
        let children = cx.background_spawn(async move {
            match item.kind.as_str() {
                "Series" => client.episodes(&item.id, None),
                "Season" => client.episodes(
                    item.series_id.as_deref().unwrap_or(&item.id),
                    Some(&item.id),
                ),
                _ => client.album_tracks(&item.id),
            }
        });
        cx.spawn(async move |this, cx| {
            if let Ok(mut children) = children.await {
                // The queue is worked through front to back, so this is the
                // order the episodes or tracks are downloaded in.
                children.sort_by_key(play_order);
                let _ = this.update(cx, |this, cx| this.enqueue_items(children, cx));
            }
        })
        .detach();
    }

    fn enqueue_items(&mut self, items: Vec<Item>, cx: &mut Context<Self>) {
        for item in items {
            match self.list.iter().position(|d| d.item.id == item.id) {
                Some(index) if matches!(self.list[index].state, State::Failed(_)) => {
                    self.list.remove(index);
                }
                Some(_) => continue,
                None => {}
            }
            self.list.push(Download {
                item,
                extras: Vec::new(),
                path: None,
                state: State::Queued,
                progress: Arc::default(),
                running: false,
            });
        }
        self.save_queue();
        self.pump(cx);
        cx.notify();
    }

    /// Cancel a running download or delete a finished one, file included.
    pub fn remove(&mut self, item_id: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.list.iter().position(|d| d.item.id == item_id) {
            let download = self.list.remove(index);
            download.progress.cancel.store(true, Relaxed);
            if download.state == State::Done
                && let Some(path) = download.path
            {
                let _ = std::fs::remove_file(path);
                for extra in download.extras {
                    let _ = std::fs::remove_file(extra);
                }
            } else if !download.running {
                // A running one is cleaned up by its thread.
                discard(item_id);
            }
            store::delete_download(item_id);
            self.save_queue();
            self.pump(cx);
            cx.notify();
        }
    }

    /// Takes in the outcome of a download thread; `progress` tells which
    /// download it worked for. `lost` means the server has gone away.
    fn fetched(
        &mut self,
        progress: &Arc<Progress>,
        result: Result<Fetched>,
        lost: bool,
        cx: &mut Context<Self>,
    ) {
        let download = self
            .list
            .iter_mut()
            .find(|d| Arc::ptr_eq(&d.progress, progress));
        let Some(download) = download else {
            // Removed at the very moment it was done.
            if let Ok(Fetched { path, extras }) = result {
                for file in extras.iter().chain([&path]) {
                    let _ = std::fs::remove_file(file);
                }
            }
            return;
        };
        download.running = false;
        match result {
            Ok(Fetched { path, extras }) => {
                let id = &download.item.id;
                if let Ok(json) = serde_json::to_string(&download.item) {
                    let extras: Vec<String> = extras
                        .iter()
                        .map(|extra| extra.to_string_lossy().into_owned())
                        .collect();
                    store::put_download(id, &json, &path.to_string_lossy(), &extras);
                }
                store::set_unfinished(id, None);
                download.extras = extras;
                download.path = Some(path);
                download.state = State::Done;
            }
            // Not this download's fault, and the rest of the queue would
            // fail the same way: it stays active and goes on later.
            Err(_) if lost => self.hold(cx),
            // Stopped to let another go first: it waits in the queue, or
            // is active again already and gets a new thread.
            Err(error) if error.is::<SetAside>() => {}
            Err(error) => download.state = State::Failed(error.to_string()),
        }
        self.save_queue();
    }

    /// Keeps downloads from starting until the server answers again. The
    /// view checks for that; here it is enough to look at the outcome.
    fn hold(&mut self, cx: &mut Context<Self>) {
        self.held = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(RETRY_INTERVAL).await;
                if !api::is_offline() {
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.held = false;
                this.pump(cx);
            });
        })
        .detach();
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        // One download at a time, so that it gets the whole line to the
        // server and the queue runs in the order shown. One that was
        // interrupted goes first.
        let mut active = self
            .list
            .iter()
            .any(|d| d.running && !d.progress.aside.load(Relaxed));
        let next = [State::Active, State::Queued]
            .iter()
            .find_map(|state| self.list.iter().position(|d| d.state == *state));
        if let Some(index) = next
            && !active
            && !self.held
            && !PAUSED.load(Relaxed)
        {
            active = true;
            let download = &mut self.list[index];
            download.state = State::Active;
            download.progress.aside.store(false, Relaxed);
            // One that was set aside may still have its thread, which then
            // goes on by itself.
            if !download.running {
                download.running = true;
                let progress = download.progress.clone();
                let work = cx.background_spawn({
                    let client = client.clone();
                    let item = download.item.clone();
                    let dir = self.dir.clone();
                    let progress = progress.clone();
                    let quality = self.quality;
                    let audio_language = self.audio_language;
                    async move {
                        let result =
                            fetch(&client, &item, &dir, &progress, quality, audio_language);
                        let lost = matches!(&result, Err(error) if error.is::<Unreachable>())
                            && !client.probe();
                        (result, lost)
                    }
                });
                cx.spawn(async move |this, cx| {
                    let (result, lost) = work.await;
                    let _ = this.update(cx, |this, cx| {
                        this.fetched(&progress, result, lost, cx);
                        this.pump(cx);
                        cx.notify();
                    });
                })
                .detach();
            }
        }

        // Repaint progress bars and measure the speed while anything is
        // running. The graph starts afresh each time downloading does.
        if active && !self.polling {
            self.polling = true;
            self.speeds.clear();
            self.sampled = Some((Instant::now(), RECEIVED.load(Relaxed)));
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(SAMPLE).await;
                    let running = this.update(cx, |this, cx| {
                        this.sample();
                        cx.notify();
                        let running = this.list.iter().any(|d| d.state == State::Active);
                        this.polling = running;
                        running
                    });
                    if !matches!(running, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_file() {
        assert_eq!(content_range(Some("bytes 0-99/100")), Some((0, 100)));
        assert_eq!(content_range(Some("bytes 50-99/100")), Some((50, 100)));
        // A server may not know the size; such a file is not split.
        assert_eq!(content_range(Some("bytes 0-99/*")), None);
        assert_eq!(content_range(None), None);
        assert_eq!(part_count(MIN_PART - 1), 1);
        assert_eq!(part_count(3 * MIN_PART), 3);
        assert_eq!(part_count(1000 * MIN_PART), CONNECTIONS);
    }

    #[test]
    fn begun_download_is_usable_only_with_its_file() {
        let partial = std::env::temp_dir().join(format!("ferrofin-kept-{}", std::process::id()));
        let mut kept = Kept {
            path: PathBuf::new(),
            partial: partial.clone(),
            total: 100,
            tag: None,
            parts: vec![(20, 50), (50, 100)],
        };
        assert_eq!(kept.done(), 20);
        assert!(!kept.usable());
        std::fs::write(&partial, [0; 100]).unwrap();
        assert!(kept.usable());
        // Not the file that was begun.
        std::fs::write(&partial, [0; 99]).unwrap();
        assert!(!kept.usable());
        // A conversion, which cannot be gone on with.
        std::fs::write(&partial, [0; 100]).unwrap();
        kept.parts.clear();
        assert!(!kept.usable());
        let _ = std::fs::remove_file(partial);
    }

    #[test]
    fn waiting_downloads_can_be_reordered() {
        let download = |id: &str, state: State| Download {
            item: Item {
                id: id.to_string(),
                ..Item::default()
            },
            path: None,
            extras: Vec::new(),
            state,
            progress: Arc::default(),
            running: false,
        };
        let mut list = vec![
            download("done", State::Done),
            download("active", State::Active),
            download("a", State::Queued),
            download("b", State::Queued),
            download("c", State::Queued),
        ];
        let order =
            |list: &[Download]| -> Vec<String> { list.iter().map(|d| d.item.id.clone()).collect() };
        // Up: lands before the one it was dropped on.
        assert!(reorder(&mut list, "c", "a"));
        assert_eq!(order(&list), ["done", "active", "c", "a", "b"]);
        // Down: lands after it.
        assert!(reorder(&mut list, "c", "b"));
        assert_eq!(order(&list), ["done", "active", "a", "b", "c"]);
        // Running and finished downloads are not part of the queue.
        assert!(!reorder(&mut list, "a", "active"));
        assert!(!reorder(&mut list, "done", "a"));
        assert!(!reorder(&mut list, "a", "a"));
        assert_eq!(order(&list), ["done", "active", "a", "b", "c"]);
    }

    #[test]
    fn waiting_download_can_go_first() {
        let download = |id: &str, state: State| Download {
            item: Item {
                id: id.to_string(),
                ..Item::default()
            },
            path: None,
            extras: Vec::new(),
            state,
            progress: Arc::default(),
            running: false,
        };
        let mut list = vec![
            download("done", State::Done),
            download("active", State::Active),
            download("a", State::Queued),
            download("b", State::Queued),
        ];
        list[1].progress.done.store(7, Relaxed);
        let order =
            |list: &[Download]| -> Vec<String> { list.iter().map(|d| d.item.id.clone()).collect() };
        assert!(promote(&mut list, "b"));
        assert_eq!(order(&list), ["done", "b", "active", "a"]);
        assert!(list[1].state == State::Active && list[2].state == State::Queued);
        assert!(list[2].progress.aside.load(Relaxed));
        assert_eq!(list[2].progress.done.load(Relaxed), 7);
        assert!(!promote(&mut list, "b"));
        assert!(!promote(&mut list, "done"));
    }

    #[test]
    fn episodes_queue_in_season_then_episode_order() {
        let episode = |season: Option<i32>, number: Option<i32>| Item {
            parent_index_number: season,
            index_number: number,
            ..Item::default()
        };
        let mut items = [
            episode(Some(2), Some(1)),
            episode(Some(1), Some(10)),
            episode(None, None),
            episode(Some(1), Some(2)),
            episode(Some(2), None),
        ];
        items.sort_by_key(play_order);
        let order: Vec<_> = items
            .iter()
            .map(|i| (i.parent_index_number, i.index_number))
            .collect();
        assert_eq!(
            order,
            [
                (Some(1), Some(2)),
                (Some(1), Some(10)),
                (Some(2), Some(1)),
                (Some(2), None),
                (None, None),
            ]
        );
    }
}

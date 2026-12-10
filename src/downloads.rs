//! Download manager: saves the original media files for offline playback.

use crate::api::{Client, Item, Language, MediaStream, Quality, pick_audio_stream};
use crate::store;
use anyhow::{Result, anyhow, bail};
use gpui::{AppContext, Context};
use std::collections::{HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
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

/// How often in a row a part may fail without getting any further.
const PART_RETRIES: u32 = 3;

#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    /// `total` is a guess (transcodes have no known size up front).
    estimated: AtomicBool,
    cancel: AtomicBool,
}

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
}

/// What is downloading right now, for the banner at the bottom.
pub struct Activity {
    /// Name of the first running download.
    pub name: String,
    /// Downloads running or waiting besides that one.
    pub others: usize,
    /// Bytes received and expected for the running downloads.
    pub done: u64,
    pub total: u64,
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

/// Fetches bytes `start..end` of a file into their place in `partial`.
/// `first` is a response already open at `start`. A connection that
/// breaks is reopened where it stopped, a few times.
fn fetch_part(
    client: &Client,
    url: &str,
    partial: &Path,
    (start, end): (u64, u64),
    first: Option<ureq::Response>,
    progress: &Progress,
    stop: &AtomicBool,
) -> Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).open(partial)?;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut response = first;
    let mut at = start;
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
                        .map_err(|e| anyhow!("{e}"))?;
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
                progress.done.fetch_add(read as u64, Relaxed);
                RECEIVED.fetch_add(read as u64, Relaxed);
            }
        })();
        if at >= end {
            break;
        }
        let mut waited = false;
        while PAUSED.load(Relaxed) && !progress.cancel.load(Relaxed) && !stop.load(Relaxed) {
            std::thread::sleep(PAUSE_POLL);
            waited = true;
        }
        if progress.cancel.load(Relaxed) || stop.load(Relaxed) {
            bail!("Cancelled");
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

/// Fetches a file of `total` bytes over `parts` connections at once.
/// `first` is the response already open at the start of the file; it is
/// read for the first part only.
fn fetch_parts(
    client: &Client,
    url: &str,
    partial: &Path,
    total: u64,
    parts: u64,
    first: ureq::Response,
    progress: &Progress,
) -> Result<()> {
    // Full size up front, so every part can write at its own offset.
    std::fs::File::create(partial)?.set_len(total)?;
    let size = total.div_ceil(parts);
    let range = |part: u64| (part * size, ((part + 1) * size).min(total));
    let stop = AtomicBool::new(false);
    // The first failure is the one worth reporting; it stops the others.
    let failure: Mutex<Option<anyhow::Error>> = Mutex::new(None);
    let run = |part: u64, first: Option<ureq::Response>| {
        if let Err(error) = fetch_part(client, url, partial, range(part), first, progress, &stop) {
            failure.lock().unwrap().get_or_insert(error);
            stop.store(true, Relaxed);
        }
    };
    std::thread::scope(|scope| {
        for part in 1..parts {
            let run = &run;
            scope.spawn(move || run(part, None));
        }
        run(0, Some(first));
    });
    match failure.into_inner().unwrap() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn fetch(
    client: &Client,
    item: &Item,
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
    let url = format!("/Items/{}/Download", item.id);
    let response = if transcode {
        let audio = audio_language.and_then(|language| pick_audio_stream(&streams, language));
        client.transcode_request(item, quality, audio)
    } else {
        // Asking for a range, even the whole file, shows whether the
        // server can serve parts: it then answers 206 instead of 200.
        client.request("GET", &url).set("Range", "bytes=0-")
    }
    .call()
    .map_err(|e| anyhow!("{e}"))?;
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

    let result = (|| -> Result<()> {
        // Also for a file small enough for one connection: fetched this
        // way it can be paused, and picks up again after a broken
        // connection.
        if let Some(total) = ranged {
            progress.total.store(total, Relaxed);
            return fetch_parts(
                client,
                &url,
                &partial,
                total,
                part_count(total),
                response,
                progress,
            );
        }
        let mut reader = response.into_reader();
        let mut file = std::io::BufWriter::new(std::fs::File::create(&partial)?);
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            // This connection cannot be reopened part-way, so a pause
            // holds it open and waits.
            while PAUSED.load(Relaxed) && !progress.cancel.load(Relaxed) {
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
        Ok(())
    })();

    match result {
        Ok(()) => {
            std::fs::rename(&partial, &path)?;
            let extras = fetch_subtitles(client, item, streams, &path, transcode, progress);
            Ok(Fetched { path, extras })
        }
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            Err(error)
        }
    }
}

impl Downloads {
    pub fn new(dir: PathBuf, quality: Quality) -> Self {
        let list = store::downloads()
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
                })
            })
            .collect();
        Self {
            dir,
            list,
            client: None,
            polling: false,
            quality,
            audio_language: None,
            speeds: VecDeque::new(),
            sampled: None,
        }
    }

    /// The speed measurements for the graph, oldest first.
    pub fn speeds(&self) -> &VecDeque<f64> {
        &self.speeds
    }

    /// `None` while nothing is downloading.
    pub fn activity(&self) -> Option<Activity> {
        let first = self.list.iter().find(|d| d.state == State::Active)?;
        let waiting = self
            .list
            .iter()
            .filter(|d| matches!(d.state, State::Active | State::Queued))
            .count();
        let (mut done, mut total) = (0, 0);
        for download in self.list.iter().filter(|d| d.state == State::Active) {
            done += download.progress.done.load(Relaxed);
            total += download.progress.total.load(Relaxed);
        }
        let recent = self.speeds.iter().rev().take(2);
        let count = recent.len().max(1) as f64;
        Some(Activity {
            name: first.item.name.clone(),
            others: waiting - 1,
            done,
            total,
            speed: recent.sum::<f64>() / count,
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

    pub fn set_client(&mut self, client: Option<Client>) {
        self.client = client;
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
            });
        }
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
            }
            store::delete_download(item_id);
            self.pump(cx);
            cx.notify();
        }
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let mut active = self
            .list
            .iter()
            .filter(|d| d.state == State::Active)
            .count();
        // One download at a time, so that it gets the whole line to the
        // server and the queue runs in the order shown.
        for download in &mut self.list {
            if active >= 1 || PAUSED.load(Relaxed) {
                break;
            }
            if download.state != State::Queued {
                continue;
            }
            download.state = State::Active;
            active += 1;

            let id = download.item.id.clone();
            let work = cx.background_spawn({
                let client = client.clone();
                let item = download.item.clone();
                let dir = self.dir.clone();
                let progress = download.progress.clone();
                let quality = self.quality;
                let audio_language = self.audio_language;
                async move { fetch(&client, &item, &dir, &progress, quality, audio_language) }
            });
            cx.spawn(async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(download) = this.list.iter_mut().find(|d| d.item.id == id) {
                        match result {
                            Ok(Fetched { path, extras }) => {
                                if let Ok(json) = serde_json::to_string(&download.item) {
                                    let extras: Vec<String> = extras
                                        .iter()
                                        .map(|extra| extra.to_string_lossy().into_owned())
                                        .collect();
                                    store::put_download(
                                        &id,
                                        &json,
                                        &path.to_string_lossy(),
                                        &extras,
                                    );
                                }
                                download.extras = extras;
                                download.path = Some(path);
                                download.state = State::Done;
                            }
                            Err(error) => download.state = State::Failed(error.to_string()),
                        }
                    }
                    this.pump(cx);
                    cx.notify();
                });
            })
            .detach();
        }

        // Repaint progress bars and measure the speed while anything is
        // running. The graph starts afresh each time downloading does.
        if active > 0 && !self.polling {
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
    fn episodes_queue_in_season_then_episode_order() {
        let episode = |season: Option<i32>, number: Option<i32>| Item {
            parent_index_number: season,
            index_number: number,
            ..Item::default()
        };
        let mut items = vec![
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

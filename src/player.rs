//! Playback through libmpv. Audio goes straight to the sound device; video
//! frames are rendered by mpv's software render API into BGRA buffers that the
//! UI paints as ordinary gpui images.

use crate::api::{self, Client, Item, Language};
use crate::downloads::Downloads;
use crate::library;
use crate::mpv::{Mpv, MpvEvent};
use gpui::{AppContext, Context, Entity, EventEmitter, RenderImage, Task};
use image::{Frame, RgbaImage};
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct Track {
    pub item: Item,
    /// Where to stream the item from when there is no downloaded copy.
    pub stream: String,
}

/// One selectable audio or subtitle track of the playing item.
pub struct TrackInfo {
    pub id: i64,
    pub label: String,
    pub selected: bool,
}

pub enum PlayerEvent {
    /// Playback of an item stopped at `seconds` of `duration`.
    Progress {
        item_id: String,
        seconds: f64,
        duration: f64,
    },
}

impl EventEmitter<PlayerEvent> for Player {}

pub struct Player {
    mpv: Option<Arc<Mpv>>,
    client: Option<Client>,
    downloads: Entity<Downloads>,
    /// The current track is playing from its downloaded file.
    pub local: bool,
    pub error: Option<String>,
    /// Why playback is impossible in this run, if mpv could not start.
    unavailable: Option<String>,
    pub queue: Vec<Track>,
    pub index: usize,
    pub active: bool,
    pub paused: bool,
    pub position: f64,
    pub duration: f64,
    pub volume: f64,
    pub frame: Option<Arc<RenderImage>>,
    /// Size of the area the video is shown in, in device pixels.
    pub viewport: (u32, u32),
    rendering: bool,
    last_report: Instant,
    _tick: Task<()>,
}

impl Player {
    pub fn new(volume: f64, downloads: Entity<Downloads>, cx: &mut Context<Self>) -> Self {
        let (mpv, error) = match Mpv::new() {
            Ok(mpv) => (Some(Arc::new(mpv)), None),
            Err(error) => (None, Some(error)),
        };
        if let Some(mpv) = &mpv {
            mpv.set("volume", &volume.to_string());
        }
        let tick = cx.spawn(async move |this, cx| {
            loop {
                let Ok(fast) = this.update(cx, |this, cx| this.tick(cx)) else {
                    break;
                };
                let delay = if fast { 5 } else { 120 };
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
            }
        });
        Self {
            mpv,
            client: None,
            downloads,
            local: false,
            unavailable: error.clone(),
            error,
            queue: Vec::new(),
            index: 0,
            active: false,
            paused: false,
            position: 0.0,
            duration: 0.0,
            volume,
            frame: None,
            viewport: (1280, 720),
            rendering: false,
            last_report: Instant::now(),
            _tick: tick,
        }
    }

    pub fn set_client(&mut self, client: Option<Client>) {
        if let (Some(mpv), Some(client)) = (&self.mpv, &client) {
            // Sent with every stream request, so the token stays out of URLs.
            mpv.set(
                "http-header-fields",
                &format!("Authorization: MediaBrowser Token=\"{}\"", client.token),
            );
        }
        self.client = client;
    }

    pub fn current(&self) -> Option<&Track> {
        self.active.then(|| self.queue.get(self.index)).flatten()
    }

    pub fn is_video(&self) -> bool {
        self.current().is_some_and(|t| t.item.is_video())
    }

    pub fn play(&mut self, queue: Vec<Track>, index: usize, start: f64, cx: &mut Context<Self>) {
        if queue.is_empty() {
            return;
        }
        self.report_stop(cx);
        self.queue = queue;
        self.index = index.min(self.queue.len() - 1);
        self.load_current(start, cx);
    }

    fn load_current(&mut self, start: f64, cx: &mut Context<Self>) {
        let Some(mpv) = self.mpv.clone() else {
            // No player (see `unavailable`): say so on every attempt.
            self.error = self.unavailable.clone();
            cx.notify();
            return;
        };
        let Some(track) = self.queue.get(self.index).cloned() else {
            return;
        };
        // A finished download always wins over streaming. This is decided
        // when the track starts, not when the queue was built, so a track
        // that finished downloading in the meantime is picked up too.
        let downloaded = self.downloads.read(cx).local_path(&track.item.id);
        if downloaded.is_none() && api::is_offline() {
            // Streaming cannot work right now. Move on to the next track
            // that is on disk, or stop with a clear message.
            let downloads = self.downloads.read(cx);
            let next = (self.index + 1..self.queue.len())
                .find(|&i| downloads.local_path(&self.queue[i].item.id).is_some());
            match next {
                Some(next) => {
                    self.index = next;
                    self.load_current(0.0, cx);
                }
                None => {
                    self.error = Some(format!(
                        "\"{}\" is not downloaded and the server cannot be reached.",
                        track.item.name
                    ));
                    self.active = false;
                    self.clear_frame(cx);
                    cx.notify();
                }
            }
            return;
        }
        self.error = None;
        self.active = true;
        self.paused = false;
        self.position = start;
        self.duration = track.item.runtime_secs().unwrap_or(0.0);
        self.clear_frame(cx);

        let start_option = if start > 1.0 {
            format!("{start:.1}")
        } else {
            "none".to_string()
        };
        mpv.set("start", &start_option);
        mpv.set("vid", if track.item.is_video() { "auto" } else { "no" });
        mpv.set("pause", "no");
        self.local = downloaded.is_some();
        let source = match downloaded {
            Some(path) => path.to_string_lossy().into_owned(),
            None => track.stream.clone(),
        };
        mpv.command(&["loadfile", &source]);

        self.last_report = Instant::now();
        if let Some(client) = self.client.clone() {
            let id = track.item.id.clone();
            cx.background_spawn(async move { client.report_start(&id, start) })
                .detach();
        }
        cx.notify();
    }

    /// Playback of the current track ends here: save the position, send
    /// it to the server and let the UI update what it shows.
    fn report_stop(&mut self, cx: &mut Context<Self>) {
        if let (Some(track), Some(client)) = (self.current(), self.client.clone()) {
            let id = track.item.id.clone();
            let (position, duration) = (self.position, self.duration);
            cx.emit(PlayerEvent::Progress {
                item_id: id.clone(),
                seconds: position,
                duration,
            });
            cx.background_spawn(async move {
                library::record_progress(&client, &id, position, duration, false, true)
            })
            .detach();
        }
    }

    /// Saves the current position without waiting for the network. Called
    /// when the app is quitting, when background work may never run.
    pub fn save_progress_now(&self) {
        if let Some(track) = self.current() {
            library::record_progress_for_later(&track.item.id, self.position, self.duration);
        }
    }

    fn clear_frame(&mut self, cx: &mut Context<Self>) {
        if let Some(old) = self.frame.take() {
            cx.drop_image(old, None);
        }
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.report_stop(cx);
        if let Some(mpv) = &self.mpv {
            mpv.command(&["stop"]);
        }
        self.active = false;
        self.clear_frame(cx);
        cx.notify();
    }

    pub fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(mpv) = &self.mpv {
            self.paused = !self.paused;
            mpv.set("pause", if self.paused { "yes" } else { "no" });
            self.last_report = Instant::now() - Duration::from_secs(60);
            cx.notify();
        }
    }

    pub fn seek_to(&mut self, seconds: f64, cx: &mut Context<Self>) {
        if let Some(mpv) = &self.mpv {
            let seconds = seconds.clamp(0.0, (self.duration - 1.0).max(0.0));
            mpv.command(&["seek", &format!("{seconds:.2}"), "absolute"]);
            self.position = seconds;
            cx.notify();
        }
    }

    pub fn seek_by(&mut self, delta: f64, cx: &mut Context<Self>) {
        self.seek_to(self.position + delta, cx);
    }

    pub fn skip(&mut self, delta: isize, cx: &mut Context<Self>) {
        let target = self.index as isize + delta;
        if delta < 0 && (self.position > 4.0 || target < 0) {
            self.seek_to(0.0, cx);
        } else if target >= 0 && (target as usize) < self.queue.len() {
            self.report_stop(cx);
            self.index = target as usize;
            self.load_current(0.0, cx);
        }
    }

    /// Which audio track to pick when a file has several. `None` leaves
    /// the choice to the file's own default.
    pub fn set_audio_language(&mut self, language: Option<&Language>) {
        if let Some(mpv) = &self.mpv {
            let codes = language.map(|l| l.aliases.join(",")).unwrap_or_default();
            mpv.set("alang", &codes);
        }
    }

    pub fn set_volume(&mut self, volume: f64, cx: &mut Context<Self>) {
        self.volume = volume.clamp(0.0, 100.0);
        if let Some(mpv) = &self.mpv {
            mpv.set("volume", &self.volume.to_string());
        }
        cx.notify();
    }

    /// The subtitle ("sub") or audio ("audio") tracks of what is playing,
    /// including subtitle files loaded from beside a downloaded video.
    pub fn tracks(&self, kind: &str) -> Vec<TrackInfo> {
        let Some(mpv) = &self.mpv else {
            return Vec::new();
        };
        let count = mpv
            .get_string("track-list/count")
            .and_then(|count| count.parse::<usize>().ok())
            .unwrap_or(0);
        let mut tracks = Vec::new();
        for index in 0..count {
            let field = |name: &str| mpv.get_string(&format!("track-list/{index}/{name}"));
            if field("type").as_deref() != Some(kind) {
                continue;
            }
            let Some(id) = field("id").and_then(|id| id.parse::<i64>().ok()) else {
                continue;
            };
            // "German", or the raw code for a language not in the list.
            let language = field("lang").map(|code| {
                let lower = code.to_ascii_lowercase();
                api::LANGUAGES
                    .iter()
                    .find(|language| language.aliases.contains(&lower.as_str()))
                    .map_or(code, |language| language.name.to_string())
            });
            // Files from beside the video carry the file name as title,
            // which says nothing the language does not.
            let external = field("external").as_deref() == Some("yes");
            let title = field("title").filter(|_| !external);
            let mut label = match (language, title) {
                (Some(language), Some(title)) => format!("{language} · {title}"),
                (Some(language), None) => language,
                (None, Some(title)) => title,
                (None, None) => format!("Track {id}"),
            };
            if field("forced").as_deref() == Some("yes") {
                label.push_str(" (forced)");
            }
            tracks.push(TrackInfo {
                id,
                label,
                selected: field("selected").as_deref() == Some("yes"),
            });
        }
        tracks
    }

    /// Selects a subtitle or audio track by id; `None` turns the kind off.
    pub fn select_track(&mut self, kind: &str, id: Option<i64>, cx: &mut Context<Self>) {
        if let Some(mpv) = &self.mpv {
            let property = if kind == "sub" { "sid" } else { "aid" };
            let value = id.map_or("no".to_string(), |id| id.to_string());
            mpv.set(property, &value);
            cx.notify();
        }
    }

    /// Switch to the next subtitle ("sub") or audio ("audio") track and
    /// return a label for what is now selected.
    pub fn cycle_track(&mut self, kind: &str) -> String {
        let Some(mpv) = &self.mpv else {
            return String::new();
        };
        mpv.command(&["cycle", kind]);
        let property = if kind == "sub" { "sid" } else { "aid" };
        let language = format!("current-tracks/{kind}/lang");
        match mpv.get_string(property).as_deref() {
            None | Some("no") => "off".into(),
            Some(id) => mpv
                .get_string(&language)
                .unwrap_or_else(|| format!("track {id}")),
        }
    }

    /// Runs on a timer. Returns true while video is playing and frames need
    /// to be picked up quickly.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(mpv) = self.mpv.clone() else {
            return false;
        };
        while let Some(event) = mpv.poll_event() {
            match event {
                MpvEvent::Loaded => {}
                MpvEvent::Finished => {
                    self.position = self.duration;
                    self.report_stop(cx);
                    if self.index + 1 < self.queue.len() {
                        self.index += 1;
                        self.load_current(0.0, cx);
                    } else {
                        self.active = false;
                        self.clear_frame(cx);
                        cx.notify();
                    }
                }
                MpvEvent::Failed => {
                    self.error = Some("Playback failed".into());
                    self.active = false;
                    self.clear_frame(cx);
                    cx.notify();
                }
            }
        }
        if !self.active {
            return false;
        }

        let position = mpv.get_f64("time-pos").unwrap_or(self.position);
        let duration = mpv.get_f64("duration").unwrap_or(self.duration);
        let paused = mpv.get_flag("pause").unwrap_or(self.paused);
        if position.floor() != self.position.floor()
            || duration != self.duration
            || paused != self.paused
        {
            cx.notify();
        }
        self.position = position;
        self.duration = duration;
        self.paused = paused;

        if self.last_report.elapsed() > Duration::from_secs(10) {
            self.last_report = Instant::now();
            if let (Some(track), Some(client)) = (self.current(), self.client.clone()) {
                let id = track.item.id.clone();
                // Also saved locally each time, so a crash or power loss
                // costs at most a few seconds of progress.
                cx.background_spawn(async move {
                    library::record_progress(&client, &id, position, duration, paused, false)
                })
                .detach();
            }
        }

        let video = self.is_video();
        if video && !self.rendering && mpv.frame_ready.swap(false, SeqCst) {
            self.rendering = true;
            let viewport = self.viewport;
            let render = cx.background_spawn(async move { mpv.render_frame(viewport) });
            cx.spawn(async move |this, cx| {
                let rendered = render.await;
                let _ = this.update(cx, |this, cx| {
                    this.rendering = false;
                    if let Some((buffer, width, height)) = rendered
                        && this.active
                        && let Some(image) = RgbaImage::from_raw(width, height, buffer)
                    {
                        this.clear_frame(cx);
                        this.frame =
                            Some(Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(
                                image
                            )])));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        video
    }
}

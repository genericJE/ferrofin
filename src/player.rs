//! Playback through libmpv. Audio goes straight to the sound device; video
//! frames are rendered by mpv's software render API into BGRA buffers that the
//! UI paints as ordinary gpui images. Where `gpu_video` is set, mpv draws
//! them itself instead, into a view that the UI puts beneath its controls.

use crate::api::{
    self, Client, Item, Language, PlaySession, Playback, Segment, SegmentKind, Trickplay, Wanted,
};
use crate::awake::Awake;
use crate::config::SkipMode;
use crate::config::SubtitleStyle;
use crate::downloads::Downloads;
#[cfg(gpu_video)]
use crate::gpu_video::VideoView;
use crate::languages;
use crate::library;
use crate::mpv::{Mpv, MpvEvent};
use crate::text::{tr, tr_with};
use gpui::{
    AppContext, Context, Entity, EventEmitter, FutureExt, Pixels, RenderImage, Size, Task, Window,
};
use image::{Frame, RgbaImage};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub struct Track {
    pub item: Item,
    /// Where to stream the item from when there is no downloaded copy.
    pub stream: String,
    /// Which version and tracks of it to play, where someone chose.
    pub wanted: Wanted,
}

/// Sets the look of text subtitles on a player instance. Shared by
/// playback and the settings preview so that the two cannot differ.
pub fn apply_subtitle_style(mpv: &Mpv, style: &SubtitleStyle) {
    mpv.set("sub-font", style.font.as_deref().unwrap_or("sans-serif"));
    mpv.set("sub-font-size", &style.size.to_string());
    mpv.set("sub-color", &argb(style.color, 100));
    mpv.set("sub-outline-size", &style.outline_size.to_string());
    mpv.set(
        "sub-outline-color",
        &argb(style.outline, style.outline_opacity),
    );
    // The player only draws a box behind the text in its
    // "background-box" mode; otherwise that colour would be a shadow.
    if style.background_opacity > 0 {
        mpv.set("sub-border-style", "background-box");
        mpv.set(
            "sub-back-color",
            &argb(style.background, style.background_opacity),
        );
    } else {
        mpv.set("sub-border-style", "outline-and-shadow");
        mpv.set("sub-back-color", "#00000000");
    }
    mpv.set("sub-shadow-offset", "0");
}

/// A colour in the player's "#AARRGGBB" form, from 0xRRGGBB and an
/// opacity in percent.
fn argb(rgb: u32, opacity: u8) -> String {
    // Whole-number rounding: 50% is 128, not 127 from a float that falls
    // just short of a half.
    let alpha = (u32::from(opacity.min(100)) * 255 + 50) / 100;
    format!("#{alpha:02X}{:06X}", rgb & 0xFF_FFFF)
}

/// What the player reports about one track, as far as labelling goes.
#[derive(Default)]
struct RawTrack {
    audio: bool,
    language: Option<String>,
    title: Option<String>,
    codec: Option<String>,
    profile: Option<String>,
    channels: Option<u32>,
    forced: bool,
    hearing_impaired: bool,
    external: bool,
}

/// The codec as people know it: "TrueHD", not "truehd".
pub fn codec_name(codec: &str) -> String {
    match codec {
        "h264" => "H.264",
        "truehd" => "TrueHD",
        "eac3" => "E-AC-3",
        "ac3" => "AC-3",
        "dts" => "DTS",
        "aac" => "AAC",
        "flac" => "FLAC",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        "mp3" => "MP3",
        "alac" => "ALAC",
        "subrip" => "SRT",
        "ass" | "ssa" => "ASS",
        "hdmv_pgs_subtitle" => "PGS",
        "dvd_subtitle" => "VobSub",
        "webvtt" => "VTT",
        "mov_text" => "text",
        other if other.starts_with("pcm_") => "PCM",
        other => return other.to_uppercase(),
    }
    .to_string()
}

pub fn channel_layout(channels: u32) -> String {
    match channels {
        1 => "mono".into(),
        2 => "stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => format!("{n} ch"),
    }
}

/// The menu label of a track: language, then the file's own title for it,
/// then what sets it apart. Audio always names its format, because a film
/// often has several tracks per language that differ only there, e.g.
/// "English · TrueHD 7.1" and "English · AC-3 5.1".
fn track_label(track: &RawTrack) -> String {
    // "Hungarian" for "hu" or "hun"; the raw code only for a language the
    // table does not know. "und" and the like are not languages at all.
    let language = track
        .language
        .as_ref()
        .filter(|code| !languages::is_unspecified(code))
        .map(|code| languages::name(code).unwrap_or_else(|| code.clone()));
    // Files from beside the video carry the file name as title, and some
    // titles only repeat the language: neither adds anything.
    let title = track.title.as_ref().filter(|title| {
        !track.external
            && language
                .as_ref()
                .is_none_or(|language| !language.eq_ignore_ascii_case(title.trim()))
    });

    let mut parts: Vec<String> = language.into_iter().collect();
    parts.extend(title.cloned());
    if track.audio {
        // DTS comes in variants that matter: "DTS-HD MA" versus plain DTS.
        let codec = track
            .profile
            .clone()
            .filter(|_| track.codec.as_deref() == Some("dts"))
            .or(track.codec.as_deref().map(codec_name));
        let format = [codec, track.channels.map(channel_layout)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        // Titles such as "TrueHD 7.1 Atmos" already say it.
        let squash = |text: &str| -> String {
            text.chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_lowercase()
        };
        let said = title.is_some_and(|title| {
            let codec_only = format.split(' ').next().unwrap_or_default();
            squash(title).contains(&squash(codec_only))
        });
        if !format.is_empty() && !said {
            parts.push(format);
        }
    }
    let mut label = if parts.is_empty() {
        tr("Unknown").to_string()
    } else {
        parts.join(" · ")
    };
    if track.forced {
        label.push_str(tr(" (forced)"));
    }
    if track.hearing_impaired {
        label.push_str(tr(" (SDH)"));
    }
    label
}

/// Makes every entry in the menu distinguishable. Tracks whose labels are
/// identical get the hints that set them apart appended, e.g. two Chinese
/// subtitle tracks become "Chinese · SRT" and "Chinese · PGS". A hint all
/// of them share says nothing and is left out. Tracks the file gives no
/// way to tell apart are numbered, all of them, so that it reads as "two
/// tracks" rather than as one track listed twice.
fn distinguish(mut labels: Vec<String>, hints: &[Vec<String>]) -> Vec<String> {
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, label) in labels.iter().enumerate() {
        groups.entry(label.clone()).or_default().push(index);
    }
    for indices in groups.values().filter(|indices| indices.len() > 1) {
        for &index in indices {
            let own: Vec<&str> = hints[index]
                .iter()
                .filter(|hint| !indices.iter().all(|&other| hints[other].contains(hint)))
                .map(String::as_str)
                .collect();
            if !own.is_empty() {
                labels[index] = format!("{} · {}", labels[index], own.join(", "));
            }
        }
    }
    number_duplicates(labels)
}

/// Sort key that orders labels alphabetically without regard to case, with
/// tr("Unknown") after everything that has a name.
fn sort_key(label: &str) -> (bool, String) {
    (label.starts_with(tr("Unknown")), label.to_lowercase())
}

/// Numbers labels that occur more than once: "Spanish (1)", "Spanish (2)".
fn number_duplicates(labels: Vec<String>) -> Vec<String> {
    let mut total: HashMap<String, usize> = HashMap::new();
    for label in &labels {
        *total.entry(label.clone()).or_insert(0) += 1;
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    labels
        .into_iter()
        .map(|label| {
            if total[&label] == 1 {
                return label;
            }
            let count = seen.entry(label.clone()).or_insert(0);
            *count += 1;
            format!("{label} ({count})")
        })
        .collect()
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

/// What about the way a video plays can be turned up and down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dial {
    Speed,
    /// How much later than the picture the subtitles and the sound come.
    SubtitleDelay,
    AudioDelay,
    /// How far down the picture the subtitles stand, in hundredths.
    SubtitlePosition,
    Zoom,
}

impl Dial {
    pub const ALL: [Self; 5] = [
        Self::Speed,
        Self::SubtitleDelay,
        Self::AudioDelay,
        Self::SubtitlePosition,
        Self::Zoom,
    ];

    /// What the player calls it.
    fn property(self) -> &'static str {
        match self {
            Self::Speed => "speed",
            Self::SubtitleDelay => "sub-delay",
            Self::AudioDelay => "audio-delay",
            Self::SubtitlePosition => "sub-pos",
            Self::Zoom => "video-zoom",
        }
    }

    /// One step, the least and the most it goes to, and where it stands
    /// when nobody has touched it.
    fn range(self) -> (f64, f64, f64, f64) {
        match self {
            Self::Speed => (0.25, 0.25, 3.0, 1.0),
            Self::SubtitleDelay | Self::AudioDelay => (0.1, -30.0, 30.0, 0.0),
            Self::SubtitlePosition => (5.0, 0.0, 100.0, 100.0),
            // Each whole step doubles the size.
            Self::Zoom => (0.1, -1.0, 2.0, 0.0),
        }
    }

    /// The value after so many steps from `value`, kept within its range.
    fn turned(self, value: f64, steps: i32) -> f64 {
        let (step, least, most, _) = self.range();
        let turned = (value + step * f64::from(steps)).clamp(least, most);
        // Steps of a tenth do not add up exactly.
        (turned * 100.0).round() / 100.0
    }

    /// The value as it is shown.
    pub fn label(self, value: f64) -> String {
        match self {
            Self::Speed => format!("{value}×"),
            Self::SubtitleDelay | Self::AudioDelay => format!("{value:+.1} s"),
            Self::SubtitlePosition => format!("{value:.0}%"),
            Self::Zoom => format!("{:.0}%", 2f64.powf(value) * 100.0),
        }
    }
}

/// The shapes a picture can be shown in: what it is called, the shape
/// forced on it, and how much of what does not fit is cut off.
const ASPECTS: [(&str, &str, &str); 5] = [
    ("Original", "-1", "0"),
    ("16:9", "16:9", "0"),
    ("4:3", "4:3", "0"),
    ("2.35:1", "2.35:1", "0"),
    ("Fill the window", "-1", "1"),
];

/// How long it says that something was skipped without asking.
const SKIPPED_SHOWN: Duration = Duration::from_secs(5);
/// How long before its end a video says what comes next.
const NEXT_UP_BEFORE: f64 = 30.0;
/// More chapters than this are not read: nobody could tell their marks
/// apart.
const MOST_CHAPTERS: usize = 200;
/// After so many videos that started by themselves, the next one waits to
/// hear that someone is still watching.
const STILL_WATCHING_AFTER: usize = 3;

/// How long playback must stand still before that is shown. Shorter
/// waits, as after most seeks, are over before one could read it.
const BUFFERING_AFTER: Duration = Duration::from_millis(700);

pub struct Player {
    mpv: Option<Arc<Mpv>>,
    client: Option<Client>,
    downloads: Entity<Downloads>,
    /// What the server knows the current playback by. It has none until the
    /// server has answered, nor when playing a downloaded file.
    session: Option<PlaySession>,
    /// Counts the tracks started, to tell a late answer for an earlier one.
    starts: usize,
    /// The minute of the clock at the last look, to notice when it turns.
    minute: u64,
    /// Keeps the display on while a video plays.
    awake: Option<Awake>,
    /// The intro, the credits and the like of the current track, where the
    /// server knows them, and which of them were skipped without asking.
    segments: Vec<Segment>,
    skipped: Vec<bool>,
    /// The kind of the last one skipped so, and when, to say so for a while.
    skipped_last: Option<(SegmentKind, Instant)>,
    /// The small pictures that show what is where in the current video.
    pub trickplay: Option<Trickplay>,
    /// What to do at each kind of them, in the order of `SegmentKind::ALL`.
    skips: [SkipMode; 5],
    /// After a video the next one starts by itself.
    autoplay: bool,
    /// How many videos have started by themselves since anyone touched
    /// anything.
    unattended: usize,
    /// Playback waits to hear whether anyone is still watching.
    pub asking: bool,
    /// The most bits per second a video stream may take, if there is a
    /// limit: above it the server is asked for a lighter form.
    limit: Option<u32>,
    /// The current track did not play as it is and was asked for in
    /// another form, which is tried once.
    retried: bool,
    /// The player has opened the current track's file.
    loaded: bool,
    /// What the server said about playing the current track, and whether
    /// that was acted on: see `apply_answer`.
    playback: Option<Playback>,
    applied: bool,
    /// The server sends the current track in another form than its file.
    pub transcoding: bool,
    /// The server's numbers for the player's audio and subtitle tracks, in
    /// the player's order.
    numbered: (Vec<i32>, Vec<i32>),
    /// No subtitles are wanted, whatever a file offers.
    subtitles_off: bool,
    /// Which of the `ASPECTS` the picture is shown in.
    aspect: usize,
    /// How far back and forward the keys and buttons for it go.
    seek: (f64, f64),
    /// Where the chapters of the current file begin, in seconds.
    pub chapters: Vec<f64>,
    /// The current track is playing from its downloaded file.
    pub local: bool,
    pub error: Option<String>,
    /// Why playback is impossible in this run, if mpv could not start.
    unavailable: Option<String>,
    pub queue: Vec<Track>,
    pub index: usize,
    pub active: bool,
    pub paused: bool,
    /// Not paused, but standing still for want of data: at the start,
    /// after a seek, or when the connection cannot keep up.
    pub buffering: bool,
    /// Since when it has been standing still.
    waiting_since: Option<Instant>,
    pub position: f64,
    pub duration: f64,
    pub volume: f64,
    pub frame: Option<Arc<RenderImage>>,
    /// Where the player draws the video itself, in place of `frame`.
    #[cfg(gpu_video)]
    view: Option<VideoView>,
    /// The current track has a frame in that view.
    #[cfg(gpu_video)]
    drawn: bool,
    /// The player has drawn since it last gave back its textures.
    #[cfg(gpu_video)]
    holds_textures: bool,
    /// Size of the area the video is shown in, in device pixels.
    pub viewport: (u32, u32),
    rendering: bool,
    last_report: Instant,
    _tick: Task<()>,
}

impl Player {
    /// The window is the one the video will show in.
    pub fn new(
        volume: f64,
        downloads: Entity<Downloads>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        #[cfg(not(gpu_video))]
        let _ = window;
        #[cfg(gpu_video)]
        let on_gpu = Self::on_gpu(window);
        #[cfg(gpu_video)]
        let (started, view) = match on_gpu {
            Some((mpv, view)) => (Ok(mpv), Some(view)),
            None => (Mpv::new().map(Arc::new), None),
        };
        #[cfg(not(gpu_video))]
        let started = Mpv::new().map(Arc::new);
        let (mpv, error) = match started {
            Ok(mpv) => (Some(mpv), None),
            Err(error) => (None, Some(error)),
        };
        if let Some(mpv) = &mpv {
            mpv.set("volume", &volume.to_string());
        }
        // The player says when it has a frame or an event, so nothing
        // runs here in between: not at all while nothing plays, and only
        // to move the clock along while something does.
        let waking = mpv.clone();
        let tick = cx.spawn(async move |this, cx| {
            let Some(mpv) = waking else {
                return;
            };
            loop {
                let Ok(clock) = this.update(cx, |this, cx| this.tick(cx)) else {
                    break;
                };
                match clock {
                    Some(interval) => {
                        let _ = mpv
                            .woken()
                            .with_timeout(interval, cx.background_executor())
                            .await;
                    }
                    None => mpv.woken().await,
                }
            }
        });
        Self {
            mpv,
            client: None,
            downloads,
            session: None,
            starts: 0,
            minute: 0,
            awake: None,
            segments: Vec::new(),
            skipped: Vec::new(),
            skipped_last: None,
            trickplay: None,
            skips: [SkipMode::default(); 5],
            autoplay: true,
            unattended: 0,
            asking: false,
            limit: None,
            retried: false,
            loaded: false,
            playback: None,
            applied: false,
            transcoding: false,
            numbered: (Vec::new(), Vec::new()),
            subtitles_off: false,
            aspect: 0,
            seek: (10.0, 30.0),
            chapters: Vec::new(),
            local: false,
            unavailable: error.clone(),
            error,
            queue: Vec::new(),
            index: 0,
            active: false,
            paused: false,
            buffering: false,
            waiting_since: None,
            position: 0.0,
            duration: 0.0,
            volume,
            frame: None,
            #[cfg(gpu_video)]
            view,
            #[cfg(gpu_video)]
            drawn: false,
            #[cfg(gpu_video)]
            holds_textures: false,
            viewport: (1280, 720),
            rendering: false,
            last_report: Instant::now(),
            _tick: tick,
        }
    }

    /// A player that draws with the graphics card, and the view it draws
    /// into. `None` if that cannot be had, or is not wanted: setting
    /// FERROFIN_SOFTWARE_VIDEO=1 keeps to drawing in memory, for a computer
    /// on which the other way fails.
    #[cfg(gpu_video)]
    fn on_gpu(window: &Window) -> Option<(Arc<Mpv>, VideoView)> {
        if std::env::var_os("FERROFIN_SOFTWARE_VIDEO").is_some_and(|value| value == "1") {
            return None;
        }
        // On Windows the player is told on creation where to draw, so
        // that comes first.
        #[cfg(windows)]
        let (mpv, view) = {
            let view = VideoView::new(window)?;
            (Arc::new(Mpv::new_in_window(&view.id()).ok()?), view)
        };
        #[cfg(not(windows))]
        let (mpv, view) = {
            let mpv = Arc::new(Mpv::new_on_gpu(window).ok()?);
            let view = VideoView::new(&mpv, window)?;
            (mpv, view)
        };
        Some((mpv, view))
    }

    /// Whether the picture of the current track lies beneath the window,
    /// which then must be see-through for it to be seen.
    pub fn beneath_window(&self) -> bool {
        #[cfg(gpu_video)]
        if let Some(view) = &self.view {
            return self.drawn && view.beneath_window();
        }
        false
    }

    /// Lets go of what the video is drawn with. To be called before the
    /// app ends, while the window's connection to the system still stands.
    pub fn close_video(&self) {
        #[cfg(gpu_video)]
        if let Some(view) = &self.view {
            view.close();
        }
    }

    /// Says how large the window is that the video fills, and how many
    /// pixels of the screen make one of its own.
    pub fn fit_video(&self, size: Size<Pixels>, scale: f32) {
        #[cfg(gpu_video)]
        if let Some(view) = &self.view {
            view.fit(size, scale);
        }
        #[cfg(not(gpu_video))]
        let _ = (size, scale);
    }

    /// The `NSView` the video is drawn into, if the player draws it itself.
    #[cfg(all(gpu_video, target_os = "macos"))]
    pub fn video_view(&self) -> Option<std::ptr::NonNull<std::ffi::c_void>> {
        self.view.as_ref().map(VideoView::as_ptr)
    }

    /// Whether there is a frame of the current track to show.
    pub fn has_picture(&self) -> bool {
        #[cfg(gpu_video)]
        if self.drawn {
            return true;
        }
        self.frame.is_some()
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

    pub fn set_skips(&mut self, skips: [SkipMode; 5]) {
        self.skips = skips;
    }

    pub fn set_autoplay(&mut self, autoplay: bool) {
        self.autoplay = autoplay;
    }

    pub fn autoplay(&self) -> bool {
        self.autoplay
    }

    /// Where a dial stands.
    pub fn dial(&self, dial: Dial) -> f64 {
        let value = self
            .mpv
            .as_ref()
            .and_then(|mpv| mpv.get_f64(dial.property()));
        value.unwrap_or(dial.range().3)
    }

    /// Turns a dial by so many steps, or with none back to where it stands
    /// when nobody has touched it.
    pub fn turn(&mut self, dial: Dial, steps: i32, cx: &mut Context<Self>) {
        let value = match steps {
            0 => dial.range().3,
            steps => dial.turned(self.dial(dial), steps),
        };
        if let Some(mpv) = &self.mpv {
            mpv.set(dial.property(), &value.to_string());
            mpv.wake();
        }
        cx.notify();
    }

    /// How many times faster than usual it plays.
    pub fn speed(&self) -> f64 {
        self.dial(Dial::Speed)
    }

    /// The shape the picture is shown in.
    pub fn aspect(&self) -> &'static str {
        tr(ASPECTS[self.aspect].0)
    }

    /// Shows the picture in the next of the shapes.
    pub fn next_aspect(&mut self, cx: &mut Context<Self>) {
        self.aspect = (self.aspect + 1) % ASPECTS.len();
        let (_, shape, cut) = ASPECTS[self.aspect];
        if let Some(mpv) = &self.mpv {
            mpv.set("video-aspect-override", shape);
            mpv.set("panscan", cut);
            mpv.wake();
        }
        cx.notify();
    }

    /// Whether the lines of an interlaced picture are joined.
    pub fn deinterlaced(&self) -> bool {
        let mpv = self.mpv.as_ref();
        mpv.and_then(|mpv| mpv.get_flag("deinterlace"))
            .unwrap_or(false)
    }

    pub fn toggle_deinterlace(&mut self, cx: &mut Context<Self>) {
        let on = !self.deinterlaced();
        if let Some(mpv) = &self.mpv {
            mpv.set("deinterlace", if on { "yes" } else { "no" });
            mpv.wake();
        }
        cx.notify();
    }

    /// Silences it, or lets it be heard again. Says whether it is silent.
    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(mpv) = &self.mpv else {
            return false;
        };
        let muted = !mpv.get_flag("mute").unwrap_or(false);
        mpv.set("mute", if muted { "yes" } else { "no" });
        cx.notify();
        muted
    }

    /// How far the keys and buttons for it go back and forward, in seconds.
    pub fn set_seek(&mut self, back: f64, forward: f64) {
        self.seek = (back, forward);
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        self.seek_by(-self.seek.0, cx);
    }

    pub fn forward(&mut self, cx: &mut Context<Self>) {
        self.seek_by(self.seek.1, cx);
    }

    /// Goes to the chapter so many after the current one, or before it.
    pub fn chapter_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        if let Some(mpv) = &self.mpv {
            mpv.command(&["add", "chapter", &delta.to_string()]);
            mpv.wake();
        }
        cx.notify();
    }

    /// Which of the chapters playback is in, counted from one.
    pub fn chapter(&self) -> usize {
        let before = self
            .chapters
            .iter()
            .filter(|start| **start <= self.position + 0.5);
        before.count().max(1)
    }

    /// Reads where the chapters of the file begin.
    fn read_chapters(&mut self, mpv: &Mpv) {
        let count = mpv.get_f64("chapter-list/count").unwrap_or(0.0) as usize;
        let times = (0..count.min(MOST_CHAPTERS))
            .filter_map(|index| mpv.get_f64(&format!("chapter-list/{index}/time")));
        self.chapters = times.collect();
    }

    /// What there is to say about the file and how it plays, for whoever
    /// wants to know why it looks or sounds as it does.
    pub fn stats(&self) -> Vec<(&'static str, String)> {
        let Some(mpv) = &self.mpv else {
            return Vec::new();
        };
        let text = |name: &str| mpv.get_string(name).filter(|value| !value.is_empty());
        let number = |name: &str| mpv.get_f64(name);
        let size = number("video-params/w").zip(number("video-params/h"));
        let megabits = |bits: f64| format!("{:.1} Mbit/s", bits / 1e6);
        let found = [
            (
                "Source",
                Some(if self.local {
                    tr("Downloaded file").to_string()
                } else if self.transcoding {
                    tr("Converted by the server").to_string()
                } else {
                    tr("Streamed as it is").to_string()
                }),
            ),
            ("Video", text("video-codec")),
            ("Resolution", size.map(|(w, h)| format!("{w:.0} × {h:.0}"))),
            (
                "Frame rate",
                number("container-fps").map(|f| format!("{f:.3}")),
            ),
            ("Video bitrate", number("video-bitrate").map(megabits)),
            ("Decoder", text("hwdec-current")),
            (
                "Dropped frames",
                number("frame-drop-count").map(|n| format!("{n:.0}")),
            ),
            ("Audio", text("audio-codec-name")),
            (
                "Channels",
                number("audio-params/channel-count").map(|n| format!("{n:.0}")),
            ),
            (
                "Audio bitrate",
                number("audio-bitrate").map(|bits| format!("{:.0} kbit/s", bits / 1e3)),
            ),
            (
                "Buffered",
                number("demuxer-cache-duration").map(|s| format!("{s:.0} s")),
            ),
        ];
        let found = found.into_iter();
        found
            .filter_map(|(label, value)| Some((tr(label), value?)))
            .collect()
    }

    /// Someone used the mouse or the keys, so someone is there.
    pub fn attended(&mut self) {
        self.unattended = 0;
    }

    /// The answer to whether anyone is still watching was yes.
    pub fn keep_watching(&mut self, cx: &mut Context<Self>) {
        self.asking = false;
        self.unattended = 0;
        if self.paused {
            self.toggle_pause(cx);
        }
        cx.notify();
    }

    /// The stretch that playback is in which can be skipped, with what to
    /// do about it. Not in its last second, when skipping gains nothing.
    pub fn segment(&self) -> Option<(usize, &Segment, SkipMode)> {
        let within = |s: &&Segment| self.position >= s.start && self.position < s.end - 1.0;
        let (index, segment) = self.segments.iter().enumerate().find(|(_, s)| within(s))?;
        Some((index, segment, self.skips[segment.kind as usize]))
    }

    /// What was skipped without asking a moment ago, to say that it was.
    pub fn just_skipped(&self) -> Option<SegmentKind> {
        let (kind, at) = self.skipped_last?;
        (at.elapsed() < SKIPPED_SHOWN).then_some(kind)
    }

    /// Jumps to the end of the stretch that playback is in.
    pub fn skip_segment(&mut self, cx: &mut Context<Self>) {
        if let Some(end) = self.segment().map(|(_, segment, _)| segment.end) {
            self.seek_to(end, cx);
        }
    }

    /// The video that comes next, once the current one is in its credits or
    /// its last half minute, and how many seconds are left until then.
    pub fn up_next(&self) -> Option<(&Item, f64)> {
        if !self.is_video() || self.asking {
            return None;
        }
        let next = &self.queue.get(self.index + 1)?.item;
        let left = self.duration - self.position;
        let credits = self
            .segment()
            .is_some_and(|(_, s, _)| s.kind == SegmentKind::Outro);
        let ending = self.duration > 2.0 * NEXT_UP_BEFORE && left <= NEXT_UP_BEFORE;
        (credits || ending).then_some((next, left.max(0.0)))
    }

    /// Asks the server for the stretches of the current track that can be
    /// skipped. Playback does not wait for the answer.
    fn fetch_segments(&mut self, item: &Item, cx: &mut Context<Self>) {
        self.segments.clear();
        self.skipped.clear();
        self.skipped_last = None;
        self.trickplay = None;
        let Some(client) = self.client.clone().filter(|_| item.is_video()) else {
            return;
        };
        if api::is_offline() {
            return;
        }
        let (id, starts) = (item.id.clone(), self.starts);
        let work = cx.background_spawn(async move {
            // A server may know neither, or not know the questions.
            let segments = client.segments(&id).unwrap_or_default();
            (segments, client.trickplay(&id).ok().flatten())
        });
        cx.spawn(async move |this, cx| {
            let (segments, trickplay) = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.starts == starts && this.active {
                    this.skipped = vec![false; segments.len()];
                    this.segments = segments;
                    this.trickplay = trickplay;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn play(&mut self, queue: Vec<Track>, index: usize, start: f64, cx: &mut Context<Self>) {
        if queue.is_empty() {
            return;
        }
        // Whoever started this is there.
        self.unattended = 0;
        self.asking = false;
        self.retried = false;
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
                    self.error = Some(tr_with(
                        "\"{0}\" is not downloaded and the server cannot be reached.",
                        &[&track.item.name],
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
        self.buffering = false;
        self.waiting_since = None;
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
        // What made up for one file's faults has no place in the next.
        mpv.set("sub-delay", "0");
        mpv.set("audio-delay", "0");
        self.chapters.clear();
        mpv.set("aid", "auto");
        mpv.set("sid", if self.subtitles_off { "no" } else { "auto" });
        self.local = downloaded.is_some();
        self.loaded = false;
        self.applied = false;
        self.playback = None;
        self.transcoding = false;
        self.numbered = (Vec::new(), Vec::new());
        self.last_report = Instant::now();
        self.session = None;
        self.starts += 1;

        let wanted = Wanted {
            max_bitrate: self.limit.filter(|_| track.item.is_video()),
            transcode: self.retried,
            ..track.wanted.clone()
        };
        // Whether the file as it is will do is the server's to say then,
        // so nothing plays before its answer.
        let wait = downloaded.is_none() && (wanted.max_bitrate.is_some() || wanted.transcode);
        let stream = match &wanted.source {
            Some(source) => format!("{}&mediaSourceId={source}", track.stream),
            None => track.stream.clone(),
        };
        match downloaded {
            Some(path) => self.open(&path.to_string_lossy()),
            None if wait => {}
            None => self.open(&stream),
        }
        self.ask(&track.item.id, wanted, stream, (start, wait), cx);
        self.fetch_segments(&track.item, cx);
        cx.notify();
    }

    fn open(&self, source: &str) {
        if let Some(mpv) = &self.mpv {
            mpv.command(&["loadfile", source]);
            mpv.wake();
        }
    }

    /// Asks the server how the track is to be played, and tells it that it
    /// started. Unless `wait` is set, playback of `stream` has begun without
    /// the answer; otherwise it begins with it, from where the answer says.
    fn ask(
        &mut self,
        item_id: &str,
        wanted: Wanted,
        stream: String,
        (start, wait): (f64, bool),
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let (id, starts) = (item_id.to_string(), self.starts);
        let answer = (!self.local).then(|| {
            let (client, id) = (client.clone(), id.clone());
            cx.background_spawn(async move { client.playback_info(&id, &wanted) })
        });
        cx.spawn(async move |this, cx| {
            let playback = match answer {
                // Reporting works without one too, as with older versions.
                Some(answer) => answer.await.ok().flatten(),
                None => None,
            };
            let _ = this.update(cx, |this, cx| {
                // Its end was reported already, and must stay the last word.
                if this.starts != starts || !this.active {
                    return;
                }
                if wait {
                    let other = playback.as_ref().and_then(|p| p.stream.clone());
                    this.transcoding = other.is_some();
                    this.open(&other.unwrap_or(stream));
                }
                let mut session = playback.as_ref().map(|p| p.session.clone());
                if let Some(session) = &mut session {
                    session.transcoding = this.transcoding;
                }
                this.session = session.clone();
                this.playback = playback;
                this.apply_answer(&client.base);
                cx.background_spawn(
                    async move { client.report_start(&id, start, session.as_ref()) },
                )
                .detach();
                cx.notify();
            });
        })
        .detach();
    }

    /// Does what the server's answer asks of the player, once both are
    /// there: the answer, and the file opened. The subtitle files that
    /// belong to the video are loaded, and the tracks are chosen that were
    /// asked for or that the account's settings pick.
    fn apply_answer(&mut self, base: &str) {
        let (Some(mpv), Some(playback)) = (self.mpv.clone(), &self.playback) else {
            return;
        };
        if !self.loaded || self.applied {
            return;
        }
        self.applied = true;
        // In another form it is one picture and one sound, as asked for.
        if self.transcoding {
            return;
        }
        let source = &playback.source;
        let of = |kind: &'static str, outside: bool| {
            let streams = source.media_streams.iter();
            streams.filter(move |s| s.kind == kind && s.is_external == outside)
        };
        // The player numbers the tracks in the file first, in its order,
        // and then what is added.
        let audio: Vec<i32> = of("Audio", false).map(|s| s.index).collect();
        let mut subtitles: Vec<i32> = of("Subtitle", false).map(|s| s.index).collect();
        for stream in of("Subtitle", true) {
            let Some(address) = &stream.delivery_url else {
                continue;
            };
            let title = stream.display_title.clone().or(stream.title.clone());
            let (title, language) = (title.unwrap_or_default(), stream.language.clone());
            let address = api::absolute(base, address);
            let language = language.unwrap_or_default();
            mpv.command(&["sub-add", &address, "auto", &title, &language]);
            subtitles.push(stream.index);
        }
        let wanted = self.queue.get(self.index).map(|track| track.wanted.clone());
        let wanted = wanted.unwrap_or_default();
        let place = |numbers: &[i32], index: i32| numbers.iter().position(|n| *n == index);
        let sound = wanted.audio.or(source.default_audio_stream_index);
        if let Some(place) = sound.and_then(|index| place(&audio, index)) {
            mpv.set("aid", &(place + 1).to_string());
        }
        // No subtitles picked means none: the server has gone by the
        // account's settings, the player would go by the file's.
        let text = wanted.subtitle.or(source.default_subtitle_stream_index);
        match text.and_then(|index| place(&subtitles, index)) {
            Some(place) => mpv.set("sid", &(place + 1).to_string()),
            None => mpv.set("sid", "no"),
        }
        self.numbered = (audio, subtitles);
        mpv.wake();
    }

    /// The session with the tracks that play now, for a report.
    fn session_now(&self) -> Option<PlaySession> {
        let mut session = self.session.clone()?;
        let Some(mpv) = &self.mpv else {
            return Some(session);
        };
        let chosen = |property: &str, numbers: &[i32]| {
            let id = mpv.get_string(property)?;
            match id.parse::<usize>() {
                Ok(id) => numbers.get(id.checked_sub(1)?).copied(),
                // Switched off.
                Err(_) => (id == "no" && !numbers.is_empty()).then_some(-1),
            }
        };
        session.audio = chosen("aid", &self.numbered.0).filter(|index| *index >= 0);
        session.subtitle = chosen("sid", &self.numbered.1);
        Some(session)
    }

    /// The most bits per second a video stream may take, or none for the
    /// file as it is. What plays goes on in the new form.
    pub fn set_limit(&mut self, limit: Option<u32>, cx: &mut Context<Self>) {
        if self.limit != limit {
            self.limit = limit;
            self.reload(cx);
        }
    }

    pub fn limit(&self) -> Option<u32> {
        self.limit
    }

    /// The versions of the current video, by name, and which one plays.
    pub fn versions(&self) -> (Vec<String>, usize) {
        let Some(playback) = &self.playback else {
            return (Vec::new(), 0);
        };
        let playing = |(id, _): &(String, String)| *id == playback.source.id;
        let names = playback.versions.iter().map(|(_, name)| name.clone());
        (
            names.collect(),
            playback.versions.iter().position(playing).unwrap_or(0),
        )
    }

    /// Goes on with the next of the video's versions.
    pub fn next_version(&mut self, cx: &mut Context<Self>) {
        let Some(playback) = &self.playback else {
            return;
        };
        let (_, playing) = self.versions();
        let next = &playback.versions[(playing + 1) % playback.versions.len()];
        let next = next.0.clone();
        if let Some(track) = self.queue.get_mut(self.index) {
            // Its tracks are not those of the version before.
            track.wanted = Wanted {
                source: Some(next),
                ..Wanted::default()
            };
        }
        self.reload(cx);
    }

    /// Starts the current video again from where it is, after a change to
    /// what is asked of the server.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.active && self.is_video() && !self.local {
            let at = self.position;
            self.report_stop(cx);
            self.load_current(at, cx);
        }
    }

    /// Playback of the current track ends here: save the position, send
    /// it to the server and let the UI update what it shows.
    fn report_stop(&mut self, cx: &mut Context<Self>) {
        if let (Some(track), Some(client)) = (self.current(), self.client.clone()) {
            let id = track.item.id.clone();
            let (position, duration) = (self.position, self.duration);
            let session = self.session_now();
            self.session = None;
            cx.emit(PlayerEvent::Progress {
                item_id: id.clone(),
                seconds: position,
                duration,
            });
            cx.background_spawn(async move {
                let told = session.as_ref();
                library::record_progress(&client, &id, position, duration, false, true, told);
                // It would go on making a stream that nobody reads.
                if let Some(session) = session.filter(|session| session.transcoding) {
                    client.stop_encoding(&session.id);
                }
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
        #[cfg(gpu_video)]
        {
            self.drawn = false;
        }
        if let Some(old) = self.frame.take() {
            cx.drop_image(old, None);
        }
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.report_stop(cx);
        if let Some(mpv) = &self.mpv {
            mpv.command(&["stop"]);
        }
        // The next video starts as any does, not as this one was left.
        if let Some(mpv) = &self.mpv {
            for dial in Dial::ALL {
                mpv.set(dial.property(), &dial.range().3.to_string());
            }
            mpv.set("video-aspect-override", ASPECTS[0].1);
            mpv.set("panscan", ASPECTS[0].2);
            mpv.set("mute", "no");
        }
        self.aspect = 0;
        self.active = false;
        self.asking = false;
        self.awake = None;
        #[cfg(all(gpu_video, target_os = "linux"))]
        if let Some(view) = &self.view {
            view.keep_awake(false);
        }
        self.clear_frame(cx);
        cx.notify();
    }

    pub fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(mpv) = &self.mpv {
            self.paused = !self.paused;
            mpv.set("pause", if self.paused { "yes" } else { "no" });
            self.last_report = Instant::now() - Duration::from_secs(60);
            mpv.wake();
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
            self.retried = false;
            self.index = target as usize;
            self.load_current(0.0, cx);
        }
    }

    /// Applies the look of text subtitles. Takes effect at once, also on
    /// a subtitle that is on screen.
    pub fn set_subtitle_style(&mut self, style: &SubtitleStyle) {
        if let Some(mpv) = &self.mpv {
            apply_subtitle_style(mpv, style);
        }
    }

    /// The language subtitles are wanted in, and whether they are wanted at
    /// all. This is what the player goes by when the server is not there
    /// to pick the tracks: for a downloaded file.
    pub fn set_subtitles(&mut self, language: Option<&Language>, off: bool) {
        self.subtitles_off = off;
        if let Some(mpv) = &self.mpv {
            let codes = language.map(|l| l.aliases.join(",")).unwrap_or_default();
            mpv.set("slang", &codes);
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
        let mut labels = Vec::new();
        let mut details = Vec::new();
        for index in 0..count {
            let field = |name: &str| mpv.get_string(&format!("track-list/{index}/{name}"));
            if field("type").as_deref() != Some(kind) {
                continue;
            }
            let Some(id) = field("id").and_then(|id| id.parse::<i64>().ok()) else {
                continue;
            };
            let flag = |name: &str| field(name).as_deref() == Some("yes");
            // Things that can tell two tracks with the same label apart.
            // Audio labels already name the format, so it is a hint only
            // for subtitles.
            let mut hints = Vec::new();
            if kind != "audio" {
                hints.extend(field("codec").map(|codec| codec_name(&codec)));
            }
            for (name, hint) in [
                ("default", tr("default")),
                ("visual-impaired", tr("audio description")),
                ("dependent", tr("dependent")),
            ] {
                if flag(name) {
                    hints.push(hint.to_string());
                }
            }
            details.push(hints);
            labels.push(track_label(&RawTrack {
                audio: kind == "audio",
                language: field("lang"),
                title: field("title"),
                codec: field("codec"),
                profile: field("codec-profile"),
                channels: field("demux-channel-count").and_then(|n| n.parse().ok()),
                forced: flag("forced"),
                hearing_impaired: flag("hearing-impaired"),
                external: flag("external"),
            }));
            tracks.push(TrackInfo {
                id,
                label: String::new(),
                selected: flag("selected"),
            });
        }
        // Alphabetical by language, as a long list is easier to scan that
        // way than in the file's own order. Tracks without a language go
        // last, and tracks sharing a label keep the file's order.
        let mut order: Vec<usize> = (0..tracks.len()).collect();
        order.sort_by_key(|&index| sort_key(&labels[index]));
        let pick = |from: &[String]| order.iter().map(|&i| from[i].clone()).collect::<Vec<_>>();
        let sorted_labels = pick(&labels);
        let sorted_details: Vec<Vec<String>> = order.iter().map(|&i| details[i].clone()).collect();
        let mut tracks: Vec<TrackInfo> = {
            let mut slots: Vec<Option<TrackInfo>> = tracks.into_iter().map(Some).collect();
            order.iter().filter_map(|&i| slots[i].take()).collect()
        };
        for (track, label) in tracks
            .iter_mut()
            .zip(distinguish(sorted_labels, &sorted_details))
        {
            track.label = label;
        }
        tracks
    }

    /// Prints everything the player reports about each track of one kind,
    /// for working out why two menu entries look alike.
    pub fn log_tracks(&self, kind: &str) {
        let Some(mpv) = &self.mpv else {
            return;
        };
        let count = mpv
            .get_string("track-list/count")
            .and_then(|count| count.parse::<usize>().ok())
            .unwrap_or(0);
        eprintln!("ferrofin: {kind} tracks as reported by the player:");
        for index in 0..count {
            let field = |name: &str| mpv.get_string(&format!("track-list/{index}/{name}"));
            if field("type").as_deref() != Some(kind) {
                continue;
            }
            let fields: Vec<String> = [
                "id",
                "lang",
                "title",
                "codec",
                "codec-profile",
                "default",
                "forced",
                "hearing-impaired",
                "visual-impaired",
                "external",
                "demux-channel-count",
            ]
            .iter()
            .filter_map(|name| Some(format!("{name}={:?}", field(name)?)))
            .collect();
            eprintln!("  {}", fields.join(" "));
        }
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
            None | Some("no") => tr("off").into(),
            Some(id) => mpv
                .get_string(&language)
                .unwrap_or_else(|| tr_with("track {0}", &[&id])),
        }
    }

    /// Runs whenever the player has a frame or an event. Returns how long
    /// to wait at most before the next run, which there is a reason for
    /// only while something is loaded: the position moves on without the
    /// player saying so.
    fn tick(&mut self, cx: &mut Context<Self>) -> Option<Duration> {
        let mpv = self.mpv.clone()?;
        while let Some(event) = mpv.poll_event() {
            match event {
                MpvEvent::Loaded => {
                    self.read_chapters(&mpv);
                    self.loaded = true;
                    if let Some(base) = self.client.as_ref().map(|c| c.base.clone()) {
                        self.apply_answer(&base);
                    }
                }
                MpvEvent::Finished => {
                    self.position = self.duration;
                    self.report_stop(cx);
                    // Music always goes on. A video does if that is wanted.
                    let video = self.is_video();
                    let more = self.index + 1 < self.queue.len();
                    if more && (self.autoplay || !video) {
                        self.index += 1;
                        self.retried = false;
                        self.load_current(0.0, cx);
                        if video {
                            self.unattended += 1;
                        }
                        // Several in a row with nobody stirring: it waits
                        // to hear that someone is there.
                        if video && self.unattended >= STILL_WATCHING_AFTER {
                            self.asking = true;
                            self.paused = true;
                            mpv.set("pause", "yes");
                        }
                    } else {
                        self.active = false;
                        self.clear_frame(cx);
                        cx.notify();
                    }
                }
                // The file as it is may be more than this computer can
                // play: the server is asked for another form, once.
                MpvEvent::Failed if !self.local && !self.retried && self.client.is_some() => {
                    self.retried = true;
                    let at = self.position;
                    self.load_current(at, cx);
                }
                MpvEvent::Failed => {
                    self.error = Some(tr("Playback failed").into());
                    self.active = false;
                    self.clear_frame(cx);
                    cx.notify();
                }
            }
        }
        if !self.active {
            self.buffering = false;
            self.waiting_since = None;
            self.awake = None;
            #[cfg(all(gpu_video, target_os = "linux"))]
            if let Some(view) = &self.view {
                view.keep_awake(false);
            }
            // Nothing plays: no reason to sit on the memory for it.
            #[cfg(gpu_video)]
            if std::mem::take(&mut self.holds_textures) {
                if let Some(view) = &self.view {
                    view.hide();
                }
                mpv.release_textures();
            }
            return None;
        }

        let position = mpv.get_f64("time-pos").unwrap_or(self.position);
        let duration = mpv.get_f64("duration").unwrap_or(self.duration);
        let paused = mpv.get_flag("pause").unwrap_or(self.paused);
        // Paused, the time it will be over at still moves on with the clock.
        let minute = SystemTime::now().duration_since(UNIX_EPOCH);
        let minute = minute.map_or(0, |since| since.as_secs() / 60);
        if position.floor() != self.position.floor()
            || duration != self.duration
            || paused != self.paused
            || minute != self.minute
        {
            cx.notify();
        }
        self.minute = minute;
        self.position = position;
        self.duration = duration;
        self.paused = paused;

        // The display may go dark when nothing moves on it.
        let watching = !paused && self.is_video();
        if watching != self.awake.is_some() {
            self.awake = if watching { Awake::hold() } else { None };
        }
        // Under Wayland it is the window that asks.
        #[cfg(all(gpu_video, target_os = "linux"))]
        if let Some(view) = &self.view {
            view.keep_awake(watching);
        }
        // Each stretch is skipped once without asking: whoever goes back
        // into it wants to see it.
        if let Some((index, segment, SkipMode::Auto)) = self.segment()
            && !paused
            && !self.skipped[index]
        {
            let (end, kind) = (segment.end, segment.kind);
            self.skipped[index] = true;
            self.skipped_last = Some((kind, Instant::now()));
            self.seek_to(end, cx);
        }

        let waiting = !paused && mpv.get_flag("core-idle").unwrap_or(false);
        if !waiting {
            self.waiting_since = None;
        }
        let since = waiting.then(|| *self.waiting_since.get_or_insert_with(Instant::now));
        let buffering = since.is_some_and(|since| since.elapsed() >= BUFFERING_AFTER);
        if buffering != self.buffering {
            self.buffering = buffering;
            cx.notify();
        }

        if self.last_report.elapsed() > Duration::from_secs(10) {
            self.last_report = Instant::now();
            if let (Some(track), Some(client)) = (self.current(), self.client.clone()) {
                let id = track.item.id.clone();
                let session = self.session_now();
                // Also saved locally each time, so a crash or power loss
                // costs at most a few seconds of progress.
                cx.background_spawn(async move {
                    let session = session.as_ref();
                    library::record_progress(
                        &client, &id, position, duration, paused, false, session,
                    )
                })
                .detach();
            }
        }

        // Paused, only the server wants to hear that the session lives.
        let interval = Duration::from_millis(if self.paused { 1000 } else { 250 });
        let video = self.is_video();
        #[cfg(gpu_video)]
        if let Some(view) = &self.view {
            if video && mpv.take_frame() {
                view.redraw();
                self.holds_textures = true;
                // The player also asks to be drawn before it has a frame.
                if !self.drawn && mpv.has_picture() {
                    self.drawn = true;
                    cx.notify();
                }
            }
            return Some(interval);
        }
        if video && !self.rendering && mpv.take_frame() {
            self.rendering = true;
            let viewport = self.viewport;
            let render = cx.background_spawn({
                let mpv = mpv.clone();
                async move { mpv.render_frame(viewport, false) }
            });
            cx.spawn(async move |this, cx| {
                let rendered = render.await;
                let _ = this.update(cx, |this, cx| {
                    this.rendering = false;
                    // A frame that came up meanwhile was left for now.
                    if mpv.frame_waiting() {
                        mpv.wake();
                    }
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
        Some(interval)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dials_stay_in_range_and_read_well() {
        assert_eq!(Dial::Speed.turned(1.0, 1), 1.25);
        assert_eq!(Dial::Speed.turned(0.25, -1), 0.25);
        assert_eq!(Dial::Speed.turned(3.0, 2), 3.0);
        assert_eq!(Dial::SubtitleDelay.turned(0.1, 2), 0.3);
        assert_eq!(Dial::Speed.label(1.5), "1.5×");
        assert_eq!(Dial::AudioDelay.label(-0.3), "-0.3 s");
        assert_eq!(Dial::SubtitlePosition.label(85.0), "85%");
        assert_eq!(Dial::Zoom.label(1.0), "200%");
    }

    fn audio(language: &str, title: Option<&str>, codec: &str, channels: u32) -> RawTrack {
        RawTrack {
            audio: true,
            language: Some(language.into()),
            title: title.map(String::from),
            codec: Some(codec.into()),
            channels: Some(channels),
            ..RawTrack::default()
        }
    }

    #[test]
    fn colours_in_the_players_format() {
        assert_eq!(argb(0x000000, 100), "#FF000000");
        assert_eq!(argb(0xffe000, 50), "#80FFE000");
        assert_eq!(argb(0x0a84ff, 0), "#000A84FF");
        assert_eq!(argb(0xffffff, 200), "#FFFFFFFF");
    }

    #[test]
    fn audio_tracks_in_one_language_are_told_apart() {
        // The usual pair on a film: lossless plus a compatibility track.
        assert_eq!(
            track_label(&audio("eng", None, "truehd", 8)),
            "English · TrueHD 7.1"
        );
        assert_eq!(
            track_label(&audio("eng", None, "ac3", 6)),
            "English · AC-3 5.1"
        );
        // A title that already names the format is not repeated.
        assert_eq!(
            track_label(&audio("eng", Some("TrueHD 7.1 Atmos"), "truehd", 8)),
            "English · TrueHD 7.1 Atmos"
        );
        // A title that only repeats the language is dropped.
        assert_eq!(
            track_label(&audio("deu", Some("German"), "aac", 2)),
            "German · AAC stereo"
        );
        assert_eq!(
            track_label(&audio("eng", Some("Commentary"), "aac", 2)),
            "English · Commentary · AAC stereo"
        );
        let dts = RawTrack {
            profile: Some("DTS-HD MA".into()),
            ..audio("eng", None, "dts", 6)
        };
        assert_eq!(track_label(&dts), "English · DTS-HD MA 5.1");
    }

    #[test]
    fn subtitle_labels_and_leftover_duplicates() {
        let subtitle = |language: Option<&str>, codec: &str| RawTrack {
            language: language.map(String::from),
            codec: Some(codec.into()),
            ..RawTrack::default()
        };
        assert_eq!(track_label(&subtitle(Some("eng"), "subrip")), "English");
        assert_eq!(track_label(&subtitle(None, "hdmv_pgs_subtitle")), "Unknown");
        let sdh = RawTrack {
            hearing_impaired: true,
            forced: true,
            ..subtitle(Some("eng"), "subrip")
        };
        assert_eq!(track_label(&sdh), "English (forced) (SDH)");
        // A file's name as title of a sidecar subtitle is not shown.
        let sidecar = RawTrack {
            external: true,
            title: Some("Film (2021).eng.srt".into()),
            ..subtitle(Some("eng"), "subrip")
        };
        assert_eq!(track_label(&sidecar), "English");

        let labels = vec!["English".to_string(), "German".into(), "English".into()];
        assert_eq!(
            number_duplicates(labels),
            ["English (1)", "German", "English (2)"]
        );

        // Menu order: by name, unnamed tracks last.
        let mut menu = vec!["Polish", "Unknown", "chinese", "Czech", "Bulgarian"];
        menu.sort_by_key(|label| sort_key(label));
        assert_eq!(menu, ["Bulgarian", "chinese", "Czech", "Polish", "Unknown"]);

        // Codes outside the short settings list still get names, and
        // "und" is not shown as a language.
        assert_eq!(track_label(&subtitle(Some("hu"), "subrip")), "Hungarian");
        assert_eq!(track_label(&subtitle(Some("ro"), "subrip")), "Romanian");
        assert_eq!(track_label(&subtitle(Some("bg"), "subrip")), "Bulgarian");
        assert_eq!(
            track_label(&subtitle(Some("zh-Hant"), "subrip")),
            "Chinese (Traditional)"
        );
        assert_eq!(track_label(&subtitle(Some("und"), "subrip")), "Unknown");
        assert_eq!(track_label(&subtitle(Some("xx"), "subrip")), "xx");

        // Two Chinese tracks: whatever differs tells them apart, and what
        // they share is left out. Unique labels are left alone.
        let chinese = |n: usize| vec!["Chinese".to_string(); n];
        let hints = |list: &[&str]| list.iter().map(|hint| hint.to_string()).collect::<Vec<_>>();
        assert_eq!(
            distinguish(chinese(2), &[hints(&["SRT"]), hints(&["PGS"])]),
            ["Chinese · SRT", "Chinese · PGS"]
        );
        assert_eq!(
            distinguish(chinese(2), &[hints(&["PGS", "default"]), hints(&["PGS"])]),
            ["Chinese · default", "Chinese"]
        );
        // Nothing differs: both are numbered.
        assert_eq!(
            distinguish(chinese(2), &[hints(&["PGS"]), hints(&["PGS"])]),
            ["Chinese (1)", "Chinese (2)"]
        );
        assert_eq!(
            distinguish(
                chinese(3),
                &[hints(&["SRT"]), hints(&["PGS"]), hints(&["SRT"])]
            ),
            ["Chinese · SRT (1)", "Chinese · PGS", "Chinese · SRT (2)"]
        );
        assert_eq!(
            distinguish(
                vec!["Czech".into(), "Polish".into()],
                &[hints(&["SRT"]), hints(&["SRT"])]
            ),
            ["Czech", "Polish"]
        );
    }
}

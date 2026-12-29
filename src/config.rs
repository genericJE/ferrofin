use crate::api::{self, Language, Quality, SegmentKind};
use crate::store::{self, Session};
use crate::synced::Synced;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Session and settings, persisted in the local database (see `store`),
/// except for the access token (see `token`).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: String,
    pub username: String,
    pub user_id: String,
    /// When loaded, only set if an earlier version left it in the database.
    pub token: String,
    pub device_id: String,
    pub download_dir: Option<PathBuf>,
    pub volume: Option<f64>,
    /// Resolution and bitrate limits for downloaded video.
    #[serde(skip)]
    pub download_quality: Quality,
    /// Preferred audio language, as a code from `api::LANGUAGES`.
    pub audio_language: Option<String>,
    /// How text subtitles are drawn.
    #[serde(skip)]
    pub subtitle_style: SubtitleStyle,
    /// How download speeds are shown.
    #[serde(skip)]
    pub speed_unit: SpeedUnit,
    /// Start paused instead of going on with unfinished downloads.
    #[serde(skip)]
    pub launch_paused: bool,
    /// Seasons also list the episodes there is no file for.
    pub missing_episodes: bool,
    /// After an episode the next one starts by itself.
    pub autoplay: bool,
    /// The language subtitles are wanted in, and when: see `Synced`.
    pub subtitle_language: Option<String>,
    pub subtitle_mode: Option<String>,
    /// The most bits per second a video stream may take when the server is
    /// on the network at hand, and when it is not. `None` for no limit.
    pub quality_near: Option<u32>,
    pub quality_far: Option<u32>,
    /// How many seconds the keys and buttons for it go back and forward.
    pub seek_back: u32,
    pub seek_forward: u32,
    /// What to do at each kind of stretch that can be skipped, in the order
    /// of `SegmentKind::ALL`.
    pub skips: [SkipMode; 5],
}

/// The unit download speeds are shown in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum SpeedUnit {
    /// Megabits, as internet connections are sold.
    #[default]
    Bits,
    /// Megabytes, as file sizes are given.
    Bytes,
}

/// The look of text subtitles. Picture-based subtitles (Blu-ray, DVD) are
/// images and keep the look they were made with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitleStyle {
    /// Font family; `None` for the player's default sans-serif.
    pub font: Option<String>,
    /// Text size, in the player's units (relative to a 720-line picture).
    pub size: f64,
    /// Colour of the letters, as 0xRRGGBB.
    pub color: u32,
    /// Colour of the box behind the text, as 0xRRGGBB.
    pub background: u32,
    /// 0 hides the box; 100 is solid.
    pub background_opacity: u8,
    /// Colour of the line around each letter, as 0xRRGGBB.
    pub outline: u32,
    pub outline_size: f64,
    pub outline_opacity: u8,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            font: None,
            size: 38.0,
            color: 0xffffff,
            background: 0x000000,
            background_opacity: 0,
            outline: 0x000000,
            outline_size: 1.5,
            outline_opacity: 100,
        }
    }
}

impl SubtitleStyle {
    /// Keeps every value inside the range the settings offer.
    pub fn clamp(&mut self) {
        self.size = self.size.clamp(12.0, 120.0);
        self.background_opacity = self.background_opacity.min(100);
        self.outline_size = self.outline_size.clamp(0.0, 10.0);
        self.outline_opacity = self.outline_opacity.min(100);
    }
}

const NAME: &str = "ferrofin";

/// Where the session, settings and download index live.
pub fn data_dir() -> PathBuf {
    // FERROFIN_CONFIG_DIR overrides the location, e.g. for a second profile.
    let dir = std::env::var_os("FERROFIN_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::config_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(NAME)
        });
    let _ = std::fs::create_dir_all(&dir);
    // The access token may be in here.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    dir
}

/// Where re-downloadable files such as posters are kept.
pub fn cache_dir() -> PathBuf {
    if std::env::var_os("FERROFIN_CONFIG_DIR").is_some() {
        return data_dir().join("cache");
    }
    dirs::cache_dir().unwrap_or_else(data_dir).join(NAME)
}

impl Config {
    pub fn load() -> Self {
        migrate_json_files();
        let session = store::session().unwrap_or_default();
        let mut config = Config {
            server: session.server,
            username: session.username,
            user_id: session.user_id,
            token: session.token,
            device_id: store::setting("device_id").unwrap_or_default(),
            download_dir: store::setting("download_dir").map(PathBuf::from),
            volume: store::setting("volume").and_then(|v| v.parse().ok()),
            download_quality: Quality {
                max_height: store::setting("download_max_height").and_then(|v| v.parse().ok()),
                max_bitrate: store::setting("download_max_bitrate").and_then(|v| v.parse().ok()),
            },
            audio_language: store::setting(Synced::AudioLanguage.key()),
            subtitle_style: store::setting("subtitle_style")
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default(),
            speed_unit: match store::setting("speed_unit").as_deref() {
                Some("bytes") => SpeedUnit::Bytes,
                _ => SpeedUnit::Bits,
            },
            launch_paused: store::setting("launch_paused").is_some(),
            missing_episodes: store::setting(Synced::MissingEpisodes.key()).is_some(),
            autoplay: store::setting(Synced::AutoPlay.key()).as_deref() != Some("0"),
            subtitle_language: store::setting(Synced::SubtitleLanguage.key()),
            subtitle_mode: store::setting(Synced::SubtitleMode.key()),
            quality_near: bits("quality_near"),
            quality_far: bits("quality_far"),
            seek_back: seconds("seek_back", 10),
            seek_forward: seconds("seek_forward", 30),
            skips: SegmentKind::ALL.map(|kind| {
                let saved = store::setting(&skip_key(kind));
                let known = |mode: &SkipMode| Some(mode.name()) == saved.as_deref();
                SkipMode::ALL.into_iter().find(known).unwrap_or_default()
            }),
        };
        if config.device_id.is_empty() {
            config.device_id = uuid::Uuid::new_v4().to_string();
            store::set_setting("device_id", Some(&config.device_id));
        }
        config
    }

    /// The name of this installation's entry in the keychain. It holds the
    /// device id so that it never matches an entry of another program.
    #[cfg(not(target_os = "macos"))]
    pub fn keychain_entry(&self) -> String {
        format!("{NAME}-{}", self.device_id)
    }

    /// Persists the session (server and account) without its token.
    pub fn save_session(&self) {
        store::set_session(&Session {
            server: self.server.clone(),
            username: self.username.clone(),
            user_id: self.user_id.clone(),
            token: String::new(),
        });
    }

    pub fn save_volume(&self) {
        let volume = self.volume.map(|v| v.to_string());
        store::set_setting("volume", volume.as_deref());
    }

    pub fn save_subtitle_style(&self) {
        let json = serde_json::to_string(&self.subtitle_style).ok();
        store::set_setting("subtitle_style", json.as_deref());
    }

    pub fn save_speed_unit(&self) {
        let unit = match self.speed_unit {
            SpeedUnit::Bits => "bits",
            SpeedUnit::Bytes => "bytes",
        };
        store::set_setting("speed_unit", Some(unit));
    }

    pub fn save_quality(&self) {
        let saved = |bits: Option<u32>| bits.map(|bits| bits.to_string());
        store::set_setting("quality_near", saved(self.quality_near).as_deref());
        store::set_setting("quality_far", saved(self.quality_far).as_deref());
    }

    /// The limit that holds for the server at `base`.
    pub fn quality(&self, base: &str) -> Option<u32> {
        if api::is_near(base) {
            self.quality_near
        } else {
            self.quality_far
        }
    }

    /// The language subtitles are wanted in, if one is set and known.
    pub fn subtitle_language(&self) -> Option<&'static Language> {
        api::language(self.subtitle_language.as_deref()?)
    }

    /// Whether subtitles are switched off altogether.
    pub fn subtitles_off(&self) -> bool {
        self.subtitle_mode.as_deref() == Some("None")
    }

    pub fn save_seek(&self) {
        store::set_setting("seek_back", Some(&self.seek_back.to_string()));
        store::set_setting("seek_forward", Some(&self.seek_forward.to_string()));
    }

    pub fn save_skip(&self, kind: SegmentKind) {
        let mode = self.skips[kind as usize];
        // The usual one needs no saving.
        let saved = (mode != SkipMode::default()).then(|| mode.name());
        store::set_setting(&skip_key(kind), saved);
    }

    pub fn save_launch_paused(&self) {
        store::set_setting("launch_paused", self.launch_paused.then_some("1"));
    }

    /// The preferred audio language, if one is set and still known.
    pub fn audio_language(&self) -> Option<&'static Language> {
        api::language(self.audio_language.as_deref()?)
    }

    pub fn save_download_quality(&self) {
        let height = self.download_quality.max_height.map(|v| v.to_string());
        let bitrate = self.download_quality.max_bitrate.map(|v| v.to_string());
        store::set_setting("download_max_height", height.as_deref());
        store::set_setting("download_max_bitrate", bitrate.as_deref());
    }

    /// Persists the chosen download folder, or forgets it for `None`.
    pub fn save_download_dir(&self) {
        let dir = self
            .download_dir
            .as_ref()
            .map(|dir| dir.to_string_lossy().into_owned());
        store::set_setting("download_dir", dir.as_deref());
    }

    pub fn download_dir(&self) -> PathBuf {
        self.download_dir.clone().unwrap_or_else(|| {
            let base = dirs::download_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("."));
            base.join(NAME)
        })
    }
}

/// One-time import of the JSON files that earlier versions wrote, after
/// which they are deleted. The token moves on to its own place from there.
fn migrate_json_files() {
    let dir = data_dir();
    let config_path = dir.join("config.json");
    if let Ok(bytes) = std::fs::read(&config_path) {
        if store::setting("device_id").is_none()
            && let Ok(old) = serde_json::from_slice::<Config>(&bytes)
        {
            if !old.device_id.is_empty() {
                store::set_setting("device_id", Some(&old.device_id));
            }
            if let Some(dir) = &old.download_dir {
                store::set_setting("download_dir", Some(&dir.to_string_lossy()));
            }
            old.save_volume();
            if !old.server.is_empty() {
                store::set_session(&Session {
                    server: old.server,
                    username: old.username,
                    user_id: old.user_id,
                    token: old.token,
                });
            }
        }
        let _ = std::fs::remove_file(&config_path);
    }

    let downloads_path = dir.join("downloads.json");
    if let Ok(bytes) = std::fs::read(&downloads_path) {
        #[derive(Deserialize)]
        struct Saved {
            item: crate::api::Item,
            path: PathBuf,
        }
        if let Ok(saved) = serde_json::from_slice::<Vec<Saved>>(&bytes) {
            for entry in saved {
                if let Ok(json) = serde_json::to_string(&entry.item) {
                    store::put_download(&entry.item.id, &json, &entry.path.to_string_lossy(), &[]);
                }
            }
        }
        let _ = std::fs::remove_file(&downloads_path);
    }
}

/// What to do when a video comes to its intro, its credits or the like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SkipMode {
    /// Offer to skip it.
    #[default]
    Ask,
    /// Skip it without asking.
    Auto,
    Off,
}

impl SkipMode {
    const ALL: [Self; 3] = [Self::Ask, Self::Auto, Self::Off];

    fn name(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Auto => "auto",
            Self::Off => "off",
        }
    }
}

/// A limit in bits per second, if one was set.
fn bits(key: &str) -> Option<u32> {
    store::setting(key).and_then(|saved| saved.parse().ok())
}

/// A setting that counts seconds, or `usual` if it was never changed.
fn seconds(key: &str, usual: u32) -> u32 {
    let saved = store::setting(key).and_then(|saved| saved.parse().ok());
    saved.filter(|seconds| *seconds > 0).unwrap_or(usual)
}

fn skip_key(kind: SegmentKind) -> String {
    format!("skip_{}", kind.name().to_lowercase())
}

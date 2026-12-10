use crate::api::{self, Language, Quality};
use crate::store::{self, Session};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Session and settings, persisted in the local database (see `store`). The
/// access token is stored in plain text in that owner-only file.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: String,
    pub username: String,
    pub user_id: String,
    pub token: String,
    pub device_id: String,
    pub download_dir: Option<PathBuf>,
    pub volume: Option<f64>,
    /// Download one item at a time instead of several in parallel.
    pub sequential_downloads: bool,
    /// Resolution and bitrate limits for downloaded video.
    #[serde(skip)]
    pub download_quality: Quality,
    /// Preferred audio language, as a code from `api::LANGUAGES`.
    pub audio_language: Option<String>,
}

/// Where the session, settings and download index live.
pub fn data_dir() -> PathBuf {
    // SLAP_LIPPER_CONFIG_DIR overrides the location, e.g. for a second profile.
    let dir = std::env::var_os("SLAP_LIPPER_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::config_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("slap-lipper")
        });
    let _ = std::fs::create_dir_all(&dir);
    // The database and its write-ahead log hold the access token.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    dir
}

/// Where re-downloadable files such as posters are kept.
pub fn cache_dir() -> PathBuf {
    if std::env::var_os("SLAP_LIPPER_CONFIG_DIR").is_some() {
        return data_dir().join("cache");
    }
    dirs::cache_dir()
        .unwrap_or_else(data_dir)
        .join("slap-lipper")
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
            sequential_downloads: store::setting("sequential_downloads").as_deref() == Some("1"),
            download_quality: Quality {
                max_height: store::setting("download_max_height").and_then(|v| v.parse().ok()),
                max_bitrate: store::setting("download_max_bitrate").and_then(|v| v.parse().ok()),
            },
            audio_language: store::setting("audio_language"),
        };
        if config.device_id.is_empty() {
            config.device_id = uuid::Uuid::new_v4().to_string();
            store::set_setting("device_id", Some(&config.device_id));
        }
        config
    }

    /// Persists the session (server, account and token).
    pub fn save_session(&self) {
        store::set_session(&Session {
            server: self.server.clone(),
            username: self.username.clone(),
            user_id: self.user_id.clone(),
            token: self.token.clone(),
        });
    }

    pub fn save_volume(&self) {
        let volume = self.volume.map(|v| v.to_string());
        store::set_setting("volume", volume.as_deref());
    }

    pub fn save_audio_language(&self) {
        store::set_setting("audio_language", self.audio_language.as_deref());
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

    pub fn save_sequential_downloads(&self) {
        let value = self.sequential_downloads.then_some("1");
        store::set_setting("sequential_downloads", value);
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
            dirs::download_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("."))
                .join("slap-lipper")
        })
    }

    pub fn logged_in(&self) -> bool {
        !self.token.is_empty() && !self.server.is_empty()
    }
}

/// One-time import of the JSON files that earlier versions wrote, after
/// which they are deleted so the token no longer sits in a second place.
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
                old.save_session();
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

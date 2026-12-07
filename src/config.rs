use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Persisted session and settings. The access token is stored in plain text,
/// with owner-only permissions on Unix.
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
    dir
}

impl Config {
    fn path() -> PathBuf {
        data_dir().join("config.json")
    }

    pub fn load() -> Self {
        let mut config: Config = std::fs::read(Self::path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if config.device_id.is_empty() {
            config.device_id = uuid::Uuid::new_v4().to_string();
            config.save();
        }
        config
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(&path, json);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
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

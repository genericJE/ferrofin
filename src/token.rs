//! Where the access token is kept between starts.
//!
//! On macOS that is a file only its owner can read. The keychain knows a
//! program without a developer certificate by its exact build, so it would
//! ask for the user's password after every update. Elsewhere it is the
//! system's keychain, which does not ask.

#[cfg(target_os = "macos")]
pub use file::{delete, read, write};
#[cfg(not(target_os = "macos"))]
pub use keychain::{delete, read, write};

#[cfg(target_os = "macos")]
mod file {
    use crate::config::{Config, data_dir};
    use anyhow::Result;
    use gpui::{App, Task};
    use objc2_foundation::{NSNumber, NSString, NSURL, NSURLIsExcludedFromBackupKey};
    use std::fs::{self, OpenOptions};
    use std::io::{ErrorKind, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    fn path() -> PathBuf {
        data_dir().join("token")
    }

    pub fn read(_: &Config, _: &App) -> Task<Result<Option<String>>> {
        Task::ready(read_from(&path()))
    }

    pub fn write(config: &Config, _: &App) -> Task<Result<()>> {
        Task::ready(write_to(&path(), &config.token))
    }

    pub fn delete(_: &Config, _: &App) -> Task<Result<()>> {
        Task::ready(delete_at(&path()))
    }

    pub(super) fn read_from(path: &Path) -> Result<Option<String>> {
        match fs::read_to_string(path) {
            Ok(token) => Ok(Some(token)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Replaces the file in one step. The new one is private and left out of
    /// backups before the token goes in.
    pub(super) fn write_to(path: &Path, token: &str) -> Result<()> {
        let new = path.with_extension("new");
        delete_at(&new)?;
        let result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&new)?;
            if let Err(error) = exclude_from_backup(&new) {
                eprintln!("ferrofin: cannot keep the token out of backups: {error}");
            }
            file.write_all(token.as_bytes())?;
            file.sync_all()?;
            fs::rename(&new, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&new);
        }
        result
    }

    pub(super) fn delete_at(path: &Path) -> Result<()> {
        match fs::remove_file(path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Time Machine skips files marked like this; other programs may not.
    fn exclude_from_backup(path: &Path) -> Result<()> {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        // SAFETY: this key takes a boolean number.
        unsafe {
            url.setResourceValue_forKey_error(
                Some(&NSNumber::new_bool(true)),
                NSURLIsExcludedFromBackupKey,
            )
        }
        .map_err(|error| anyhow::anyhow!("{}", error.localizedDescription()))
    }
}

#[cfg(not(target_os = "macos"))]
mod keychain {
    use crate::config::Config;
    use anyhow::Result;
    use gpui::{App, AppContext, Task};

    pub fn read(config: &Config, cx: &App) -> Task<Result<Option<String>>> {
        let saved = cx.read_credentials(&config.keychain_entry());
        cx.background_spawn(async move {
            Ok(match saved.await? {
                Some((_, token)) => Some(String::from_utf8(token)?),
                None => None,
            })
        })
    }

    pub fn write(config: &Config, cx: &App) -> Task<Result<()>> {
        cx.write_credentials(
            &config.keychain_entry(),
            &config.username,
            config.token.as_bytes(),
        )
    }

    pub fn delete(config: &Config, cx: &App) -> Task<Result<()>> {
        let work = cx.delete_credentials(&config.keychain_entry());
        cx.background_spawn(async move {
            // Fails when there is no entry, which is fine.
            let _ = work.await;
            Ok(())
        })
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::file::{delete_at, read_from, write_to};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    #[test]
    fn token_file_is_private_and_not_backed_up() {
        let dir = std::env::temp_dir().join(format!("ferrofin-token-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("token");
        assert_eq!(read_from(&path).unwrap(), None);

        for token in ["first", "second"] {
            write_to(&path, token).unwrap();
            assert_eq!(read_from(&path).unwrap().as_deref(), Some(token));
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            let marked = Command::new("/usr/bin/xattr")
                .args(["-p", "com.apple.metadata:com_apple_backup_excludeItem"])
                .arg(&path)
                .output()
                .unwrap();
            assert!(marked.status.success());
            // Nothing else may be left with a token in it.
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        }

        delete_at(&path).unwrap();
        assert_eq!(read_from(&path).unwrap(), None);
        delete_at(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

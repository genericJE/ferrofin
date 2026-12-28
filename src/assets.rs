//! Icons compiled into the binary, so the app is a single file and needs
//! no asset folder at run time. gpui's `svg()` element loads them by path
//! and tints them with the element's text colour.

use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

pub const FULLSCREEN: &str = "icons/fullscreen.svg";
pub const FULLSCREEN_EXIT: &str = "icons/fullscreen-exit.svg";
pub const PAUSE: &str = "icons/pause.svg";
pub const PLAY: &str = "icons/play.svg";
pub const NEXT: &str = "icons/next.svg";
pub const PREVIOUS: &str = "icons/previous.svg";
pub const ARROW_UP: &str = "icons/arrow-up.svg";
pub const CLOSE: &str = "icons/close.svg";
pub const FILTER: &str = "icons/filter.svg";
pub const INFO: &str = "icons/info.svg";
pub const SORT: &str = "icons/sort.svg";
pub const DOWNLOAD: &str = "icons/download.svg";
pub const RETRY: &str = "icons/retry.svg";

const ICONS: [(&str, &[u8]); 13] = [
    (INFO, include_bytes!("../assets/icons/info.svg")),
    (RETRY, include_bytes!("../assets/icons/retry.svg")),
    (DOWNLOAD, include_bytes!("../assets/icons/download.svg")),
    (SORT, include_bytes!("../assets/icons/sort.svg")),
    (FILTER, include_bytes!("../assets/icons/filter.svg")),
    (CLOSE, include_bytes!("../assets/icons/close.svg")),
    (ARROW_UP, include_bytes!("../assets/icons/arrow-up.svg")),
    (PAUSE, include_bytes!("../assets/icons/pause.svg")),
    (PLAY, include_bytes!("../assets/icons/play.svg")),
    (NEXT, include_bytes!("../assets/icons/next.svg")),
    (PREVIOUS, include_bytes!("../assets/icons/previous.svg")),
    (FULLSCREEN, include_bytes!("../assets/icons/fullscreen.svg")),
    (
        FULLSCREEN_EXIT,
        include_bytes!("../assets/icons/fullscreen-exit.svg"),
    ),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

//! Poster and cover cache: fetches over HTTP on a background thread, keeps
//! the downloaded file on disk for offline use, decodes to the BGRA layout
//! gpui paints, and keeps a bounded number of decoded images in memory.

use gpui::{App, AppContext, Global, RenderImage};
use image::Frame;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

/// How much memory the decoded images may take, about 400 posters. A
/// backdrop takes as much as six of them.
const MAX_BYTES: usize = 256 * 1024 * 1024;
const RETRY_FAILED: Duration = Duration::from_secs(30);

/// Width requested for every poster and cover. One size everywhere means
/// one cached file per image.
pub const POSTER_WIDTH: u32 = 320;

enum Slot {
    Loading,
    Ready(Arc<RenderImage>),
    /// Could not be loaded; tried again after `RETRY_FAILED`.
    Failed(Instant),
}

#[derive(Default)]
pub struct Images {
    slots: HashMap<String, Slot>,
    order: VecDeque<String>,
    /// The memory taken by the images that are ready.
    bytes: usize,
}

impl Global for Images {}

/// Where a downloaded image is kept on disk, so posters still show offline.
/// The URL contains the image's tag, so a changed poster gets a new file.
fn cache_path(url: &str) -> Option<PathBuf> {
    let mut hasher = DefaultHasher::new();
    url.hash(&mut hasher);
    let dir = crate::config::cache_dir().join("images");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join(format!("{:016x}", hasher.finish())))
}

/// Lets posters that failed to load be requested again right away, e.g.
/// when the connection has come back.
pub fn forget_failures(cx: &mut App) {
    cx.default_global::<Images>()
        .slots
        .retain(|_, slot| !matches!(slot, Slot::Failed(_)));
}

/// Number of posters kept on disk and their total size in bytes.
pub fn disk_usage() -> (usize, u64) {
    let Ok(entries) = std::fs::read_dir(crate::config::cache_dir().join("images")) else {
        return (0, 0);
    };
    entries
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .filter(|metadata| metadata.is_file())
        .fold((0, 0), |(count, bytes), metadata| {
            (count + 1, bytes + metadata.len())
        })
}

/// Deletes the posters kept on disk. Images already shown stay in memory
/// until the app is closed.
pub fn clear_disk() {
    let _ = std::fs::remove_dir_all(crate::config::cache_dir().join("images"));
}

/// Downloads an image to the disk cache if it is not there yet, without
/// decoding it. Used by the library sync so posters are ready offline.
pub fn prefetch(url: &str) {
    if let Some(path) = cache_path(url)
        && !path.exists()
        && let Some(bytes) = download(url)
    {
        let _ = std::fs::write(path, bytes);
    }
}

/// What a request for a picture that is not public is signed with.
static AUTHORIZATION: RwLock<Option<String>> = RwLock::new(None);

/// Sets the header that says who asks, or takes it away on signing out.
/// It only goes with requests for pictures the server keeps to its users.
pub fn set_authorization(header: Option<String>) {
    if let Ok(mut held) = AUTHORIZATION.write() {
        *held = header;
    }
}

/// Whether a picture is one the server only gives to its users.
fn is_private(url: &str) -> bool {
    url.contains("/Trickplay/")
}

fn download(url: &str) -> Option<Vec<u8>> {
    // Known to be offline: do not tie up a worker waiting for a timeout.
    if crate::api::is_offline() {
        return None;
    }
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_secs(20))
            .build()
    });
    let mut request = agent.get(url);
    let header = AUTHORIZATION.read().ok().and_then(|held| held.clone());
    if let Some(header) = header.filter(|_| is_private(url)) {
        request = request.set("Authorization", &header);
    }
    let response = request.call().ok()?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(32 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

fn fetch(url: &str) -> Option<RenderImage> {
    let path = cache_path(url);
    let bytes = match path.as_ref().and_then(|path| std::fs::read(path).ok()) {
        Some(bytes) => bytes,
        None => {
            let bytes = download(url)?;
            if let Some(path) = &path {
                let _ = std::fs::write(path, &bytes);
            }
            bytes
        }
    };
    let mut rgba = image::load_from_memory(&bytes).ok()?.into_rgba8();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(RenderImage::new(smallvec::smallvec![Frame::new(rgba)]))
}

/// The memory a decoded image takes, at four bytes a pixel.
fn size(image: &RenderImage) -> usize {
    let size = image.size(0);
    size.width.0.max(0) as usize * size.height.0.max(0) as usize * 4
}

/// Returns the image if it is already loaded; otherwise starts loading it and
/// refreshes the windows once it arrives.
pub fn get(url: &str, cx: &mut App) -> Option<Arc<RenderImage>> {
    let images = cx.default_global::<Images>();
    match images.slots.get(url) {
        Some(Slot::Ready(image)) => return Some(image.clone()),
        Some(Slot::Loading) => return None,
        // A failure is not final: the poster may just have been requested
        // while offline.
        Some(Slot::Failed(at)) if at.elapsed() < RETRY_FAILED => return None,
        Some(Slot::Failed(_)) | None => {}
    }
    images.slots.insert(url.to_string(), Slot::Loading);

    let url = url.to_string();
    let load = cx.background_spawn({
        let url = url.clone();
        async move { fetch(&url) }
    });
    cx.spawn(async move |cx| {
        let loaded = load.await;
        cx.update(|cx| {
            let images = cx.default_global::<Images>();
            let mut evicted = Vec::new();
            match loaded {
                Some(image) => {
                    images.bytes += size(&image);
                    images
                        .slots
                        .insert(url.clone(), Slot::Ready(Arc::new(image)));
                    images.order.push_back(url);
                    while images.bytes > MAX_BYTES && images.order.len() > 1 {
                        if let Some(old) = images.order.pop_front()
                            && let Some(Slot::Ready(image)) = images.slots.remove(&old)
                        {
                            images.bytes -= size(&image);
                            evicted.push(image);
                        }
                    }
                }
                None => {
                    images.slots.insert(url, Slot::Failed(Instant::now()));
                }
            }
            for image in evicted {
                cx.drop_image(image, None);
            }
            cx.refresh_windows();
        });
    })
    .detach();
    None
}

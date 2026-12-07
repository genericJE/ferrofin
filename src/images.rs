//! Poster and cover cache: fetches over HTTP on a background thread, decodes
//! to the BGRA layout gpui paints, and keeps a bounded number in memory.

use gpui::{App, AppContext, Global, RenderImage};
use image::Frame;
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::sync::Arc;

const MAX_IMAGES: usize = 500;

enum Slot {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

#[derive(Default)]
pub struct Images {
    slots: HashMap<String, Slot>,
    order: VecDeque<String>,
}

impl Global for Images {}

fn fetch(url: &str) -> Option<RenderImage> {
    let response = ureq::get(url).call().ok()?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(32 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    let mut rgba = image::load_from_memory(&bytes).ok()?.into_rgba8();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(RenderImage::new(smallvec::smallvec![Frame::new(rgba)]))
}

/// Returns the image if it is already loaded; otherwise starts loading it and
/// refreshes the windows once it arrives.
pub fn get(url: &str, cx: &mut App) -> Option<Arc<RenderImage>> {
    let images = cx.default_global::<Images>();
    match images.slots.get(url) {
        Some(Slot::Ready(image)) => return Some(image.clone()),
        Some(_) => return None,
        None => {}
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
                    images
                        .slots
                        .insert(url.clone(), Slot::Ready(Arc::new(image)));
                    images.order.push_back(url);
                    while images.order.len() > MAX_IMAGES {
                        if let Some(old) = images.order.pop_front()
                            && let Some(Slot::Ready(image)) = images.slots.remove(&old)
                        {
                            evicted.push(image);
                        }
                    }
                }
                None => {
                    images.slots.insert(url, Slot::Failed);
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

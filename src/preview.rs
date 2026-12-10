//! A live preview of the subtitle style for the settings page: a second,
//! silent player instance loops a small test clip with a sample subtitle,
//! so what is shown is drawn by the same renderer as during playback and
//! matches it exactly, font included.

use crate::config::{self, SubtitleStyle};
use crate::mpv::Mpv;
use crate::player::apply_subtitle_style;
use gpui::{AppContext, Context, RenderImage, Task};
use image::{Frame, RgbaImage};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

/// Size of the preview on screen, in the clip's 16:9 shape.
pub const WIDTH: f32 = 480.;
pub const HEIGHT: f32 = 270.;
/// Frames are rendered at twice that, so the text stays sharp on high
/// density displays.
const RENDER: (u32, u32) = (960, 540);

const CLIP: &[u8] = include_bytes!("../assets/preview/test-loop.gif");
const SAMPLE: &str = "1\n00:00:00,000 --> 10:00:00,000\nSubtitles will look like this\n";

pub struct Preview {
    mpv: Option<Arc<Mpv>>,
    pub frame: Option<Arc<RenderImage>>,
    rendering: bool,
    _tick: Task<()>,
}

/// The player needs real files: puts the clip and the sample subtitle in
/// the cache folder and returns their paths.
fn write_files() -> Option<(PathBuf, PathBuf)> {
    let dir = config::cache_dir().join("preview");
    std::fs::create_dir_all(&dir).ok()?;
    let clip = dir.join("test-loop.gif");
    let subtitle = dir.join("sample.srt");
    std::fs::write(&clip, CLIP).ok()?;
    std::fs::write(&subtitle, SAMPLE).ok()?;
    Some((clip, subtitle))
}

impl Preview {
    pub fn new(style: &SubtitleStyle, cx: &mut Context<Self>) -> Self {
        let mpv = write_files().and_then(|(clip, subtitle)| {
            let mpv = Mpv::new().ok()?;
            // Loop inside the GIF reader, so that playback never reaches an
            // end. Restarting the file instead ("loop-file") stalls for a
            // couple of frames at every pass.
            mpv.set("demuxer-lavf-o", "ignore_loop=0");
            mpv.set("aid", "no");
            // Only the sample subtitle, not whatever lies next to the clip.
            mpv.set("sub-auto", "no");
            mpv.set("sub-files", &subtitle.to_string_lossy());
            apply_subtitle_style(&mpv, style);
            mpv.command(&["loadfile", &clip.to_string_lossy()]);
            Some(Arc::new(mpv))
        });
        let tick = cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
            }
        });
        // Free the last frame's texture when the preview goes away.
        cx.on_release(|this, cx| {
            if let Some(frame) = this.frame.take() {
                cx.drop_image(frame, None);
            }
        })
        .detach();
        Self {
            mpv,
            frame: None,
            rendering: false,
            _tick: tick,
        }
    }

    /// Whether a preview can be shown at all (it needs the player).
    pub fn available(&self) -> bool {
        self.mpv.is_some()
    }

    pub fn set_style(&self, style: &SubtitleStyle) {
        if let Some(mpv) = &self.mpv {
            apply_subtitle_style(mpv, style);
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let Some(mpv) = self.mpv.clone() else {
            return;
        };
        if self.rendering || !mpv.frame_ready.swap(false, SeqCst) {
            return;
        }
        self.rendering = true;
        let render = cx.background_spawn(async move { mpv.render_frame(RENDER, true) });
        cx.spawn(async move |this, cx| {
            let rendered = render.await;
            let _ = this.update(cx, |this, cx| {
                this.rendering = false;
                if let Some((buffer, width, height)) = rendered
                    && let Some(image) = RgbaImage::from_raw(width, height, buffer)
                {
                    if let Some(old) = this.frame.take() {
                        cx.drop_image(old, None);
                    }
                    this.frame = Some(Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(
                        image
                    )])));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

//! Minimal safe wrapper around an mpv core plus its render context: the
//! software one, or where `gpu_video` is set, the OpenGL one. On Windows
//! that is none at all, as mpv there draws into a window of its own.

#[cfg(all(gpu_video, not(windows)))]
use crate::gpu_video::{self, GlContext};
use libmpv2_sys::*;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::future::poll_fn;
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::task::{Poll, Waker};

pub enum MpvEvent {
    Loaded,
    Finished,
    Failed,
}

/// What mpv's threads leave behind for the app to pick up.
#[derive(Default)]
struct Signal {
    /// A new video frame can be rendered.
    frame_ready: AtomicBool,
    /// Something happened since the app last looked: a frame or an event.
    woken: AtomicBool,
    /// Who waits for that, see `Mpv::woken`.
    waker: Mutex<Option<Waker>>,
}

impl Signal {
    fn wake(&self) {
        self.woken.store(true, SeqCst);
        let waiting = self.waker.lock().ok().and_then(|mut waker| waker.take());
        if let Some(waker) = waiting {
            waker.wake();
        }
    }
}

pub struct Mpv {
    handle: *mut mpv_handle,
    /// Null for a player that draws into a window of its own.
    render: Mutex<*mut mpv_render_context>,
    signal: Box<Signal>,
    /// What mpv draws with, if not into memory. Dropped after `drop` ran,
    /// which needs it.
    #[cfg(all(gpu_video, not(windows)))]
    gl: Option<GlContext>,
}

// The mpv client API is thread safe; the render context is guarded by a mutex.
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

// Both are called from mpv's own threads, and must not call back into it.
unsafe extern "C" fn on_render_update(ctx: *mut c_void) {
    let signal = unsafe { &*(ctx as *const Signal) };
    signal.frame_ready.store(true, SeqCst);
    signal.wake();
}

unsafe extern "C" fn on_event(ctx: *mut c_void) {
    let signal = unsafe { &*(ctx as *const Signal) };
    signal.wake();
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

impl Mpv {
    /// A player that draws its frames into memory, see `render_frame`.
    pub fn new() -> Result<Self, String> {
        // Decoded by the graphics card where it can, then copied back.
        let handle = Self::start("auto-copy", &[])?;
        let mut params = [
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                data: MPV_RENDER_API_TYPE_SW.as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        let render = match Self::renderer(handle, &mut params) {
            Ok(render) => render,
            Err(error) => {
                unsafe { mpv_terminate_destroy(handle) };
                return Err(error);
            }
        };
        Ok(Self::finish(
            handle,
            render,
            #[cfg(all(gpu_video, not(windows)))]
            None,
        ))
    }

    /// A player that draws its frames into the window of that id, with
    /// the renderer it has for windows of its own. As with `new_on_gpu`
    /// the frames never leave the graphics card, and it also shows them
    /// by itself: there is nothing to draw or to render here.
    #[cfg(all(gpu_video, windows))]
    pub fn new_in_window(id: &str) -> Result<Self, String> {
        let handle = Self::start(
            "auto-safe",
            &[
                // The renderer that also draws where mpv is handed OpenGL,
                // so that a video looks the same on every system. The one
                // mpv would pick for a window shows the colours of video
                // with a wide range, as films in HDR have, paler than
                // they are.
                ("vo", "gpu"),
                ("wid", id),
                // The window is behind the app's, which has the keyboard
                // and the pointer.
                ("input-vo-keyboard", "no"),
                ("input-cursor", "no"),
                ("cursor-autohide", "no"),
            ],
        )?;
        Ok(Self::finish(handle, ptr::null_mut()))
    }

    /// A player that draws its frames with the graphics card, see `draw`.
    /// The frames never leave it: decoded there, and scaled, converted
    /// and shown there too.
    #[cfg(all(gpu_video, not(windows)))]
    pub fn new_on_gpu(window: &gpui::Window) -> Result<Self, String> {
        let gl = GlContext::new(window).ok_or("could not set up OpenGL")?;
        let handle = Self::start("auto-safe", &[])?;
        match Self::gl_renderer(handle, &gl) {
            Ok(render) => Ok(Self::finish(handle, render, Some(gl))),
            Err(error) => {
                unsafe { mpv_terminate_destroy(handle) };
                Err(error)
            }
        }
    }

    /// The renderer of a player that draws with the graphics card.
    #[cfg(all(gpu_video, not(windows)))]
    fn gl_renderer(
        handle: *mut mpv_handle,
        gl: &GlContext,
    ) -> Result<*mut mpv_render_context, String> {
        gl.make_current();
        let mut init = mpv_opengl_init_params {
            get_proc_address: Some(gpu_video::gl_function),
            get_proc_address_ctx: ptr::null_mut(),
        };
        let mut params = vec![
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                data: MPV_RENDER_API_TYPE_OPENGL.as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: &mut init as *mut mpv_opengl_init_params as *mut c_void,
            },
        ];
        // With it, a frame decoded by the graphics card stays there.
        #[cfg(target_os = "linux")]
        params.push(mpv_render_param {
            type_: mpv_render_param_type_MPV_RENDER_PARAM_WL_DISPLAY,
            data: gl.wl_display(),
        });
        params.push(mpv_render_param {
            type_: mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
            data: ptr::null_mut(),
        });
        Self::renderer(handle, &mut params)
    }

    /// Gives back what the renderer holds on the graphics card between
    /// two videos: the textures it works in, which for a large video are
    /// some hundred megabytes. It keeps them for as long as it exists,
    /// so it is replaced by a new one. Only for when nothing plays.
    #[cfg(all(gpu_video, not(windows)))]
    pub fn release_textures(&self) {
        let (Some(gl), Ok(mut render)) = (&self.gl, self.render.lock()) else {
            return;
        };
        gl.make_current();
        unsafe { mpv_render_context_free(*render) };
        // Without a renderer, should there be no new one, nothing is
        // drawn, and freeing it again does nothing.
        *render = Self::gl_renderer(self.handle, gl).unwrap_or(ptr::null_mut());
        if !render.is_null() {
            let context = &*self.signal as *const Signal as *mut c_void;
            unsafe {
                mpv_render_context_set_update_callback(*render, Some(on_render_update), context)
            };
        }
    }

    /// With a window of its own mpv gives up what it draws with when
    /// nothing plays, without being told.
    #[cfg(all(gpu_video, windows))]
    pub fn release_textures(&self) {}

    /// Creates the player itself, decoding as `hwdec` says. `more` are
    /// further options, which win over the ones here.
    fn start(hwdec: &str, more: &[(&str, &str)]) -> Result<*mut mpv_handle, String> {
        unsafe {
            let handle = mpv_create();
            if handle.is_null() {
                return Err("could not create mpv instance".into());
            }
            let usual = [
                ("vo", "libmpv"),
                ("hwdec", hwdec),
                ("idle", "yes"),
                ("terminal", "no"),
                ("ytdl", "no"),
                ("osc", "no"),
                // The scripts mpv brings for its own window. Nothing here
                // shows them, but each would run in a thread of its own.
                ("load-stats-overlay", "no"),
                ("load-console", "no"),
                ("load-select", "no"),
                ("load-positioning", "no"),
                ("load-commands", "no"),
                ("load-context-menu", "no"),
                ("load-auto-profiles", "no"),
                ("input-default-bindings", "no"),
                ("audio-display", "no"),
                ("keep-open", "no"),
                // Streams are read ahead into memory, as far as
                // `demuxer-max-bytes` allows. A file on disk is not: that
                // would only keep a second copy of it.
                ("cache", "auto"),
                // Pick up subtitle files saved next to a downloaded video,
                // including several per language (`Film.eng.2.srt`).
                ("sub-auto", "fuzzy"),
                // Give up on an unreachable stream quickly instead of
                // mpv's default of a minute.
                ("network-timeout", "15"),
                ("demuxer-max-bytes", "200MiB"),
                ("audio-client-name", "Ferrofin"),
            ];
            for &(name, value) in usual.iter().chain(more) {
                mpv_set_option_string(handle, cstring(name).as_ptr(), cstring(value).as_ptr());
            }
            let status = mpv_initialize(handle);
            if status < 0 {
                mpv_terminate_destroy(handle);
                return Err(format!("mpv failed to initialize ({status})"));
            }
            Ok(handle)
        }
    }

    /// Gives the player what it draws frames with.
    fn renderer(
        handle: *mut mpv_handle,
        params: &mut [mpv_render_param],
    ) -> Result<*mut mpv_render_context, String> {
        let mut render = ptr::null_mut();
        let status = unsafe { mpv_render_context_create(&mut render, handle, params.as_mut_ptr()) };
        if status < 0 {
            return Err(format!("mpv render context failed ({status})"));
        }
        Ok(render)
    }

    fn finish(
        handle: *mut mpv_handle,
        render: *mut mpv_render_context,
        #[cfg(all(gpu_video, not(windows)))] gl: Option<GlContext>,
    ) -> Self {
        let signal = Box::new(Signal::default());
        let context = &*signal as *const Signal as *mut c_void;
        unsafe {
            if !render.is_null() {
                mpv_render_context_set_update_callback(render, Some(on_render_update), context);
            }
            mpv_set_wakeup_callback(handle, Some(on_event), context);
        }
        Self {
            handle,
            render: Mutex::new(render),
            signal,
            #[cfg(all(gpu_video, not(windows)))]
            gl,
        }
    }

    /// What this player draws with, if it is one from `new_on_gpu`.
    #[cfg(all(gpu_video, not(windows)))]
    pub fn gl(&self) -> Option<&GlContext> {
        self.gl.as_ref()
    }

    /// Draws the current video frame into an OpenGL framebuffer of the
    /// given size, fitted into it. The player's OpenGL context must be
    /// the current one.
    #[cfg(all(gpu_video, not(windows)))]
    pub fn draw(&self, framebuffer: c_int, width: c_int, height: c_int) {
        let Ok(render) = self.render.lock() else {
            return;
        };
        if render.is_null() {
            return;
        }
        let mut target = mpv_opengl_fbo {
            fbo: framebuffer,
            w: width,
            h: height,
            internal_format: 0,
        };
        // OpenGL counts rows from the bottom.
        let mut flip: c_int = 1;
        // Drawn on the main thread, which must not wait for the moment
        // the frame is due. That is at most one refresh of the screen away.
        let mut wait: c_int = 0;
        let mut params = [
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_FBO,
                data: &mut target as *mut mpv_opengl_fbo as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_FLIP_Y,
                data: &mut flip as *mut c_int as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: &mut wait as *mut c_int as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        unsafe { mpv_render_context_render(*render, params.as_mut_ptr()) };
    }

    /// Resolves once mpv has a frame or an event to pick up, or `wake`
    /// was called, since this was last waited for. One task at a time
    /// can wait.
    pub async fn woken(&self) {
        poll_fn(|cx| {
            if let Ok(mut waker) = self.signal.waker.lock() {
                *waker = Some(cx.waker().clone());
            }
            if self.signal.woken.swap(false, SeqCst) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await
    }

    /// Makes `woken` resolve without mpv having anything new.
    pub fn wake(&self) {
        self.signal.wake();
    }

    /// Whether there is a frame to render that `take_frame` has not
    /// been told about yet.
    pub fn frame_waiting(&self) -> bool {
        self.signal.frame_ready.load(SeqCst)
    }

    /// The same, and marks that frame as taken care of. A player that
    /// draws into a window of its own does not say when it has a frame,
    /// and shows it without being asked: of that one, always true.
    pub fn take_frame(&self) -> bool {
        self.signal.frame_ready.swap(false, SeqCst) || self.shows_frames_itself()
    }

    /// Whether the current track has a frame to be seen. mpv asks to be
    /// drawn, or sets up its window, before it has one.
    pub fn has_picture(&self) -> bool {
        if self.shows_frames_itself() {
            // Known only once a frame has gone to the window.
            self.get_flag("video-frame-info/interlaced").is_some()
        } else {
            self.get_f64("video-out-params/w").is_some()
        }
    }

    fn shows_frames_itself(&self) -> bool {
        self.render.lock().is_ok_and(|render| render.is_null())
    }

    pub fn command(&self, args: &[&str]) {
        let owned: Vec<CString> = args.iter().map(|a| cstring(a)).collect();
        let mut pointers: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr()).collect();
        pointers.push(ptr::null());
        unsafe { mpv_command(self.handle, pointers.as_mut_ptr()) };
    }

    pub fn set(&self, name: &str, value: &str) {
        unsafe {
            mpv_set_property_string(self.handle, cstring(name).as_ptr(), cstring(value).as_ptr())
        };
    }

    pub fn get_f64(&self, name: &str) -> Option<f64> {
        let mut value = 0f64;
        let status = unsafe {
            mpv_get_property(
                self.handle,
                cstring(name).as_ptr(),
                mpv_format_MPV_FORMAT_DOUBLE,
                &mut value as *mut f64 as *mut c_void,
            )
        };
        (status >= 0).then_some(value)
    }

    pub fn get_flag(&self, name: &str) -> Option<bool> {
        let mut value: c_int = 0;
        let status = unsafe {
            mpv_get_property(
                self.handle,
                cstring(name).as_ptr(),
                mpv_format_MPV_FORMAT_FLAG,
                &mut value as *mut c_int as *mut c_void,
            )
        };
        (status >= 0).then_some(value != 0)
    }

    pub fn get_string(&self, name: &str) -> Option<String> {
        unsafe {
            let raw = mpv_get_property_string(self.handle, cstring(name).as_ptr());
            if raw.is_null() {
                return None;
            }
            let value = CStr::from_ptr(raw).to_string_lossy().into_owned();
            mpv_free(raw as *mut c_void);
            Some(value)
        }
    }

    pub fn poll_event(&self) -> Option<MpvEvent> {
        loop {
            let event = unsafe { &*mpv_wait_event(self.handle, 0.0) };
            match event.event_id {
                id if id == mpv_event_id_MPV_EVENT_NONE => return None,
                id if id == mpv_event_id_MPV_EVENT_FILE_LOADED => return Some(MpvEvent::Loaded),
                id if id == mpv_event_id_MPV_EVENT_END_FILE => {
                    let end = unsafe { &*(event.data as *const mpv_event_end_file) };
                    if end.reason == mpv_end_file_reason_MPV_END_FILE_REASON_EOF {
                        return Some(MpvEvent::Finished);
                    }
                    if end.reason == mpv_end_file_reason_MPV_END_FILE_REASON_ERROR {
                        return Some(MpvEvent::Failed);
                    }
                    // STOP and REDIRECT are caused by our own commands.
                }
                _ => {}
            }
        }
    }

    /// Renders the current video frame scaled into `max`, as BGRA. Blocks
    /// until the frame is due, so call it off the main thread.
    ///
    /// A video smaller than that keeps its size, as the GPU can enlarge it,
    /// unless subtitles are on: those are drawn on the frame, and would be
    /// enlarged with it and look blurred.
    ///
    /// With `exact`, the frame is rendered at `max` itself, whatever the
    /// shape of the video.
    pub fn render_frame(&self, max: (u32, u32), exact: bool) -> Option<(Vec<u8>, u32, u32)> {
        let render = self.render.lock().ok()?;
        if render.is_null() {
            return None;
        }
        let flags = unsafe { mpv_render_context_update(*render) };
        if flags & (mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME as u64) == 0 {
            return None;
        }
        let video_w = self.get_f64("dwidth")?;
        let video_h = self.get_f64("dheight")?;
        if video_w < 1.0 || video_h < 1.0 {
            return None;
        }
        let subtitles = self.get_string("sid").is_some_and(|id| id != "no");
        let largest = if subtitles { f64::INFINITY } else { 1.0 };
        let scale = (max.0 as f64 / video_w)
            .min(max.1 as f64 / video_h)
            .min(largest);
        let (width, height) = if exact {
            (max.0.max(16) & !1, max.1.max(16) & !1)
        } else {
            (
                ((video_w * scale) as u32).max(16) & !1,
                ((video_h * scale) as u32).max(16) & !1,
            )
        };

        let mut size = [width as c_int, height as c_int];
        let mut stride: usize = width as usize * 4;
        let mut buffer = vec![0u8; stride * height as usize];
        let mut params = [
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_SW_FORMAT,
                data: c"bgr0".as_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_SW_STRIDE,
                data: &mut stride as *mut usize as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_SW_POINTER,
                data: buffer.as_mut_ptr() as *mut c_void,
            },
            mpv_render_param {
                type_: mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        let status = unsafe { mpv_render_context_render(*render, params.as_mut_ptr()) };
        if status < 0 {
            return None;
        }
        // The padding byte of bgr0 is undefined; gpui reads it as alpha.
        for pixel in buffer.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Some((buffer, width, height))
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe {
            if let Ok(render) = self.render.lock() {
                // The OpenGL renderer cleans up in its context.
                #[cfg(all(gpu_video, not(windows)))]
                if let Some(gl) = &self.gl {
                    gl.make_current();
                }
                mpv_render_context_free(*render);
            }
            mpv_terminate_destroy(self.handle);
        }
    }
}

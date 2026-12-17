//! Minimal safe wrapper around an mpv core plus its software render context.

use libmpv2_sys::*;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

pub enum MpvEvent {
    Loaded,
    Finished,
    Failed,
}

pub struct Mpv {
    handle: *mut mpv_handle,
    render: Mutex<*mut mpv_render_context>,
    pub frame_ready: Box<AtomicBool>,
}

// The mpv client API is thread safe; the render context is guarded by a mutex.
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

unsafe extern "C" fn on_render_update(ctx: *mut c_void) {
    let flag = unsafe { &*(ctx as *const AtomicBool) };
    flag.store(true, SeqCst);
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

impl Mpv {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let handle = mpv_create();
            if handle.is_null() {
                return Err("could not create mpv instance".into());
            }
            for (name, value) in [
                ("vo", "libmpv"),
                ("hwdec", "auto-copy"),
                ("idle", "yes"),
                ("terminal", "no"),
                ("ytdl", "no"),
                ("osc", "no"),
                ("input-default-bindings", "no"),
                ("audio-display", "no"),
                ("keep-open", "no"),
                ("cache", "yes"),
                // Pick up subtitle files saved next to a downloaded video,
                // including several per language (`Film.eng.2.srt`).
                ("sub-auto", "fuzzy"),
                // Give up on an unreachable stream quickly instead of
                // mpv's default of a minute.
                ("network-timeout", "15"),
                ("demuxer-max-bytes", "200MiB"),
                ("audio-client-name", "Ferrofin"),
            ] {
                mpv_set_option_string(handle, cstring(name).as_ptr(), cstring(value).as_ptr());
            }
            let status = mpv_initialize(handle);
            if status < 0 {
                mpv_terminate_destroy(handle);
                return Err(format!("mpv failed to initialize ({status})"));
            }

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
            let mut render = ptr::null_mut();
            let status = mpv_render_context_create(&mut render, handle, params.as_mut_ptr());
            if status < 0 {
                mpv_terminate_destroy(handle);
                return Err(format!("mpv render context failed ({status})"));
            }
            let frame_ready = Box::new(AtomicBool::new(false));
            mpv_render_context_set_update_callback(
                render,
                Some(on_render_update),
                &*frame_ready as *const AtomicBool as *mut c_void,
            );
            Ok(Self {
                handle,
                render: Mutex::new(render),
                frame_ready,
            })
        }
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
                mpv_render_context_free(*render);
            }
            mpv_terminate_destroy(self.handle);
        }
    }
}

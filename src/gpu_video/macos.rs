//! On macOS mpv draws into the layer of a view of the system's, which gpui
//! shows beneath its own picture.
//!
//! Apple no longer develops OpenGL, but it is the only way mpv has of
//! drawing into something that is not a window of its own.

// Of OpenGL, as said.
#![allow(deprecated)]

use crate::mpv::Mpv;
use objc2::encode::{Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, DefinedClass, class, define_class, msg_send};
use objc2_core_video::CVTimeStamp;
use objc2_quartz_core::CAOpenGLLayer;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{self, NonNull};
use std::sync::{Arc, Weak};

/// The system's `CGLContextObj` and `CGLPixelFormatObj` point to these.
#[repr(C)]
pub struct CglContext {
    _private: [u8; 0],
}

#[repr(C)]
pub struct CglPixelFormat {
    _private: [u8; 0],
}

/// The system's `CGColorSpaceRef` points to this.
#[repr(C)]
struct CgColorSpace {
    _private: [u8; 0],
}

// The names the system knows them by, which are checked where a method
// takes them.
unsafe impl RefEncode for CglContext {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("_CGLContextObject", &[]));
}

unsafe impl RefEncode for CglPixelFormat {
    const ENCODING_REF: Encoding =
        Encoding::Pointer(&Encoding::Struct("_CGLPixelFormatObject", &[]));
}

unsafe impl RefEncode for CgColorSpace {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColorSpace", &[]));
}

const PFA_DOUBLE_BUFFER: c_int = 5;
const PFA_ACCELERATED: c_int = 73;
const PFA_ALLOW_OFFLINE_RENDERERS: c_int = 96;
const PFA_OPENGL_PROFILE: c_int = 99;
const PFA_AUTOMATIC_GRAPHICS_SWITCHING: c_int = 101;
const PROFILE_3_2_CORE: c_int = 0x3200;
const GL_VIEWPORT: u32 = 0x0BA2;
const GL_FRAMEBUFFER_BINDING: u32 = 0x8CA6;

#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {
    fn CGLChoosePixelFormat(
        attributes: *const c_int,
        format: *mut *mut CglPixelFormat,
        count: *mut c_int,
    ) -> c_int;
    fn CGLCreateContext(
        format: *mut CglPixelFormat,
        share: *mut CglContext,
        context: *mut *mut CglContext,
    ) -> c_int;
    fn CGLSetCurrentContext(context: *mut CglContext) -> c_int;
    fn CGLRetainContext(context: *mut CglContext) -> *mut CglContext;
    fn CGLReleaseContext(context: *mut CglContext);
    fn CGLRetainPixelFormat(format: *mut CglPixelFormat) -> *mut CglPixelFormat;
    fn CGLReleasePixelFormat(format: *mut CglPixelFormat);
    fn glGetIntegerv(name: u32, values: *mut c_int);
    fn glFlush();
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *mut CgColorSpace;
    fn CGColorSpaceRelease(space: *mut CgColorSpace);
}

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

/// Where mpv finds the OpenGL functions it asks for by name: among
/// everything this program has loaded, see `RTLD_DEFAULT`.
pub unsafe extern "C" fn gl_function(_: *mut c_void, name: *const c_char) -> *mut c_void {
    let everywhere = -2isize as *mut c_void;
    unsafe { dlsym(everywhere, name) }
}

/// An OpenGL context of its own, not tied to a window, and what kind of
/// picture it draws.
pub struct GlContext {
    format: *mut CglPixelFormat,
    context: *mut CglContext,
}

impl GlContext {
    /// The window is of no account here: the context is tied to none.
    pub fn new(_window: &gpui::Window) -> Option<Self> {
        let attributes = [
            PFA_OPENGL_PROFILE,
            PROFILE_3_2_CORE,
            PFA_ACCELERATED,
            PFA_DOUBLE_BUFFER,
            // On a Mac with two graphics cards, do not wake the large one.
            PFA_ALLOW_OFFLINE_RENDERERS,
            PFA_AUTOMATIC_GRAPHICS_SWITCHING,
            0,
        ];
        let mut format = ptr::null_mut();
        let mut count = 0;
        unsafe { CGLChoosePixelFormat(attributes.as_ptr(), &mut format, &mut count) };
        if format.is_null() {
            return None;
        }
        let mut context = ptr::null_mut();
        unsafe { CGLCreateContext(format, ptr::null_mut(), &mut context) };
        if context.is_null() {
            unsafe { CGLReleasePixelFormat(format) };
            return None;
        }
        Some(Self { format, context })
    }

    /// Makes OpenGL calls on this thread go to this context.
    pub fn make_current(&self) {
        unsafe { CGLSetCurrentContext(self.context) };
    }
}

impl Clone for GlContext {
    fn clone(&self) -> Self {
        unsafe {
            Self {
                format: CGLRetainPixelFormat(self.format),
                context: CGLRetainContext(self.context),
            }
        }
    }
}

impl Drop for GlContext {
    fn drop(&mut self) {
        unsafe {
            CGLReleaseContext(self.context);
            CGLReleasePixelFormat(self.format);
        }
    }
}

struct LayerState {
    gl: GlContext,
    /// Not kept alive from here: the view can outlast the player.
    mpv: Weak<Mpv>,
}

define_class!(
    // A layer the system has OpenGL draw into. It asks for a context to
    // do that with, which is the one mpv was set up in, and calls `draw`
    // whenever the layer was marked as out of date or changed its size.
    #[unsafe(super(CAOpenGLLayer))]
    #[name = "FerrofinVideoLayer"]
    #[ivars = LayerState]
    struct VideoLayer;

    impl VideoLayer {
        #[unsafe(method(copyCGLPixelFormatForDisplayMask:))]
        fn pixel_format(&self, _displays: u32) -> *mut CglPixelFormat {
            unsafe { CGLRetainPixelFormat(self.ivars().gl.format) }
        }

        #[unsafe(method(copyCGLContextForPixelFormat:))]
        fn context(&self, _format: *mut CglPixelFormat) -> *mut CglContext {
            unsafe { CGLRetainContext(self.ivars().gl.context) }
        }

        #[unsafe(method(drawInCGLContext:pixelFormat:forLayerTime:displayTime:))]
        fn draw(
            &self,
            _context: *mut CglContext,
            _format: *mut CglPixelFormat,
            _time: f64,
            _display_time: *const CVTimeStamp,
        ) {
            // The system has made the context current and bound what the
            // layer shows.
            let mut framebuffer = 0;
            let mut viewport = [0; 4];
            unsafe {
                glGetIntegerv(GL_FRAMEBUFFER_BINDING, &mut framebuffer);
                glGetIntegerv(GL_VIEWPORT, viewport.as_mut_ptr());
            }
            if let Some(mpv) = self.ivars().mpv.upgrade() {
                mpv.draw(framebuffer, viewport[2], viewport[3]);
            }
            unsafe { glFlush() };
        }
    }
);

impl VideoLayer {
    fn new(state: LayerState) -> Retained<Self> {
        let this = Self::alloc().set_ivars(state);
        unsafe { msg_send![super(this), init] }
    }
}

/// The view that shows the video, for gpui to put into the window. Made
/// and used on the main thread only.
pub struct VideoView {
    view: Retained<AnyObject>,
    layer: Retained<VideoLayer>,
}

impl VideoView {
    /// `None` for a player that does not draw with the graphics card.
    pub fn new(mpv: &Arc<Mpv>, _window: &gpui::Window) -> Option<Self> {
        let layer = VideoLayer::new(LayerState {
            gl: mpv.gl()?.clone(),
            mpv: Arc::downgrade(mpv),
        });
        let view: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
        unsafe {
            let _: () = msg_send![&*layer, setOpaque: true];
            // mpv draws for an ordinary screen. Without being told so,
            // the system shows those colours as they are, which on a
            // screen with a wider range makes them too strong.
            let srgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            let _: () = msg_send![&*layer, setColorspace: srgb];
            CGColorSpaceRelease(srgb);
            // Resizing the window shows the frame at the new size at
            // once, also while paused.
            let _: () = msg_send![&*layer, setNeedsDisplayOnBoundsChange: true];
            // In this order, the view takes the layer as it is, instead
            // of making one of its own.
            let _: () = msg_send![&*view, setLayer: &*layer];
            let _: () = msg_send![&*view, setWantsLayer: true];
        }
        Some(Self { view, layer })
    }

    /// Whether the video lies beneath all of the window, which then has
    /// to be see-through where it shows. Here gpui places the view.
    pub fn beneath_window(&self) -> bool {
        false
    }

    /// The view takes its size from gpui.
    pub fn fit(&self, _size: gpui::Size<gpui::Pixels>, _scale: f32) {}

    /// The view is on screen only while gpui draws it.
    pub fn hide(&self) {}

    /// Nothing here has to go before the app ends.
    pub fn close(&self) {}

    /// The `NSView`.
    pub fn as_ptr(&self) -> NonNull<c_void> {
        NonNull::from(&*self.view).cast()
    }

    /// Has the layer draw the player's current frame.
    pub fn redraw(&self) {
        unsafe {
            // As sharp as the screen the window is on.
            let window: Option<Retained<AnyObject>> = msg_send![&*self.view, window];
            if let Some(window) = window {
                let scale: f64 = msg_send![&*window, backingScaleFactor];
                let current: f64 = msg_send![&*self.layer, contentsScale];
                if scale != current {
                    let _: () = msg_send![&*self.layer, setContentsScale: scale];
                }
            }
            let _: () = msg_send![&*self.layer, setNeedsDisplay];
        }
    }
}

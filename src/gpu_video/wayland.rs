//! On Linux under Wayland mpv draws into a surface of its own, which lies
//! beneath the window's. gpui leaves the window see-through where the
//! video is, and draws the controls over it as it does everything else.
//!
//! Under X11 nothing can lie beneath a window's own picture, so there the
//! video is drawn in memory as before.

use crate::mpv::Mpv;
use gpui::{Pixels, Size, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::ptr;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_subcompositor::WlSubcompositor;
use wayland_client::protocol::wl_subsurface::WlSubsurface;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

const EGL_PLATFORM_WAYLAND: u32 = 0x31D8;
const EGL_OPENGL_API: u32 = 0x30A2;
const EGL_SURFACE_TYPE: c_int = 0x3033;
const EGL_WINDOW_BIT: c_int = 0x0004;
const EGL_RENDERABLE_TYPE: c_int = 0x3040;
const EGL_OPENGL_BIT: c_int = 0x0008;
const EGL_RED_SIZE: c_int = 0x3024;
const EGL_GREEN_SIZE: c_int = 0x3023;
const EGL_BLUE_SIZE: c_int = 0x3022;
const EGL_ALPHA_SIZE: c_int = 0x3021;
const EGL_NONE: c_int = 0x3038;
const EGL_CONTEXT_MAJOR_VERSION: c_int = 0x3098;
const EGL_CONTEXT_MINOR_VERSION: c_int = 0x30FB;
const EGL_CONTEXT_OPENGL_PROFILE_MASK: c_int = 0x30FD;
const EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT: c_int = 0x0001;

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetPlatformDisplay(
        platform: u32,
        native: *mut c_void,
        attributes: *const isize,
    ) -> *mut c_void;
    fn eglInitialize(display: *mut c_void, major: *mut c_int, minor: *mut c_int) -> u32;
    fn eglBindAPI(api: u32) -> u32;
    fn eglChooseConfig(
        display: *mut c_void,
        attributes: *const c_int,
        configs: *mut *mut c_void,
        size: c_int,
        count: *mut c_int,
    ) -> u32;
    fn eglCreateContext(
        display: *mut c_void,
        config: *mut c_void,
        share: *mut c_void,
        attributes: *const c_int,
    ) -> *mut c_void;
    fn eglDestroyContext(display: *mut c_void, context: *mut c_void) -> u32;
    fn eglCreateWindowSurface(
        display: *mut c_void,
        config: *mut c_void,
        window: *mut c_void,
        attributes: *const c_int,
    ) -> *mut c_void;
    fn eglDestroySurface(display: *mut c_void, surface: *mut c_void) -> u32;
    fn eglMakeCurrent(
        display: *mut c_void,
        draw: *mut c_void,
        read: *mut c_void,
        context: *mut c_void,
    ) -> u32;
    fn eglSwapInterval(display: *mut c_void, interval: c_int) -> u32;
    fn eglSwapBuffers(display: *mut c_void, surface: *mut c_void) -> u32;
    fn eglGetProcAddress(name: *const c_char) -> *mut c_void;
}

#[link(name = "wayland-egl")]
unsafe extern "C" {
    fn wl_egl_window_create(surface: *mut c_void, width: c_int, height: c_int) -> *mut c_void;
    fn wl_egl_window_resize(window: *mut c_void, width: c_int, height: c_int, dx: c_int, dy: c_int);
    fn wl_egl_window_destroy(window: *mut c_void);
}

/// Where mpv finds the OpenGL functions it asks for by name.
pub unsafe extern "C" fn gl_function(_: *mut c_void, name: *const c_char) -> *mut c_void {
    unsafe { eglGetProcAddress(name) }
}

struct Egl {
    /// The connection to Wayland that the window uses, as EGL knows it
    /// and as Wayland itself does.
    display: *mut c_void,
    wl_display: *mut c_void,
    config: *mut c_void,
    context: *mut c_void,
    /// What is drawn into while a video shows, see `VideoView`.
    surface: Cell<*mut c_void>,
    /// The context is no more, see `VideoView::close`.
    closed: Cell<bool>,
}

impl Egl {
    fn close(&self) {
        if self.closed.replace(true) {
            return;
        }
        unsafe {
            let none = ptr::null_mut();
            eglMakeCurrent(self.display, none, none, none);
            eglDestroyContext(self.display, self.context);
        }
    }
}

impl Drop for Egl {
    fn drop(&mut self) {
        self.close();
    }
}

/// An OpenGL context on the window's connection to Wayland. All of it is
/// used on the main thread only.
#[derive(Clone)]
pub struct GlContext(Rc<Egl>);

impl GlContext {
    /// `None` if the window is not one of Wayland's, or there is no
    /// OpenGL to be had there.
    pub fn new(window: &Window) -> Option<Self> {
        let RawDisplayHandle::Wayland(handle) =
            HasDisplayHandle::display_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        let wl_display = handle.display.as_ptr();
        unsafe {
            let display = eglGetPlatformDisplay(EGL_PLATFORM_WAYLAND, wl_display, ptr::null());
            if display.is_null()
                || eglInitialize(display, ptr::null_mut(), ptr::null_mut()) == 0
                || eglBindAPI(EGL_OPENGL_API) == 0
            {
                return None;
            }
            // No transparency: the video is the lowest thing in the window.
            #[rustfmt::skip]
            let wanted = [
                EGL_SURFACE_TYPE, EGL_WINDOW_BIT,
                EGL_RENDERABLE_TYPE, EGL_OPENGL_BIT,
                EGL_RED_SIZE, 8,
                EGL_GREEN_SIZE, 8,
                EGL_BLUE_SIZE, 8,
                EGL_ALPHA_SIZE, 0,
                EGL_NONE,
            ];
            let mut config = ptr::null_mut();
            let mut count = 0;
            eglChooseConfig(display, wanted.as_ptr(), &mut config, 1, &mut count);
            if count < 1 {
                return None;
            }
            #[rustfmt::skip]
            let version = [
                EGL_CONTEXT_MAJOR_VERSION, 3,
                EGL_CONTEXT_MINOR_VERSION, 3,
                EGL_CONTEXT_OPENGL_PROFILE_MASK, EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
                EGL_NONE,
            ];
            let context = eglCreateContext(display, config, ptr::null_mut(), version.as_ptr());
            if context.is_null() {
                return None;
            }
            let this = Self(Rc::new(Egl {
                display,
                wl_display,
                config,
                context,
                surface: Cell::new(ptr::null_mut()),
                closed: Cell::new(false),
            }));
            // mpv sets itself up before there is anything to draw into.
            let none = ptr::null_mut();
            (eglMakeCurrent(display, none, none, context) != 0).then_some(this)
        }
    }

    /// Makes OpenGL calls on this thread go to this context.
    pub fn make_current(&self) {
        if self.0.closed.get() {
            return;
        }
        let surface = self.0.surface.get();
        unsafe { eglMakeCurrent(self.0.display, surface, surface, self.0.context) };
    }

    /// The `wl_display`, which mpv wants to know of for decoding on the
    /// graphics card.
    pub fn wl_display(&self) -> *mut c_void {
        self.0.wl_display
    }
}

/// Receives what Wayland has to say about the surface. None of it matters.
struct Events;

impl Dispatch<WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Events: WlCompositor);
delegate_noop!(Events: WlSubcompositor);
delegate_noop!(Events: WlRegion);
delegate_noop!(Events: ZwpIdleInhibitManagerV1);
delegate_noop!(Events: ZwpIdleInhibitorV1);
delegate_noop!(Events: WpViewporter);
delegate_noop!(Events: WpViewport);
delegate_noop!(Events: WlSubsurface);
delegate_noop!(Events: ignore WlSurface);

/// What OpenGL draws into: made when a video starts to show, and given
/// back with its memory when it ends.
#[derive(Clone, Copy)]
struct Target {
    window: *mut c_void,
    surface: *mut c_void,
}

/// What there is of the video on Wayland's side.
struct Surface {
    connection: Connection,
    queue: EventQueue<Events>,
    surface: WlSurface,
    subsurface: WlSubsurface,
    viewport: WpViewport,
    /// The app's window, and what keeps the display on while it shows:
    /// not every desktop offers that. `awake` is there while it is held.
    window: WlSurface,
    idle: Option<ZwpIdleInhibitManagerV1>,
    awake: RefCell<Option<ZwpIdleInhibitorV1>>,
}

/// The surface beneath the window that shows the video. Made and used on
/// the main thread only.
pub struct VideoView {
    gl: GlContext,
    /// Not kept alive from here.
    mpv: Weak<Mpv>,
    /// `None` once closed, see `close`.
    wayland: RefCell<Option<Surface>>,
    target: Cell<Option<Target>>,
    /// Its size as the window counts, and in pixels of the screen.
    size: Cell<(i32, i32)>,
    pixels: Cell<(i32, i32)>,
}

impl VideoView {
    /// `None` for a player that does not draw with the graphics card, or
    /// if Wayland here lacks something this needs.
    pub fn new(mpv: &Arc<Mpv>, window: &Window) -> Option<Self> {
        let gl = mpv.gl()?.clone();
        let RawWindowHandle::Wayland(handle) =
            HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        // gpui's own connection, with a queue of our own for what is
        // made here: gpui never hears of these objects.
        let backend = unsafe { Backend::from_foreign_display(gl.wl_display().cast()) };
        let connection = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<Events>(&connection).ok()?;
        let queue_handle = queue.handle();
        let compositor: WlCompositor = globals.bind(&queue_handle, 1..=4, ()).ok()?;
        let subcompositor: WlSubcompositor = globals.bind(&queue_handle, 1..=1, ()).ok()?;
        let viewporter: WpViewporter = globals.bind(&queue_handle, 1..=1, ()).ok()?;
        let idle: Option<ZwpIdleInhibitManagerV1> = globals.bind(&queue_handle, 1..=1, ()).ok();
        let parent =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), handle.surface.as_ptr().cast()) }
                .ok()?;
        let parent = WlSurface::from_id(&connection, parent).ok()?;

        let surface = compositor.create_surface(&queue_handle, ());
        let subsurface = subcompositor.get_subsurface(&surface, &parent, &queue_handle, ());
        subsurface.place_below(&parent);
        subsurface.set_position(0, 0);
        // Shows each frame when it is drawn, not when the window next is.
        subsurface.set_desync();
        // Nowhere does it take the pointer, which so stays with gpui.
        let nowhere = compositor.create_region(&queue_handle, ());
        surface.set_input_region(Some(&nowhere));
        nowhere.destroy();
        // Drawn in the screen's pixels, shown at the window's size.
        let viewport = viewporter.get_viewport(&surface, &queue_handle, ());
        let _ = connection.flush();

        let this = Self {
            gl,
            mpv: Arc::downgrade(mpv),
            wayland: RefCell::new(Some(Surface {
                connection,
                queue,
                surface,
                subsurface,
                viewport,
                window: parent,
                idle,
                awake: RefCell::new(None),
            })),
            target: Cell::new(None),
            size: Cell::new((0, 0)),
            pixels: Cell::new((0, 0)),
        };
        this.fit(window.viewport_size(), window.scale_factor());
        Some(this)
    }

    /// Whether the video lies beneath all of the window, which then has
    /// to be see-through where it shows.
    pub fn beneath_window(&self) -> bool {
        true
    }

    /// Makes it as large as the window, whose size is `size` at `scale`
    /// pixels of the screen for each of its own.
    pub fn fit(&self, size: Size<Pixels>, scale: f32) {
        let size = (
            (f32::from(size.width).round() as i32).max(1),
            (f32::from(size.height).round() as i32).max(1),
        );
        let pixels = (
            ((size.0 as f32 * scale).round() as i32).max(1),
            ((size.1 as f32 * scale).round() as i32).max(1),
        );
        if size == self.size.get() && pixels == self.pixels.get() {
            return;
        }
        match &*self.wayland.borrow() {
            Some(wayland) => wayland.viewport.set_destination(size.0, size.1),
            None => return,
        }
        self.size.set(size);
        self.pixels.set(pixels);
        if let Some(target) = self.target.get() {
            unsafe { wl_egl_window_resize(target.window, pixels.0, pixels.1, 0, 0) };
            // At once, as while paused no new frame would bring it about.
            self.redraw();
        }
    }

    /// Draws the player's current frame and shows it.
    pub fn redraw(&self) {
        let mut wayland = self.wayland.borrow_mut();
        let (Some(wayland), Some(mpv)) = (wayland.as_mut(), self.mpv.upgrade()) else {
            return;
        };
        let (width, height) = self.pixels.get();
        let Some(target) = self
            .target
            .get()
            .or_else(|| self.make_target(&wayland.surface))
        else {
            return;
        };
        self.gl.make_current();
        mpv.draw(0, width, height);
        unsafe { eglSwapBuffers(self.gl.0.display, target.surface) };
        // Nothing reads what Wayland says of the surface, but it must
        // not pile up.
        let _ = wayland.queue.dispatch_pending(&mut Events);
    }

    fn make_target(&self, surface: &WlSurface) -> Option<Target> {
        let (width, height) = self.pixels.get();
        let egl = &self.gl.0;
        unsafe {
            let window = wl_egl_window_create(surface.id().as_ptr().cast(), width, height);
            if window.is_null() {
                return None;
            }
            let surface = eglCreateWindowSurface(egl.display, egl.config, window, ptr::null());
            if surface.is_null() {
                wl_egl_window_destroy(window);
                return None;
            }
            egl.surface.set(surface);
            self.gl.make_current();
            // Never wait for the screen: this is the main thread, and a
            // hidden window is not asked for frames at all.
            eglSwapInterval(egl.display, 0);
            let target = Target { window, surface };
            self.target.set(Some(target));
            Some(target)
        }
    }

    /// Has the display stay on while the window shows, or lets it go dark
    /// again. Asking for what already holds does nothing.
    pub fn keep_awake(&self, awake: bool) {
        let wayland = self.wayland.borrow();
        let Some(wayland) = wayland.as_ref() else {
            return;
        };
        let mut held = wayland.awake.borrow_mut();
        match (awake, held.take(), &wayland.idle) {
            (true, Some(holding), _) => *held = Some(holding),
            (true, None, Some(idle)) => {
                let handle = wayland.queue.handle();
                *held = Some(idle.create_inhibitor(&wayland.window, &handle, ()));
            }
            (false, Some(holding), _) => holding.destroy(),
            _ => return,
        }
        let _ = wayland.connection.flush();
    }

    /// Takes the video off the screen and gives back the memory of what
    /// was shown. Drawing again brings it back.
    pub fn hide(&self) {
        let wayland = self.wayland.borrow();
        let (Some(wayland), Some(target)) = (wayland.as_ref(), self.target.take()) else {
            return;
        };
        let egl = &self.gl.0;
        egl.surface.set(ptr::null_mut());
        self.gl.make_current();
        unsafe {
            eglDestroySurface(egl.display, target.surface);
            wl_egl_window_destroy(target.window);
        }
        wayland.surface.attach(None, 0, 0);
        wayland.surface.commit();
        let _ = wayland.connection.flush();
    }

    /// Lets go of everything, for good. To be called before the app
    /// ends: this itself is dropped only after gpui has closed the
    /// connection to Wayland, and nothing that belongs to it may be
    /// touched then, nor let go of.
    pub fn close(&self) {
        self.hide();
        if let Some(wayland) = self.wayland.borrow_mut().take() {
            if let Some(holding) = wayland.awake.borrow_mut().take() {
                holding.destroy();
            }
            wayland.viewport.destroy();
            wayland.subsurface.destroy();
            wayland.surface.destroy();
            let _ = wayland.connection.flush();
        }
        self.gl.0.close();
    }
}

impl Drop for VideoView {
    fn drop(&mut self) {
        self.close();
    }
}

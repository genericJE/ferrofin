//! On Windows mpv draws into a window of its own, with its own renderer
//! and no OpenGL. That window has no frame and lies directly behind the
//! app's, over the same part of the screen. gpui leaves its window
//! see-through where the video is, and draws the controls over it as it
//! does everything else.
//!
//! Nothing can lie beneath gpui's picture inside its own window: what it
//! draws there is beneath any window put into it.

use gpui::{Pixels, Size, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};

/// The system's `HWND`.
type Handle = isize;

#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

type WindowProcedure = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;

#[repr(C)]
struct WindowClass {
    style: u32,
    procedure: WindowProcedure,
    class_extra: i32,
    window_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
}

const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const GWLP_WNDPROC: i32 = -4;
const WM_WINDOWPOSCHANGED: u32 = 0x0047;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SW_HIDE: i32 = 0;
const BLACK_BRUSH: i32 = 4;
const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
/// How long the video window stays after it was last wanted, in
/// milliseconds: long enough for gpui to have drawn its window opaque.
const LINGER: u32 = 250;

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(class: *const WindowClass) -> u16;
    fn DefWindowProcW(window: Handle, message: u32, w: usize, l: isize) -> isize;
    fn CallWindowProcW(procedure: isize, window: Handle, message: u32, w: usize, l: isize)
    -> isize;
    fn CreateWindowExW(
        extended_style: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: isize,
        instance: isize,
        parameter: *mut c_void,
    ) -> Handle;
    fn DestroyWindow(window: Handle) -> i32;
    fn GetWindowLongPtrW(window: Handle, index: i32) -> isize;
    fn SetWindowLongPtrW(window: Handle, index: i32, value: isize) -> isize;
    fn SetWindowPos(
        window: Handle,
        after: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    fn GetClientRect(window: Handle, rect: *mut Rect) -> i32;
    fn ClientToScreen(window: Handle, point: *mut Point) -> i32;
    fn IsIconic(window: Handle) -> i32;
    fn IsWindowVisible(window: Handle) -> i32;
    fn ShowWindow(window: Handle, command: i32) -> i32;
    fn UpdateWindow(window: Handle) -> i32;
    fn SetTimer(
        window: Handle,
        id: usize,
        milliseconds: u32,
        callback: Option<unsafe extern "system" fn(Handle, u32, usize, u32)>,
    ) -> usize;
    fn KillTimer(window: Handle, id: usize) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetStockObject(object: i32) -> isize;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        window: Handle,
        attribute: u32,
        value: *const c_void,
        size: u32,
    ) -> i32;
}

// There is one app window and so one video window. The system calls back
// without anything to tell them by, so they are kept here.

/// The app window, or 0 while there is no video window.
static APP: AtomicIsize = AtomicIsize::new(0);
/// The video window, or 0 while there is none.
static VIDEO: AtomicIsize = AtomicIsize::new(0);
/// What the app window did with its messages before `follow` took them.
static ORIGINAL: AtomicIsize = AtomicIsize::new(0);
/// A video is playing, so its window belongs on screen.
static WANTED: AtomicBool = AtomicBool::new(false);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Puts the video window where the app window's content is and directly
/// behind it, or takes it off screen if it has no business there.
fn place(app: Handle) {
    let video = VIDEO.load(SeqCst);
    if video == 0 {
        return;
    }
    unsafe {
        // A window that is minimized is drawn nowhere, but the video
        // would stay where it was.
        if !WANTED.load(SeqCst) || IsWindowVisible(app) == 0 || IsIconic(app) != 0 {
            if IsWindowVisible(video) != 0 {
                ShowWindow(video, SW_HIDE);
            }
            return;
        }
        let hidden = IsWindowVisible(video) == 0;
        let mut content = Rect::default();
        let mut origin = Point::default();
        GetClientRect(app, &mut content);
        ClientToScreen(app, &mut origin);
        SetWindowPos(
            video,
            app,
            origin.x,
            origin.y,
            content.right,
            content.bottom,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        if hidden {
            // Black at once. Left to its turn, that can come after gpui
            // has made its window see-through.
            UpdateWindow(video);
        }
    }
}

/// Stands in for the app window's own handling of messages, to hear at
/// once when it was moved, resized, hidden or put above other windows.
/// Following it from gpui instead would come a frame late, with the
/// desktop showing through in between.
unsafe extern "system" fn follow(window: Handle, message: u32, w: usize, l: isize) -> isize {
    if message == WM_WINDOWPOSCHANGED {
        place(window);
    }
    unsafe { CallWindowProcW(ORIGINAL.load(SeqCst), window, message, w, l) }
}

/// The system animates a window that is minimized, maximized or restored
/// as it looks itself, which without the video beneath it is a hole
/// showing the desktop. So while there is a video it does not animate.
fn animate(app: Handle, on: bool) {
    let off = u32::from(!on);
    unsafe {
        DwmSetWindowAttribute(
            app,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &off as *const u32 as *const c_void,
            size_of::<u32>() as u32,
        );
    }
}

/// Runs a moment after the video was last wanted, see `VideoView::hide`.
unsafe extern "system" fn linger_over(video: Handle, _message: u32, timer: usize, _time: u32) {
    unsafe { KillTimer(video, timer) };
    let app = APP.load(SeqCst);
    if app != 0 && !WANTED.load(SeqCst) {
        place(app);
        animate(app, true);
    }
}

/// The window behind the app's that shows the video. Made and used on the
/// main thread only.
pub struct VideoView {
    app: Handle,
    video: Handle,
}

impl VideoView {
    /// Unlike elsewhere this comes before the player, which is told on
    /// creation where to draw. `None` if there already is one.
    pub fn new(window: &Window) -> Option<Self> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return None;
        };
        let app = handle.hwnd.get();
        if VIDEO.load(SeqCst) != 0 {
            return None;
        }
        let class_name = wide("FerrofinVideo");
        let class = WindowClass {
            style: 0,
            procedure: DefWindowProcW,
            class_extra: 0,
            window_extra: 0,
            instance: 0,
            icon: 0,
            cursor: 0,
            // Black where the video is not: around it, and before and
            // after it.
            background: unsafe { GetStockObject(BLACK_BRUSH) },
            menu_name: ptr::null(),
            class_name: class_name.as_ptr(),
        };
        // Fails if the class is there already, which is as good.
        unsafe { RegisterClassW(&class) };
        // Not in the taskbar or the list of windows to switch to, and
        // never the one that has the keyboard.
        let video = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                16,
                16,
                0,
                0,
                0,
                ptr::null_mut(),
            )
        };
        if video == 0 {
            return None;
        }
        WANTED.store(false, SeqCst);
        APP.store(app, SeqCst);
        VIDEO.store(video, SeqCst);
        unsafe {
            ORIGINAL.store(GetWindowLongPtrW(app, GWLP_WNDPROC), SeqCst);
            SetWindowLongPtrW(
                app,
                GWLP_WNDPROC,
                follow as WindowProcedure as usize as isize,
            );
        }
        Some(Self { app, video })
    }

    /// The window for mpv to draw into, as its `wid` option wants it.
    pub fn id(&self) -> String {
        self.video.to_string()
    }

    /// Whether the video lies beneath all of the window, which then has
    /// to be see-through where it shows.
    pub fn beneath_window(&self) -> bool {
        true
    }

    /// The video window follows the app's by itself, see `follow`.
    pub fn fit(&self, _size: Size<Pixels>, _scale: f32) {}

    /// mpv shows its frames itself. This only sees to it that its window
    /// is on screen.
    pub fn redraw(&self) {
        if !WANTED.swap(true, SeqCst) {
            animate(self.app, false);
            place(self.app);
        }
    }

    /// Takes the video window off screen. Not at once: gpui may not have
    /// drawn its window opaque yet, and until then the desktop would show
    /// through where the video was.
    pub fn hide(&self) {
        if WANTED.swap(false, SeqCst) {
            unsafe { SetTimer(self.video, 1, LINGER, Some(linger_over)) };
        }
    }
}

impl VideoView {
    /// Before the app ends: takes both windows off screen, the app's
    /// first. That may be see-through for a video, and without the video
    /// there would be only the desktop to see in it.
    pub fn close(&self) {
        if WANTED.swap(false, SeqCst) {
            unsafe { ShowWindow(self.app, SW_HIDE) };
            place(self.app);
        }
    }
}

impl Drop for VideoView {
    fn drop(&mut self) {
        self.close();
        VIDEO.store(0, SeqCst);
        APP.store(0, SeqCst);
        unsafe {
            // Only if nothing else took the messages in the meantime, as
            // that would be cut out too.
            let current = GetWindowLongPtrW(self.app, GWLP_WNDPROC);
            if current == follow as WindowProcedure as usize as isize {
                SetWindowLongPtrW(self.app, GWLP_WNDPROC, ORIGINAL.load(SeqCst));
            }
            DestroyWindow(self.video);
        }
        animate(self.app, true);
    }
}

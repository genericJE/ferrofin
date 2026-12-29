//! Keeping the display from going dark while a video plays, which nobody
//! touches the mouse during. Each system has its own way of being told.
//! Under Linux it is the window that asks, where Wayland lets it: see
//! `keep_awake` in `gpu_video`. Under X11 nothing is done yet.

/// The display stays on for as long as this is held.
pub struct Awake {
    #[cfg(target_os = "macos")]
    assertion: u32,
}

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::{c_char, c_void};

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        pub fn CFStringCreateWithCString(
            allocator: *const c_void,
            text: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        pub fn CFRelease(object: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        pub fn IOPMAssertionCreateWithName(
            kind: *const c_void,
            level: u32,
            reason: *const c_void,
            assertion: *mut u32,
        ) -> i32;
        pub fn IOPMAssertionRelease(assertion: u32) -> i32;
    }

    pub const UTF8: u32 = 0x0800_0100;
    pub const ON: u32 = 255;
}

#[cfg(windows)]
mod system {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn SetThreadExecutionState(flags: u32) -> u32;
    }

    /// Until told otherwise; that the display is needed; and the computer.
    pub const CONTINUOUS: u32 = 0x8000_0000;
    pub const DISPLAY: u32 = 0x0000_0002;
    pub const SYSTEM: u32 = 0x0000_0001;
}

impl Awake {
    /// `None` if the system would not have it, or has no way that is known
    /// here. Under Windows it has to be let go of on the thread that took it.
    pub fn hold() -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            let text = |text: &std::ffi::CStr| unsafe {
                system::CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), system::UTF8)
            };
            let (kind, reason) = (
                text(c"PreventUserIdleDisplaySleep"),
                text(c"Playing a video"),
            );
            let mut assertion = 0;
            let held = !kind.is_null()
                && !reason.is_null()
                && unsafe {
                    system::IOPMAssertionCreateWithName(kind, system::ON, reason, &mut assertion)
                        == 0
                };
            for made in [kind, reason] {
                if !made.is_null() {
                    unsafe { system::CFRelease(made) };
                }
            }
            held.then_some(Self { assertion })
        }
        #[cfg(windows)]
        {
            let flags = system::CONTINUOUS | system::DISPLAY | system::SYSTEM;
            (unsafe { system::SetThreadExecutionState(flags) } != 0).then_some(Self {})
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            None
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            system::IOPMAssertionRelease(self.assertion);
        }
        #[cfg(windows)]
        unsafe {
            system::SetThreadExecutionState(system::CONTINUOUS);
        }
    }
}

// Only macOS gives something back that a test can look at.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn the_system_takes_and_gives_back() {
        let first = Awake::hold().expect("the system refused");
        let second = Awake::hold().expect("the system refused");
        assert_ne!(first.assertion, second.assertion);
    }
}

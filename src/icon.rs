//! The app's own icon, where the running program has to bring it along:
//! in the macOS Dock when started outside an app bundle, and on X11.

use image::RgbaImage;
use std::sync::Arc;

const PNG: &[u8] = include_bytes!("../assets/app-icon/ferrofin.png");

/// The icon for the window. Only X11 takes it from here.
pub fn window_icon() -> Option<Arc<RgbaImage>> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let icon = image::load_from_memory(PNG).ok()?;
    Some(Arc::new(icon.into_rgba8()))
}

/// Shows the icon in the Dock. An app bundle has its own, which macOS
/// draws better than a picture set here.
#[cfg(target_os = "macos")]
pub fn show_in_dock() {
    use objc2::{AllocAnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let bundled = std::env::current_exe()
        .is_ok_and(|path| path.to_string_lossy().contains(".app/Contents/MacOS/"));
    let Some(main_thread) = MainThreadMarker::new().filter(|_| !bundled) else {
        return;
    };
    let data = NSData::with_bytes(PNG);
    if let Some(icon) = NSImage::initWithData(NSImage::alloc(), &data) {
        // SAFETY: called on the main thread with a valid image.
        unsafe {
            NSApplication::sharedApplication(main_thread).setApplicationIconImage(Some(&icon))
        };
    }
}

#[cfg(not(target_os = "macos"))]
pub fn show_in_dock() {}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_is_a_readable_square() {
        let icon = image::load_from_memory(super::PNG).unwrap();
        assert_eq!((icon.width(), icon.height()), (512, 512));
        // The corners are see-through.
        assert_eq!(icon.into_rgba8().get_pixel(0, 0).0[3], 0);
    }
}

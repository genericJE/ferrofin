//! Video drawn by the graphics card: mpv renders with OpenGL into something
//! of the system's that is shown beneath gpui's own picture. A frame is then
//! decoded, scaled, converted and shown without ever being copied into
//! memory, which is what costs the time otherwise.
//!
//! What that something is differs by system. Each has a file here, with a
//! `GlContext` for mpv to draw with and a `VideoView` that shows the result.
//! Windows has only the latter: there mpv draws with what it has for
//! windows of its own.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{GlContext, VideoView, gl_function};

#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
pub use wayland::{GlContext, VideoView, gl_function};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::VideoView;

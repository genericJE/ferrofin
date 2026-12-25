//! Video drawn by the graphics card: mpv renders with OpenGL into something
//! of the system's that is shown beneath gpui's own picture. A frame is then
//! decoded, scaled, converted and shown without ever being copied into
//! memory, which is what costs the time otherwise.
//!
//! What that something is differs by system. Each has a file here, with a
//! `GlContext` for mpv to draw with and a `VideoView` that shows the result.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{GlContext, VideoView, gl_function};

#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
pub use wayland::{GlContext, VideoView, gl_function};

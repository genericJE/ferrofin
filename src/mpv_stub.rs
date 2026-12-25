//! Stand-in used when the app is built without the `mpv` feature: browsing
//! and downloads work, playback reports an error.

#[allow(dead_code)]
pub enum MpvEvent {
    Loaded,
    Finished,
    Failed,
}

pub struct Mpv;

impl Mpv {
    pub fn new() -> Result<Self, String> {
        Err("This build has no playback support (built without the mpv feature).".into())
    }
    pub async fn woken(&self) {
        std::future::pending().await
    }
    pub fn wake(&self) {}
    pub fn frame_waiting(&self) -> bool {
        false
    }
    pub fn take_frame(&self) -> bool {
        false
    }
    pub fn command(&self, _args: &[&str]) {}
    pub fn set(&self, _name: &str, _value: &str) {}
    pub fn get_f64(&self, _name: &str) -> Option<f64> {
        None
    }
    pub fn get_flag(&self, _name: &str) -> Option<bool> {
        None
    }
    pub fn get_string(&self, _name: &str) -> Option<String> {
        None
    }
    pub fn poll_event(&self) -> Option<MpvEvent> {
        None
    }
    pub fn render_frame(&self, _max: (u32, u32), _exact: bool) -> Option<(Vec<u8>, u32, u32)> {
        None
    }
}

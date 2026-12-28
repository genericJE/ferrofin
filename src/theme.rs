//! The colours the app is drawn in. Everything asks `theme` for them by what
//! they are for, so that another set can take their place.
//!
//! What lies on top of a video is not in here: that is always light on dark,
//! whatever the rest of the app looks like.

/// Each colour as 0xRRGGBB, or 0xRRGGBBAA where it says so.
pub struct Theme {
    pub background: u32,
    /// The sidebar, the boxes of the settings page and the bars at the bottom.
    pub panel: u32,
    /// Buttons at rest, and rows under the pointer.
    pub hover: u32,
    /// Buttons under the pointer, the edges of menus, and what a progress
    /// bar has yet to fill.
    pub raised: u32,
    /// Menus and tooltips.
    pub popup: u32,
    pub text: u32,
    pub muted: u32,
    /// Hardly more than a shape: a switch that is off, the letter in place
    /// of a poster.
    pub faint: u32,
    pub faint_hover: u32,
    pub accent: u32,
    pub accent_hover: u32,
    /// Text and icons on top of the accent colour.
    pub on_accent: u32,
    /// A link in the accent colour, under the pointer.
    pub link_hover: u32,
    pub error: u32,
    /// The notice that the server cannot be reached, and its text.
    pub notice: u32,
    pub on_notice: u32,
    /// A row something dragged can be dropped on.
    pub drop_target: u32,
    /// A scroll bar's thumb at rest, under the pointer and while dragged:
    /// steps of the same grey as `hover`, so it stays quieter than any text.
    pub scroll_thumb: [u32; 3],
    pub field: u32,
    pub field_border: u32,
    pub placeholder: u32,
    /// Selected text, with an opacity: see-through enough for the text to
    /// stay readable.
    pub selection: u32,
}

static DARK: Theme = Theme {
    background: 0x0f1115,
    panel: 0x171a21,
    hover: 0x252a36,
    raised: 0x323848,
    popup: 0x1d212b,
    text: 0xe6e8ee,
    muted: 0x8b91a1,
    faint: 0x3a4050,
    faint_hover: 0x4a5063,
    accent: 0x00a4dc,
    accent_hover: 0x19b5ea,
    on_accent: 0x04121a,
    link_hover: 0x5cc8f0,
    error: 0xff6b6b,
    notice: 0x4a3a12,
    on_notice: 0xf5c451,
    drop_target: 0x173a4a,
    scroll_thumb: [0x2e3442, 0x414859, 0x565e72],
    field: 0x0b0d11,
    field_border: 0x2a2f3b,
    placeholder: 0x6b7180,
    selection: 0x00a4dc66,
};

/// The colours in use.
pub fn theme() -> &'static Theme {
    &DARK
}

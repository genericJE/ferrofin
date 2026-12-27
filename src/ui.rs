//! The single root view: login, library browsing, detail pages, downloads,
//! the now-playing bar and the embedded video player.

use crate::api::{self, Client, Item, Quality, Unauthorized, UserData};
use crate::assets;
use crate::config::{self, Config, SpeedUnit, SubtitleStyle};
use crate::downloads::{self, Downloads, State};
use crate::filter::{self, Filter, Watched};
use crate::images;
use crate::input::{FieldEvent, TextField};
use crate::library::{self, Loaded};
use crate::player::{Player, PlayerEvent, Track};
use crate::preview::{self, Preview};
use crate::sort::{Sort, SortBy};
use crate::store;
use crate::token;
use crate::tooltip::Tip;
use anyhow::Result;
use gpui::{
    Along, Anchor, Animation, AnimationExt, AnyElement, App, Axis, Bounds, ClickEvent, Context,
    DispatchPhase, Div, DragMoveEvent, Entity, FocusHandle, HitboxBehavior, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NativeView, NavigationDirection,
    ObjectFit, PathPromptOptions, Pixels, ScrollEvent, ScrollHandle, ScrollStrategy, SharedString,
    Stateful, Subscription, UniformListScrollHandle, Window, WindowBackgroundAppearance, anchored,
    canvas, deferred, div, fill, img, prelude::*, px, relative, rgb, rgba, size, svg, uniform_list,
};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

const BG: u32 = 0x0f1115;
const PANEL: u32 = 0x171a21;
const HOVER: u32 = 0x252a36;
const TEXT: u32 = 0xe6e8ee;
const MUTED: u32 = 0x8b91a1;
const ACCENT: u32 = 0x00a4dc;
/// Text and icons on top of the accent colour.
const ON_ACCENT: u32 = 0x04121a;
/// A row something dragged can be dropped on.
const DROP_TARGET: u32 = 0x173a4a;

const SIDEBAR_W: f32 = 220.;
const CARD_W: f32 = 150.;
const CARD_GAP: f32 = 18.;
const PAGE_PAD: f32 = 24.;
const SEEK_PAD: f32 = 16.;
/// Choices for the preferred audio language: the file's own default, then
/// every known language in alphabetical order.
static AUDIO_LANGUAGES: LazyLock<Vec<(&'static str, Option<&'static str>)>> = LazyLock::new(|| {
    let mut languages: Vec<_> = api::LANGUAGES
        .iter()
        .map(|language| (language.name, Some(language.code)))
        .collect();
    languages.sort_by_key(|(name, _)| *name);
    std::iter::once(("File default", None))
        .chain(languages)
        .collect()
});

/// Colours offered for the subtitle background and outline.
const SWATCHES: [u32; 9] = [
    0x000000, 0xffffff, 0x808080, 0xffe000, 0xff3b30, 0x34c759, 0x0a84ff, 0x00d5ff, 0xff2d92,
];

/// Choices offered for downloaded video in Settings.
const RESOLUTIONS: [(&str, Option<u32>); 8] = [
    ("Original", None),
    ("2160p (4K)", Some(2160)),
    ("1440p", Some(1440)),
    ("1080p", Some(1080)),
    ("720p", Some(720)),
    ("576p", Some(576)),
    ("480p", Some(480)),
    ("360p", Some(360)),
];
const BITRATES: [(&str, Option<u32>); 19] = [
    ("Original", None),
    ("120 Mbps", Some(120_000_000)),
    ("100 Mbps", Some(100_000_000)),
    ("80 Mbps", Some(80_000_000)),
    ("60 Mbps", Some(60_000_000)),
    ("40 Mbps", Some(40_000_000)),
    ("30 Mbps", Some(30_000_000)),
    ("20 Mbps", Some(20_000_000)),
    ("15 Mbps", Some(15_000_000)),
    ("10 Mbps", Some(10_000_000)),
    ("8 Mbps", Some(8_000_000)),
    ("6 Mbps", Some(6_000_000)),
    ("4 Mbps", Some(4_000_000)),
    ("3 Mbps", Some(3_000_000)),
    ("2 Mbps", Some(2_000_000)),
    ("1.5 Mbps", Some(1_500_000)),
    ("1 Mbps", Some(1_000_000)),
    ("720 kbps", Some(720_000)),
    ("420 kbps", Some(420_000)),
];
/// Choices for how download speeds are shown.
const SPEED_UNITS: [(&str, SpeedUnit); 2] =
    [("Mbit/s", SpeedUnit::Bits), ("MB/s", SpeedUnit::Bytes)];
/// How often to check whether an unreachable server is back.
const PROBE_INTERVAL: Duration = Duration::from_secs(15);
/// How many pages to remember the content of.
const REMEMBERED_PAGES: usize = 60;
/// How long the server may take to take in a changed watch state.
const EDIT_GRACE: Duration = Duration::from_secs(5);
/// How long to wait for more typing before searching.
const SEARCH_DELAY: Duration = Duration::from_millis(250);
/// Name of the setting that keeps how the libraries are sorted.
const SORTS_SETTING: &str = "library_sorts";
/// Choices for the watched state of a film, and of a show, for which the
/// server does not say whether it was started.
const WATCHED: [(&str, Watched); 3] = [
    ("Unwatched", Watched::No),
    ("In progress", Watched::Started),
    ("Watched", Watched::Yes),
];
const WATCHED_SHOWS: [(&str, Watched); 2] = [WATCHED[0], WATCHED[2]];
/// Ways to sort films; shows have no length of their own.
const SORTS: [(&str, SortBy); 5] = [
    ("Name", SortBy::Name),
    ("Date added", SortBy::Added),
    ("Release date", SortBy::Released),
    ("Rating", SortBy::Rating),
    ("Length", SortBy::Length),
];
/// Choices for the lowest rating.
const RATINGS: [u8; 5] = [9, 8, 7, 6, 5];
/// Side length of an icon button; matches the height of a text button.
const ICON_BUTTON: f32 = 32.;
const TOGGLE_W: f32 = 40.;
const TOGGLE_H: f32 = 22.;
const TOGGLE_PAD: f32 = 3.;
/// Distance of the track menu from the window's bottom edge, clearing
/// the video controls.
const TRACK_MENU_BOTTOM: f32 = 84.;
const DROPDOWN_W: f32 = 150.;
/// Width of the menu that lists the filters, and of the list of choices
/// for one of them that opens to its left.
const FILTER_MENU_W: f32 = 230.;
const SORT_MENU_W: f32 = 170.;
const FILTER_LIST_W: f32 = 200.;
const FILTER_LIST_MAX_H: f32 = 480.;
/// Height of a row in either, the space around the rows, and between the
/// two. The list is placed by these.
const FILTER_ROW_H: f32 = 32.;
const FILTER_PAD: f32 = 5.;
/// Font names are longer than the other choices.
const FONT_DROPDOWN_W: f32 = 230.;
const DROPDOWN_MAX_H: f32 = 320.;
/// A click this soon after its own press closed the menu is the same click.
const MENU_REOPEN_GUARD: Duration = Duration::from_millis(400);
/// Size of an episode's still in the list of a season's episodes.
const EPISODE_ART: (f32, f32) = (112., 63.);
/// Below this window width the download rows leave out the runtime.
const NARROW_W: f32 = 900.;
/// Wide enough for "Queued".
const DOWNLOAD_STATUS_W: f32 = 56.;
/// Height of a row in the download queue, the same for all: its picture
/// and the space above and below. Dragging relies on it.
const QUEUE_ROW_H: f32 = EPISODE_ART.1 + 16.;
/// How long rows take to make room for one that is dragged.
const MAKE_ROOM: Duration = Duration::from_millis(140);
/// Dragging this close to the top or bottom of the list scrolls it, up to
/// so many pixels per frame.
const SCROLL_EDGE: f32 = 70.;
const SCROLL_MAX: f32 = 14.;
/// The strip that takes presses for a scroll bar, and the thumb drawn in
/// its middle. The page's strip lies in its right padding and a card row's
/// in the gap under it, so neither covers anything.
const SCROLL_BAR_W: f32 = 16.;
const SCROLL_THUMB_W: f32 = 8.;
/// A long page would otherwise leave a thumb too small to grab.
const SCROLL_THUMB_MIN: f32 = 36.;
/// The thumb at rest, under the pointer and while dragged: steps of the
/// same blue grey as `HOVER`, so it stays quieter than any text.
const SCROLL_THUMB: [u32; 3] = [0x2e3442, 0x414859, 0x565e72];
/// Between the sections of the home page; a row's scroll bar goes in it.
const HOME_GAP: f32 = 20.;
/// Height of the picture next to the large speed graph.
const GRAPH_ART_H: f32 = 216.;
/// Upper bound for the software-rendered video frame; larger frames cost
/// CPU time for scaling and upload without looking much better.
const MAX_VIDEO: (f32, f32) = (1920., 1200.);

#[derive(PartialEq)]
enum Kind {
    Home,
    Grid,
    Series,
    /// One season of a show: its episodes as a list.
    Season,
    Album,
    Detail,
    Downloads,
    Settings,
}

/// What a page lists, as it comes from the server or is saved here.
#[derive(Clone, Default, PartialEq)]
struct Content {
    items: Vec<Item>,
    sections: Vec<(String, Vec<Item>)>,
    seasons: Vec<Item>,
}

impl Content {
    fn of_items(items: Vec<Item>) -> Self {
        Self {
            items,
            ..Self::default()
        }
    }

    /// Every item in it, wherever it is listed.
    fn all_mut(&mut self) -> impl Iterator<Item = &mut Item> {
        let sectioned = self.sections.iter_mut().flat_map(|(_, items)| items);
        self.items
            .iter_mut()
            .chain(&mut self.seasons)
            .chain(sectioned)
    }
}

/// A page's content, and a more complete copy of the item it is about
/// where the one it was opened with says little.
type PageData = (Option<Item>, Content);

struct Page {
    id: u64,
    kind: Kind,
    title: String,
    item: Option<Item>,
    content: Content,
    loading: bool,
    /// The content came from the local copy because the server is unreachable.
    offline: bool,
    error: Option<String>,
    scroll: UniformListScrollHandle,
    /// Scroll position of the non-grid page bodies.
    body: ScrollHandle,
    /// Scroll positions of the home page's rows of cards.
    rows: Vec<ScrollHandle>,
}

impl Page {
    /// Replaces the page's item by a more complete copy, if there is one.
    fn set_item(&mut self, item: Option<Item>) {
        if let Some(item) = item {
            self.title = item.name.clone();
            self.item = Some(item);
        }
    }

    /// Takes over `data`, leaving alone what is the same. Says whether
    /// anything was not.
    fn show(&mut self, (item, content): &PageData) -> bool {
        let new_item = item.is_some() && *item != self.item;
        if new_item {
            self.set_item(item.clone());
        }
        let new_content = *content != self.content;
        if new_content {
            self.content = content.clone();
        }
        new_item || new_content
    }
}

pub struct AppView {
    config: Config,
    client: Option<Client>,
    player: Entity<Player>,
    downloads: Entity<Downloads>,
    server: Entity<TextField>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    search: Entity<TextField>,
    login_error: Option<String>,
    /// The token of the last session is being read.
    restoring: bool,
    saving_token: bool,
    busy: bool,
    views: Vec<Item>,
    pages: Vec<Page>,
    /// What pages opened earlier listed, by the key given to `load`, each
    /// with the number of `remember` calls at the time. Shown at once when such a
    /// page is opened again, while the server is asked for news.
    remembered: HashMap<String, (usize, PageData)>,
    remember_calls: usize,
    /// Watch states changed here, and when. An answer the server was
    /// already preparing then does not know of them yet.
    edited: HashMap<String, (Instant, UserData)>,
    /// What was searched for, if the first of `pages` shows its results.
    searching: Option<String>,
    /// Counts changes to the search field, so that only the last of
    /// several in quick succession is acted on.
    search_edits: usize,
    /// What each library is narrowed down to, by its id; kept until the
    /// app is closed.
    filters: HashMap<String, Filter>,
    /// How each library is sorted, by its id; kept for good.
    sorts: HashMap<String, Sort>,
    next_page: u64,
    cols: usize,
    /// A background copy of the library into the database is running.
    syncing: bool,
    /// Figures shown on the settings page, gathered off the main thread.
    stats: Option<Stats>,
    /// A manual connection check (the Retry button) is running.
    checking_connection: bool,
    /// The live subtitle preview on the settings page, with the
    /// subscription that redraws the page for each of its frames.
    preview: Option<(Entity<Preview>, Subscription)>,
    /// The fonts offered for subtitles: "Default", then the system's.
    subtitle_fonts: &'static [(&'static str, Option<&'static str>)],
    /// Which track menu is open in the video player: "sub" or "audio".
    track_menu: Option<&'static str>,
    /// Which dropdown menu is open, by its id.
    open_menu: Option<&'static str>,
    /// Which filter's choices are listed next to the filter menu.
    open_filter: Option<&'static str>,
    filter_scroll: ScrollHandle,
    /// The menu a press outside just closed, and when.
    menu_closed: Option<(&'static str, Instant)>,
    /// The queue row being dragged, once it has moved.
    dragging: Option<Dragging>,
    /// The current page's body scroll handle, refreshed on every render.
    body_scroll: ScrollHandle,
    /// The scroll bar whose thumb is being dragged.
    scroll_grab: ScrollGrab,
    focus: FocusHandle,
    show_video: bool,
    /// The player's own view of the video, where it draws that itself.
    video_view: Option<NativeView>,
    /// The window is see-through, for a video that lies beneath it.
    see_through: bool,
    controls_until: Instant,
    osd: Option<(String, Instant)>,
    _subscriptions: Vec<Subscription>,
}

/// Figures for the settings page.
struct Stats {
    items: usize,
    last_sync: Option<i64>,
    posters: usize,
    poster_bytes: u64,
}

fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn base_button(
    id: impl Into<SharedString>,
    content: impl IntoElement,
    background: u32,
    hovered: u32,
) -> Stateful<Div> {
    // gpui allows `hover` to be set only once per element, so both button
    // flavours pass their colours in here instead of restyling each other.
    div()
        .id(id.into())
        .px_3()
        .py_1p5()
        .rounded_md()
        .bg(rgb(background))
        .hover(move |s| s.bg(rgb(hovered)))
        .cursor_pointer()
        .flex_none()
        .child(content)
}

fn button(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Stateful<Div> {
    base_button(id, label.into(), HOVER, 0x323848)
}

fn primary(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Stateful<Div> {
    prominent(id, label.into())
}

/// The look of a page's main button, whatever it contains.
fn prominent(id: impl Into<SharedString>, content: impl IntoElement) -> Stateful<Div> {
    base_button(id, content, ACCENT, 0x19b5ea)
        .text_color(rgb(ON_ACCENT))
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

/// A button with an icon before its label, for what can be done with the
/// item a page is about. `main` is for the one most likely wanted.
fn action_button(
    id: impl Into<SharedString>,
    icon: &'static str,
    label: impl Into<SharedString>,
    main: bool,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let content = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            svg()
                .path(icon)
                .size(px(14.))
                .flex_none()
                .text_color(rgb(if main { ON_ACCENT } else { TEXT })),
        )
        .when(!label.is_empty(), |content| content.child(label));
    if main {
        prominent(id, content)
    } else {
        base_button(id, content, HOVER, 0x323848)
    }
}

/// A button as high as one with a label, but showing an icon. The player's
/// symbols are not written as text, as Windows draws those as emoji.
fn symbol_button(id: impl Into<SharedString>, icon: &'static str) -> Stateful<Div> {
    let content = div()
        .h(gpui::rems(1.618))
        .flex()
        .items_center()
        .child(svg().path(icon).size(px(14.)).text_color(rgb(TEXT)));
    base_button(id, content, HOVER, 0x323848)
}

/// A square button showing one of the icons from `assets` instead of a
/// label; `tip` says what it does. The caller adds `on_click`.
fn icon_button(
    id: impl Into<SharedString>,
    icon: &'static str,
    tip: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .tip(tip)
        .size(px(ICON_BUTTON))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(rgb(HOVER))
        .hover(|style| style.bg(rgb(0x323848)))
        .cursor_pointer()
        .child(
            svg()
                .path(icon)
                .size(px(ICON_BUTTON / 2.))
                .text_color(rgb(TEXT)),
        )
}

/// An on/off switch: a pill-shaped track with a knob that sits on the
/// right and turns the track accent-coloured when `on`. It only draws the
/// state it is given; the caller adds `on_click` and flips the value.
fn toggle(id: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id.into())
        .w(px(TOGGLE_W))
        .h(px(TOGGLE_H))
        .p(px(TOGGLE_PAD))
        .flex_none()
        .flex()
        .items_center()
        // The knob is the only child, so its side is just the alignment.
        .when(on, |track| track.justify_end())
        .rounded_full()
        .bg(rgb(if on { ACCENT } else { 0x3a4050 }))
        .hover(move |style| style.bg(rgb(if on { 0x19b5ea } else { 0x4a5063 })))
        .cursor_pointer()
        .child(
            div()
                .size(px(TOGGLE_H - 2. * TOGGLE_PAD))
                .rounded_full()
                .bg(rgb(0xffffff)),
        )
}

fn poster(item: &Item, client: &Client, width: f32, height: f32, cx: &mut App) -> Div {
    let image = client
        .image_url(item, images::POSTER_WIDTH)
        .and_then(|url| images::get(&url, cx));
    // Cropping to fill is fine for small differences in shape, not for an
    // upright poster or a square cover in a wide frame, or the reverse.
    let fit = if (item.is_square() && height > width) || (item.kind != "Episode" && width > height)
    {
        ObjectFit::Contain
    } else {
        ObjectFit::Cover
    };
    let frame = div()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .relative()
        .rounded_md()
        .overflow_hidden()
        .bg(rgb(PANEL))
        .flex()
        .items_center()
        .justify_center();
    let frame = match image {
        Some(image) => frame.child(img(image).size_full().rounded_md().object_fit(fit)),
        None => frame.child(
            div()
                .text_2xl()
                .text_color(rgb(0x3a4050))
                .child(item.name.chars().next().unwrap_or('?').to_string()),
        ),
    };
    frame.when_some(item.progress(), |frame, fraction| {
        frame.child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .h(px(4.))
                .w(relative(fraction))
                .bg(rgb(ACCENT)),
        )
    })
}

/// Which scroll bar the pointer drags, and how far past the thumb's start
/// it holds it. The page's own bar is 0; the rows of the home page follow.
type ScrollGrab = Rc<Cell<Option<(usize, Pixels)>>>;

/// A scroll bar for what `handle` scrolls along `axis`, filling the strip
/// that the caller places it in. It shows nothing while the content fits.
/// The thumb can be dragged; a press beside it brings it there.
fn scroll_bar(
    key: usize,
    axis: Axis,
    handle: ScrollHandle,
    grab: ScrollGrab,
) -> impl IntoElement + Styled {
    canvas(
        move |bounds, window, _| {
            // Read here and not while rendering: the content has been laid
            // out by now, so these are this frame's sizes.
            let max = handle.max_offset().along(axis);
            if max <= px(0.) || bounds.size.along(axis) <= px(0.) {
                if grab.get().is_some_and(|(held, _)| held == key) {
                    grab.set(None);
                }
                return None;
            }
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            Some((handle, grab, max, hitbox))
        },
        move |bounds, state, window, _| {
            let Some((handle, grab, max, hitbox)) = state else {
                return;
            };
            let held = move |grab: &ScrollGrab| {
                grab.get()
                    .and_then(|(bar, held)| (bar == key).then_some(held))
            };
            // The strip may be longer than what scrolls: the page's bar
            // runs past the title row as well.
            let strip = bounds.size.along(axis);
            let view = handle.bounds().size.along(axis);
            let length = (strip * (view / (view + max))).max(px(SCROLL_THUMB_MIN).min(strip));
            let travel = strip - length;
            let origin = bounds.origin.along(axis);
            let start = origin + travel * (-handle.offset().along(axis) / max).clamp(0., 1.);
            let hovered = hitbox.is_hovered(window);
            let shade = match (held(&grab).is_some(), hovered) {
                (true, _) => 2,
                (false, true) => 1,
                (false, false) => 0,
            };
            let across = axis.invert();
            let inset = (bounds.size.along(across) - px(SCROLL_THUMB_W)) / 2.;
            let thumb = Bounds::new(
                bounds
                    .origin
                    .apply_along(axis, |_| start)
                    .apply_along(across, |edge| edge + inset),
                size(px(SCROLL_THUMB_W), px(SCROLL_THUMB_W)).apply_along(axis, |_| length),
            );
            window.paint_quad(
                fill(thumb, rgb(SCROLL_THUMB[shade])).corner_radii(px(SCROLL_THUMB_W / 2.)),
            );

            // Puts the thumb's start where the pointer holds it.
            let follow = {
                let (handle, grab) = (handle.clone(), grab.clone());
                move |at: Pixels, window: &mut Window| {
                    let (Some(held), true) = (held(&grab), travel > px(0.)) else {
                        return;
                    };
                    let fraction = ((at - held - origin) / travel).clamp(0., 1.);
                    handle.set_offset(handle.offset().apply_along(axis, |_| -(max * fraction)));
                    window.refresh();
                }
            };
            window.on_mouse_event({
                let (grab, follow, hitbox) = (grab.clone(), follow.clone(), hitbox.clone());
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    let at = event.position.along(axis);
                    // Beside the thumb, the press takes it by its middle.
                    let held = if at >= start && at < start + length {
                        at - start
                    } else {
                        length / 2.
                    };
                    grab.set(Some((key, held)));
                    follow(at, window);
                    cx.stop_propagation();
                }
            });
            window.on_mouse_event({
                let grab = grab.clone();
                move |event: &MouseMoveEvent, phase, window, _| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if held(&grab).is_none() {
                        // For the thumb to light up under the pointer.
                        if hitbox.is_hovered(window) != hovered {
                            window.refresh();
                        }
                    } else if event.pressed_button == Some(MouseButton::Left) {
                        follow(event.position.along(axis), window);
                    } else {
                        // The release happened where the window did not see it.
                        grab.set(None);
                        window.refresh();
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
                if phase == DispatchPhase::Capture && held(&grab).is_some() {
                    grab.set(None);
                    window.refresh();
                }
            });
        },
    )
    .absolute()
}

/// The box that a menu's entries go in. Long menus scroll inside it
/// instead of running off the window.
fn menu_box(id: String, width: f32, max_height: f32) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .w(px(width))
        .max_h(px(max_height))
        .overflow_y_scroll()
        .restrict_scroll_to_axis()
        .flex_none()
        .flex()
        .flex_col()
        .rounded_md()
        .bg(rgb(0x1d212b))
        .border_1()
        .border_color(rgb(0x323848))
        .shadow_lg()
        // Clicks on the menu must not reach whatever lies underneath.
        .occlude()
}

/// A row in the filter menu, in one of its lists or in the sort menu.
fn filter_row(id: String, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .h(px(FILTER_ROW_H))
        .flex_none()
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .cursor_pointer()
        .hover(|row| row.bg(rgb(HOVER)))
        .child(div().flex_1().min_w(px(0.)).truncate().child(label.into()))
}

fn check_mark() -> Div {
    div().flex_none().text_color(rgb(ACCENT)).child("✓")
}

/// One filter in the menu: its name, what is chosen, and the choices.
struct FilterList {
    title: &'static str,
    /// The choice made, and its place among the rows.
    chosen: Option<(usize, String)>,
    rows: Vec<Stateful<Div>>,
}

impl FilterList {
    /// `property` is the part of the filter this is about. Clicking the
    /// choice already made lifts it again.
    fn new<T: Clone + PartialEq + 'static>(
        title: &'static str,
        choices: impl Iterator<Item = (String, T)>,
        chosen: &Option<T>,
        property: fn(&mut Filter) -> &mut Option<T>,
        cx: &mut Context<AppView>,
    ) -> Self {
        let mut list = Self {
            title,
            chosen: None,
            rows: Vec::new(),
        };
        for (label, value) in choices {
            let on = chosen.as_ref() == Some(&value);
            if on {
                list.chosen = Some((list.rows.len(), label.clone()));
            }
            let row = filter_row(format!("filter-{title}-{label}"), label)
                .when(on, |row| row.child(check_mark()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let choice = (!on).then(|| value.clone());
                    this.change_filter(|filter| *property(filter) = choice, cx)
                }));
            list.rows.push(row);
        }
        list
    }

    /// Height of the list of choices when nothing limits it.
    fn height(&self) -> f32 {
        // The border is one pixel on each side.
        self.rows.len() as f32 * FILTER_ROW_H + 2. * (FILTER_PAD + 1.)
    }
}

/// Where a list of this height begins, next to the row at `row` of the
/// menu: level with it if there is room below, otherwise higher up.
fn list_top(row: usize, height: f32, room: f32) -> f32 {
    (row as f32 * FILTER_ROW_H).min(room - height).max(0.)
}

fn watched_tip(played: bool) -> &'static str {
    if played {
        "Mark as unwatched"
    } else {
        "Mark as watched"
    }
}

/// The round mark in a poster's corner that shows, and for films and
/// episodes toggles, whether the item is watched. On an unwatched item it
/// is an outline; with `hover_group` it only appears while that group (the
/// card) is hovered, so grids are not littered with empty circles.
fn watched_badge(
    item: &Item,
    hover_group: Option<SharedString>,
    cx: &mut Context<AppView>,
) -> Option<AnyElement> {
    let played = item.played();
    let can_toggle = item.is_video();
    if !played && !can_toggle {
        return None;
    }
    let badge = div()
        .id(SharedString::from(format!("watched-{}", item.id)))
        .absolute()
        .top_1()
        .right_1()
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .text_xs()
        .child("✓");
    let badge = if played {
        badge.bg(rgb(ACCENT)).text_color(rgb(ON_ACCENT))
    } else {
        let outline = badge
            .bg(rgba(0x000000a0))
            .border_1()
            .border_color(rgba(0xffffff70))
            .text_color(rgba(0xffffffb0));
        match hover_group {
            Some(group) => outline
                .opacity(0.)
                .group_hover(group, |style| style.opacity(1.)),
            None => outline,
        }
    };
    if !can_toggle {
        // A series or season: shown when watched, but not changed here.
        return Some(badge.into_any_element());
    }
    let id = item.id.clone();
    Some(
        badge
            .tip(watched_tip(played))
            .cursor_pointer()
            .hover(|style| style.border_color(rgb(ACCENT)))
            // Toggle without also opening the card underneath.
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.set_played(&id, !played, cx)
            }))
            .into_any_element(),
    )
}

/// A row in a list of things to play: the episodes of a season, the tracks
/// of an album, the downloads. Its cells are the ones below, then the name.
fn list_row(id: String) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .rounded_md()
        .hover(|s| s.bg(rgb(HOVER)))
}

/// The narrow first cell of a row: a number, or the grip to drag it by.
fn lead_cell(label: impl Into<SharedString>) -> Div {
    div()
        .w(px(28.))
        .flex_none()
        .text_color(rgb(MUTED))
        .child(label.into())
}

/// An item's name in a row, with what it belongs to below. The rows on the
/// Downloads page show the same as links, see `linked_name`.
fn row_name(item: &Item) -> Div {
    let below = match parents(item) {
        (Some(series), Some(season)) => {
            let episode = episode_label(item).map(|label| format!("  ›  {label}"));
            let episode = episode.unwrap_or_default();
            format!("{}  ›  {}{episode}", series.name, season.name)
        }
        _ => item.subtitle(),
    };
    div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .child(div().truncate().child(item.name.clone()))
        .child(
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .truncate()
                .child(below),
        )
}

fn episode_label(item: &Item) -> Option<String> {
    let number = item.index_number.filter(|_| item.kind == "Episode")?;
    Some(format!("Episode {number}"))
}

/// A row's picture with a play mark on it while the row, of the group
/// `row`, is pointed at.
fn play_art(art: Div, row: &'static str) -> Div {
    art.child(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000080))
            .opacity(0.)
            .group_hover(row, |mark| mark.opacity(1.))
            .child(
                svg()
                    .path(assets::PLAY)
                    .size(px(22.))
                    .text_color(rgb(0xffffff)),
            ),
    )
}

/// The picture in a row. Always as wide as an episode's still, so the
/// names line up; posters and covers are shown whole within that.
fn row_art(item: &Item, client: &Client, cx: &mut App) -> Div {
    poster(item, client, EPISODE_ART.0, EPISODE_ART.1, cx)
}

fn runtime_cell(item: &Item) -> Div {
    div()
        .w(px(56.))
        .flex_none()
        .flex()
        .justify_end()
        .text_color(rgb(MUTED))
        .child(item.runtime_secs().map(clock).unwrap_or_default())
}

/// Width of an item's picture at the given height: an episode's is a still
/// in the shape of the screen, covers are square and posters upright.
fn art_width(item: &Item, height: f32) -> f32 {
    if item.kind == "Episode" {
        height * 16. / 9.
    } else if item.is_square() {
        height
    } else {
        height * 2. / 3.
    }
}

fn card(item: &Item, client: &Client, square: bool, cx: &mut Context<AppView>) -> AnyElement {
    let height = if square { CARD_W } else { CARD_W * 1.5 };
    let target = item.clone();
    let group = SharedString::from(format!("card-{}", item.id));
    div()
        .id(group.clone())
        .group(group.clone())
        .w(px(CARD_W))
        .flex_none()
        .flex()
        .flex_col()
        .gap_1()
        .cursor_pointer()
        .hover(|s| s.opacity(0.8))
        .on_click(
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.open_item(&target, window, cx)
            }),
        )
        .child(
            poster(item, client, CARD_W, height, cx).children(watched_badge(item, Some(group), cx)),
        )
        .child(div().truncate().child(item.name.clone()))
        .child(
            div()
                .h(px(16.))
                .text_xs()
                .text_color(rgb(MUTED))
                .truncate()
                .child(item.subtitle()),
        )
        .into_any_element()
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = Config::load();
        let downloads = cx.new(|_| {
            Downloads::new(
                config.download_dir(),
                config.download_quality,
                config.launch_paused,
            )
        });
        let player = cx.new(|cx| {
            Player::new(
                config.volume.unwrap_or(100.0),
                downloads.clone(),
                window,
                cx,
            )
        });
        #[cfg(all(gpu_video, target_os = "macos"))]
        let video_view = player.read(cx).video_view().and_then(|view| {
            // SAFETY: an `NSView` that is in no other view.
            let shown = unsafe { NativeView::new(view, window, cx) };
            if let Err(error) = &shown {
                eprintln!("ferrofin: cannot show the video: {error:#}");
            }
            shown.ok()
        });
        #[cfg(not(all(gpu_video, target_os = "macos")))]
        let video_view = None;
        let audio_language = config.audio_language();
        player.update(cx, |player, _| {
            player.set_audio_language(audio_language);
            player.set_subtitle_style(&config.subtitle_style);
        });
        // The system's fonts, for the subtitle font setting. Built once
        // and kept for the life of the app, as the dropdown wants.
        let subtitle_fonts: &'static [(&'static str, Option<&'static str>)] = {
            let mut names = cx.text_system().all_font_names();
            // Names starting with a dot are the system's internal fonts.
            names.retain(|name| !name.starts_with('.'));
            names.sort_by_key(|name| name.to_lowercase());
            names.dedup();
            let fonts = names.into_iter().map(|name| {
                let name: &'static str = name.leak();
                (name, Some(name))
            });
            std::iter::once(("Default", None))
                .chain(fonts)
                .collect::<Vec<_>>()
                .leak()
        };
        downloads.update(cx, |downloads, _| {
            downloads.set_audio_language(audio_language)
        });
        let server =
            cx.new(|cx| TextField::new("Server, e.g. http://192.168.1.10:8096", false, cx));
        let username = cx.new(|cx| TextField::new("User name", false, cx));
        let password = cx.new(|cx| TextField::new("Password", true, cx));
        let search = cx.new(|cx| TextField::new("Search", false, cx).clearable());
        server.update(cx, |field, cx| field.set_text(&config.server, cx));
        username.update(cx, |field, cx| field.set_text(&config.username, cx));

        // Closing the window quits the app, but destroys this view before
        // the quit hook above could run, so save the position here as well.
        window.on_window_should_close(cx, {
            let player = player.clone();
            move |_, cx| {
                player.read(cx).save_progress_now();
                true
            }
        });
        // The player outlives this view, and with it the window: what the
        // video is drawn with must go while the window is still there.
        cx.on_release({
            let player = player.clone();
            move |_, cx| player.read(cx).close_video()
        })
        .detach();

        let mut subscriptions = vec![
            cx.observe(&player, |this, player, cx| {
                if !player.read(cx).active {
                    this.show_video = false;
                }
                cx.notify();
            }),
            // Show the new resume point or watched mark right away on
            // whatever pages are open.
            cx.subscribe(&player, |this, _, event, cx| {
                let PlayerEvent::Progress {
                    item_id,
                    seconds,
                    duration,
                } = event;
                let (seconds, duration) = (*seconds, *duration);
                this.update_item(item_id, |item| item.set_progress(seconds, duration));
                cx.notify();
            }),
            // Quitting mid-playback (e.g. Cmd-Q): keep the position for the
            // next launch.
            cx.on_app_quit(|this, cx| {
                this.player.read(cx).save_progress_now();
                this.player.read(cx).close_video();
                async {}
            }),
            cx.observe(&downloads, |_, _, cx| cx.notify()),
            cx.subscribe_in(&search, window, |this, _, event, _, cx| match event {
                FieldEvent::Changed => this.search_changed(cx),
                FieldEvent::Submit => this.search_now(cx),
                FieldEvent::Tab { .. } => {}
            }),
        ];
        let fields = [server.clone(), username.clone(), password.clone()];
        for (index, field) in fields.iter().enumerate() {
            let next = fields[(index + 1) % fields.len()].clone();
            let previous = fields[(index + fields.len() - 1) % fields.len()].clone();
            subscriptions.push(cx.subscribe_in(
                field,
                window,
                move |this, _, event, window, cx| match event {
                    FieldEvent::Changed => {}
                    FieldEvent::Submit => this.login(cx),
                    FieldEvent::Tab { back } => {
                        let to = if *back { &previous } else { &next };
                        let focus = to.read(cx).focus.clone();
                        window.focus(&focus, cx)
                    }
                },
            ));
        }

        let mut this = Self {
            client: None,
            player,
            downloads,
            server,
            username,
            password,
            search,
            login_error: None,
            restoring: false,
            saving_token: false,
            busy: false,
            views: Vec::new(),
            pages: Vec::new(),
            remembered: HashMap::new(),
            remember_calls: 0,
            edited: HashMap::new(),
            searching: None,
            search_edits: 0,
            filters: HashMap::new(),
            sorts: store::setting(SORTS_SETTING)
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default(),
            next_page: 0,
            cols: 4,
            syncing: false,
            stats: None,
            checking_connection: false,
            track_menu: None,
            preview: None,
            subtitle_fonts,
            open_menu: None,
            open_filter: None,
            filter_scroll: ScrollHandle::new(),
            menu_closed: None,
            dragging: None,
            body_scroll: ScrollHandle::new(),
            scroll_grab: Rc::default(),
            focus: cx.focus_handle(),
            show_video: false,
            video_view,
            see_through: false,
            controls_until: Instant::now(),
            osd: None,
            _subscriptions: subscriptions,
            config,
        };
        Self::watch_connection(cx);
        this.restore_session(cx);
        this
    }

    // ---- session -------------------------------------------------------

    /// Continues the last session if its token is still there.
    fn restore_session(&mut self, cx: &mut Context<Self>) {
        if self.config.server.is_empty() {
            return;
        }
        if !self.config.token.is_empty() {
            // Left in the database by an earlier version.
            self.save_token(cx);
            self.enter_saved(cx);
            return;
        }
        self.restoring = true;
        let saved = token::read(&self.config, cx);
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            let _ = this.update(cx, |this, cx| {
                this.restoring = false;
                match saved {
                    Ok(Some(token)) => {
                        this.config.token = token;
                        if !this.config.token.is_empty() {
                            this.enter_saved(cx);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        this.login_error =
                            Some(format!("Could not read the saved session: {error}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Signs in with the server, account and token of the configuration.
    fn enter_saved(&mut self, cx: &mut Context<Self>) {
        let client = Client::new(
            &self.config.server,
            &self.config.token,
            &self.config.user_id,
            &self.config.device_id,
        );
        self.enter(client, cx);
    }

    /// Brings the saved token in line with the current one, or with there
    /// being none. One call at a time does the work and repeats it if the
    /// token changed meanwhile, so that the last change always wins.
    fn save_token(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.saving_token, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let Ok((token, work)) = this.update(cx, |this, cx| {
                    let token = this.config.token.clone();
                    let work = if token.is_empty() {
                        token::delete(&this.config, cx)
                    } else {
                        token::write(&this.config, cx)
                    };
                    (token, work)
                }) else {
                    return;
                };
                let result = work.await;
                let done = this.update(cx, |this, _| {
                    if this.config.token != token {
                        return false;
                    }
                    this.saving_token = false;
                    match result {
                        Ok(()) => store::forget_token(),
                        Err(error) => {
                            eprintln!("ferrofin: cannot update the saved token: {error}")
                        }
                    }
                    true
                });
                if !matches!(done, Ok(false)) {
                    return;
                }
            }
        })
        .detach();
    }

    fn login(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let server = self.server.read(cx).text().to_string();
        let username = self.username.read(cx).text().to_string();
        let password = self.password.read(cx).text().to_string();
        if server.trim().is_empty() || username.trim().is_empty() {
            self.login_error = Some("Enter a server address and a user name.".into());
            cx.notify();
            return;
        }
        self.busy = true;
        self.login_error = None;
        cx.notify();

        let device_id = self.config.device_id.clone();
        let name = username.clone();
        let attempt = cx.background_spawn(async move {
            Client::login(&server, name.trim(), &password, &device_id)
        });
        cx.spawn(async move |this, cx| {
            let result = attempt.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(client) => {
                        if this.config.server != client.base
                            || this.config.user_id != client.user_id
                        {
                            // Another server or account: its library differs.
                            store::clear_library();
                            store::set_setting("last_sync", None);
                        }
                        this.config.server = client.base.clone();
                        this.config.username = username.trim().to_string();
                        this.config.user_id = client.user_id.clone();
                        this.config.token = client.token.clone();
                        this.config.save_session();
                        this.save_token(cx);
                        this.password.update(cx, |field, cx| field.reset(cx));
                        this.enter(client, cx);
                    }
                    Err(error) => this.login_error = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn enter(&mut self, client: Client, cx: &mut Context<Self>) {
        self.player
            .update(cx, |player, _| player.set_client(Some(client.clone())));
        self.downloads.update(cx, |downloads, cx| {
            downloads.set_client(Some(client.clone()), cx)
        });
        self.client = Some(client.clone());

        self.start_sync(false, cx);
        self.refresh_views(cx);
        self.open_home(cx);
    }

    /// Loads the list of libraries shown in the sidebar.
    fn refresh_views(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.views.is_empty() {
            self.views = library::saved_views();
        }
        let views = cx.background_spawn(async move { library::views(&client) });
        cx.spawn(async move |this, cx| {
            let views = views.await;
            let _ = this.update(cx, |this, cx| {
                match views {
                    Ok(views) => this.views = views.data,
                    Err(error) if error.is::<Unauthorized>() => this.session_expired(cx),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// While the server is unreachable, checks every so often whether it
    /// is back. Runs for the lifetime of the view.
    fn watch_connection(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROBE_INTERVAL).await;
                let Ok(client) = this.update(cx, |this, _| {
                    api::is_offline().then(|| this.client.clone()).flatten()
                }) else {
                    break;
                };
                let Some(client) = client else {
                    continue;
                };
                if cx.background_spawn(async move { client.probe() }).await {
                    let _ = this.update(cx, |this, cx| this.came_online(cx));
                }
            }
        })
        .detach();
    }

    /// The "Retry" button: check the connection now instead of waiting.
    fn retry_connection(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.checking_connection {
            return;
        }
        self.checking_connection = true;
        cx.notify();
        let probe = cx.background_spawn(async move { client.probe() });
        cx.spawn(async move |this, cx| {
            let online = probe.await;
            let _ = this.update(cx, |this, cx| {
                this.checking_connection = false;
                if online {
                    this.came_online(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The server answered again after being unreachable: send what was
    /// held back and refresh what is on screen.
    fn came_online(&mut self, cx: &mut Context<Self>) {
        images::forget_failures(cx);
        // Also sends watch progress recorded while offline.
        self.start_sync(false, cx);
        self.refresh_views(cx);
        if self.pages.len() == 1 {
            let page = &self.pages[0];
            match (&page.kind, page.item.clone()) {
                (Kind::Home, _) => self.open_home(cx),
                (Kind::Grid, Some(view)) => self.open_library(&view, true, cx),
                _ => {}
            }
        }
        cx.notify();
    }

    /// Copies the library's metadata into the database in the background
    /// when the saved copy is missing or stale.
    /// `force` syncs now even if the saved copy is still fresh.
    fn start_sync(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.syncing {
            return;
        }
        self.syncing = true;
        let work = cx.background_spawn(async move {
            library::flush_pending(&client);
            if (force || library::sync_due())
                && let Err(error) = library::sync(&client)
            {
                eprintln!("ferrofin: library sync stopped: {error}");
            }
        });
        cx.spawn(async move |this, cx| {
            work.await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                this.refresh_stats(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn logout(&mut self, cx: &mut Context<Self>) {
        if let Some(client) = self.client.clone() {
            cx.background_spawn(async move { client.logout() }).detach();
        }
        // Signing out on purpose also removes the saved library.
        store::clear_library();
        store::set_setting("last_sync", None);
        self.leave(cx);
    }

    /// Called when the server answers 401 to a request made with the saved
    /// token: drop the session and ask the user to sign in again.
    fn session_expired(&mut self, cx: &mut Context<Self>) {
        if self.client.is_some() {
            self.leave(cx);
            self.login_error = Some("Your session has expired. Please sign in again.".into());
        }
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.player.update(cx, |player, cx| {
            player.stop(cx);
            player.set_client(None);
        });
        self.downloads
            .update(cx, |downloads, cx| downloads.set_client(None, cx));
        self.config.token.clear();
        self.config.save_session();
        self.save_token(cx);
        self.client = None;
        self.login_error = None;
        self.views.clear();
        self.remembered.clear();
        self.edited.clear();
        self.close_pages(cx);
        self.show_video = false;
        cx.notify();
    }

    /// Records a failed request on its page; a rejected token ends the session.
    fn fail(&mut self, page_id: u64, error: anyhow::Error, cx: &mut Context<Self>) {
        if error.is::<Unauthorized>() {
            self.session_expired(cx);
        } else if let Some(page) = self.pages.iter_mut().find(|p| p.id == page_id) {
            page.loading = false;
            page.error = Some(error.to_string());
        }
    }

    // ---- navigation ----------------------------------------------------

    fn page(&mut self, cx: &mut Context<Self>, kind: Kind, title: &str, item: Option<Item>) -> u64 {
        // A playback error belongs to the page it happened on.
        self.clear_player_error(cx);
        // Leaving Settings stops the subtitle preview.
        self.preview = None;
        self.next_page += 1;
        self.pages.push(Page {
            id: self.next_page,
            loading: !matches!(kind, Kind::Detail | Kind::Downloads | Kind::Settings),
            kind,
            title: title.to_string(),
            item,
            content: Content::default(),
            offline: false,
            error: None,
            scroll: UniformListScrollHandle::new(),
            body: ScrollHandle::new(),
            rows: Vec::new(),
        });
        self.next_page
    }

    /// Closes everything, the search included, before opening another part
    /// of the app.
    fn close_pages(&mut self, cx: &mut Context<Self>) {
        self.pages.clear();
        self.searching = None;
        self.search_edits += 1;
        self.search.update(cx, |field, cx| field.reset(cx));
    }

    /// Fills a page: at once with what it showed last time, or else with
    /// what is `saved` on disk, and then with what the server has, for
    /// which `live` asks on a background thread. `key` names the content.
    fn load(
        &mut self,
        page_id: u64,
        key: String,
        cx: &mut Context<Self>,
        saved: impl FnOnce() -> Option<PageData> + Send + 'static,
        live: impl FnOnce(Client) -> Result<Loaded<PageData>> + Send + 'static,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let known = self.show_remembered(page_id, &key);
        let started = Instant::now();
        let live = cx.background_spawn(async move { live(client) });
        let saved = (!known).then(|| cx.background_spawn(async move { saved() }));
        cx.spawn(async move |this, cx| {
            if let Some(saved) = saved
                && let Some(data) = saved.await
            {
                let _ = this.update(cx, |this, cx| this.show_saved(page_id, &data, cx));
            }
            let result = live.await;
            let _ = this.update(cx, |this, cx| {
                this.arrived(page_id, key, result, started, cx)
            });
        })
        .detach();
    }

    /// Shows what a page listed when it was last open in this session.
    fn show_remembered(&mut self, page_id: u64, key: &str) -> bool {
        let page = self.pages.iter_mut().find(|page| page.id == page_id);
        let (Some(page), Some((_, data))) = (page, self.remembered.get(key)) else {
            return false;
        };
        page.show(data);
        page.loading = false;
        true
    }

    /// Shows what is saved on disk, until the server has answered.
    fn show_saved(&mut self, page_id: u64, data: &PageData, cx: &mut Context<Self>) {
        if let Some(page) = self.pages.iter_mut().find(|page| page.id == page_id) {
            page.show(data);
            page.loading = false;
            cx.notify();
        }
    }

    /// Takes in the answer to a request made at `started`. If it says
    /// nothing new, the page is left as it is.
    fn arrived(
        &mut self,
        page_id: u64,
        key: String,
        result: Result<Loaded<PageData>>,
        started: Instant,
        cx: &mut Context<Self>,
    ) {
        let (mut data, offline) = match result {
            Ok(loaded) => (loaded.data, loaded.offline),
            Err(error) => {
                self.fail(page_id, error, cx);
                cx.notify();
                return;
            }
        };
        for item in data.0.iter_mut().chain(data.1.all_mut()) {
            if let Some((at, state)) = self.edited.get(&item.id)
                && *at + EDIT_GRACE > started
            {
                item.user_data = Some(state.clone());
            }
        }
        if let Some(page) = self.pages.iter_mut().find(|page| page.id == page_id) {
            let news = page.loading || page.offline != offline || page.error.is_some();
            page.loading = false;
            page.offline = offline;
            page.error = None;
            if page.show(&data) || news {
                cx.notify();
            }
        }
        self.remember(key, data);
    }

    fn remember(&mut self, key: String, data: PageData) {
        self.remember_calls += 1;
        self.remembered.insert(key, (self.remember_calls, data));
        if self.remembered.len() > REMEMBERED_PAGES {
            let oldest = self.remembered.iter().min_by_key(|(_, (call, _))| *call);
            if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
                self.remembered.remove(&oldest);
            }
        }
    }

    /// Applies `change` to every copy of an item held by the open pages
    /// and those remembered.
    fn update_item(&mut self, item_id: &str, change: impl Fn(&mut Item)) {
        let open = self
            .pages
            .iter_mut()
            .map(|page| (&mut page.item, &mut page.content));
        let remembered = self
            .remembered
            .values_mut()
            .map(|(_, (item, content))| (item, content));
        for (about, content) in open.chain(remembered) {
            for item in about.iter_mut().chain(content.all_mut()) {
                if item.id == item_id {
                    change(item);
                    if let Some(state) = &item.user_data {
                        let edit = (Instant::now(), state.clone());
                        self.edited.insert(item.id.clone(), edit);
                    }
                }
            }
        }
    }

    /// Marks an item watched or unwatched: on screen now, then in the
    /// saved library and on the server.
    fn set_played(&mut self, item_id: &str, played: bool, cx: &mut Context<Self>) {
        self.update_item(item_id, |item| item.set_played(played));
        if let Some(client) = self.client.clone() {
            let item_id = item_id.to_string();
            cx.background_spawn(async move { library::set_played(&client, &item_id, played) })
                .detach();
        }
        cx.notify();
    }

    /// Whether the view is exactly this sidebar destination: its page with
    /// nothing opened on top of it. Clicking the menu item for the page
    /// already on screen then does nothing, instead of loading it again.
    /// `item_id` tells the libraries apart, which all share one page kind.
    fn showing(&self, kind: &Kind, item_id: Option<&str>) -> bool {
        match self.pages.as_slice() {
            [page] => {
                page.kind == *kind && page.item.as_ref().map(|item| item.id.as_str()) == item_id
            }
            _ => false,
        }
    }

    fn clear_player_error(&mut self, cx: &mut Context<Self>) {
        if self.player.read(cx).error.is_some() {
            self.player.update(cx, |player, _| player.error = None);
        }
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.clear_player_error(cx);
        if self.pages.len() > 1 {
            self.pages.pop();
            cx.notify();
        }
    }

    /// Whether the pages are what the window shows, rather than the login
    /// or a video.
    fn browsing(&self, cx: &App) -> bool {
        let video = self.show_video && self.player.read(cx).is_video();
        self.client.is_some() && !self.restoring && !video
    }

    /// For the shortcut and the menu: one page back.
    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.browsing(cx) {
            self.back(cx);
        }
    }

    /// For the shortcut and the menu: puts the cursor into the search field.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browsing(cx) {
            let search = self.search.read(cx).focus_handle();
            window.focus(&search, cx);
        }
    }

    /// For the shortcut and the menu: opens the settings.
    pub fn show_settings(&mut self, cx: &mut Context<Self>) {
        if self.browsing(cx) && !self.showing(&Kind::Settings, None) {
            self.open_settings(cx);
        }
    }

    /// For the shortcut and the menu: closes the window, and with it the
    /// app. Nothing asks the window whether it may close here, so what that
    /// would have saved is saved here.
    pub fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.player.read(cx).save_progress_now();
        window.remove_window();
    }

    fn open_home(&mut self, cx: &mut Context<Self>) {
        self.close_pages(cx);
        let id = self.page(cx, Kind::Home, "Home", None);
        let data = |sections| {
            let content = Content {
                sections,
                ..Content::default()
            };
            (None, content)
        };
        self.load(
            id,
            "home".to_string(),
            cx,
            move || library::saved_home().map(data),
            move |client| Ok(library::home(&client)?.map(data)),
        );
        cx.notify();
    }

    fn open_library(&mut self, view: &Item, root: bool, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if root {
            self.close_pages(cx);
        }
        let id = self.page(cx, Kind::Grid, &view.name, Some(view.clone()));
        let view = view.clone();
        let key = format!("library:{}", view.id);
        let mut known = self.show_remembered(id, &key);
        cx.spawn(async move |this, cx| {
            if !known {
                let view_id = view.id.clone();
                let saved = cx.background_spawn(async move { library::saved_library(&view_id) });
                if let Some(items) = saved.await {
                    known = true;
                    let data = (None, Content::of_items(items));
                    let _ = this.update(cx, |this, cx| this.show_saved(id, &data, cx));
                }
            }
            // It comes in pages. With nothing to show yet each is added as
            // it arrives; otherwise all are compared with what is shown.
            let started = Instant::now();
            let mut all = Vec::new();
            loop {
                let start = all.len();
                let fetch = cx.background_spawn({
                    let (client, view) = (client.clone(), view.clone());
                    async move { library::library_page(&client, &view, start, 300) }
                });
                let (items, total, offline) = match fetch.await {
                    Ok(loaded) => (loaded.data.0, loaded.data.1, loaded.offline),
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.arrived(id, key, Err(error), started, cx)
                        });
                        break;
                    }
                };
                // The connection was lost half-way: what there is stays.
                let cut_off = offline && start > 0;
                let more = !items.is_empty() && start + items.len() < total;
                all.extend(items);
                if !more && !cut_off {
                    let data = (None, Content::of_items(all));
                    let loaded = Loaded { data, offline };
                    let _ = this.update(cx, |this, cx| {
                        this.arrived(id, key, Ok(loaded), started, cx)
                    });
                    break;
                }
                let open = this.update(cx, |this, cx| {
                    let Some(page) = this.pages.iter_mut().find(|p| p.id == id) else {
                        return false;
                    };
                    if !known {
                        page.content.items.extend_from_slice(&all[start..]);
                    }
                    if cut_off {
                        page.loading = false;
                        page.offline = true;
                    }
                    cx.notify();
                    true
                });
                if cut_off || !matches!(open, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Searches shortly after the last change to the field. Emptying it
    /// leaves the page as it is.
    fn search_changed(&mut self, cx: &mut Context<Self>) {
        self.search_edits += 1;
        let edit = self.search_edits;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if this.search_edits == edit {
                    this.search_now(cx);
                }
            });
        })
        .detach();
    }

    /// Searches for what is in the field. The results before stay on
    /// screen until the new ones are there.
    fn search_now(&mut self, cx: &mut Context<Self>) {
        self.search_edits += 1;
        let term = self.search.read(cx).text().trim().to_string();
        if term.is_empty() {
            return;
        }
        let id = if let Some(shown) = &mut self.searching {
            // Back from anything opened from the results.
            self.pages.truncate(1);
            cx.notify();
            if *shown == term && self.pages[0].error.is_none() {
                return;
            }
            *shown = term.clone();
            self.pages[0].loading = true;
            self.pages[0].id
        } else {
            self.pages.clear();
            self.searching = Some(term.clone());
            self.page(cx, Kind::Grid, "Search", None)
        };
        let Some(client) = self.client.clone() else {
            return;
        };
        let work = cx.background_spawn({
            let term = term.clone();
            async move { library::search(&client, &term) }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                // Another search has taken over.
                if this.searching.as_ref() != Some(&term) {
                    return;
                }
                let Some(page) = this.pages.iter_mut().find(|p| p.id == id) else {
                    return;
                };
                page.title = format!("Results for \"{term}\"");
                page.loading = false;
                page.error = None;
                page.content.items.clear();
                page.scroll.scroll_to_item(0, ScrollStrategy::Top);
                match result {
                    Ok(loaded) => {
                        page.offline = loaded.offline;
                        page.content.items = loaded.data;
                    }
                    Err(error) => this.fail(id, error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_downloads(&mut self, cx: &mut Context<Self>) {
        self.close_pages(cx);
        self.page(cx, Kind::Downloads, "Downloads", None);
        cx.notify();
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.close_pages(cx);
        self.page(cx, Kind::Settings, "Settings", None);
        // The subtitle preview runs a small player of its own, so it only
        // exists while this page is open.
        let preview = cx.new(|cx| Preview::new(&self.config.subtitle_style, cx));
        let redraw = cx.observe(&preview, |_, _, cx| cx.notify());
        self.preview = Some((preview, redraw));
        self.refresh_stats(cx);
        cx.notify();
    }

    /// Recounts saved items and poster files in the background.
    fn refresh_stats(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async move {
            let (posters, poster_bytes) = images::disk_usage();
            Stats {
                items: store::item_count(),
                last_sync: library::last_sync(),
                posters,
                poster_bytes,
            }
        });
        cx.spawn(async move |this, cx| {
            let stats = work.await;
            let _ = this.update(cx, |this, cx| {
                this.stats = Some(stats);
                cx.notify();
            });
        })
        .detach();
    }

    fn set_download_dir(&mut self, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        self.config.download_dir = dir;
        self.config.save_download_dir();
        let dir = self.config.download_dir();
        self.downloads.update(cx, |downloads, cx| {
            downloads.set_dir(dir);
            cx.notify();
        });
        cx.notify();
    }

    /// Sets the preferred audio language for playback and for the single
    /// audio track of converted downloads.
    fn set_audio_language(&mut self, code: Option<&'static str>, cx: &mut Context<Self>) {
        self.config.audio_language = code.map(String::from);
        self.config.save_audio_language();
        let language = self.config.audio_language();
        self.player
            .update(cx, |player, _| player.set_audio_language(language));
        self.downloads
            .update(cx, |downloads, _| downloads.set_audio_language(language));
        cx.notify();
    }

    /// Changes the subtitle look, keeps it in range, saves it and applies
    /// it to the player straight away.
    fn update_subtitle_style(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut SubtitleStyle),
    ) {
        let style = &mut self.config.subtitle_style;
        change(style);
        style.clamp();
        let style = style.clone();
        self.config.save_subtitle_style();
        self.player
            .update(cx, |player, _| player.set_subtitle_style(&style));
        if let Some((preview, _)) = &self.preview {
            preview.read(cx).set_style(&style);
        }
        cx.notify();
    }

    /// A value with a button on each side to lower and raise it.
    fn stepper(
        &self,
        id: &'static str,
        value: String,
        lower: fn(&mut SubtitleStyle),
        raise: fn(&mut SubtitleStyle),
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(
                button(format!("{id}-lower"), "−").on_click(
                    cx.listener(move |this, _, _, cx| this.update_subtitle_style(cx, lower)),
                ),
            )
            .child(div().w(px(48.)).flex().justify_center().child(value))
            .child(
                button(format!("{id}-raise"), "+").on_click(
                    cx.listener(move |this, _, _, cx| this.update_subtitle_style(cx, raise)),
                ),
            )
    }

    /// A row of colour dots to choose from; the current one has a ring.
    fn swatches(
        &self,
        id: &'static str,
        current: u32,
        pick: fn(&mut SubtitleStyle, u32),
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div().flex().flex_none().items_center().gap_2();
        for colour in SWATCHES {
            row = row.child(
                div()
                    .id(SharedString::from(format!("{id}-{colour:06x}")))
                    .size(px(22.))
                    .rounded_full()
                    .bg(rgb(colour))
                    .border_2()
                    .border_color(rgb(if colour == current { ACCENT } else { 0x3a4050 }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_subtitle_style(cx, |style| pick(style, colour))
                    })),
            );
        }
        row
    }

    fn set_download_quality(&mut self, quality: Quality, cx: &mut Context<Self>) {
        self.config.download_quality = quality;
        self.config.save_download_quality();
        self.downloads
            .update(cx, |downloads, _| downloads.set_quality(quality));
        cx.notify();
    }

    fn set_speed_unit(&mut self, unit: SpeedUnit, cx: &mut Context<Self>) {
        self.config.speed_unit = unit;
        self.config.save_speed_unit();
        cx.notify();
    }

    fn choose_download_dir(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use this folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.set_download_dir(Some(dir), cx));
            }
        })
        .detach();
    }

    fn clear_saved_library(&mut self, cx: &mut Context<Self>) {
        store::clear_library();
        store::set_setting("last_sync", None);
        self.remembered.clear();
        self.refresh_stats(cx);
    }

    fn clear_posters(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async move { images::clear_disk() });
        cx.spawn(async move |this, cx| {
            work.await;
            let _ = this.update(cx, |this, cx| this.refresh_stats(cx));
        })
        .detach();
    }

    fn open_item(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        let target = item.clone();
        match item.kind.as_str() {
            "Series" => {
                let id = self.page(cx, Kind::Series, &item.name, Some(target.clone()));
                let series_id = target.id.clone();
                self.load(
                    id,
                    format!("series:{}", target.id),
                    cx,
                    move || {
                        let content = Content {
                            seasons: library::saved_seasons(&series_id)?,
                            items: library::saved_episodes(&series_id, None)?,
                            ..Content::default()
                        };
                        Some((None, content))
                    },
                    move |client| {
                        let seasons = library::seasons(&client, &target.id)?;
                        // Every episode: for the counts beside the seasons
                        // and for playing the show from here.
                        let episodes = library::episodes(&client, &target.id, None)?;
                        let content = Content {
                            seasons: seasons.data,
                            items: episodes.data,
                            ..Content::default()
                        };
                        Ok(Loaded {
                            offline: seasons.offline || episodes.offline,
                            data: (full_item(&client, &target), content),
                        })
                    },
                );
            }
            "Season" => {
                let id = self.page(cx, Kind::Season, &item.name, Some(target.clone()));
                let season_id = target.id.clone();
                let series_id = target.series_id.clone().unwrap_or_default();
                let saved_in = series_id.clone();
                self.load(
                    id,
                    format!("season:{}", target.id),
                    cx,
                    move || {
                        let episodes = library::saved_episodes(&saved_in, Some(&season_id))?;
                        Some((None, Content::of_items(episodes)))
                    },
                    move |client| {
                        let episodes = library::episodes(&client, &series_id, Some(&target.id))?;
                        Ok(episodes.map(|episodes| {
                            let season = full_item(&client, &target);
                            (season, Content::of_items(episodes))
                        }))
                    },
                );
            }
            "MusicAlbum" => {
                let id = self.page(cx, Kind::Album, &item.name, Some(target.clone()));
                let album_id = target.id.clone();
                self.load(
                    id,
                    format!("album:{}", target.id),
                    cx,
                    move || Some((None, Content::of_items(library::saved_album(&album_id)?))),
                    move |client| {
                        let tracks = library::album_tracks(&client, &target.id)?;
                        Ok(tracks.map(|tracks| (None, Content::of_items(tracks))))
                    },
                );
            }
            "MusicArtist" => {
                let id = self.page(cx, Kind::Grid, &item.name, Some(target.clone()));
                self.load(
                    id,
                    format!("artist:{}", target.id),
                    cx,
                    || None,
                    move |client| {
                        let albums = client.artist_albums(&target.id)?;
                        Ok(Loaded {
                            data: (None, Content::of_items(albums)),
                            offline: false,
                        })
                    },
                );
            }
            "Audio" => self.play(vec![target], 0, false, window, cx),
            _ if item.is_video() => {
                self.page(cx, Kind::Detail, &item.name, Some(target));
            }
            _ => self.open_library(item, false, cx),
        }
        cx.notify();
    }

    /// How much of a set of episodes or tracks is downloaded.
    fn saved<'a>(&self, items: impl Iterator<Item = &'a Item>, cx: &App) -> Saved {
        let downloads = self.downloads.read(cx);
        let mut have = Saved::default();
        for item in items {
            have.total += 1;
            match downloads.get(&item.id).map(|download| &download.state) {
                Some(State::Done) => have.saved += 1,
                Some(State::Active | State::Queued) => have.waiting += 1,
                _ => {}
            }
        }
        have
    }

    /// Goes up from an episode to its season, or from either to the show.
    /// If that page is already open further down, returns to it instead
    /// of opening it a second time.
    fn open_parent(&mut self, parent: &Item, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.pages.iter().rposition(|page| {
            matches!(page.kind, Kind::Series | Kind::Season)
                && page.item.as_ref().is_some_and(|item| item.id == parent.id)
        });
        match open {
            Some(index) => {
                self.clear_player_error(cx);
                self.pages.truncate(index + 1);
                cx.notify();
            }
            None => self.open_item(parent, window, cx),
        }
    }

    /// The path above an episode or a season, as links: the show, then for
    /// an episode its season. `quiet` links only stand out when pointed at.
    fn render_parents(&self, item: &Item, quiet: bool, cx: &mut Context<Self>) -> Option<Div> {
        let (series, season) = parents(item);
        let series = series?;
        let link = |id: &'static str, parent: Item, cx: &mut Context<Self>| {
            div()
                .id(id)
                .cursor_pointer()
                .text_color(rgb(if quiet { MUTED } else { ACCENT }))
                .hover(move |style| style.text_color(rgb(if quiet { ACCENT } else { 0x5cc8f0 })))
                .child(parent.name.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    // Not also a click on the row it may be in.
                    cx.stop_propagation();
                    this.open_parent(&parent, window, cx)
                }))
        };
        let separator = || div().flex_none().text_color(rgb(MUTED)).child("›");
        let mut path = div().flex().items_center().gap_2().child(
            // The one to be cut short when there is little room.
            link("parent-series", series, cx).min_w(px(0.)).truncate(),
        );
        if let Some(season) = season {
            path = path
                .child(separator())
                .child(link("parent-season", season, cx).flex_none());
        }
        if let Some(episode) = episode_label(item) {
            path = path
                .child(separator())
                .child(div().flex_none().text_color(rgb(MUTED)).child(episode));
        }
        Some(path)
    }

    /// An item's name, which opens its page, with links to what it belongs
    /// to below. Tracks have no page, so theirs is only text.
    fn linked_name(&self, item: &Item, cx: &mut Context<Self>) -> (Div, Div) {
        let target = item.clone();
        let name = div()
            .id("name")
            .min_w(px(0.))
            .truncate()
            .child(item.name.clone())
            .when(item.is_video(), |name| {
                name.cursor_pointer()
                    .hover(|style| style.text_color(rgb(ACCENT)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        // The library's copy knows what was watched since.
                        let saved = library::saved_item(&target.id);
                        this.open_item(saved.as_ref().unwrap_or(&target), window, cx)
                    }))
            });
        let below = self.render_parents(item, true, cx).unwrap_or_else(|| {
            div()
                .text_color(rgb(MUTED))
                .truncate()
                .child(item.subtitle())
        });
        // In a row of its own, so that only the text itself is the link.
        (div().flex().child(name), below)
    }

    // ---- playback ------------------------------------------------------

    fn play(
        &mut self,
        items: Vec<Item>,
        index: usize,
        resume: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(client), Some(first)) = (self.client.clone(), items.get(index).cloned()) else {
            return;
        };
        // The player swaps in the downloaded file, if there is one, when
        // each track starts.
        let queue: Vec<Track> = items
            .into_iter()
            .map(|item| Track {
                stream: client.stream_url(&item),
                item,
            })
            .collect();
        let start = if resume { first.resume_secs() } else { 0.0 };
        self.player
            .update(cx, |player, cx| player.play(queue, index, start, cx));
        // Playback may have been refused, e.g. offline without a download.
        if first.is_video() && self.player.read(cx).active {
            self.show_video(window, cx);
        }
    }

    /// What to play for an item opened from a list: the whole list, from
    /// that item on. Otherwise just the item.
    fn with_following(&self, item: &Item) -> (Vec<Item>, usize) {
        let list = self.pages.iter().rev().nth(1);
        let list = list.filter(|page| matches!(page.kind, Kind::Season | Kind::Series));
        list.and_then(|page| {
            let items = &page.content.items;
            let index = items.iter().position(|other| other.id == item.id)?;
            Some((items.clone(), index))
        })
        .unwrap_or_else(|| (vec![item.clone()], 0))
    }

    fn show_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_video = true;
        self.controls_until = Instant::now() + Duration::from_secs(3);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn close_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.track_menu = None;
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.show_video = false;
        self.player.update(cx, |player, cx| player.stop(cx));
        cx.notify();
    }

    fn change_volume(&mut self, delta: f64, cx: &mut Context<Self>) {
        let volume = self.player.update(cx, |player, cx| {
            player.set_volume(player.volume + delta, cx);
            player.volume
        });
        self.config.volume = Some(volume);
        self.config.save_volume();
        self.osd = Some((
            format!("Volume {volume:.0}%"),
            Instant::now() + Duration::from_secs(2),
        ));
    }

    fn cycle(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        let label = self.player.update(cx, |player, _| player.cycle_track(kind));
        let name = if kind == "sub" { "Subtitles" } else { "Audio" };
        self.osd = Some((
            format!("{name}: {label}"),
            Instant::now() + Duration::from_secs(2),
        ));
        cx.notify();
    }

    fn video_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.controls_until = Instant::now() + Duration::from_secs(3);
        let player = self.player.clone();
        match event.keystroke.key.as_str() {
            "space" => player.update(cx, |p, cx| p.toggle_pause(cx)),
            "left" => player.update(cx, |p, cx| p.seek_by(-10.0, cx)),
            "right" => player.update(cx, |p, cx| p.seek_by(30.0, cx)),
            "up" => self.change_volume(5.0, cx),
            "down" => self.change_volume(-5.0, cx),
            "f" => window.toggle_fullscreen(),
            "s" => self.cycle("sub", cx),
            "a" => self.cycle("audio", cx),
            "escape" if self.track_menu.is_some() => self.track_menu = None,
            "escape" if window.is_fullscreen() => window.toggle_fullscreen(),
            "escape" => self.close_video(window, cx),
            _ => return,
        }
        cx.notify();
    }

    fn seek_click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let width = f32::from(window.viewport_size().width);
        let x = f32::from(event.position.x);
        let fraction = ((x - SEEK_PAD) / (width - 2. * SEEK_PAD)).clamp(0., 1.) as f64;
        self.player.update(cx, |player, cx| {
            player.seek_to(fraction * player.duration, cx)
        });
    }

    /// The page body only scrolls while the cursor is over it. This forwards
    /// wheel events from the rest of the content pane (the padding around
    /// the body and the title row) so the page scrolls from there too.
    fn scroll_outside_body(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.pages.last() else {
            return;
        };
        let handle = if page.kind == Kind::Grid {
            page.scroll.0.borrow().base_handle.clone()
        } else {
            page.body.clone()
        };
        if handle.bounds().contains(&event.position) {
            return; // The body handles this one itself.
        }
        let delta = event.delta.pixel_delta(window.line_height());
        let mut offset = handle.offset();
        let lowest = -handle.max_offset().y;
        offset.y = (offset.y + delta.y).clamp(lowest.min(px(0.)), px(0.));
        handle.set_offset(offset);
        cx.notify();
    }

    // ---- dragging in the download queue --------------------------------

    /// Ids of the rows in the queue, top to bottom.
    fn queue_ids(&self, cx: &App) -> Vec<String> {
        let downloads = self.downloads.read(cx);
        let current = downloads.activity().map(|activity| activity.item.id);
        downloads
            .list
            .iter()
            .filter(|d| d.state == State::Queued && Some(&d.item.id) != current.as_ref())
            .map(|d| d.item.id.clone())
            .collect()
    }

    /// The pointer moved with a queue row on it. `event.bounds` is the
    /// whole queue.
    fn queue_dragged(
        &mut self,
        event: &DragMoveEvent<QueueDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = event.drag(cx).item.id.clone();
        let Some(from) = self.queue_ids(cx).iter().position(|row| *row == id) else {
            return; // Its download has started in the meantime.
        };
        let top = event.bounds.top() - self.body_scroll.offset().y;
        let dragging = match self.dragging.take().filter(|dragging| dragging.id == id) {
            Some(dragging) => dragging,
            None => Dragging {
                id,
                y: 0.,
                top: 0.,
                slot: from,
                before: from,
                moves: 0,
                scrolling: false,
            },
        };
        self.dragging = Some(Dragging {
            y: f32::from(event.event.position.y),
            top: f32::from(top),
            ..dragging
        });
        self.update_slot(cx);
        self.scroll_at_edge(cx);
        cx.notify();
    }

    /// Finds the place in the queue the pointer is at.
    fn update_slot(&mut self, cx: &mut Context<Self>) {
        let rows = self.queue_ids(cx).len();
        let offset = f32::from(self.body_scroll.offset().y);
        if let Some(dragging) = &mut self.dragging {
            let slot = slot_at(dragging.y - dragging.top - offset, rows);
            if slot != dragging.slot {
                dragging.before = dragging.slot;
                dragging.slot = slot;
                dragging.moves += 1;
            }
        }
    }

    /// Keeps scrolling for as long as a row is held near the top or bottom
    /// of the list, also while the pointer rests.
    fn scroll_at_edge(&mut self, cx: &mut Context<Self>) {
        match &mut self.dragging {
            Some(dragging) if !dragging.scrolling => dragging.scrolling = true,
            _ => return,
        }
        cx.spawn(async move |this, cx| {
            loop {
                let scrolled = this.update(cx, |this, cx| {
                    let more = this.scroll_step(cx);
                    if let Some(dragging) = &mut this.dragging {
                        dragging.scrolling = more;
                    }
                    more
                });
                if !matches!(scrolled, Ok(true)) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
        })
        .detach();
    }

    /// Scrolls a little, and says whether there was anything to scroll.
    fn scroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(dragging) = self.dragging.as_ref().filter(|_| cx.has_active_drag()) else {
            return false;
        };
        let list = self.body_scroll.bounds();
        let speed = edge_speed(dragging.y, list.top().into(), list.bottom().into());
        let before = self.body_scroll.offset();
        let mut offset = before;
        let lowest = -self.body_scroll.max_offset().y;
        offset.y = (offset.y - px(speed)).clamp(lowest.min(px(0.)), px(0.));
        if offset.y == before.y {
            return false;
        }
        self.body_scroll.set_offset(offset);
        self.update_slot(cx);
        cx.notify();
        true
    }

    /// Puts the dragged row in the place that was made for it.
    fn queue_dropped(&mut self, drag: &QueueDrag, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(dragging) = self.dragging.take()
            && let Some(onto) = self.queue_ids(cx).get(dragging.slot)
        {
            self.downloads.update(cx, |downloads, cx| {
                downloads.move_queued(&drag.item.id, onto, cx)
            });
        }
        cx.notify();
    }

    // ---- rendering -----------------------------------------------------

    fn seek_bar(&self, position: f64, duration: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let fraction = if duration > 0.0 {
            (position / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        div()
            .id("seek")
            .w_full()
            .h(px(14.))
            .px(px(SEEK_PAD))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::seek_click))
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(rgba(0xffffff30))
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .w(relative(fraction))
                            .bg(rgb(ACCENT)),
                    ),
            )
    }

    /// What the download of an item is doing, in a word, and its colour.
    fn download_label(&self, item: &Item, cx: &App) -> Option<(String, u32)> {
        let download = self.downloads.read(cx).get(&item.id)?;
        Some(match &download.state {
            State::Queued => ("Queued".into(), MUTED),
            State::Active => (format!("{:.0}%", download.fraction() * 100.), ACCENT),
            State::Done => ("Saved".into(), MUTED),
            State::Failed(error) => (format!("Failed: {error}"), MUTED),
        })
    }

    fn retry_button(&self, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let item = item.clone();
        icon_button(format!("dl-retry-{}", item.id), assets::RETRY, "Try again").on_click(
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.downloads
                    .update(cx, |downloads, cx| downloads.enqueue(&item, cx))
            }),
        )
    }

    /// The download controls on an item's own page: a button to download
    /// it or, once that is under way or done, how it stands and a button
    /// to take it off again.
    fn download_controls(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let controls = div().min_w(px(0.)).flex().items_center().gap_3();
        let Some((label, color)) = self.download_label(item, cx) else {
            let target = item.clone();
            return controls.child(
                action_button("download", assets::DOWNLOAD, "Download", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.downloads
                            .update(cx, |downloads, cx| downloads.enqueue(&target, cx))
                    }),
                ),
            );
        };
        let (begun, failed, fraction) = match self.downloads.read(cx).get(&item.id) {
            Some(download) => {
                let fraction = download.fraction();
                let begun = match download.state {
                    State::Active => true,
                    State::Queued => fraction > 0.0,
                    _ => false,
                };
                (begun, matches!(download.state, State::Failed(_)), fraction)
            }
            None => (false, false, 0.0),
        };
        controls
            .pl_1()
            .when(begun, |controls| {
                controls.child(progress_bar(fraction).w(px(160.)))
            })
            .child(
                div()
                    // As wide as "100%", so that the button stays put.
                    .min_w(px(if begun { 40. } else { 0. }))
                    .truncate()
                    .text_color(rgb(color))
                    .child(label),
            )
            .when(failed, |controls| {
                controls.child(self.retry_button(item, cx))
            })
            .child(self.download_action(item, cx))
    }

    /// How an item's download stands, for a row: empty if there is none,
    /// and a button to try again if it failed.
    fn download_status(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let failed = matches!(
            self.downloads.read(cx).get(&item.id).map(|d| &d.state),
            Some(State::Failed(_))
        );
        let cell = div()
            .w(px(DOWNLOAD_STATUS_W))
            .flex_none()
            .flex()
            .justify_end()
            .text_xs();
        match self.download_label(item, cx) {
            _ if failed => cell.child(self.retry_button(item, cx)),
            Some((label, color)) => cell.text_color(rgb(color)).child(label),
            None => cell,
        }
    }

    /// The button at the end of a row: downloads the item or, once that
    /// is under way or done, takes it off again.
    fn download_action(&self, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = self.downloads.read(cx).get(&item.id).map(|d| &d.state);
        let remove = state.is_some();
        let (icon, tip) = match state {
            None => (assets::DOWNLOAD, "Download"),
            Some(State::Queued) => (assets::CLOSE, "Remove from the queue"),
            Some(State::Active) => (assets::CLOSE, "Cancel the download"),
            Some(State::Done) => (assets::CLOSE, "Delete the download"),
            Some(State::Failed(_)) => (assets::CLOSE, "Remove"),
        };
        let item = item.clone();
        icon_button(format!("dl-{}", item.id), icon, tip).on_click(cx.listener(
            move |this, _, _, cx| {
                cx.stop_propagation();
                this.downloads.update(cx, |downloads, cx| {
                    if remove {
                        downloads.remove(&item.id, cx)
                    } else {
                        downloads.enqueue(&item, cx)
                    }
                })
            },
        ))
    }

    fn render_login(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(380.))
                    .p_6()
                    .rounded_lg()
                    .bg(rgb(PANEL))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_xl().child("Connect to Jellyfin"))
                    .child(self.server.clone())
                    .child(self.username.clone())
                    .child(self.password.clone())
                    .when_some(self.login_error.clone(), |form, error| {
                        form.child(div().text_color(rgb(0xff6b6b)).child(error))
                    })
                    .child(
                        primary(
                            "login",
                            if self.busy {
                                "Signing in…"
                            } else {
                                "Sign in"
                            },
                        )
                        .flex()
                        .justify_center()
                        .on_click(cx.listener(|this, _, _, cx| this.login(cx))),
                    ),
            )
            .into_any_element()
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let entry = |id: SharedString, label: String| {
            div()
                .id(id)
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(HOVER)))
                .truncate()
                .child(label)
        };
        let mut sidebar = div()
            .w(px(SIDEBAR_W))
            .h_full()
            .flex_none()
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .bg(rgb(PANEL))
            .child(div().pb_2().child(self.search.clone()))
            .child(
                entry("nav-home".into(), "Home".into()).on_click(cx.listener(|this, _, _, cx| {
                    if !this.showing(&Kind::Home, None) {
                        this.open_home(cx)
                    }
                })),
            );
        for view in self.views.clone() {
            let label = view.name.clone();
            sidebar = sidebar.child(entry(format!("nav-{}", view.id).into(), label).on_click(
                cx.listener(move |this, _, _, cx| {
                    if !this.showing(&Kind::Grid, Some(&view.id)) {
                        this.open_library(&view, true, cx)
                    }
                }),
            ));
        }
        let active = self
            .downloads
            .read(cx)
            .list
            .iter()
            .filter(|d| matches!(d.state, State::Active | State::Queued))
            .count();
        let downloads_label = if active > 0 {
            format!("Downloads ({active})")
        } else {
            "Downloads".to_string()
        };
        sidebar
            .child(
                entry("nav-downloads".into(), downloads_label).on_click(cx.listener(
                    |this, _, _, cx| {
                        if !this.showing(&Kind::Downloads, None) {
                            this.open_downloads(cx)
                        }
                    },
                )),
            )
            .child(div().flex_1())
            .when(self.syncing, |sidebar| {
                sidebar.child(
                    div()
                        .px_3()
                        .pb_1()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child("Saving library for offline…"),
                )
            })
            .child(
                div()
                    .px_3()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .truncate()
                    .child(self.config.username.clone()),
            )
            .child(
                entry("nav-settings".into(), "Settings".into())
                    .text_color(rgb(MUTED))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.showing(&Kind::Settings, None) {
                            this.open_settings(cx)
                        }
                    })),
            )
            .child(
                entry("nav-logout".into(), "Sign out".into())
                    .text_color(rgb(MUTED))
                    .on_click(cx.listener(|this, _, _, cx| this.logout(cx))),
            )
    }

    /// The library of films or shows on screen, which can be filtered and
    /// sorted.
    fn filterable(&self) -> Option<&Item> {
        let page = self.pages.last().filter(|page| page.kind == Kind::Grid)?;
        page.item
            .as_ref()
            .filter(|view| matches!(view.collection_type.as_deref(), Some("movies" | "tvshows")))
    }

    /// Which of a page's items to list, by their place in it, sorted.
    fn shown(&self, page: &Page, cx: &App) -> Vec<usize> {
        let mut places = self.filtered(page, cx);
        let sort = page.item.as_ref().and_then(|v| self.sorts.get(&v.id));
        if let Some(sort) = sort {
            sort.apply(&page.content.items, &mut places);
        }
        places
    }

    /// Which of a page's items the filter leaves, by their place in it.
    fn filtered(&self, page: &Page, cx: &App) -> Vec<usize> {
        let filter = page.item.as_ref().and_then(|v| self.filters.get(&v.id));
        let Some(filter) = filter.filter(|filter| !filter.is_empty()) else {
            return (0..page.content.items.len()).collect();
        };
        // A show counts as downloaded if any of its episodes is.
        let downloads = self.downloads.read(cx);
        let saved: HashSet<&String> = downloads
            .list
            .iter()
            .filter(|d| filter.downloaded && d.state == State::Done)
            .flat_map(|d| [Some(&d.item.id), d.item.series_id.as_ref()])
            .flatten()
            .collect();
        let matches = |item: &Item| filter.matches(item, saved.contains(&item.id));
        (0..page.content.items.len())
            .filter(|index| matches(&page.content.items[*index]))
            .collect()
    }

    fn change_filter(&mut self, change: impl FnOnce(&mut Filter), cx: &mut Context<Self>) {
        let Some(id) = self.filterable().map(|view| view.id.clone()) else {
            return;
        };
        change(self.filters.entry(id).or_default());
        if let Some(page) = self.pages.last() {
            page.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    fn change_sort(&mut self, by: SortBy, cx: &mut Context<Self>) {
        let Some(id) = self.filterable().map(|view| view.id.clone()) else {
            return;
        };
        let sort = self.sorts.entry(id).or_default();
        *sort = sort.pick(by);
        if let Ok(json) = serde_json::to_string(&self.sorts) {
            store::set_setting(SORTS_SETTING, Some(&json));
        }
        if let Some(page) = self.pages.last() {
            page.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// Lists the choices for one filter, with the one made, at `place`,
    /// in view.
    fn open_filter(&mut self, title: &'static str, place: Option<usize>, cx: &mut Context<Self>) {
        if self.open_filter != Some(title) {
            self.open_filter = Some(title);
            self.filter_scroll = ScrollHandle::new();
            if let Some(place) = place {
                self.filter_scroll.scroll_to_item(place);
            }
            cx.notify();
        }
    }

    /// A button at the top of a library that opens the menu `id`.
    fn library_button(
        &self,
        id: &'static str,
        icon: &'static str,
        tip: &'static str,
        lit: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let button = div()
            .id(id)
            .tip(tip)
            .size(px(ICON_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .hover(|button| button.bg(rgb(HOVER)))
            .when(self.open_menu == Some(id), |button| button.bg(rgb(HOVER)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(id, cx)))
            .child(svg().path(icon).size(px(18.)).text_color(rgb(if lit {
                ACCENT
            } else {
                MUTED
            })));
        div().relative().flex_none().child(button)
    }

    /// Puts an open menu below its button.
    fn with_menu(
        &self,
        button: Div,
        id: &'static str,
        menu: impl IntoElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // Covers the window, so that a press outside the menu only closes it
        // and does not also open the film underneath.
        let window_size = window.viewport_size();
        let backdrop = anchored().position(gpui::point(px(0.), px(0.))).child(
            div()
                .w(window_size.width)
                .h(window_size.height)
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.close_menu(id, cx)),
                ),
        );
        let menu = anchored().anchor(Anchor::TopRight).child(menu);
        button.child(deferred(backdrop).with_priority(1)).child(
            div()
                .absolute()
                .right_0()
                .top_full()
                .mt_1()
                .child(deferred(menu).with_priority(2)),
        )
    }

    /// The button to sort a library of films or shows, with its menu. An
    /// arrow shows which way round the current order goes.
    fn render_sort(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        const ID: &str = "sort";
        let view = self.filterable()?;
        let sort = self.sorts.get(&view.id).copied().unwrap_or_default();
        let shows = view.collection_type.as_deref() == Some("tvshows");
        let button = self.library_button(ID, assets::SORT, "Sort", false, cx);
        if self.open_menu != Some(ID) {
            return Some(button);
        }
        let room = f32::from(window.viewport_size().height) - 100.;
        let mut menu = menu_box("sort-menu".into(), SORT_MENU_W, room).p(px(FILTER_PAD));
        for (label, by) in SORTS {
            if shows && by == SortBy::Length {
                continue;
            }
            let arrow = if sort.ascending() { "↑" } else { "↓" };
            menu = menu.child(
                filter_row(format!("sort-{label}"), label)
                    .when(by == sort.by, |row| {
                        row.child(div().flex_none().text_color(rgb(ACCENT)).child(arrow))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.change_sort(by, cx))),
            );
        }
        Some(self.with_menu(button, ID, menu, window, cx))
    }

    /// The button at the top of a library of films or shows that opens
    /// the menu to filter it. It lights up while a filter is set.
    fn render_filters(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        const ID: &str = "filters";
        let view = self.filterable()?;
        let filter = self.filters.get(&view.id).cloned().unwrap_or_default();
        let button = self.library_button(ID, assets::FILTER, "Filter", !filter.is_empty(), cx);
        if self.open_menu != Some(ID) {
            return Some(button);
        }

        // Offer what there is, and always the current choice, which may
        // not have been loaded yet.
        let items = &self.pages.last()?.content.items;
        let mut genres = filter::genres(items);
        genres.extend(filter.genre.clone());
        let mut decades = filter::decades(items);
        decades.extend(filter.decade);
        let watched: &[_] = if view.collection_type.as_deref() == Some("tvshows") {
            &WATCHED_SHOWS
        } else {
            &WATCHED
        };

        let status = watched
            .iter()
            .map(|(label, value)| (label.to_string(), *value));
        let ratings = RATINGS.iter().map(|least| (format!("{least}+"), *least));
        let decades = decades.into_iter().rev();
        let decades = decades.map(|start| (format!("{start}s"), start));
        let genres = genres.into_iter().map(|genre| (genre.clone(), genre));
        let lists = [
            FilterList::new("Status", status, &filter.watched, |f| &mut f.watched, cx),
            FilterList::new("Rating", ratings, &filter.rating, |f| &mut f.rating, cx),
            FilterList::new("Year", decades, &filter.decade, |f| &mut f.decade, cx),
            FilterList::new("Genre", genres, &filter.genre, |f| &mut f.genre, cx),
        ];

        // What the window leaves below the button.
        let room = f32::from(window.viewport_size().height) - 100.;
        let mut menu = menu_box("filter-menu".into(), FILTER_MENU_W, room).p(px(FILTER_PAD));
        let mut open = None;
        for (index, list) in lists.into_iter().enumerate() {
            let title = list.title;
            let is_open = self.open_filter == Some(title);
            let place = list.chosen.as_ref().map(|(place, _)| *place);
            menu = menu.child(
                filter_row(format!("filter-{title}"), title)
                    .when(is_open, |row| row.bg(rgb(HOVER)))
                    .children(list.chosen.clone().map(|(_, chosen)| {
                        div()
                            .max_w(px(110.))
                            .truncate()
                            .text_color(rgb(ACCENT))
                            .child(chosen)
                    }))
                    .child(div().flex_none().text_color(rgb(MUTED)).child("›"))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_filter(title, place, cx)))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.open_filter(title, place, cx);
                        }
                    })),
            );
            if is_open {
                let height = list.height().min(FILTER_LIST_MAX_H).min(room);
                open = Some(
                    menu_box(format!("filter-list-{title}"), FILTER_LIST_W, height)
                        .track_scroll(&self.filter_scroll)
                        .mt(px(list_top(index, height, room)))
                        .p(px(FILTER_PAD))
                        .children(list.rows),
                );
            }
        }
        // These act by themselves, so pointing at them closes the list.
        let no_list = |row: Stateful<Div>, cx: &mut Context<Self>| {
            row.on_hover(cx.listener(|this, over: &bool, _, cx| {
                if *over {
                    this.open_filter = None;
                    cx.notify();
                }
            }))
        };
        let downloaded = filter_row("filter-downloaded".into(), "Downloaded")
            .when(filter.downloaded, |row| row.child(check_mark()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.change_filter(|filter| filter.downloaded = !filter.downloaded, cx)
            }));
        menu = menu.child(no_list(downloaded, cx));
        if !filter.is_empty() {
            let clear = filter_row("filter-clear".into(), "Clear filters")
                .text_color(rgb(MUTED))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.change_filter(|filter| *filter = Filter::default(), cx)
                }));
            menu = menu.child(no_list(clear, cx));
        }

        let menus = div()
            .flex()
            .items_start()
            .gap(px(FILTER_PAD))
            .children(open)
            .child(menu);
        Some(self.with_menu(button, ID, menus, window, cx))
    }

    fn render_grid(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(page) = self.pages.last() else {
            return div().into_any_element();
        };
        let cols = self.cols.max(1);
        let shown = self.shown(page, cx);
        let rows = shown.len().div_ceil(cols);
        uniform_list(
            SharedString::from(format!("grid-{}", page.id)),
            rows,
            cx.processor(move |this, range: Range<usize>, _window, cx| {
                let (Some(page), Some(client)) = (this.pages.last(), this.client.clone()) else {
                    return Vec::new();
                };
                let square = !page.content.items.is_empty()
                    && page.content.items.iter().all(|i| i.is_square());
                let rows: Vec<Vec<Item>> = range
                    .map(|row| {
                        let end = ((row + 1) * cols).min(shown.len());
                        shown[(row * cols).min(end)..end]
                            .iter()
                            .filter_map(|index| page.content.items.get(*index).cloned())
                            .collect()
                    })
                    .collect();
                rows.into_iter()
                    .map(|row| {
                        div()
                            .flex()
                            .gap(px(CARD_GAP))
                            .pb(px(CARD_GAP))
                            .children(row.iter().map(|item| card(item, &client, square, cx)))
                    })
                    .collect()
            }),
        )
        .track_scroll(&page.scroll)
        .size_full()
        .into_any_element()
    }

    fn render_home(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (Some(page), Some(client)) = (self.pages.last_mut(), self.client.clone()) else {
            return div().into_any_element();
        };
        let sections = page.content.sections.clone();
        page.rows.resize_with(sections.len(), ScrollHandle::new);
        let rows = page.rows.clone();
        let mut column = div()
            .id("home")
            .size_full()
            .overflow_y_scroll()
            // Vertical only: gpui would otherwise turn a sideways swipe
            // (say, over a card row) into vertical scrolling of the page.
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            .gap(px(HOME_GAP))
            // Room for the last row's scroll bar.
            .pb(px(HOME_GAP));
        for (index, ((title, items), scroll)) in sections.iter().zip(rows).enumerate() {
            let square = items.iter().all(|i| i.is_square());
            let bar = scroll_bar(
                index + 1,
                Axis::Horizontal,
                scroll.clone(),
                self.scroll_grab.clone(),
            )
            .left_0()
            .right_0()
            .bottom(px(-(HOME_GAP + SCROLL_BAR_W) / 2.))
            .h(px(SCROLL_BAR_W));
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_lg().child(title.clone()))
                    .child(
                        div()
                            .relative()
                            .child(
                                div()
                                    .id(("home-row", index))
                                    .flex()
                                    .gap(px(CARD_GAP))
                                    .overflow_x_scroll()
                                    // Without this gpui turns a vertical wheel into a
                                    // sideways scroll of the row under the cursor.
                                    .restrict_scroll_to_axis()
                                    .track_scroll(&scroll)
                                    .children(
                                        items.iter().map(|item| card(item, &client, square, cx)),
                                    ),
                            )
                            .child(bar),
                    ),
            );
        }
        column.into_any_element()
    }

    fn render_header(&self, item: &Item, client: &Client, cx: &mut Context<Self>) -> Div {
        let height = if item.kind == "Episode" || item.is_square() {
            180.
        } else {
            270.
        };
        let width = art_width(item, height);
        let mut facts = Vec::new();
        if let Some(year) = item.production_year {
            facts.push(year.to_string());
        }
        if let Some(runtime) = item.runtime_secs() {
            facts.push(format!("{} min", (runtime / 60.0).round()));
        }
        if let Some(rating) = &item.official_rating {
            facts.push(rating.clone());
        }
        if let Some(rating) = item.community_rating {
            facts.push(format!("★ {rating:.1}"));
        }
        // Episodes and seasons show where they belong as links instead.
        let parents = self.render_parents(item, false, cx);
        let subtitle = match item.kind.as_str() {
            "Episode" | "MusicAlbum" if parents.is_none() => item.subtitle(),
            _ => String::new(),
        };
        div()
            .flex()
            .gap_5()
            .child(
                poster(item, client, width, height, cx)
                    // Always visible here: there is no card to hover.
                    .children(watched_badge(item, None, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_2xl().child(item.name.clone()))
                    .children(parents)
                    .when(!subtitle.is_empty(), |d| {
                        d.child(div().text_color(rgb(MUTED)).child(subtitle))
                    })
                    .child(div().text_color(rgb(MUTED)).child(facts.join("  ·  ")))
                    .when_some(item.overview.clone(), |d, overview| {
                        d.child(div().max_w(px(720.)).line_clamp(8).child(overview))
                    }),
            )
    }

    fn render_detail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (Some(item), Some(client)) = (
            self.pages.last().and_then(|p| p.item.clone()),
            self.client.clone(),
        ) else {
            return div().into_any_element();
        };
        let (queue, index) = self.with_following(&item);
        let resume = item.resume_secs();
        let mut actions = div().flex().items_center().gap_2().pt_2();
        if resume > 10.0 {
            let (queue, index) = (queue.clone(), index);
            actions = actions.child(
                action_button(
                    "resume",
                    assets::PLAY,
                    format!("Resume from {}", clock(resume)),
                    true,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.play(queue.clone(), index, true, window, cx)
                })),
            );
        }
        let play = if resume > 10.0 {
            action_button("play", assets::PLAY, "Play from start", false)
        } else {
            action_button("play", assets::PLAY, "Play", true)
        };
        actions = actions
            .child(play.on_click(cx.listener(move |this, _, window, cx| {
                this.play(queue.clone(), index, false, window, cx)
            })))
            .child(self.download_controls(&item, cx));
        div()
            .id("detail")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            .gap_3()
            .child(self.render_header(&item, &client, cx))
            .child(actions)
            .into_any_element()
    }

    /// Series and album pages: a header plus a list of episodes or tracks.
    fn render_children(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(client) = self.client.clone() else {
            return div().into_any_element();
        };
        let Some(page) = self.pages.last() else {
            return div().into_any_element();
        };
        let Some(item) = page.item.clone() else {
            return div().into_any_element();
        };
        let (items, seasons) = (page.content.items.clone(), page.content.seasons.clone());
        let is_series = page.kind == Kind::Series;
        let is_season = page.kind == Kind::Season;

        let all = items.clone();
        // A show plays on from its first episode not yet watched.
        let start = if is_series {
            all.iter().position(|e| !e.played()).unwrap_or(0)
        } else {
            0
        };
        // One download button per level: the page's own item, whole. It
        // is there while it would still fetch something.
        let have = self.saved(items.iter(), cx);
        let begun = have.saved + have.waiting > 0;
        let download = (!begun || have.saved + have.waiting < have.total).then(|| {
            let what = if begun {
                "the rest"
            } else if is_series {
                "series"
            } else if is_season {
                "season"
            } else {
                "album"
            };
            let whole = item.clone();
            let label = format!("Download {what}");
            action_button("download-all", assets::DOWNLOAD, label, false).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.downloads
                        .update(cx, |downloads, cx| downloads.enqueue(&whole, cx))
                },
            ))
        });
        let status = if have.waiting > 0 {
            Some(format!("Downloading  ·  {} saved", have.label()))
        } else if begun && have.saved == have.total {
            Some("Saved".to_string())
        } else {
            begun.then(|| format!("{} saved", have.label()))
        };
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .pt_2()
            .child(
                action_button("play-all", assets::PLAY, "Play", true).on_click(cx.listener(
                    move |this, _, window, cx| this.play(all.clone(), start, false, window, cx),
                )),
            )
            .children(download)
            .children(status.map(|status| div().pl_1().text_color(rgb(MUTED)).child(status)));

        let column = div()
            .id("children")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            .gap_3()
            .child(self.render_header(&item, &client, cx))
            .child(actions);

        // A show lists its seasons as poster cells; each opens its own
        // page of episodes.
        if is_series {
            let mut list = div().flex().flex_wrap().gap(px(CARD_GAP)).pt_2();
            for mut season in seasons {
                season.series_name.get_or_insert_with(|| item.name.clone());
                season.series_id.get_or_insert_with(|| item.id.clone());
                // A season without art of its own shows the show's.
                if season.series_primary_image_tag.is_none() {
                    season.series_primary_image_tag = item.image_tags.get("Primary").cloned();
                }
                let art = poster(&season, &client, CARD_W, CARD_W * 1.5, cx);
                let episodes: Vec<&Item> = items
                    .iter()
                    .filter(|episode| episode.season_id.as_deref() == Some(season.id.as_str()))
                    .collect();
                let count = match episodes.len() {
                    1 => "1 episode".to_string(),
                    count => format!("{count} episodes"),
                };
                let watched = !episodes.is_empty() && episodes.iter().all(|e| e.played());
                let name = season.name.clone();
                // The season's download button: an arrow until its episodes
                // are queued, then how many are saved, then "Saved".
                let have = self.saved(episodes.iter().copied(), cx);
                let download = if have.total > 0 && have.saved == have.total {
                    div().text_color(rgb(MUTED)).child("Saved")
                } else if have.waiting > 0 {
                    div().text_color(rgb(MUTED)).child(have.label())
                } else {
                    // A season saved in part says so on its button, which
                    // then fetches only what is missing.
                    let label = if have.saved > 0 {
                        have.label()
                    } else {
                        String::new()
                    };
                    let downloads = self.downloads.clone();
                    let whole = season.clone();
                    div().child(
                        action_button(
                            format!("season-dl-{}", season.id),
                            assets::DOWNLOAD,
                            label,
                            false,
                        )
                        .tip(if have.saved > 0 {
                            "Download the rest"
                        } else {
                            "Download season"
                        })
                        .px_2()
                        .py_1()
                        .on_click(move |_, _, cx| {
                            // Not also a click on the cell, which opens
                            // the season.
                            cx.stop_propagation();
                            downloads.update(cx, |downloads, cx| downloads.enqueue(&whole, cx))
                        }),
                    )
                };
                list = list.child(
                    div()
                        .id(SharedString::from(format!("season-{}", season.id)))
                        .w(px(CARD_W))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_item(&season, window, cx)
                        }))
                        .child(art)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().min_w(px(0.)).truncate().child(name))
                                .when(watched, |line| {
                                    line.child(div().text_color(rgb(ACCENT)).child("✓"))
                                }),
                        )
                        // The count and the download button share a line of
                        // fixed height, so cells line up whatever the button
                        // currently says.
                        .child(
                            div()
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .child(div().text_color(rgb(MUTED)).truncate().child(count))
                                .child(div().flex_none().child(download)),
                        ),
                );
            }
            return column.child(list).into_any_element();
        }

        let mut list = div().flex().flex_col();
        for (index, child) in items.iter().enumerate() {
            let queue = items.clone();
            let resume = child.resume_secs() > 10.0;
            let played = child.played();
            let state = if played {
                "✓".to_string()
            } else if let Some(fraction) = child.progress() {
                format!("{:.0}%", fraction * 100.)
            } else if child.is_video() {
                // A faint mark to click for marking the episode watched.
                "○".to_string()
            } else {
                String::new()
            };
            let toggle_id = child.id.clone();
            let can_toggle = child.is_video();
            // Episodes show their still; tracks share the album's cover
            // above and get none.
            let play = cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.play(queue.clone(), index, resume, window, cx)
            });
            let row = list_row(format!("row-{}", child.id))
                .group("row")
                .cursor_pointer();
            // An episode plays from its picture, and the rest of its row
            // opens its page. A track has neither, so its row plays it.
            let (row, art) = if child.kind == "Episode" {
                let target = child.clone();
                let art = play_art(row_art(child, &client, cx), "row")
                    .id(SharedString::from(format!("play-{}", child.id)))
                    .on_click(play);
                let row = row.on_click(
                    cx.listener(move |this, _, window, cx| this.open_item(&target, window, cx)),
                );
                (row, Some(art))
            } else {
                (row.on_click(play), None)
            };
            list = list.child(
                row.child(lead_cell(
                    child
                        .index_number
                        .map(|n| n.to_string())
                        .unwrap_or_default(),
                ))
                .children(art)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .child(child.name.clone()),
                )
                // The columns right of the name have fixed widths, so the
                // runtime stays put when the watched mark or the download
                // button's label changes.
                .child(
                    div()
                        .id(SharedString::from(format!("played-{}", child.id)))
                        .w(px(44.))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .text_color(rgb(if state == "○" { 0x4a5063 } else { ACCENT }))
                        .child(state)
                        // Clicking the mark toggles watched, without
                        // also starting playback of the row.
                        .when(can_toggle, |cell| {
                            cell.tip(watched_tip(played))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.set_played(&toggle_id, !played, cx)
                                }))
                        }),
                )
                .child(runtime_cell(child))
                .child(self.download_status(child, cx))
                .child(self.download_action(child, cx)),
            );
        }
        column.child(list).into_any_element()
    }

    fn render_downloads(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Names matter more than runtimes when there is little room.
        let narrow = window.viewport_size().width < px(NARROW_W);
        let Some(client) = self.client.clone() else {
            return div().into_any_element();
        };
        let downloads = self.downloads.read(cx);
        let paused = downloads.paused();
        let activity = downloads.activity();
        // What is at the top of the page is not listed again below.
        let current = activity.as_ref().map(|activity| activity.item.id.clone());
        let rows: Vec<(Item, State, f32)> = downloads
            .list
            .iter()
            .filter(|d| Some(&d.item.id) != current.as_ref())
            .map(|d| (d.item.clone(), d.state.clone(), d.fraction()))
            .collect();
        let unit = self.config.speed_unit;
        let bars = speed_bars(downloads.speeds());
        // The running download: its picture and name, how fast it comes
        // in, and the buttons to cancel and to pause it.
        let graph = activity.map(|activity| {
            let item = &activity.item;
            let art = poster(item, &client, art_width(item, GRAPH_ART_H), GRAPH_ART_H, cx)
                // In a narrow window the picture gives way to the graph.
                .flex_shrink_1();
            let (name, below) = self.linked_name(item, cx);
            let title = div()
                .flex()
                .gap_4()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(name.text_xl())
                        .child(below),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_end()
                        .child(speed_label(activity.speed, unit))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child(format!("Peak {}", speed_label(activity.peak, unit))),
                        ),
                );
            let graph = div()
                .h(px(100.))
                .flex()
                .items_end()
                .gap(px(2.))
                .border_b_1()
                .border_color(rgb(HOVER))
                .children(bars);
            let progress = progress_label(&activity);
            // The pause is for the whole queue: it stops this download
            // where it is and keeps the rest from starting.
            let (icon, tip) = if paused {
                (assets::PLAY, "Resume")
            } else {
                (assets::PAUSE, "Pause")
            };
            let controls = div()
                .flex()
                .items_center()
                .gap_3()
                .child(progress_bar(activity.fraction).flex_1())
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(MUTED))
                        .child(format!("{:.0}%", activity.fraction * 100.)),
                )
                .child(div().flex_none().text_color(rgb(MUTED)).child(if paused {
                    format!("Paused  ·  {progress}")
                } else {
                    progress
                }))
                .child(self.download_action(item, cx))
                .child(
                    icon_button("downloads-pause", icon, tip).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.downloads
                                .update(cx, |downloads, cx| downloads.set_paused(!paused, cx))
                        },
                    )),
                );
            div()
                .flex_none()
                .mb_3()
                .p_4()
                .rounded_lg()
                .bg(rgb(PANEL))
                // A waiting row dropped here is downloaded now.
                .drag_over::<QueueDrag>(|style, _, _, _| style.bg(rgb(DROP_TARGET)))
                .on_drop(cx.listener(|this, drag: &QueueDrag, _, cx| {
                    this.dragging = None;
                    this.downloads
                        .update(cx, |downloads, cx| downloads.start_now(&drag.item.id, cx))
                }))
                .flex()
                .gap_4()
                .child(art)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(310.))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .child(title)
                        .child(graph)
                        .child(controls),
                )
        });
        let mut column = div()
            .id("downloads")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            // Anywhere on the page: the gap shows where the row will go.
            .on_drop(cx.listener(Self::queue_dropped))
            .children(graph);
        // What is waiting comes first, in the order it will run; those rows
        // can be dragged to change it.
        let (queue, rest): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .partition(|(_, state, _)| *state == State::Queued);
        let queued = queue.len();
        // A drag that ended elsewhere leaves nothing behind.
        if !cx.has_active_drag() {
            self.dragging = None;
        }
        let dragging = self
            .dragging
            .clone()
            .filter(|dragging| queue.iter().any(|(item, _, _)| item.id == dragging.id));
        let (mut queue_rows, mut done_rows) = (Vec::new(), Vec::new());
        let heading = |label: String| {
            div()
                .px_3()
                .pt_2()
                .pb_1()
                .text_color(rgb(MUTED))
                .child(label)
        };
        for (index, (item, state, fraction)) in queue.into_iter().chain(rest).enumerate() {
            if index == queued && (queued > 0 || current.is_some()) {
                done_rows.push(heading("Downloaded".to_string()).into_any_element());
            }
            if dragging.as_ref().is_some_and(|d| d.id == item.id) {
                continue; // It is under the pointer.
            }
            let done = state == State::Done;
            let target = item.clone();
            // Set aside for another download; what it has is kept.
            let begun = state == State::Queued && fraction > 0.0;
            // `download_status` says the rest: queued or saved.
            let status = match &state {
                State::Queued if begun => Some(format!("{:.0}%", fraction * 100.)),
                State::Failed(error) => Some(format!("Failed: {error}")),
                _ => None,
            };
            let grip = if state == State::Queued { "≡" } else { "" };
            let art = row_art(&item, &client, cx);
            let art = if done { play_art(art, "dlrow") } else { art };
            let (name, below) = self.linked_name(&item, cx);
            let row = list_row(format!("dlrow-{}", item.id))
                .group("dlrow")
                .flex_none()
                .when(done, |row| {
                    row.cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // The list holds the item as it was when it
                            // was downloaded; resume from where it is now.
                            let mut item = target.clone();
                            if let Some(state) = store::watch_state(&item.id) {
                                item.user_data = Some(state);
                            }
                            this.play(vec![item], 0, true, window, cx)
                        }))
                })
                .when(state == State::Queued, |row| {
                    let drag = QueueDrag {
                        item: item.clone(),
                        client: client.clone(),
                    };
                    row.h(px(QUEUE_ROW_H))
                        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                })
                .child(lead_cell(grip))
                .child(art)
                // The name gets most of the room it shares with a
                // progress bar.
                .child(
                    div()
                        .flex_1()
                        .flex_grow(3.)
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .child(name)
                        .child(below.text_xs()),
                )
                .when(begun, |row| {
                    row.child(progress_bar(fraction).flex_1().max_w(px(160.)))
                })
                .children(status.map(|status| {
                    div()
                        .max_w(px(260.))
                        .flex_none()
                        .truncate()
                        .text_color(rgb(MUTED))
                        .child(status)
                }))
                .when(!narrow, |row| row.child(runtime_cell(&item)))
                .child(self.download_status(&item, cx))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .gap_2()
                        // Other rows leave its space empty, so that the
                        // columns line up.
                        .child(if state == State::Queued {
                            let id = item.id.clone();
                            icon_button(format!("dlnow-{id}"), assets::ARROW_UP, "Download now")
                                .opacity(0.)
                                .group_hover("dlrow", |style| style.opacity(1.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.downloads
                                        .update(cx, |downloads, cx| downloads.start_now(&id, cx))
                                }))
                                .into_any_element()
                        } else {
                            div().size(px(ICON_BUTTON)).into_any_element()
                        })
                        .child(self.download_action(&item, cx)),
                );
            if state != State::Queued {
                done_rows.push(row.into_any_element());
                continue;
            }
            // Rows between the old and the new gap slide over to their new
            // place.
            let shift = dragging.as_ref().map_or(0, |dragging| {
                let place = |gap: usize| queue_rows.len() + usize::from(queue_rows.len() >= gap);
                place(dragging.before) as i32 - place(dragging.slot) as i32
            });
            queue_rows.push(if shift == 0 {
                row.into_any_element()
            } else {
                let moves = dragging.as_ref().map_or(0, |dragging| dragging.moves);
                row.relative()
                    .with_animation(
                        SharedString::from(format!("make-room-{}-{moves}", item.id)),
                        Animation::new(MAKE_ROOM).with_easing(gpui::ease_out_quint()),
                        move |row, done| row.top(px(shift as f32 * QUEUE_ROW_H * (1. - done))),
                    )
                    .into_any_element()
            });
        }
        if let Some(dragging) = &dragging {
            let gap = div().h(px(QUEUE_ROW_H)).flex_none();
            queue_rows.insert(dragging.slot.min(queue_rows.len()), gap.into_any_element());
        }
        if queued > 0 {
            column = column.child(heading(format!("Queue ({queued})"))).child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .on_drag_move(cx.listener(Self::queue_dragged))
                    .children(queue_rows),
            );
        }
        column = column.children(done_rows);
        column.into_any_element()
    }

    /// For the button of a menu: opens it, or closes it if it is open.
    fn toggle_menu(&mut self, id: &'static str, cx: &mut Context<Self>) {
        // The press that closes an open menu (see `close_menu`) is followed by
        // this click on the same button; do not reopen it then.
        let just_closed = self
            .menu_closed
            .take()
            .is_some_and(|(menu, at)| menu == id && at.elapsed() < MENU_REOPEN_GUARD);
        self.open_menu = (!just_closed).then_some(id);
        self.open_filter = None;
        cx.notify();
    }

    /// For a press outside the open menu.
    fn close_menu(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.menu_closed = Some((id, Instant::now()));
        cx.notify();
    }

    /// A button showing the current choice that opens a menu of `options`
    /// below it. Only one menu is open at a time; clicking outside closes it.
    fn dropdown<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        options: &'static [(&'static str, T)],
        current: T,
        on_pick: fn(&mut Self, T, &mut Context<Self>),
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = options
            .iter()
            .find(|(_, value)| *value == current)
            .map_or("", |(label, _)| label);
        let open = self.open_menu == Some(id);

        // `button` already adds the label; the arrow goes at the far end.
        let trigger = button(id, label)
            .w(px(width))
            .flex()
            .justify_between()
            .child(div().text_color(rgb(MUTED)).child("▾"))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(id, cx)));

        let wrapper = div().relative().flex_none().child(trigger);
        if !open {
            return wrapper;
        }
        let mut menu = menu_box(format!("{id}-menu"), width, DROPDOWN_MAX_H)
            .p_1()
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| this.close_menu(id, cx)));
        for (index, (label, value)) in options.iter().enumerate() {
            let value = *value;
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("{id}-option-{index}")))
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .flex()
                    .justify_between()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(*label)
                    .when(value == current, |option| {
                        option.child(div().text_color(rgb(ACCENT)).child("✓"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_menu = None;
                        on_pick(this, value, cx);
                        cx.notify();
                    })),
            );
        }
        // `deferred` paints the menu above everything else on the page, and
        // `anchored` keeps it inside the window if the button is near an edge.
        wrapper.child(
            div().absolute().left_0().top_full().mt_1().child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .snap_to_window_with_margin(px(8.))
                        .child(menu),
                )
                .with_priority(1),
            ),
        )
    }

    fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let section = |title: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_4()
                .rounded_lg()
                .bg(rgb(PANEL))
                .child(div().text_lg().child(title))
        };
        // One setting: what it is, its current value, and its buttons.
        let row = |label: &'static str, value: String| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(150.))
                        .flex_none()
                        .text_color(rgb(MUTED))
                        .child(label),
                )
                .child(div().flex_1().min_w(px(0.)).truncate().child(value))
        };

        let volume = self.player.read(cx).volume;
        let custom_dir = self.config.download_dir.is_some();
        let quality = self.config.download_quality;
        let style = self.config.subtitle_style.clone();
        // The dropdown compares against its own static names.
        let current_font = style.font.as_deref().and_then(|font| {
            self.subtitle_fonts
                .iter()
                .find_map(|(name, _)| (*name == font).then_some(*name))
        });
        let fonts = self.dropdown(
            "subtitle-font",
            self.subtitle_fonts,
            current_font,
            |this, font, cx| {
                this.update_subtitle_style(cx, |style| style.font = font.map(String::from))
            },
            FONT_DROPDOWN_W,
            cx,
        );
        let preview = self.preview.as_ref().map(|(preview, _)| {
            let preview = preview.read(cx);
            (preview.frame.clone(), preview.available())
        });
        let preview = div().flex().justify_center().py_1().child(
            div()
                .w(px(preview::WIDTH))
                .h(px(preview::HEIGHT))
                .rounded_md()
                .overflow_hidden()
                .bg(gpui::black())
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(MUTED))
                .child(match preview {
                    Some((Some(frame), _)) => img(frame).size_full().into_any_element(),
                    Some((None, true)) => "Loading preview…".into_any_element(),
                    _ => "Preview needs playback support".into_any_element(),
                }),
        );
        let subtitles = section("Subtitles")
            .child(preview)
            .child(row("Font", String::new()).child(fonts))
            .child(row("Size", String::new()).child(self.stepper(
                "subtitle-size",
                format!("{:.0}", style.size),
                |style| style.size -= 2.0,
                |style| style.size += 2.0,
                cx,
            )))
            .child(row("Text", String::new()).child(self.swatches(
                "subtitle-color",
                style.color,
                |style, colour| style.color = colour,
                cx,
            )))
            .child(row("Background", String::new()).child(self.swatches(
                "subtitle-background",
                style.background,
                |style, colour| style.background = colour,
                cx,
            )))
            .child(row("Background opacity", String::new()).child(self.stepper(
                "subtitle-background-opacity",
                format!("{}%", style.background_opacity),
                |style| style.background_opacity = style.background_opacity.saturating_sub(10),
                |style| style.background_opacity += 10,
                cx,
            )))
            .child(row("Outline", String::new()).child(self.swatches(
                "subtitle-outline",
                style.outline,
                |style, colour| style.outline = colour,
                cx,
            )))
            .child(row("Outline thickness", String::new()).child(self.stepper(
                "subtitle-outline-size",
                format!("{:.1}", style.outline_size),
                |style| style.outline_size -= 0.5,
                |style| style.outline_size += 0.5,
                cx,
            )))
            .child(row("Outline opacity", String::new()).child(self.stepper(
                "subtitle-outline-opacity",
                format!("{}%", style.outline_opacity),
                |style| style.outline_opacity = style.outline_opacity.saturating_sub(10),
                |style| style.outline_opacity += 10,
                cx,
            )))
            .when(style != SubtitleStyle::default(), |section| {
                section.child(div().flex().justify_end().child(
                    button("subtitle-reset", "Reset to defaults").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.update_subtitle_style(cx, |style| {
                                *style = SubtitleStyle::default()
                            })
                        },
                    )),
                ))
            });
        let audio_languages = self.dropdown(
            "audio-language",
            &AUDIO_LANGUAGES,
            self.config.audio_language().map(|language| language.code),
            |this, code, cx| this.set_audio_language(code, cx),
            DROPDOWN_W,
            cx,
        );
        let resolutions = self.dropdown(
            "resolution",
            &RESOLUTIONS,
            quality.max_height,
            |this, max_height, cx| {
                let quality = Quality {
                    max_height,
                    ..this.config.download_quality
                };
                this.set_download_quality(quality, cx)
            },
            DROPDOWN_W,
            cx,
        );
        let bitrates = self.dropdown(
            "bitrate",
            &BITRATES,
            quality.max_bitrate,
            |this, max_bitrate, cx| {
                let quality = Quality {
                    max_bitrate,
                    ..this.config.download_quality
                };
                this.set_download_quality(quality, cx)
            },
            DROPDOWN_W,
            cx,
        );
        let speed_units = self.dropdown(
            "speed-unit",
            &SPEED_UNITS,
            self.config.speed_unit,
            |this, unit, cx| this.set_speed_unit(unit, cx),
            DROPDOWN_W,
            cx,
        );
        let download_dir = self.config.download_dir().to_string_lossy().into_owned();
        let (saved, synced, posters) = match &self.stats {
            Some(stats) => (
                format!("{} items", stats.items),
                match stats.last_sync {
                    Some(when) => library::ago(when),
                    None => "never".to_string(),
                },
                format!(
                    "{} files, {:.1} MB",
                    stats.posters,
                    stats.poster_bytes as f64 / 1_048_576.0
                ),
            ),
            None => ("…".into(), "…".into(), "…".into()),
        };
        let sync_label = if self.syncing {
            "Syncing…"
        } else {
            "Sync now"
        };

        div()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .child(
                div()
                    .max_w(px(760.))
                    .pb_6()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        section("Account")
                            .child(row("Server", self.config.server.clone()))
                            .child(row("User", self.config.username.clone()).child(
                                button("settings-logout", "Sign out").on_click(
                                    cx.listener(|this, _, _, cx| this.logout(cx)),
                                ),
                            )),
                    )
                    .child(
                        section("Playback")
                            .child(row("Audio language", String::new()).child(audio_languages))
                            .child(
                            row("Volume", format!("{volume:.0}%"))
                                .child(button("settings-quieter", "−").tip("Quieter").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.change_volume(-5.0, cx);
                                        cx.notify();
                                    },
                                )))
                                .child(button("settings-louder", "+").tip("Louder").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.change_volume(5.0, cx);
                                        cx.notify();
                                    },
                                ))),
                        ),
                    )
                    .child(subtitles)
                    .child(
                        section("Downloads")
                            .child(
                                row("Save to", download_dir)
                                    .child(button("settings-dir", "Change…").on_click(
                                        cx.listener(|this, _, _, cx| this.choose_download_dir(cx)),
                                    ))
                                    .when(custom_dir, |row| {
                                        row.child(button("settings-dir-reset", "Use default").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.set_download_dir(None, cx)
                                            }),
                                        ))
                                    }),
                            )
                            .child(row("Resolution", String::new()).child(resolutions))
                            .child(row("Bitrate", String::new()).child(bitrates))
                            .child(row("Speed unit", String::new()).child(speed_units))
                            .child(row("Resume on launch", String::new()).child(
                                toggle("resume-on-launch", !self.config.launch_paused).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.config.launch_paused = !this.config.launch_paused;
                                        this.config.save_launch_paused();
                                        cx.notify();
                                    }),
                                ),
                            )),
                    )
                    .child(
                        section("Offline library")
                            .child(
                                row("Saved", saved).child(
                                    button("settings-clear-library", "Clear").on_click(
                                        cx.listener(|this, _, _, cx| this.clear_saved_library(cx)),
                                    ),
                                ),
                            )
                            .child(row("Last synced", synced).child(
                                button("settings-sync", sync_label).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.start_sync(true, cx);
                                        cx.notify();
                                    },
                                )),
                            ))
                            .child(row("Posters on disk", posters).child(
                                button("settings-clear-posters", "Clear").on_click(
                                    cx.listener(|this, _, _, cx| this.clear_posters(cx)),
                                ),
                            ))
                            .child(div().text_xs().text_color(rgb(MUTED)).child(
                                "The library is copied automatically when the saved copy is older than six hours.",
                            )),
                    )
                    .child(
                        section("About")
                            .child(row("Version", env!("CARGO_PKG_VERSION").to_string()))
                            .child(row(
                                "Data folder",
                                config::data_dir().to_string_lossy().into_owned(),
                            ))
                            .child(row(
                                "Cache folder",
                                config::cache_dir().to_string_lossy().into_owned(),
                            )),
                    ),
            )
            .into_any_element()
    }

    /// A strip along the bottom while something is downloading: what it
    /// is, how fast it comes in, and a bar graph of the speed over the
    /// last minute, newest on the right.
    fn render_download_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The Downloads page shows the same thing, larger.
        if self.showing(&Kind::Downloads, None) {
            return None;
        }
        let downloads = self.downloads.read(cx);
        let activity = downloads.activity()?;
        let unit = self.config.speed_unit;
        let state = if downloads.paused() {
            "Paused"
        } else {
            "Downloading"
        };
        let bars = speed_bars(downloads.speeds());
        let progress = progress_label(&activity);
        Some(
            div()
                .id("download-banner")
                .flex()
                .items_center()
                .gap_4()
                .px_4()
                .py_2()
                .bg(rgb(PANEL))
                .border_t_1()
                .border_color(rgb(HOVER))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.showing(&Kind::Downloads, None) {
                        this.open_downloads(cx)
                    }
                }))
                .child(
                    div()
                        .w(px(220.))
                        .flex()
                        .flex_col()
                        .child(div().text_xs().text_color(rgb(MUTED)).child(
                            match activity.others {
                                0 => state.to_string(),
                                others => format!("{state}, {others} more to go"),
                            },
                        ))
                        .child(div().truncate().child(activity.item.name))
                        .child(div().text_xs().text_color(rgb(MUTED)).child(progress)),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(44.))
                        .flex()
                        .items_end()
                        .gap(px(1.))
                        .children(bars),
                )
                .child(
                    div()
                        .w(px(120.))
                        .flex()
                        .flex_col()
                        .items_end()
                        .child(div().text_base().child(speed_label(activity.speed, unit)))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child(format!("Peak {}", speed_label(activity.peak, unit))),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_now_playing(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let player = self.player.read(cx);
        let client = self.client.clone()?;
        let track = player.current()?.clone();
        let (position, duration, paused, video, local) = (
            player.position,
            player.duration,
            player.paused,
            player.is_video(),
            player.local,
        );
        let handle = self.player.clone();
        let control = move |button: Stateful<Div>,
                            tip: &'static str,
                            action: fn(&mut Player, &mut Context<Player>)| {
            let handle = handle.clone();
            button
                .tip(tip)
                .bg(rgb(PANEL))
                .on_click(move |_, _, cx| handle.update(cx, action))
        };
        Some(
            div()
                .w_full()
                .flex_none()
                .bg(rgb(PANEL))
                .border_t_1()
                .border_color(rgb(HOVER))
                .flex()
                .flex_col()
                .child(self.seek_bar(position, duration, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_4()
                        .pb_2()
                        .child(poster(&track.item, &client, 44., 44., cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .child(div().truncate().child(track.item.name.clone()))
                                .child(div().text_xs().text_color(rgb(MUTED)).truncate().child(
                                    if local {
                                        format!("{} · from download", track.item.subtitle())
                                    } else {
                                        track.item.subtitle()
                                    },
                                )),
                        )
                        .child(control(
                            symbol_button("np-prev", assets::PREVIOUS),
                            "Previous",
                            |p, cx| p.skip(-1, cx),
                        ))
                        .child(control(
                            symbol_button(
                                "np-toggle",
                                if paused { assets::PLAY } else { assets::PAUSE },
                            ),
                            if paused { "Play" } else { "Pause" },
                            |p, cx| p.toggle_pause(cx),
                        ))
                        .child(control(
                            symbol_button("np-next", assets::NEXT),
                            "Next",
                            |p, cx| p.skip(1, cx),
                        ))
                        .child(
                            div()
                                .w(px(110.))
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child(format!("{} / {}", clock(position), clock(duration))),
                        )
                        .child(
                            button("np-quieter", "−")
                                .tip("Quieter")
                                .bg(rgb(PANEL))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.change_volume(-5.0, cx)),
                                ),
                        )
                        .child(
                            button("np-louder", "+")
                                .tip("Louder")
                                .bg(rgb(PANEL))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.change_volume(5.0, cx)),
                                ),
                        )
                        .when(video, |bar| {
                            bar.child(button("np-video", "Show video").on_click(
                                cx.listener(|this, _, window, cx| this.show_video(window, cx)),
                            ))
                        })
                        .child(control(button("np-stop", "✕"), "Stop", |p, cx| {
                            p.stop(cx)
                        })),
                )
                .into_any_element(),
        )
    }

    fn render_video(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let fullscreen = window.is_fullscreen();
        let viewport = window.viewport_size();
        let scale = window.scale_factor();
        let target = (
            (f32::from(viewport.width) * scale).min(MAX_VIDEO.0) as u32,
            (f32::from(viewport.height) * scale).min(MAX_VIDEO.1) as u32,
        );
        self.player.update(cx, |player, _| {
            player.viewport = target;
            player.fit_video(viewport, scale);
        });

        let player = self.player.read(cx);
        let (frame, picture, beneath, buffering, position, duration, paused) = (
            player.frame.clone(),
            player.has_picture(),
            player.beneath_window(),
            player.buffering,
            player.position,
            player.duration,
            player.paused,
        );
        let title = player
            .current()
            .map(|t| {
                let subtitle = t.item.subtitle();
                let title = if t.item.kind == "Episode" && !subtitle.is_empty() {
                    format!("{subtitle} · {}", t.item.name)
                } else {
                    t.item.name.clone()
                };
                if player.local {
                    format!("{title} · from download")
                } else {
                    title
                }
            })
            .unwrap_or_default();
        let now = Instant::now();
        // An open track menu keeps the controls on screen.
        let controls = paused || now < self.controls_until || self.track_menu.is_some();
        let osd = self
            .osd
            .as_ref()
            .filter(|(_, until)| now < *until)
            .map(|(text, _)| text.clone());

        let handle = self.player.clone();
        let control = move |button: Stateful<Div>,
                            tip: &'static str,
                            action: fn(&mut Player, &mut Context<Player>)| {
            let handle = handle.clone();
            button
                .tip(tip)
                .bg(rgba(0xffffff18))
                .on_click(move |_, _, cx| handle.update(cx, action))
        };

        let mut root = div()
            .id("video")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::video_key))
            .on_mouse_move(cx.listener(|this, _, _, cx| {
                this.controls_until = Instant::now() + Duration::from_secs(3);
                cx.notify();
            }))
            .size_full()
            .relative()
            // The video may lie beneath the window, which then shows it
            // by having nothing of its own there.
            .when(!beneath, |root| root.bg(gpui::black()))
            .text_color(rgb(TEXT));
        root = match (&self.video_view, frame) {
            // The view is only shown once the track has a frame, as it
            // keeps the last one of the track before.
            (Some(view), _) if picture => root.child(view.clone()).child(
                // The pointer over such a view is the view's affair, and
                // nothing behind it hears of it. This lies in front.
                div()
                    .id("video-pointer")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_move(cx.listener(|this, _, _, cx| {
                        this.controls_until = Instant::now() + Duration::from_secs(3);
                        cx.notify();
                    })),
            ),
            _ if beneath => root,
            (_, Some(frame)) => root.child(img(frame).size_full().object_fit(ObjectFit::Contain)),
            _ => root.child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(MUTED))
                    .child("Loading…"),
            ),
        };
        // Without a picture, "Loading…" says as much.
        if buffering && picture {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .px_3()
                            .py_1p5()
                            .rounded_md()
                            .bg(rgba(0x000000b0))
                            .child("Buffering…"),
                    ),
            );
        }
        if let Some(osd) = osd {
            root = root.child(
                div()
                    .absolute()
                    .top_16()
                    .right_6()
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .bg(rgba(0x000000b0))
                    .child(osd),
            );
        }
        if controls {
            root = root
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .p_4()
                        .flex()
                        .items_center()
                        .gap_3()
                        .bg(rgba(0x00000090))
                        .child(
                            button("video-close", "←")
                                .tip("Back")
                                .bg(rgba(0xffffff18))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.close_video(window, cx)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_lg()
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .pt_2()
                        .pb_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .bg(rgba(0x00000090))
                        .child(self.seek_bar(position, duration, cx))
                        .child(
                            div()
                                .px_4()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(control(
                                    button("v-back", "−10s"),
                                    "Back 10 seconds",
                                    |p, cx| p.seek_by(-10.0, cx),
                                ))
                                .child(control(
                                    symbol_button(
                                        "v-toggle",
                                        if paused { assets::PLAY } else { assets::PAUSE },
                                    ),
                                    if paused { "Play" } else { "Pause" },
                                    |p, cx| p.toggle_pause(cx),
                                ))
                                .child(control(
                                    button("v-fwd", "+30s"),
                                    "Forward 30 seconds",
                                    |p, cx| p.seek_by(30.0, cx),
                                ))
                                .child(control(
                                    symbol_button("v-next", assets::NEXT),
                                    "Next",
                                    |p, cx| p.skip(1, cx),
                                ))
                                .child(div().px_2().child(format!(
                                    "{} / {}",
                                    clock(position),
                                    clock(duration)
                                )))
                                .child(div().flex_1())
                                .child(self.track_menu_button("sub", "Subtitles", cx))
                                .child(self.track_menu_button("audio", "Audio", cx))
                                .child(
                                    icon_button(
                                        "v-full",
                                        if fullscreen {
                                            assets::FULLSCREEN_EXIT
                                        } else {
                                            assets::FULLSCREEN
                                        },
                                        if fullscreen {
                                            "Leave full screen"
                                        } else {
                                            "Full screen"
                                        },
                                    )
                                    .bg(rgba(0xffffff18))
                                    .on_click(|_, window, _| window.toggle_fullscreen()),
                                ),
                        ),
                );
        }
        if let Some(kind) = self.track_menu {
            root = root.child(self.render_track_menu(kind, cx));
        }
        root.into_any_element()
    }

    /// A button in the video controls that opens the menu of subtitle or
    /// audio tracks.
    fn track_menu_button(
        &self,
        kind: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let open = self.track_menu == Some(kind);
        button(if kind == "sub" { "v-subs" } else { "v-audio" }, label)
            .bg(if open {
                rgba(0xffffff38)
            } else {
                rgba(0xffffff18)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                // As with the dropdowns: the press that closed this menu
                // must not reopen it when its click arrives.
                let just_closed = this
                    .menu_closed
                    .take()
                    .is_some_and(|(menu, at)| menu == kind && at.elapsed() < MENU_REOPEN_GUARD);
                this.track_menu = (!just_closed).then_some(kind);
                // FERROFIN_DEBUG_TRACKS=1 prints what the player knows
                // about the tracks whenever a menu is opened.
                if this.track_menu.is_some() && std::env::var_os("FERROFIN_DEBUG_TRACKS").is_some()
                {
                    this.player.read(cx).log_tracks(kind);
                }
                cx.notify();
            }))
    }

    /// The translucent panel listing the tracks of one kind, shown above
    /// the controls in the bottom right corner of the video.
    fn render_track_menu(&mut self, kind: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let tracks = self.player.read(cx).tracks(kind);
        let none_selected = !tracks.iter().any(|track| track.selected);
        let title = if kind == "sub" { "Subtitles" } else { "Audio" };

        let option = |id: SharedString, label: String, selected: bool| {
            div()
                .id(id)
                .px_3()
                .py_1p5()
                .rounded_md()
                .flex()
                .items_center()
                .gap_3()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff1c)))
                .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                .child(div().w(px(14.)).text_color(rgb(ACCENT)).child(if selected {
                    "✓"
                } else {
                    ""
                }))
        };
        let pick = |track: Option<i64>| {
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.track_menu = None;
                this.player
                    .update(cx, |player, cx| player.select_track(kind, track, cx));
                cx.notify();
            })
        };

        let mut list = div().flex().flex_col();
        // Subtitles can be switched off; there is always some audio.
        if kind == "sub" {
            list = list.child(
                option("track-off".into(), "Off".into(), none_selected).on_click(pick(None)),
            );
        }
        for track in tracks {
            list = list.child(
                option(
                    format!("track-{}", track.id).into(),
                    track.label,
                    track.selected,
                )
                .on_click(pick(Some(track.id))),
            );
        }

        div()
            .id("track-menu")
            .absolute()
            .right(px(SEEK_PAD))
            .bottom(px(TRACK_MENU_BOTTOM))
            .w(px(280.))
            .max_h(px(360.))
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .p_1()
            .rounded_lg()
            // Dark but see-through, so the picture stays visible behind.
            .bg(rgba(0x0f1115c8))
            .border_1()
            .border_color(rgba(0xffffff26))
            .shadow_lg()
            .text_color(rgb(TEXT))
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                this.track_menu = None;
                this.menu_closed = Some((kind, Instant::now()));
                cx.notify();
            }))
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(title),
            )
            .child(list)
            .into_any_element()
    }

    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let width = f32::from(window.viewport_size().width) - SIDEBAR_W - 2. * PAGE_PAD;
        self.cols = (((width + CARD_GAP) / (CARD_W + CARD_GAP)).floor() as usize).max(1);

        if let Some(page) = self.pages.last() {
            self.body_scroll = page.body.clone();
        }
        let offline = self.pages.last().is_some_and(|p| p.offline);
        let checking = self.checking_connection;
        let (title, loading, error, count, kind_is) = match self.pages.last() {
            Some(page) => (
                page.title.clone(),
                page.loading,
                page.error.clone(),
                self.filtered(page, cx).len() + page.content.sections.len(),
                Some(&page.kind),
            ),
            None => (String::new(), false, None, 0, None),
        };
        let body = match kind_is {
            Some(Kind::Home) => self.render_home(cx),
            Some(Kind::Grid) => self.render_grid(cx),
            Some(Kind::Series | Kind::Season | Kind::Album) => self.render_children(cx),
            Some(Kind::Detail) => self.render_detail(cx),
            Some(Kind::Downloads) => self.render_downloads(window, cx),
            Some(Kind::Settings) => self.render_settings(cx),
            None => div().into_any_element(),
        };
        let is_list = matches!(
            self.pages.last().map(|p| &p.kind),
            Some(Kind::Home | Kind::Grid)
        );
        let bar = self.pages.last().map(|page| {
            let handle = if page.kind == Kind::Grid {
                page.scroll.0.borrow().base_handle.clone()
            } else {
                page.body.clone()
            };
            // As far from the view's top and bottom as the thumb is from
            // its side.
            let edge = (PAGE_PAD - SCROLL_THUMB_W) / 2.;
            scroll_bar(0, Axis::Vertical, handle, self.scroll_grab.clone())
                .top(px(edge))
                .bottom(px(edge))
                .right(px((PAGE_PAD - SCROLL_BAR_W) / 2.))
                .w(px(SCROLL_BAR_W))
        });
        let player_error = self.player.read(cx).error.clone();

        let content = div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .relative()
            .on_scroll(cx.listener(Self::scroll_outside_body))
            .flex()
            .flex_col()
            .px(px(PAGE_PAD))
            .pt_4()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .when(self.pages.len() > 1, |header| {
                        header.child(
                            button("back", "←").tip("Back")
                                .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                        )
                    })
                    .child(div().text_xl().truncate().child(title))
                    .when(loading, |header| {
                        header.child(div().text_color(rgb(MUTED)).child("Loading…"))
                    })
                    .when(offline, |header| {
                        header.child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .bg(rgb(0x4a3a12))
                                .text_xs()
                                .text_color(rgb(0xf5c451))
                                .child("Offline: saved copy"),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap_1()
                            .children(self.render_sort(window, cx))
                            .children(self.render_filters(window, cx)),
                    ),
            )
            .when(api::is_offline(), |content| {
                content.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(rgb(0x4a3a12))
                        .text_color(rgb(0xf5c451))
                        .child(div().flex_1().child(
                            "No connection to the server. Showing saved data; downloads still play.",
                        ))
                        .child(
                            button(
                                "retry-connection",
                                if checking { "Checking…" } else { "Retry" },
                            )
                            .text_color(rgb(TEXT))
                            .on_click(cx.listener(|this, _, _, cx| this.retry_connection(cx))),
                        ),
                )
            })
            .when_some(error, |content, error| {
                content.child(div().text_color(rgb(0xff6b6b)).child(error))
            })
            .when_some(player_error, |content, error| {
                content.child(div().text_color(rgb(0xff6b6b)).child(error))
            })
            .when(is_list && !loading && count == 0, |content| {
                content.child(div().text_color(rgb(MUTED)).child("Nothing here."))
            })
            .child(div().flex_1().min_h(px(0.)).child(body))
            // Last, so that the page is laid out when the bar reads its
            // size. It spans the whole height, the title row included.
            .children(bar);

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .child(self.render_sidebar(cx))
                    // The download banner sits under the page only, so the
                    // sidebar keeps its full height and its entries stay put.
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(div().flex_1().min_h(px(0.)).flex().child(content))
                            .children(self.render_download_banner(cx)),
                    ),
            )
            .children(self.render_now_playing(cx))
            .into_any_element()
    }
}

/// A waiting download being dragged to another place in the queue. Also
/// what is drawn under the pointer meanwhile: the row, lifted.
#[derive(Clone)]
struct QueueDrag {
    item: Item,
    client: Client,
}

impl Render for QueueDrag {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width) - SIDEBAR_W - 2. * PAGE_PAD;
        list_row("dragged-row".to_string())
            .w(px(width))
            .h(px(QUEUE_ROW_H))
            .bg(rgb(HOVER))
            .shadow_lg()
            .opacity(0.9)
            .text_color(rgb(TEXT))
            .text_sm()
            .child(lead_cell("≡"))
            .child(row_art(&self.item, &self.client, cx))
            .child(row_name(&self.item))
    }
}

/// Where a dragged queue row is, and the place made for it.
#[derive(Clone)]
struct Dragging {
    id: String,
    /// The pointer's height in the window.
    y: f32,
    /// Where the queue begins in the window when not scrolled.
    top: f32,
    /// The place the row would take now, and the one before that.
    slot: usize,
    before: usize,
    /// How often the place has changed; tells animations apart.
    moves: usize,
    /// The list is being scrolled because the row is held at its edge.
    scrolling: bool,
}

/// The place in a queue of `rows` rows at `y` below its top; the first or
/// the last when outside.
fn slot_at(y: f32, rows: usize) -> usize {
    ((y / QUEUE_ROW_H).max(0.) as usize).min(rows.saturating_sub(1))
}

/// How fast to scroll a list while something is dragged at height `y`:
/// down if positive, faster the closer to the edge or beyond it.
fn edge_speed(y: f32, top: f32, bottom: f32) -> f32 {
    let depth = |distance: f32| (distance / SCROLL_EDGE).clamp(0., 1.) * SCROLL_MAX;
    depth(y - (bottom - SCROLL_EDGE)) - depth(top + SCROLL_EDGE - y)
}

/// The speed graph: one bar per measurement over the last minute, newest
/// on the right, drawn against the highest speed in view. The parent
/// gives the height and lines the bars up along its bottom.
fn speed_bars(speeds: &std::collections::VecDeque<f64>) -> Vec<Div> {
    let scale = speeds.iter().copied().fold(1.0, f64::max);
    let empty = downloads::HISTORY - speeds.len().min(downloads::HISTORY);
    std::iter::repeat_n(0.0, empty)
        .chain(speeds.iter().copied())
        .map(|speed| {
            // Even a trickle shows as a sliver; a stall as nothing.
            let height = if speed > 0.0 {
                (speed / scale).max(0.04) as f32
            } else {
                0.0
            };
            div().flex_1().h(relative(height)).bg(rgb(ACCENT))
        })
        .collect()
}

/// How far something is, as a thin bar that also shows on a hovered row.
/// The caller gives the width.
fn progress_bar(fraction: f32) -> Div {
    div().h(px(4.)).rounded_full().bg(rgb(0x323848)).child(
        div()
            .h_full()
            .rounded_full()
            .w(relative(fraction))
            .bg(rgb(ACCENT)),
    )
}

/// How much of the running downloads has arrived, as "85 of 160 MB".
fn progress_label(activity: &downloads::Activity) -> String {
    let megabytes = |bytes: u64| bytes as f64 / 1_048_576.0;
    if activity.total > 0 {
        format!(
            "{:.0} of {:.0} MB",
            megabytes(activity.done),
            megabytes(activity.total)
        )
    } else {
        format!("{:.0} MB", megabytes(activity.done))
    }
}

/// How much of a season, a show or an album is downloaded.
#[derive(Clone, Copy, Default)]
struct Saved {
    /// Files on disk.
    saved: usize,
    /// Running or queued.
    waiting: usize,
    total: usize,
}

impl Saved {
    /// "2 of 6".
    fn label(&self) -> String {
        format!("{} of {}", self.saved, self.total)
    }
}

/// The show and the season an episode or a season belongs to, as items
/// that can be opened. They carry only what the child knows about them;
/// their pages fetch the rest.
fn parents(item: &Item) -> (Option<Item>, Option<Item>) {
    if !matches!(item.kind.as_str(), "Episode" | "Season") {
        return (None, None);
    }
    let series = item.series_id.as_ref().map(|id| Item {
        id: id.clone(),
        name: item.series_name.clone().unwrap_or_else(|| "Show".into()),
        kind: "Series".into(),
        ..Item::default()
    });
    let season = match (item.kind.as_str(), &item.season_id) {
        ("Episode", Some(id)) => Some(Item {
            id: id.clone(),
            name: match item.parent_index_number {
                Some(0) => "Specials".into(),
                Some(number) => format!("Season {number}"),
                None => "Season".into(),
            },
            kind: "Season".into(),
            series_id: item.series_id.clone(),
            series_name: item.series_name.clone(),
            index_number: item.parent_index_number,
            ..Item::default()
        }),
        _ => None,
    };
    (series, season)
}

/// The complete item behind one that was opened from a link and so
/// carries little more than its id and name. `None` if the item is
/// already complete or cannot be fetched; the page then keeps what it has.
fn full_item(client: &Client, item: &Item) -> Option<Item> {
    let partial = item.image_tags.is_empty() && item.overview.is_none();
    partial
        .then(|| library::item(client, &item.id).ok())
        .flatten()
        .map(|loaded| loaded.data)
}

/// A download speed for display, from bytes per second. Bits count in
/// steps of 1000, as connections do; bytes in steps of 1024, as the file
/// sizes next to them do.
fn speed_label(speed: f64, unit: SpeedUnit) -> String {
    let (speed, step, small, large) = match unit {
        SpeedUnit::Bits => (speed * 8.0, 1000.0, "kbit/s", "Mbit/s"),
        SpeedUnit::Bytes => (speed, 1024.0, "KB/s", "MB/s"),
    };
    let kilo = speed / step;
    let mega = kilo / step;
    if mega >= 100.0 {
        format!("{mega:.0} {large}")
    } else if mega >= 1.0 {
        format!("{mega:.1} {large}")
    } else {
        format!("{kilo:.0} {small}")
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let video = self.show_video && self.player.read(cx).is_video();
        // A video beneath the window is seen through it.
        let beneath = video
            && !self.restoring
            && self.client.is_some()
            && self.player.read(cx).beneath_window();
        if beneath != self.see_through {
            self.see_through = beneath;
            window.set_background_appearance(if beneath {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            });
        }
        let body = if self.restoring {
            div().size_full().into_any_element()
        } else if self.client.is_none() {
            self.render_login(cx)
        } else if video {
            self.render_video(window, cx)
        } else {
            self.render_main(window, cx)
        };
        div()
            .size_full()
            .when(!beneath, |root| root.bg(rgb(BG)))
            .text_color(rgb(TEXT))
            .text_sm()
            // The mouse's button for going back.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _, cx| this.go_back(cx)),
            )
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_finds_its_place_and_scrolls_at_the_edges() {
        assert_eq!(slot_at(-50., 3), 0);
        assert_eq!(slot_at(QUEUE_ROW_H * 1.5, 3), 1);
        assert_eq!(slot_at(QUEUE_ROW_H * 9., 3), 2);
        assert_eq!(slot_at(10., 0), 0);

        assert_eq!(edge_speed(300., 100., 600.), 0.);
        assert_eq!(edge_speed(50., 100., 600.), -SCROLL_MAX);
        assert_eq!(edge_speed(700., 100., 600.), SCROLL_MAX);
        assert!((1. ..SCROLL_MAX).contains(&edge_speed(570., 100., 600.)));
    }

    #[test]
    fn content_reaches_every_item() {
        let item = |id: &str| Item {
            id: id.into(),
            ..Item::default()
        };
        let mut content = Content {
            items: vec![item("a")],
            sections: vec![("Next up".into(), vec![item("b"), item("a")])],
            seasons: vec![item("c")],
        };
        let before = content.clone();
        for item in content.all_mut().filter(|item| item.id == "a") {
            item.set_played(true);
        }
        assert!(content != before);
        assert!(content.items[0].played());
        assert!(content.sections[0].1[1].played());
        assert!(!content.seasons[0].played());
    }

    #[test]
    fn filter_lists_stay_in_the_window() {
        // Room for it: level with its row.
        assert_eq!(list_top(2, 100., 600.), 2. * FILTER_ROW_H);
        // Not quite: as low as it fits.
        assert_eq!(list_top(3, 550., 600.), 50.);
        assert_eq!(list_top(3, 600., 600.), 0.);
    }

    #[test]
    fn speeds_in_both_units() {
        let bits = |speed| speed_label(speed, SpeedUnit::Bits);
        assert_eq!(bits(50_000.0), "400 kbit/s");
        assert_eq!(bits(1_250_000.0), "10.0 Mbit/s");
        assert_eq!(bits(25_000_000.0), "200 Mbit/s");
        let bytes = |speed| speed_label(speed, SpeedUnit::Bytes);
        assert_eq!(bytes(51_200.0), "50 KB/s");
        assert_eq!(bytes(1_572_864.0), "1.5 MB/s");
    }
}

//! The pieces that several pages are made of: buttons, posters, rows, menus and
//! scroll bars.

use super::detail::parents;
use super::item_menu::with_item_menu;
use super::playback::clock;
use super::{
    AppView, CARD_GAP, CARD_W, EPISODE_ART, ICON_BUTTON, MENU_REOPEN_GUARD, SCROLL_BAR_W,
    SCROLL_THUMB_W,
};
use crate::api::{Client, Item};
use crate::assets;
use crate::images;
use crate::text::{tr, tr_with};
use crate::theme::theme;
use crate::tooltip::Tip;
use gpui::{
    Along, Anchor, AnyElement, App, Axis, Bounds, ClickEvent, Context, DispatchPhase, Div,
    HitboxBehavior, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels,
    ScrollHandle, SharedString, Stateful, Window, anchored, canvas, deferred, div, fill, img,
    prelude::*, px, relative, rgb, rgba, size, svg,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

const TOGGLE_W: f32 = 40.;
const TOGGLE_H: f32 = 22.;
const TOGGLE_PAD: f32 = 3.;
/// Between a page's rows of cards; a row's scroll bar goes in it.
pub(super) const ROW_GAP: f32 = 20.;
pub(super) const DROPDOWN_MAX_H: f32 = 320.;
pub(super) const MENU_ROW_H: f32 = 32.;
/// A long page would otherwise leave a thumb too small to grab.
const SCROLL_THUMB_MIN: f32 = 36.;

/// Which scroll bar the pointer drags, and how far past the thumb's start
/// it holds it. The page's own bar is 0; the rows of the home page follow.
pub(super) type ScrollGrab = Rc<Cell<Option<(usize, Pixels)>>>;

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

pub(super) fn button(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Stateful<Div> {
    base_button(id, label.into(), theme().hover, theme().raised)
}

pub(super) fn primary(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    prominent(id, label.into())
}

/// The look of a page's main button, whatever it contains.
fn prominent(id: impl Into<SharedString>, content: impl IntoElement) -> Stateful<Div> {
    base_button(id, content, theme().accent, theme().accent_hover)
        .text_color(rgb(theme().on_accent))
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

/// A button with an icon before its label, for what can be done with the
/// item a page is about. `main` is for the one most likely wanted.
pub(super) fn action_button(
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
                .text_color(rgb(if main {
                    theme().on_accent
                } else {
                    theme().text
                })),
        )
        .when(!label.is_empty(), |content| content.child(label));
    if main {
        prominent(id, content)
    } else {
        base_button(id, content, theme().hover, theme().raised)
    }
}

/// A button as high as one with a label, but showing an icon. The player's
/// symbols are not written as text, as Windows draws those as emoji.
pub(super) fn symbol_button(id: impl Into<SharedString>, icon: &'static str) -> Stateful<Div> {
    let content = div()
        .h(gpui::rems(1.618))
        .flex()
        .items_center()
        .child(svg().path(icon).size(px(14.)).text_color(rgb(theme().text)));
    base_button(id, content, theme().hover, theme().raised)
}

/// A square button showing one of the icons from `assets` instead of a
/// label; `tip` says what it does. The caller adds `on_click`.
pub(super) fn icon_button(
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
        .bg(rgb(theme().hover))
        .hover(|style| style.bg(rgb(theme().raised)))
        .cursor_pointer()
        .child(
            svg()
                .path(icon)
                .size(px(ICON_BUTTON / 2.))
                .text_color(rgb(theme().text)),
        )
}

/// An on/off switch: a pill-shaped track with a knob that sits on the
/// right and turns the track accent-coloured when `on`. It only draws the
/// state it is given; the caller adds `on_click` and flips the value.
pub(super) fn toggle(id: impl Into<SharedString>, on: bool) -> Stateful<Div> {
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
        .bg(rgb(if on { theme().accent } else { theme().faint }))
        .hover(move |style| {
            style.bg(rgb(if on {
                theme().accent_hover
            } else {
                theme().faint_hover
            }))
        })
        .cursor_pointer()
        .child(
            div()
                .size(px(TOGGLE_H - 2. * TOGGLE_PAD))
                .rounded_full()
                .bg(rgb(0xffffff)),
        )
}

pub(super) fn poster(item: &Item, client: &Client, width: f32, height: f32, cx: &mut App) -> Div {
    let image = client
        .image_url(item, images::POSTER_WIDTH)
        .and_then(|url| images::get(&url, cx));
    // Cropping to fill is fine for small differences in shape, not for an
    // upright poster or a square cover in a wide frame, or the reverse.
    let fit = if (item.is_square() && height > width) || (!item.is_wide() && width > height) {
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
        .bg(rgb(theme().panel))
        .flex()
        .items_center()
        .justify_center();
    let frame = match image {
        Some(image) => frame.child(img(image).size_full().rounded_md().object_fit(fit)),
        None => frame.child(
            div()
                .text_2xl()
                .text_color(rgb(theme().faint))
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
                .bg(rgb(theme().accent)),
        )
    })
}

/// A scroll bar for what `handle` scrolls along `axis`, filling the strip
/// that the caller places it in. It shows nothing while the content fits.
/// The thumb can be dragged; a press beside it brings it there.
pub(super) fn scroll_bar(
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
                fill(thumb, rgb(theme().scroll_thumb[shade])).corner_radii(px(SCROLL_THUMB_W / 2.)),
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
pub(super) fn menu_box(id: String, width: f32, max_height: f32) -> Stateful<Div> {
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
        .bg(rgb(theme().popup))
        .border_1()
        .border_color(rgb(theme().raised))
        .shadow_lg()
        // Clicks on the menu must not reach whatever lies underneath.
        .occlude()
}

/// A row in a menu. The caller adds `on_click`.
pub(super) fn menu_row(id: String, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .h(px(MENU_ROW_H))
        .flex_none()
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .cursor_pointer()
        .hover(|row| row.bg(rgb(theme().hover)))
        .child(div().flex_1().min_w(px(0.)).truncate().child(label.into()))
}

pub(super) fn watched_tip(played: bool) -> &'static str {
    if played {
        tr("Mark as unwatched")
    } else {
        tr("Mark as watched")
    }
}

/// The round mark in a poster's corner that shows, and for films and
/// episodes toggles, whether the item is watched. On an unwatched item it
/// is an outline; with `hover_group` it only appears while that group (the
/// card) is hovered, so grids are not littered with empty circles.
pub(super) fn watched_badge(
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
        badge
            .bg(rgb(theme().accent))
            .text_color(rgb(theme().on_accent))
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
            .hover(|style| style.border_color(rgb(theme().accent)))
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
pub(super) fn list_row(id: String) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .rounded_md()
        .hover(|s| s.bg(rgb(theme().hover)))
}

/// The narrow first cell of a row: a number, or the grip to drag it by.
pub(super) fn lead_cell(label: impl Into<SharedString>) -> Div {
    div()
        .w(px(28.))
        .flex_none()
        .text_color(rgb(theme().muted))
        .child(label.into())
}

/// An item's name in a row, with what it belongs to below. The rows on the
/// Downloads page show the same as links, see `linked_name`.
pub(super) fn row_name(item: &Item) -> Div {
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
                .text_color(rgb(theme().muted))
                .truncate()
                .child(below),
        )
}

pub(super) fn episode_label(item: &Item) -> Option<String> {
    let number = item.index_number.filter(|_| item.kind == "Episode")?;
    Some(tr_with("Episode {0}", &[&number]))
}

/// A row's picture with a play mark on it while the row, of the group
/// `row`, is pointed at.
pub(super) fn play_art(art: Div, row: &'static str) -> Div {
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
pub(super) fn row_art(item: &Item, client: &Client, cx: &mut App) -> Div {
    poster(item, client, EPISODE_ART.0, EPISODE_ART.1, cx)
}

pub(super) fn runtime_cell(item: &Item) -> Div {
    div()
        .w(px(56.))
        .flex_none()
        .flex()
        .justify_end()
        .text_color(rgb(theme().muted))
        .child(item.runtime_secs().map(clock).unwrap_or_default())
}

/// Width of an item's picture at the given height: an episode's is a still
/// in the shape of the screen, covers are square and posters upright.
pub(super) fn art_width(item: &Item, height: f32) -> f32 {
    if item.is_wide() {
        height * 16. / 9.
    } else if item.is_square() {
        height
    } else {
        height * 2. / 3.
    }
}

/// The shape of the pictures in a grid or a row of cards.
#[derive(Clone, Copy)]
pub(super) enum Shape {
    /// Posters.
    Upright,
    /// Covers of albums.
    Square,
    /// Stills, in the shape of the screen.
    Wide,
}

impl Shape {
    /// The shape that suits what a row lists.
    pub(super) fn of(items: &[Item]) -> Self {
        if items.iter().all(|item| item.is_square()) {
            Self::Square
        } else if items.iter().all(|item| item.extra_type.is_some()) {
            Self::Wide
        } else {
            Self::Upright
        }
    }

    pub(super) fn size(self) -> (f32, f32) {
        match self {
            Self::Upright => (CARD_W, CARD_W * 1.5),
            Self::Square => (CARD_W, CARD_W),
            Self::Wide => (208., 117.),
        }
    }
}

pub(super) fn card(
    item: &Item,
    client: &Client,
    shape: Shape,
    cx: &mut Context<AppView>,
) -> AnyElement {
    card_with(item, item.subtitle(), client, shape, cx)
}

/// A card with `below` as the line under the item's name.
pub(super) fn card_with(
    item: &Item,
    below: String,
    client: &Client,
    shape: Shape,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let (width, height) = shape.size();
    let target = item.clone();
    let group = SharedString::from(format!("card-{}", item.id));
    let card = div()
        .id(group.clone())
        .group(group.clone())
        .w(px(width))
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
            poster(item, client, width, height, cx).children(watched_badge(item, Some(group), cx)),
        )
        .child(div().truncate().child(item.name.clone()))
        .child(
            div()
                .h(px(16.))
                .text_xs()
                .text_color(rgb(theme().muted))
                .truncate()
                .child(below),
        );
    with_item_menu(card, item, cx).into_any_element()
}

/// A line of tabs, of which the one at `current` is shown.
pub(super) fn tabs(
    id: &'static str,
    names: &[String],
    current: usize,
    on_pick: fn(&mut AppView, usize, &mut Context<AppView>),
    cx: &mut Context<AppView>,
) -> Div {
    let tabs = names.iter().enumerate().map(|(index, name)| {
        let shown = index == current;
        let tab = div()
            .id((id, index))
            .pb_1()
            .border_b_2()
            .border_color(rgba(0x00000000))
            .cursor_pointer()
            .max_w(px(240.))
            .truncate()
            .child(name.clone());
        if shown {
            tab.border_color(rgb(theme().accent))
        } else {
            tab.text_color(rgb(theme().muted))
                .hover(|tab| tab.text_color(rgb(theme().text)))
                .on_click(cx.listener(move |this, _, _, cx| on_pick(this, index, cx)))
        }
    });
    let tabs: Vec<_> = tabs.collect();
    div().flex().flex_wrap().gap_4().children(tabs)
}

/// The title above a row of cards.
pub(super) fn row_title(title: impl Into<SharedString>) -> Div {
    div().text_lg().child(title.into())
}

impl AppView {
    /// Where the page's row of cards number `index` is scrolled to.
    pub(super) fn row_scroll(&mut self, index: usize) -> ScrollHandle {
        let Some(page) = self.pages.last_mut() else {
            return ScrollHandle::new();
        };
        if page.rows.len() <= index {
            page.rows.resize_with(index + 1, ScrollHandle::new);
        }
        page.rows[index].clone()
    }

    /// How many of a row's cards, each `width` wide, to fetch pictures for
    /// when there may be hundreds: those up to the ones in view and as many
    /// again.
    pub(super) fn cards_near(&mut self, index: usize, width: f32) -> usize {
        let scrolled = f32::from(-self.row_scroll(index).offset().x).max(0.);
        let page = self.cols as f32 * (CARD_W + CARD_GAP);
        ((scrolled + 2. * page) / (width + CARD_GAP)).ceil() as usize
    }

    /// Such a row on an item's page, with the room it needs there.
    pub(super) fn item_row(
        &mut self,
        index: usize,
        title: impl Into<SharedString>,
        cards: Vec<AnyElement>,
    ) -> Div {
        let row = self.card_row(index, row_title(title), cards);
        row.pt_3().pb(px(ROW_GAP))
    }

    /// A row of cards that scrolls sideways, under its title. `index` tells
    /// it from the page's other rows. Its scroll bar lies below it, in the
    /// gap of `ROW_GAP` that the page has to leave.
    pub(super) fn card_row(
        &mut self,
        index: usize,
        title: impl IntoElement,
        cards: Vec<AnyElement>,
    ) -> Div {
        let scroll = self.row_scroll(index);
        let bar = scroll_bar(
            index + 1,
            Axis::Horizontal,
            scroll.clone(),
            self.scroll_grab.clone(),
        )
        .left_0()
        .right_0()
        .bottom(px(-(ROW_GAP + SCROLL_BAR_W) / 2.))
        .h(px(SCROLL_BAR_W));
        div().flex().flex_col().gap_2().child(title).child(
            div()
                .relative()
                .child(
                    div()
                        .id(("card-row", index))
                        .flex()
                        .gap(px(CARD_GAP))
                        .overflow_x_scroll()
                        // Without this gpui turns a vertical wheel into a
                        // sideways scroll of the row under the cursor.
                        .restrict_scroll_to_axis()
                        .track_scroll(&scroll)
                        .children(cards),
                )
                .child(bar),
        )
    }

    /// For the button of a menu: opens it, or closes it if it is open.
    pub(super) fn toggle_menu(&mut self, id: &'static str, cx: &mut Context<Self>) {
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
    pub(super) fn close_menu(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.menu_closed = Some((id, Instant::now()));
        cx.notify();
    }

    /// A button showing the current choice that opens a menu of `options`
    /// below it. Only one menu is open at a time; clicking outside closes it.
    pub(super) fn dropdown<T: Copy + PartialEq + 'static>(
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
        let trigger = button(id, tr(label))
            .w(px(width))
            .flex()
            .justify_between()
            .child(div().text_color(rgb(theme().muted)).child("▾"))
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
                    .hover(|s| s.bg(rgb(theme().hover)))
                    .child(tr(label))
                    .when(value == current, |option| {
                        option.child(div().text_color(rgb(theme().accent)).child("✓"))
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
}

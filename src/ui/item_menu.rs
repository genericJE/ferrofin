//! The menu that opens at the pointer when an item is clicked with the
//! right button, with what can be done with it.

use super::AppView;
use super::detail::parents;
use super::widgets::{menu_box, menu_row};
use crate::api::{self, Item};
use crate::text::{tr, tr_with};
use gpui::{
    AnyElement, Context, Div, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Stateful,
    Window, anchored, deferred, div, point, prelude::*, px,
};

const MENU_W: f32 = 210.;
const MENU_MAX_H: f32 = 400.;

/// The open menu: for which item, and where.
pub(super) struct ItemMenu {
    item: Item,
    at: Point<Pixels>,
}

/// Something to do with an item.
#[derive(Clone, Debug, PartialEq)]
enum Choice {
    Resume,
    Play,
    MarkPlayed(bool),
    Download,
    Open(&'static str, Box<Item>),
    MediaInfo,
}

impl Choice {
    fn label(&self) -> &'static str {
        match self {
            Self::Resume => tr("Resume"),
            Self::Play => tr("Play"),
            Self::MarkPlayed(true) => tr("Mark as watched"),
            Self::MarkPlayed(false) => tr("Mark as unwatched"),
            Self::Download => tr("Download"),
            Self::Open(label, _) => tr(label),
            Self::MediaInfo => tr("Media info"),
        }
    }
}

/// What to offer for `item`. `fetchable` says if downloading it would do
/// something.
fn choices(item: &Item, fetchable: bool) -> Vec<Choice> {
    let mut choices = Vec::new();
    if item.is_playable() {
        if item.resume_secs() > 10.0 {
            choices.push(Choice::Resume);
        }
        choices.push(Choice::Play);
    }
    if item.is_video() {
        choices.push(Choice::MarkPlayed(!item.played()));
    }
    let whole = matches!(item.kind.as_str(), "Series" | "Season" | "MusicAlbum");
    if fetchable && (item.is_playable() || whole) {
        choices.push(Choice::Download);
    }
    let (series, season) = parents(item);
    let up = [("Go to the show", series), ("Go to the season", season)];
    for (label, parent) in up {
        choices.extend(parent.map(|parent| Choice::Open(label, Box::new(parent))));
    }
    if item.is_playable() {
        choices.push(Choice::MediaInfo);
    }
    choices
}

/// Has `element`, which shows `item`, open its menu.
pub(super) fn with_item_menu(
    element: Stateful<Div>,
    item: &Item,
    cx: &mut Context<AppView>,
) -> Stateful<Div> {
    let item = item.clone();
    element.on_mouse_down(
        MouseButton::Right,
        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            this.open_item_menu(&item, event.position, window, cx)
        }),
    )
}

impl AppView {
    fn choices(&self, item: &Item, cx: &Context<Self>) -> Vec<Choice> {
        let begun = self.downloads.read(cx).get(&item.id).is_some();
        // The server has to be asked what is in a show or an album.
        let known = item.is_playable() || !api::is_offline();
        let mut choices = choices(item, !begun && known);
        // Nobody needs to be led to the page they are on.
        let here = self.pages.last().and_then(|page| page.item.as_ref());
        let here = here.map(|item| item.id.as_str());
        choices.retain(|choice| match choice {
            Choice::Open(_, parent) => Some(parent.id.as_str()) != here,
            _ => true,
        });
        choices
    }

    fn open_item_menu(
        &mut self,
        item: &Item,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // People and collections have nothing to offer.
        if self.choices(item, cx).is_empty() {
            return;
        }
        self.item_menu = Some(ItemMenu {
            item: item.clone(),
            at,
        });
        // So that the escape key gets here.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn close_item_menu(&mut self, cx: &mut Context<Self>) {
        self.item_menu = None;
        cx.notify();
    }

    fn choose(
        &mut self,
        item: &Item,
        choice: &Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_item_menu(cx);
        match choice {
            Choice::Resume | Choice::Play => {
                let (queue, index) = self.with_listed(item);
                self.play(queue, index, *choice == Choice::Resume, window, cx);
            }
            Choice::MarkPlayed(played) => self.set_played(&item.id, *played, cx),
            Choice::Download => {
                self.downloads
                    .update(cx, |downloads, cx| downloads.enqueue(item, cx));
                self.toast(
                    tr_with("Adding \"{0}\" to the downloads", &[&item.name]),
                    cx,
                );
            }
            Choice::Open(_, parent) => self.open_item(parent, window, cx),
            Choice::MediaInfo => self.open_media_info(item, window, cx),
        }
    }

    pub(super) fn render_item_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ItemMenu { item, at } = self.item_menu.as_ref()?;
        let mut menu = menu_box("item-menu".into(), MENU_W, MENU_MAX_H).p_1();
        for (index, choice) in self.choices(item, cx).into_iter().enumerate() {
            let item = item.clone();
            menu = menu.child(
                menu_row(format!("item-menu-{index}"), choice.label()).on_click(
                    cx.listener(move |this, _, window, cx| this.choose(&item, &choice, window, cx)),
                ),
            );
        }
        let menu = anchored()
            .position(*at)
            .snap_to_window_with_margin(px(8.))
            .child(menu);
        // Covers the window, so that a press outside only closes the menu.
        let close = |this: &mut Self,
                     _: &MouseDownEvent,
                     _: &mut Window,
                     cx: &mut Context<Self>| { this.close_item_menu(cx) };
        let room = window.viewport_size();
        let behind = div()
            .w(room.width)
            .h(room.height)
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_item_menu(cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(close))
            .on_mouse_down(MouseButton::Right, cx.listener(close));
        let behind = anchored().position(point(px(0.), px(0.))).child(behind);
        Some(
            div()
                .child(deferred(behind).with_priority(1))
                .child(deferred(menu).with_priority(2))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_what_can_be_done_with_an_item() {
        let mut film = Item {
            id: "m1".into(),
            kind: "Movie".into(),
            run_time_ticks: Some(60_000_000_000),
            ..Item::default()
        };
        let fresh = [
            Choice::Play,
            Choice::MarkPlayed(true),
            Choice::Download,
            Choice::MediaInfo,
        ];
        assert_eq!(choices(&film, true), fresh);
        film.set_progress(600.0, 6000.0);
        assert_eq!(choices(&film, false)[0], Choice::Resume);
        assert!(!choices(&film, false).contains(&Choice::Download));
        film.set_played(true);
        assert!(choices(&film, false).contains(&Choice::MarkPlayed(false)));

        let of_kind = |kind: &str| Item {
            kind: kind.into(),
            ..Item::default()
        };
        assert_eq!(choices(&of_kind("Series"), true), [Choice::Download]);
        assert!(choices(&of_kind("Person"), true).is_empty());
        assert!(choices(&of_kind("BoxSet"), true).is_empty());
    }
}

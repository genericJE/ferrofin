//! The home page: rows of what to go on with and of what is new.

use super::widgets::{card, scroll_bar};
use super::{AppView, CARD_GAP, Content, Kind, SCROLL_BAR_W};
use crate::library;
use crate::text::tr;
use gpui::{AnyElement, Axis, Context, ScrollHandle, div, prelude::*, px};

/// Between the sections of the home page; a row's scroll bar goes in it.
const HOME_GAP: f32 = 20.;

impl AppView {
    pub(super) fn open_home(&mut self, cx: &mut Context<Self>) {
        self.close_pages(cx);
        let id = self.page(cx, Kind::Home, tr("Home"), None);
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

    pub(super) fn render_home(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
}

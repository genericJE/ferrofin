//! The home page: rows of what to go on with and of what is new.

use super::widgets::{ROW_GAP, Shape, card, row_title};
use super::{AppView, Content, Kind};
use crate::library;
use crate::text::tr;
use gpui::{AnyElement, Context, div, prelude::*, px};

impl AppView {
    pub(super) fn open_home(&mut self, cx: &mut Context<Self>) {
        self.close_pages(cx);
        let id = self.page(cx, Kind::Home, tr("Home"), None);
        self.load_home(id, cx);
        cx.notify();
    }

    pub(super) fn load_home(&mut self, id: u64, cx: &mut Context<Self>) {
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
    }

    pub(super) fn render_home(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (Some(page), Some(client)) = (self.pages.last(), self.client.clone()) else {
            return div().into_any_element();
        };
        let sections = page.content.sections.clone();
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
            .gap(px(ROW_GAP))
            // Room for the last row's scroll bar.
            .pb(px(ROW_GAP));
        for (index, (title, items)) in sections.into_iter().enumerate() {
            let shape = Shape::of(&items);
            let cards = items.iter().map(|item| card(item, &client, shape, cx));
            let cards = cards.collect();
            column = column.child(self.card_row(index, row_title(title), cards));
        }
        column.into_any_element()
    }
}

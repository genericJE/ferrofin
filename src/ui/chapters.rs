//! The row of a film's or an episode's chapters on its page.

use super::AppView;
use super::playback::clock;
use super::widgets::Shape;
use crate::api::{Chapter, Item};
use crate::images;
use crate::text::{tr, tr_with};
use crate::theme::theme;
use gpui::{Context, Div, ObjectFit, div, img, prelude::*, px, rgb};

/// How wide a chapter is in the row when there are no pictures of them.
const PLAIN_W: f32 = 150.;
/// The number of the row on the item's page.
const CHAPTER_ROW: usize = 1;

impl AppView {
    /// The chapters of an item, if it has more than one. A click plays
    /// `queue` with the item, at `place` in it, starting at that chapter.
    pub(super) fn render_chapters(
        &mut self,
        item: &Item,
        chapters: &[Chapter],
        queue: &[Item],
        place: usize,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let client = self.client.clone()?;
        if chapters.len() < 2 {
            return None;
        }
        let (width, height) = Shape::Wide.size();
        // Most servers make no pictures of chapters: it has to be asked for
        // in each library's settings. Empty frames would say nothing then.
        let pictured = chapters.iter().any(|chapter| chapter.image_tag.is_some());
        let width = if pictured { width } else { PLAIN_W };
        let near = self.cards_near(CHAPTER_ROW, width);
        let cards = chapters.iter().enumerate().map(|(index, chapter)| {
            let tag = chapter.image_tag.as_ref().filter(|_| index < near);
            let picture = tag
                .map(|tag| client.chapter_url(&item.id, index, tag))
                .and_then(|url| images::get(&url, cx));
            let name = chapter.name.clone().filter(|name| !name.is_empty());
            let name = name.unwrap_or_else(|| tr_with("Chapter {0}", &[&(index + 1)]));
            let start = chapter.start_secs();
            let queue = queue.to_vec();
            div()
                .id(("chapter", index))
                .w(px(width))
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .cursor_pointer()
                .hover(|style| style.opacity(0.8))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.play_from(queue.clone(), place, start, window, cx)
                }))
                .when(!pictured, |card| {
                    card.px_3().py_2().rounded_md().bg(rgb(theme().panel))
                })
                .when(pictured, |card| {
                    card.child(
                        div()
                            .h(px(height))
                            .rounded_md()
                            .overflow_hidden()
                            .bg(rgb(theme().panel))
                            .children(picture.map(|picture| {
                                img(picture)
                                    .size_full()
                                    .rounded_md()
                                    .object_fit(ObjectFit::Cover)
                            })),
                    )
                })
                .child(div().truncate().child(name))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme().muted))
                        .child(clock(start)),
                )
                .into_any_element()
        });
        let cards = cards.collect();
        Some(self.item_row(CHAPTER_ROW, tr("Chapters"), cards))
    }
}

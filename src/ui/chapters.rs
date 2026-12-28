//! The row of a film's or an episode's chapters on its page.

use super::AppView;
use super::playback::clock;
use super::widgets::{ROW_GAP, row_title};
use crate::api::{Chapter, Item};
use crate::images;
use crate::text::{tr, tr_with};
use crate::theme::theme;
use gpui::{Context, Div, ObjectFit, div, img, prelude::*, px, rgb};

/// The number of the row on the item's page; the cast is number 0.
const CHAPTER_ROW: usize = 1;
/// Size of a chapter's picture, in the shape of the screen.
const CHAPTER_ART: (f32, f32) = (208., 117.);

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
        let (width, height) = CHAPTER_ART;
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
                .child(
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
        let row = self.card_row(CHAPTER_ROW, row_title(tr("Chapters")), cards);
        Some(row.pt_3().pb(px(ROW_GAP)))
    }
}

//! An artist's page: who they are, and their albums and songs.

use super::detail::in_full;
use super::widgets::{ROW_GAP, Shape, action_button, card};
use super::{AppView, Content, Kind, Sections};
use crate::api::{Client, Item, Unreachable};
use crate::assets;
use crate::library::Loaded;
use crate::text::tr;
use anyhow::Result;
use gpui::{AnyElement, Context, Window, div, prelude::*, px};

/// How many of an artist's songs to list: the ones played most.
const SONGS: usize = 30;
const SONGS_TITLE: &str = "Songs";

/// The rows of an artist's page that have anything in them.
fn rows(client: &Client, artist_id: &str) -> Result<Loaded<Sections>> {
    let albums = match client.artist_albums(artist_id) {
        Ok(albums) => albums,
        Err(error) if error.is::<Unreachable>() => {
            return Ok(Loaded {
                data: Sections::new(),
                offline: true,
            });
        }
        Err(error) => return Err(error),
    };
    let mut rows = Sections::new();
    // The page does without a row it cannot get.
    let mut add = |title: &'static str, items: Result<Vec<Item>>| {
        if let Some(items) = items.ok().filter(|items| !items.is_empty()) {
            rows.push((tr(title).to_string(), items));
        }
    };
    add("Albums", Ok(albums));
    add("Appears on", client.artist_appears_on(artist_id));
    add(SONGS_TITLE, client.artist_songs(artist_id, SONGS));
    add("Similar artists", client.similar(artist_id));
    Ok(Loaded {
        data: rows,
        offline: false,
    })
}

impl AppView {
    pub(super) fn open_artist(&mut self, artist: &Item, cx: &mut Context<Self>) {
        let id = self.page(cx, Kind::Artist, &artist.name, Some(artist.clone()));
        let artist_id = artist.id.clone();
        self.load(
            id,
            format!("artist:{artist_id}"),
            cx,
            || None,
            move |client| {
                let Loaded {
                    data: sections,
                    offline,
                } = rows(&client, &artist_id)?;
                let (item, details) = in_full(&client, &artist_id);
                let content = Content {
                    details,
                    sections,
                    ..Content::default()
                };
                Ok(Loaded {
                    data: (item, content),
                    offline,
                })
            },
        );
    }

    pub(super) fn render_artist(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (Some(page), Some(client)) = (self.pages.last(), self.client.clone()) else {
            return div().into_any_element();
        };
        let Some(artist) = page.item.clone() else {
            return div().into_any_element();
        };
        let (details, sections) = (page.content.details.clone(), page.content.sections.clone());
        let songs = sections.iter().find(|(title, _)| title == tr(SONGS_TITLE));
        let play = songs.map(|(_, songs)| {
            let songs = songs.clone();
            let play = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.play(songs.clone(), 0, false, window, cx)
            };
            div().flex().child(
                action_button("play-artist", assets::PLAY, tr("Play"), true)
                    .on_click(cx.listener(move |this, _, window, cx| play(this, window, cx))),
            )
        });
        let mut column = div()
            .id("artist")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .pb(px(ROW_GAP))
            .child(self.render_header(&artist, &details, &client, cx))
            .children(play);
        for (index, (title, items)) in sections.into_iter().enumerate() {
            let cards = items.iter();
            let cards = cards.map(|item| card(item, &client, Shape::Square, cx));
            let cards = cards.collect();
            column = column.child(self.item_row(index, title, cards));
        }
        column.into_any_element()
    }
}

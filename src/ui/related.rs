//! What has to do with the item a page is about: the rows at its end. Each
//! takes a request of its own, some of them slow, so the page does not wait
//! for them.

use super::detail::album_artist;
use super::playback::clock;
use super::widgets::{Shape, card, card_with};
use super::{AppView, Content, Sections};
use crate::api::{Client, Item};
use crate::text::{tr, tr_with};
use gpui::{Context, Div, prelude::*};
use std::time::Instant;

/// The number of the first of these rows; the ones before are the cast and
/// the chapters.
const FIRST_ROW: usize = 2;

/// Asks the server for the rows. The page does without what it cannot get.
fn rows(client: &Client, item: &Item) -> Sections {
    let mut rows = Sections::new();
    let mut add_titled = |title: String, items: anyhow::Result<Vec<Item>>| {
        if let Some(items) = items.ok().filter(|items| !items.is_empty()) {
            rows.push((title, items));
        }
    };
    if let Some(artist) = album_artist(item) {
        let others = client.artist_albums(&artist.id);
        let others = others.map(|mut albums| {
            albums.retain(|album| album.id != item.id);
            albums
        });
        add_titled(tr_with("More from {0}", &[&artist.name]), others);
    }
    let mut add = |title: &'static str, items| add_titled(tr(title).to_string(), items);
    if item.is_video() || item.kind == "Series" {
        add("Trailers", client.trailers(&item.id));
        add("Extras", client.extras(&item.id));
    }
    add("Collections", client.collections_with(&item.id));
    // An episode's are those of its show, on whose page they are, and an
    // extra's those of its film.
    if item.kind != "Episode" && item.extra_type.is_none() {
        add("More like this", client.similar(&item.id));
    }
    rows
}

/// For something that comes with a film or show: what it is, and how long.
fn extra(item: &Item) -> Option<String> {
    let what = match item.extra_type.as_deref()? {
        "Trailer" => tr("Trailer"),
        "BehindTheScenes" => tr("Behind the scenes"),
        "DeletedScene" => tr("Deleted scene"),
        "Interview" => tr("Interview"),
        "Featurette" => tr("Featurette"),
        "Short" => tr("Short film"),
        "Scene" => tr("Scene"),
        "Clip" => tr("Clip"),
        "Sample" => tr("Sample"),
        _ => tr("Extra"),
    };
    Some(match item.runtime_secs() {
        Some(runtime) => format!("{what}  ·  {}", clock(runtime)),
        None => what.to_string(),
    })
}

impl AppView {
    pub(super) fn load_related(&mut self, page_id: u64, item: &Item, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let key = format!("related:{}", item.id);
        let known = self.remembered.get(&key);
        let known = known.map(|(_, (_, rows))| rows.clone());
        if let (Some(known), Some(page)) = (known, self.pages.last_mut()) {
            page.related = known;
        }
        let item = item.clone();
        let rows = cx.background_spawn(async move { rows(&client, &item) });
        let started = Instant::now();
        cx.spawn(async move |this, cx| {
            let content = Content {
                sections: rows.await,
                ..Content::default()
            };
            // Offline there are none; then what is known stays.
            if content.sections.is_empty() {
                return;
            }
            let mut data = (None, content);
            let _ = this.update(cx, |this, cx| {
                this.keep_edits(&mut data, started);
                let page = this.pages.iter_mut().find(|page| page.id == page_id);
                if let Some(page) = page.filter(|page| page.related != data.1) {
                    page.related = data.1.clone();
                    cx.notify();
                }
                this.remember(key, data);
            });
        })
        .detach();
    }

    pub(super) fn render_related(&mut self, cx: &mut Context<Self>) -> Vec<Div> {
        let (Some(page), Some(client)) = (self.pages.last(), self.client.clone()) else {
            return Vec::new();
        };
        let rows = page.related.sections.clone();
        let rows = rows.into_iter().enumerate();
        rows.map(|(index, (title, items))| {
            let shape = Shape::of(&items);
            let cards = items.iter().map(|item| match extra(item) {
                Some(what) => card_with(item, what, &client, shape, cx),
                None => card(item, &client, shape, cx),
            });
            let cards = cards.collect();
            self.item_row(FIRST_ROW + index, title, cards)
        })
        .collect()
    }
}

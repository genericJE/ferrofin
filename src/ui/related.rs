//! What has to do with the item a page is about: the rows at its end. Each
//! takes a request of its own, some of them slow, so the page does not wait
//! for them.

use super::widgets::card;
use super::{AppView, Content, Sections};
use crate::api::{Client, Item};
use crate::text::tr;
use gpui::{Context, Div, prelude::*};
use std::time::Instant;

/// The number of the first of these rows; the ones before are the cast and
/// the chapters.
const FIRST_ROW: usize = 2;

/// Asks the server for the rows. The page does without what it cannot get.
fn rows(client: &Client, item: &Item) -> Sections {
    let mut rows = Sections::new();
    let mut add = |title: &'static str, items: anyhow::Result<Vec<Item>>| {
        if let Some(items) = items.ok().filter(|items| !items.is_empty()) {
            rows.push((tr(title).to_string(), items));
        }
    };
    add("Collections", client.collections_with(&item.id));
    // An episode's are those of its show, on whose page they are.
    if item.kind != "Episode" {
        add("More like this", client.similar(&item.id));
    }
    rows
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
            let square = items.iter().all(|item| item.is_square());
            let cards = items.iter().map(|item| card(item, &client, square, cx));
            let cards = cards.collect();
            self.item_row(FIRST_ROW + index, title, cards)
        })
        .collect()
    }
}

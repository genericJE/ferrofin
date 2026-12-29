//! A grid of everything the server finds for a query. Unlike a library, which
//! is loaded whole and sorted and filtered here, this one is sorted and
//! filtered by the server, and more of it is asked for as one scrolls.

use super::{AppView, Content, Kind, PageData};
use crate::api::{FilterChoices, Item, Query};
use crate::filter::Filter;
use crate::sort::Sort;
use anyhow::Result;
use gpui::{Context, ScrollStrategy, prelude::*};
use std::time::Instant;

/// How many items to ask for at a time.
const LISTING_PAGE: usize = 100;

pub(super) struct Listing {
    query: Query,
    pub(super) sort: Sort,
    pub(super) filter: Filter,
    /// What there is to filter by, once it is known.
    pub(super) choices: Option<FilterChoices>,
    /// The choices are those that occur in the listing, and no others.
    exact: bool,
    /// How many items there are; unknown until the first have come.
    total: Option<usize>,
    fetching: bool,
    /// Counts the times it was started from the top, to tell the answers
    /// to an earlier start.
    run: usize,
}

impl Listing {
    fn new(query: Query, sort: Sort) -> Self {
        Self {
            query,
            sort,
            filter: Filter::default(),
            choices: None,
            exact: false,
            total: None,
            fetching: false,
            run: 0,
        }
    }

    /// What to ask the server for.
    fn asked(&self) -> Query {
        self.sort.ask(self.filter.ask(self.query.clone()))
    }

    /// Whether it lists shows and nothing else.
    pub(super) fn of_shows(&self) -> bool {
        self.query.types() == Some("Series")
    }

    /// Whether there are more items than the `loaded` ones, as far as is
    /// known.
    fn has_more(&self, loaded: usize) -> bool {
        self.total.is_none_or(|total| loaded < total)
    }
}

fn key(query: &Query) -> String {
    format!("query:{}", query.key())
}

impl AppView {
    /// Opens a page of everything a query finds. Only libraries are kept
    /// for when the server cannot be reached.
    pub(super) fn open_query(
        &mut self,
        title: &str,
        query: Query,
        sort: Sort,
        cx: &mut Context<Self>,
    ) {
        let id = self.page(cx, Kind::Grid, title, None);
        if let Some(page) = self.pages.last_mut() {
            page.listing = Some(Listing::new(query, sort));
        }
        self.list_anew(id, cx);
    }

    /// Sorts or filters the listing on screen another way.
    pub(super) fn change_listing(
        &mut self,
        change: impl FnOnce(&mut Listing),
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.pages.last_mut() else {
            return;
        };
        let (id, Some(listing)) = (page.id, &mut page.listing) else {
            return;
        };
        change(listing);
        page.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.list_anew(id, cx);
    }

    /// Starts a listing from the top. What was there stays until the server
    /// has answered, unless it is known from before what comes now.
    fn list_anew(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(page) = self.pages.iter_mut().find(|page| page.id == id) else {
            return;
        };
        let Some(listing) = &mut page.listing else {
            return;
        };
        listing.total = None;
        listing.fetching = false;
        listing.run += 1;
        page.loading = true;
        let key = key(&listing.asked());
        self.show_remembered(id, &key);
        self.fetch(id, 0, cx);
        cx.notify();
    }

    /// Asks for what follows in the listing on screen, if there is more.
    pub(super) fn list_more(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.pages.last() else {
            return;
        };
        let loaded = page.content.items.len();
        let more = page.listing.as_ref().is_some_and(|listing| {
            !listing.fetching && listing.total.is_some() && listing.has_more(loaded)
        });
        if more {
            self.fetch(page.id, loaded, cx);
        }
    }

    fn fetch(&mut self, id: u64, start: usize, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let page = self.pages.iter_mut().find(|page| page.id == id);
        let Some(listing) = page.and_then(|page| page.listing.as_mut()) else {
            return;
        };
        listing.fetching = true;
        let (query, run) = (listing.asked(), listing.run);
        let started = Instant::now();
        let work = cx.background_spawn({
            let query = query.clone();
            async move { client.list(&query, start, LISTING_PAGE) }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.listed(id, (run, start), &query, result, started, cx)
            });
        })
        .detach();
    }

    /// Takes in the items from `start` on that `query` found, in answer to
    /// the given run of the listing.
    fn listed(
        &mut self,
        id: u64,
        (run, start): (usize, usize),
        query: &Query,
        result: Result<(Vec<Item>, usize)>,
        started: Instant,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.pages.iter_mut().find(|page| page.id == id) else {
            return;
        };
        let loaded = page.content.items.len();
        let Some(listing) = &mut page.listing else {
            return;
        };
        // Sorted or filtered another way since, or started over.
        if listing.run != run || (start > 0 && start != loaded) {
            return;
        }
        listing.fetching = false;
        cx.notify();
        let (items, total) = match result {
            Ok(found) => found,
            Err(error) => {
                // Asking on and on would not help. What there is stays.
                listing.total = Some(loaded);
                return self.fail(id, error, cx);
            }
        };
        // None at all must be the end, whatever the server counts.
        let end = start + items.len();
        listing.total = Some(if items.is_empty() { end } else { total });
        // All of it is here, with nothing left out: what can be filtered by
        // is what these have. Of a longer one the server has to say, which
        // it can only for everything of the kind.
        if start == 0 && end >= total && listing.filter.is_empty() {
            listing.choices = Some(FilterChoices::of(&items));
            listing.exact = true;
        }
        page.loading = false;
        page.error = None;
        let mut data: PageData = (None, Content::of_items(items));
        self.keep_edits(&mut data, started);
        let Some(page) = self.pages.iter_mut().find(|page| page.id == id) else {
            return;
        };
        if start == 0 {
            page.show(&data);
            self.remember(key(query), data);
        } else {
            page.content.items.append(&mut data.1.items);
        }
    }

    /// Asks what the listing on screen can be filtered by.
    pub(super) fn fetch_choices(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(page) = self.pages.last() else {
            return;
        };
        let (id, Some(listing)) = (page.id, &page.listing) else {
            return;
        };
        if listing.choices.is_some() {
            return;
        }
        let query = listing.query.clone();
        let work = cx.background_spawn(async move { client.filter_choices(&query) });
        cx.spawn(async move |this, cx| {
            // Without an answer the menu offers what the items show.
            let Ok(choices) = work.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let page = this.pages.iter_mut().find(|page| page.id == id);
                let listing = page.and_then(|page| page.listing.as_mut());
                if let Some(listing) = listing.filter(|listing| !listing.exact) {
                    listing.choices = Some(choices);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sort::SortBy;

    #[test]
    fn asks_for_what_was_chosen() {
        let query = Query::of_types("Series").with("GenreIds", "g1");
        let mut listing = Listing::new(query, Sort::default());
        assert!(listing.of_shows());
        assert!(listing.has_more(0));
        let before = listing.asked();
        listing.sort = listing.sort.pick(SortBy::Rating);
        listing.filter.rating = Some(7);
        let asked = listing.asked().key();
        assert_ne!(asked, before.key());
        assert!(asked.contains("GenreIds=g1"));
        assert!(asked.contains("SortBy=CommunityRating"));
        assert!(asked.contains("MinCommunityRating=7"));
        listing.total = Some(3);
        assert!(listing.has_more(2) && !listing.has_more(3));
    }
}

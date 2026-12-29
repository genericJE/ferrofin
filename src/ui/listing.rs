//! A grid of everything the server finds for a query. Unlike a library, which
//! is loaded whole and sorted and filtered here, this one is sorted and
//! filtered by the server, and more of it is asked for as one scrolls.

use super::{AppView, Content, Kind, PageData};
use crate::api::{FilterChoices, Item, Named, Query, Shared};
use crate::filter::Filter;
use crate::sort::Sort;
use crate::text::tr_with;
use anyhow::Result;
use gpui::{Context, ScrollStrategy, prelude::*};
use std::time::Instant;

/// How many items to ask for at a time.
const LISTING_PAGE: usize = 100;

/// The genre, studio or tag that a listing is of. Another can be put in
/// its place.
pub(super) struct Base {
    pub(super) kind: Shared,
    /// The id of the one listed, and its name.
    pub(super) of: String,
    pub(super) name: String,
    /// All there are to choose from, once they were asked for.
    pub(super) options: Option<Vec<Named>>,
}

/// What the page that lists everything sharing `name` is called.
fn title_of(kind: Shared, name: &str) -> String {
    match kind {
        Shared::Genre => tr_with("Genre: {0}", &[&name]),
        Shared::Studio => tr_with("Studio: {0}", &[&name]),
        Shared::Tag => tr_with("Tag: {0}", &[&name]),
    }
}

pub(super) struct Listing {
    query: Query,
    pub(super) base: Option<Base>,
    pub(super) sort: Sort,
    pub(super) filter: Filter,
    /// What there is to filter by, once it is known.
    pub(super) choices: Option<FilterChoices>,
    /// The choices are those that occur in the listing, and no others.
    exact: bool,
    /// How many items there are; unknown until the first have come.
    total: Option<usize>,
    /// How many of them the server has sent. Not all of those need to be
    /// listed: see `Filter::has_genres`.
    received: usize,
    fetching: bool,
    /// Counts the times it was started from the top, to tell the answers
    /// to an earlier start.
    run: usize,
}

impl Listing {
    fn new(query: Query, sort: Sort) -> Self {
        Self {
            query,
            base: None,
            sort,
            filter: Filter::default(),
            choices: None,
            exact: false,
            total: None,
            received: 0,
            fetching: false,
            run: 0,
        }
    }

    /// What to ask the server for.
    fn asked(&self) -> Query {
        self.sort.ask(self.filter.ask(self.query.clone()))
    }

    /// The genre that everything listed has, if it is a listing by genre.
    pub(super) fn genre(&self) -> Option<&str> {
        let base = self
            .base
            .as_ref()
            .filter(|base| base.kind == Shared::Genre)?;
        Some(&base.name)
    }

    /// Whether it lists shows and nothing else.
    pub(super) fn of_shows(&self) -> bool {
        self.query.types() == Some("Series")
    }

    /// Whether the server has more items than it has sent, as far as is
    /// known.
    fn has_more(&self) -> bool {
        self.total.is_none_or(|total| self.received < total)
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

    /// Opens a page of everything of the given types that shares a genre, a
    /// studio or a tag.
    pub(super) fn open_shared(
        &mut self,
        kind: Shared,
        shared: &Named,
        types: &str,
        cx: &mut Context<Self>,
    ) {
        let query = Query::of_types(types).with(kind.parameter(), &shared.id);
        self.open_query(&title_of(kind, &shared.name), query, Sort::default(), cx);
        let listing = self.pages.last_mut().and_then(|page| page.listing.as_mut());
        if let Some(listing) = listing {
            listing.base = Some(Base {
                kind,
                of: shared.id.clone(),
                name: shared.name.clone(),
                options: None,
            });
        }
    }

    /// Lists what shares another genre, studio or tag on the page on screen.
    /// The filters are taken back, as they may not fit the new list.
    pub(super) fn change_base(&mut self, to: &Named, cx: &mut Context<Self>) {
        self.open_menu = None;
        let Some(page) = self.pages.last_mut() else {
            return;
        };
        let Some(base) = page.listing.as_mut().and_then(|l| l.base.as_mut()) else {
            return;
        };
        let kind = base.kind;
        base.of = to.id.clone();
        base.name = to.name.clone();
        page.title = title_of(kind, &to.name);
        self.change_listing(
            |listing| {
                listing.query = listing.query.clone().with(kind.parameter(), &to.id);
                listing.filter = Filter::default();
                listing.choices = None;
                listing.exact = false;
            },
            cx,
        );
    }

    /// Asks what else the listing on screen could be of.
    pub(super) fn fetch_base_options(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(page) = self.pages.last() else {
            return;
        };
        let Some(listing) = &page.listing else {
            return;
        };
        let Some(base) = listing.base.as_ref().filter(|base| base.options.is_none()) else {
            return;
        };
        let (id, kind) = (page.id, base.kind);
        let types = listing.query.types().unwrap_or_default().to_string();
        let work = cx.background_spawn(async move { client.shared(kind, &types) });
        cx.spawn(async move |this, cx| {
            // Without an answer the menu has only the one that is listed.
            let Ok(options) = work.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let page = this.pages.iter_mut().find(|page| page.id == id);
                let listing = page.and_then(|page| page.listing.as_mut());
                if let Some(base) = listing.and_then(|listing| listing.base.as_mut()) {
                    base.options = Some(options);
                    cx.notify();
                }
            });
        })
        .detach();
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
        listing.received = 0;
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
        let more = page
            .listing
            .as_ref()
            .filter(|listing| !listing.fetching && listing.total.is_some() && listing.has_more());
        if let Some(start) = more.map(|listing| listing.received) {
            self.fetch(page.id, start, cx);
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
        let Some(listing) = &mut page.listing else {
            return;
        };
        // Sorted or filtered another way since, or started over.
        if listing.run != run || (start > 0 && start != listing.received) {
            return;
        }
        listing.fetching = false;
        cx.notify();
        let (mut items, total) = match result {
            Ok(found) => found,
            Err(error) => {
                // Asking on and on would not help. What there is stays.
                listing.total = Some(listing.received);
                return self.fail(id, error, cx);
            }
        };
        // None at all must be the end, whatever the server counts.
        let end = start + items.len();
        listing.total = Some(if items.is_empty() { end } else { total });
        listing.received = end;
        // All of it is here, with nothing left out: what can be filtered by
        // is what these have. Of a longer one the server has to say, which
        // it can only for everything of the kind.
        if start == 0 && end >= total && listing.filter.is_empty() {
            listing.choices = Some(FilterChoices::of(&items));
            listing.exact = true;
        }
        // Of several genres the server finds what has any of them.
        items.retain(|item| listing.filter.has_genres(item));
        // Nothing to show for it: on to the next part, which nobody could
        // scroll to.
        let on = items.is_empty() && listing.has_more();
        page.loading = on;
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
        if on {
            self.fetch(id, end, cx);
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
        assert!(listing.has_more());
        let before = listing.asked();
        listing.sort = listing.sort.pick(SortBy::Rating);
        listing.filter.rating = Some(7);
        let asked = listing.asked().key();
        assert_ne!(asked, before.key());
        assert!(asked.contains("GenreIds=g1"));
        assert!(asked.contains("SortBy=CommunityRating"));
        assert!(asked.contains("MinCommunityRating=7"));
        listing.total = Some(3);
        listing.received = 2;
        assert!(listing.has_more());
        listing.received = 3;
        assert!(!listing.has_more());
    }
}

//! Searching while typing. The results are shown as a grid, see `grid`, over
//! the page one was on. Emptying the field leads back to that.

use super::{AppView, Kind};
use crate::library;
use crate::text::{tr, tr_with};
use gpui::{Context, ScrollStrategy, prelude::*};
use std::time::Duration;

/// How long to wait for more typing before searching.
const SEARCH_DELAY: Duration = Duration::from_millis(250);

/// The search whose results are among the open pages.
pub(super) struct Search {
    term: String,
    page: u64,
}

impl AppView {
    /// Searches shortly after the last change to the field, or goes back at
    /// once if it is empty.
    pub(super) fn search_changed(&mut self, cx: &mut Context<Self>) {
        if self.search.read(cx).text().trim().is_empty() {
            return self.search_now(cx);
        }
        self.search_edits += 1;
        let edit = self.search_edits;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if this.search_edits == edit {
                    this.search_now(cx);
                }
            });
        })
        .detach();
    }

    /// Searches for what is in the field. The results before stay on
    /// screen until the new ones are there.
    pub(super) fn search_now(&mut self, cx: &mut Context<Self>) {
        self.search_edits += 1;
        let term = self.search.read(cx).text().trim().to_string();
        if term.is_empty() {
            return self.close_results(cx);
        }
        let id = if let Some(at) = self.results_at() {
            // Back from anything opened from the results.
            self.pages.truncate(at + 1);
            cx.notify();
            let page = &mut self.pages[at];
            let same = self.searching.as_ref().is_some_and(|s| s.term == term);
            if same && page.error.is_none() {
                return;
            }
            page.loading = true;
            page.id
        } else {
            self.page(cx, Kind::Grid, tr("Search"), None)
        };
        self.searching = Some(Search {
            term: term.clone(),
            page: id,
        });
        let Some(client) = self.client.clone() else {
            return;
        };
        let work = cx.background_spawn({
            let term = term.clone();
            async move { library::search(&client, &term) }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                // Another search has taken over.
                if this.searching.as_ref().is_none_or(|s| s.term != term) {
                    return;
                }
                let Some(page) = this.pages.iter_mut().find(|p| p.id == id) else {
                    return;
                };
                page.title = tr_with("Results for \"{0}\"", &[&term]);
                page.loading = false;
                page.error = None;
                page.content.items.clear();
                page.scroll.scroll_to_item(0, ScrollStrategy::Top);
                match result {
                    Ok(loaded) => {
                        page.offline = loaded.offline;
                        page.content.items = loaded.data;
                    }
                    Err(error) => this.fail(id, error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Which of the open pages shows the results of the search, if any.
    pub(super) fn results_at(&self) -> Option<usize> {
        let id = self.searching.as_ref()?.page;
        self.pages.iter().position(|page| page.id == id)
    }

    /// Goes back to the page one was on before searching.
    pub(super) fn close_results(&mut self, cx: &mut Context<Self>) {
        let at = self.results_at();
        self.searching = None;
        let Some(at) = at else {
            return;
        };
        self.pages.truncate(at);
        match self.pages.last() {
            None => self.open_home(cx),
            Some(page) if page.kind == Kind::Settings => self.start_preview(cx),
            Some(_) => {}
        }
        cx.notify();
    }
}

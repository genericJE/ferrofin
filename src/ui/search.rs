//! Searching while typing. The results are shown as a grid, see `grid`.

use super::{AppView, Kind};
use crate::library;
use crate::text::{tr, tr_with};
use gpui::{Context, ScrollStrategy, prelude::*};
use std::time::Duration;

/// How long to wait for more typing before searching.
const SEARCH_DELAY: Duration = Duration::from_millis(250);

impl AppView {
    /// Searches shortly after the last change to the field. Emptying it
    /// leaves the page as it is.
    pub(super) fn search_changed(&mut self, cx: &mut Context<Self>) {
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
            return;
        }
        let id = if let Some(shown) = &mut self.searching {
            // Back from anything opened from the results.
            self.pages.truncate(1);
            cx.notify();
            if *shown == term && self.pages[0].error.is_none() {
                return;
            }
            *shown = term.clone();
            self.pages[0].loading = true;
            self.pages[0].id
        } else {
            self.pages.clear();
            self.searching = Some(term.clone());
            self.page(cx, Kind::Grid, tr("Search"), None)
        };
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
                if this.searching.as_ref() != Some(&term) {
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
}

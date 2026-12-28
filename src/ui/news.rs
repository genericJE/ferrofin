//! What follows when the server says that something has changed.

use super::{AppView, EDIT_GRACE, Kind};
use crate::api::Client;
use crate::library;
use crate::live::{self, Change, News};
use gpui::{Context, prelude::*};

impl AppView {
    /// Listens to the server until signing out.
    pub(super) fn listen(&mut self, client: Client, cx: &mut Context<Self>) {
        let (live, news) = live::connect(client);
        let listener = cx.spawn(async move |this, cx| {
            while let Ok(news) = news.recv().await {
                if this.update(cx, |this, cx| this.heard(news, cx)).is_err() {
                    break;
                }
            }
        });
        self.live = Some((live, listener));
    }

    fn heard(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Connected { missed: true } => self.came_online(cx),
            News::Connected { missed: false } => {}
            News::Watched(changes) => self.watched(changes, cx),
            News::LibraryChanged => {
                self.refresh_views(cx);
                self.refresh_root(cx);
            }
        }
    }

    /// Takes over what was watched, most likely on another device.
    fn watched(&mut self, mut changes: Vec<Change>, cx: &mut Context<Self>) {
        // What was done here a moment ago is newer than what the server had
        // to say then, and what plays here is only told of from here.
        let playing = self.player.read(cx).current();
        let playing = playing.map(|track| track.item.id.clone());
        changes.retain(|change| {
            let edited = self.edited.get(&change.item_id);
            let fresh = edited.is_some_and(|(at, _)| at.elapsed() < EDIT_GRACE);
            !fresh && playing.as_ref() != Some(&change.item_id)
        });
        for change in &changes {
            self.each_copy(&change.item_id, |item| {
                item.user_data = Some(change.state.clone())
            });
        }
        cx.background_spawn(async move {
            for change in changes {
                library::take_in(&change.item_id, &change.state);
            }
        })
        .detach();
        // What to go on with is another matter now, whoever watched it.
        if self.pages.first().is_some_and(|p| p.kind == Kind::Home) {
            self.refresh_root(cx);
        }
        cx.notify();
    }

    /// Asks again for what the first of the open pages lists, home or a
    /// library. It stays as it is meanwhile, and where it is scrolled to.
    pub(super) fn refresh_root(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.pages.first() else {
            return;
        };
        let id = page.id;
        match (&page.kind, page.item.clone()) {
            (Kind::Home, _) => self.load_home(id, cx),
            (Kind::Grid, Some(view)) => self.load_library(id, &view, cx),
            _ => {}
        }
    }
}

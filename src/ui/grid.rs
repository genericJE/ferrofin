//! A library, a folder or the results of a search as a grid of posters, with
//! the menus that sort and filter it.

use super::widgets::{card, menu_box};
use super::{AppView, CARD_GAP, Content, ICON_BUTTON, Kind, Page, SORTS_SETTING};
use crate::api::{Item, Query};
use crate::assets;
use crate::downloads::State;
use crate::filter::{self, Filter, Watched};
use crate::library::{self, Loaded};
use crate::sort::SortBy;
use crate::store;
use crate::text::{tr, tr_with};
use crate::theme::theme;
use crate::tooltip::Tip;
use anyhow::Result;
use gpui::{
    Anchor, AnyElement, App, Context, Div, MouseButton, ScrollHandle, ScrollStrategy, SharedString,
    Stateful, Window, anchored, deferred, div, prelude::*, px, rgb, svg, uniform_list,
};
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

/// How many items a grid asks for at a time.
const GRID_PAGE: usize = 300;
/// Choices for the watched state of a film, and of a show, for which the
/// server does not say whether it was started.
const WATCHED: [(&str, Watched); 3] = [
    ("Unwatched", Watched::No),
    ("In progress", Watched::Started),
    ("Watched", Watched::Yes),
];
const WATCHED_SHOWS: [(&str, Watched); 2] = [WATCHED[0], WATCHED[2]];
/// Ways to sort films; shows have no length of their own.
const SORTS: [(&str, SortBy); 5] = [
    ("Name", SortBy::Name),
    ("Date added", SortBy::Added),
    ("Release date", SortBy::Released),
    ("Rating", SortBy::Rating),
    ("Length", SortBy::Length),
];
/// Choices for the lowest rating.
const RATINGS: [u8; 5] = [9, 8, 7, 6, 5];
/// Width of the menu that lists the filters, and of the list of choices
/// for one of them that opens to its left.
const FILTER_MENU_W: f32 = 230.;
const SORT_MENU_W: f32 = 170.;
const FILTER_LIST_W: f32 = 200.;
const FILTER_LIST_MAX_H: f32 = 480.;
/// Height of a row in either, the space around the rows, and between the
/// two. The list is placed by these.
const FILTER_ROW_H: f32 = 32.;
const FILTER_PAD: f32 = 5.;

/// One filter in the menu: its name, what is chosen, and the choices.
struct FilterList {
    title: &'static str,
    /// The choice made, and its place among the rows.
    chosen: Option<(usize, String)>,
    rows: Vec<Stateful<Div>>,
}

impl FilterList {
    /// `property` is the part of the filter this is about. Clicking the
    /// choice already made lifts it again.
    fn new<T: Clone + PartialEq + 'static>(
        title: &'static str,
        choices: impl Iterator<Item = (String, T)>,
        chosen: &Option<T>,
        property: fn(&mut Filter) -> &mut Option<T>,
        cx: &mut Context<AppView>,
    ) -> Self {
        let mut list = Self {
            title,
            chosen: None,
            rows: Vec::new(),
        };
        for (label, value) in choices {
            let on = chosen.as_ref() == Some(&value);
            if on {
                list.chosen = Some((list.rows.len(), label.clone()));
            }
            let row = filter_row(format!("filter-{title}-{label}"), label)
                .when(on, |row| row.child(check_mark()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let choice = (!on).then(|| value.clone());
                    this.change_filter(|filter| *property(filter) = choice, cx)
                }));
            list.rows.push(row);
        }
        list
    }

    /// Height of the list of choices when nothing limits it.
    fn height(&self) -> f32 {
        // The border is one pixel on each side.
        self.rows.len() as f32 * FILTER_ROW_H + 2. * (FILTER_PAD + 1.)
    }
}

impl AppView {
    pub(super) fn open_library(&mut self, view: &Item, root: bool, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if root {
            self.close_pages(cx);
        }
        let id = self.page(cx, Kind::Grid, &view.name, Some(view.clone()));
        let (saved, view) = (view.id.clone(), view.clone());
        self.fill_grid(
            id,
            format!("library:{}", view.id),
            cx,
            move || library::saved_library(&saved),
            move |start| library::library_page(&client, &view, start, GRID_PAGE),
        );
    }

    /// Opens a page of everything a query finds. Only libraries are kept
    /// for when the server cannot be reached.
    pub(super) fn open_query(&mut self, title: &str, query: Query, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let id = self.page(cx, Kind::Grid, title, None);
        self.fill_grid(
            id,
            format!("query:{}", query.key()),
            cx,
            || None,
            move |start| {
                let data = client.list(&query, start, GRID_PAGE)?;
                Ok(Loaded {
                    data,
                    offline: false,
                })
            },
        );
    }

    /// Fills a grid that is too long for one request: at once with what it
    /// showed last time or with what is `saved`, and then with what `fetch`
    /// gets, on background threads. `fetch` is told how many items it has
    /// got so far, and says how many there are in all.
    fn fill_grid(
        &mut self,
        id: u64,
        key: String,
        cx: &mut Context<Self>,
        saved: impl FnOnce() -> Option<Vec<Item>> + Send + 'static,
        fetch: impl Fn(usize) -> Result<Loaded<(Vec<Item>, usize)>> + Send + Sync + 'static,
    ) {
        let mut known = self.show_remembered(id, &key);
        let fetch = Arc::new(fetch);
        cx.spawn(async move |this, cx| {
            if !known {
                let saved = cx.background_spawn(async move { saved() });
                if let Some(items) = saved.await {
                    known = true;
                    let data = (None, Content::of_items(items));
                    let _ = this.update(cx, |this, cx| this.show_saved(id, &data, cx));
                }
            }
            // It comes in pages. With nothing to show yet each is added as
            // it arrives; otherwise all are compared with what is shown.
            let started = Instant::now();
            let mut all = Vec::new();
            loop {
                let start = all.len();
                let page = cx.background_spawn({
                    let fetch = fetch.clone();
                    async move { fetch(start) }
                });
                let (items, total, offline) = match page.await {
                    Ok(loaded) => (loaded.data.0, loaded.data.1, loaded.offline),
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.arrived(id, key, Err(error), started, cx)
                        });
                        break;
                    }
                };
                // The connection was lost half-way: what there is stays.
                let cut_off = offline && start > 0;
                let more = !items.is_empty() && start + items.len() < total;
                all.extend(items);
                if !more && !cut_off {
                    let data = (None, Content::of_items(all));
                    let loaded = Loaded { data, offline };
                    let _ = this.update(cx, |this, cx| {
                        this.arrived(id, key, Ok(loaded), started, cx)
                    });
                    break;
                }
                let open = this.update(cx, |this, cx| {
                    let Some(page) = this.pages.iter_mut().find(|p| p.id == id) else {
                        return false;
                    };
                    if !known {
                        page.content.items.extend_from_slice(&all[start..]);
                    }
                    if cut_off {
                        page.loading = false;
                        page.offline = true;
                    }
                    cx.notify();
                    true
                });
                if cut_off || !matches!(open, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// The library of films or shows on screen, which can be filtered and
    /// sorted.
    fn filterable(&self) -> Option<&Item> {
        let page = self.pages.last().filter(|page| page.kind == Kind::Grid)?;
        page.item
            .as_ref()
            .filter(|view| matches!(view.collection_type.as_deref(), Some("movies" | "tvshows")))
    }

    /// Which of a page's items to list, by their place in it, sorted.
    pub(super) fn shown(&self, page: &Page, cx: &App) -> Vec<usize> {
        let mut places = self.filtered(page, cx);
        let sort = page.item.as_ref().and_then(|v| self.sorts.get(&v.id));
        if let Some(sort) = sort {
            sort.apply(&page.content.items, &mut places);
        }
        places
    }

    /// Which of a page's items the filter leaves, by their place in it.
    pub(super) fn filtered(&self, page: &Page, cx: &App) -> Vec<usize> {
        let filter = page.item.as_ref().and_then(|v| self.filters.get(&v.id));
        let Some(filter) = filter.filter(|filter| !filter.is_empty()) else {
            return (0..page.content.items.len()).collect();
        };
        // A show counts as downloaded if any of its episodes is.
        let downloads = self.downloads.read(cx);
        let saved: HashSet<&String> = downloads
            .list
            .iter()
            .filter(|d| filter.downloaded && d.state == State::Done)
            .flat_map(|d| [Some(&d.item.id), d.item.series_id.as_ref()])
            .flatten()
            .collect();
        let matches = |item: &Item| filter.matches(item, saved.contains(&item.id));
        (0..page.content.items.len())
            .filter(|index| matches(&page.content.items[*index]))
            .collect()
    }

    fn change_filter(&mut self, change: impl FnOnce(&mut Filter), cx: &mut Context<Self>) {
        let Some(id) = self.filterable().map(|view| view.id.clone()) else {
            return;
        };
        change(self.filters.entry(id).or_default());
        if let Some(page) = self.pages.last() {
            page.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    fn change_sort(&mut self, by: SortBy, cx: &mut Context<Self>) {
        let Some(id) = self.filterable().map(|view| view.id.clone()) else {
            return;
        };
        let sort = self.sorts.entry(id).or_default();
        *sort = sort.pick(by);
        if let Ok(json) = serde_json::to_string(&self.sorts) {
            store::set_setting(SORTS_SETTING, Some(&json));
        }
        if let Some(page) = self.pages.last() {
            page.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// Lists the choices for one filter, with the one made, at `place`,
    /// in view.
    pub(super) fn open_filter(
        &mut self,
        title: &'static str,
        place: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.open_filter != Some(title) {
            self.open_filter = Some(title);
            self.filter_scroll = ScrollHandle::new();
            if let Some(place) = place {
                self.filter_scroll.scroll_to_item(place);
            }
            cx.notify();
        }
    }

    /// A button at the top of a library that opens the menu `id`.
    fn library_button(
        &self,
        id: &'static str,
        icon: &'static str,
        tip: &'static str,
        lit: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let button = div()
            .id(id)
            .tip(tr(tip))
            .size(px(ICON_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .hover(|button| button.bg(rgb(theme().hover)))
            .when(self.open_menu == Some(id), |button| {
                button.bg(rgb(theme().hover))
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(id, cx)))
            .child(svg().path(icon).size(px(18.)).text_color(rgb(if lit {
                theme().accent
            } else {
                theme().muted
            })));
        div().relative().flex_none().child(button)
    }

    /// Puts an open menu below its button.
    fn with_menu(
        &self,
        button: Div,
        id: &'static str,
        menu: impl IntoElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // Covers the window, so that a press outside the menu only closes it
        // and does not also open the film underneath.
        let window_size = window.viewport_size();
        let backdrop = anchored().position(gpui::point(px(0.), px(0.))).child(
            div()
                .w(window_size.width)
                .h(window_size.height)
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.close_menu(id, cx)),
                ),
        );
        let menu = anchored().anchor(Anchor::TopRight).child(menu);
        button.child(deferred(backdrop).with_priority(1)).child(
            div()
                .absolute()
                .right_0()
                .top_full()
                .mt_1()
                .child(deferred(menu).with_priority(2)),
        )
    }

    /// The button to sort a library of films or shows, with its menu. An
    /// arrow shows which way round the current order goes.
    pub(super) fn render_sort(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        const ID: &str = "sort";
        let view = self.filterable()?;
        let sort = self.sorts.get(&view.id).copied().unwrap_or_default();
        let shows = view.collection_type.as_deref() == Some("tvshows");
        let button = self.library_button(ID, assets::SORT, "Sort", false, cx);
        if self.open_menu != Some(ID) {
            return Some(button);
        }
        let room = f32::from(window.viewport_size().height) - 100.;
        let mut menu = menu_box("sort-menu".into(), SORT_MENU_W, room).p(px(FILTER_PAD));
        for (label, by) in SORTS {
            if shows && by == SortBy::Length {
                continue;
            }
            let arrow = if sort.ascending() { "↑" } else { "↓" };
            menu = menu.child(
                filter_row(format!("sort-{label}"), tr(label))
                    .when(by == sort.by, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .text_color(rgb(theme().accent))
                                .child(arrow),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.change_sort(by, cx))),
            );
        }
        Some(self.with_menu(button, ID, menu, window, cx))
    }

    /// The button at the top of a library of films or shows that opens
    /// the menu to filter it. It lights up while a filter is set.
    pub(super) fn render_filters(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        const ID: &str = "filters";
        let view = self.filterable()?;
        let filter = self.filters.get(&view.id).cloned().unwrap_or_default();
        let button = self.library_button(ID, assets::FILTER, "Filter", !filter.is_empty(), cx);
        if self.open_menu != Some(ID) {
            return Some(button);
        }

        // Offer what there is, and always the current choice, which may
        // not have been loaded yet.
        let items = &self.pages.last()?.content.items;
        let mut genres = filter::genres(items);
        genres.extend(filter.genre.clone());
        let mut decades = filter::decades(items);
        decades.extend(filter.decade);
        let watched: &[_] = if view.collection_type.as_deref() == Some("tvshows") {
            &WATCHED_SHOWS
        } else {
            &WATCHED
        };

        let status = watched
            .iter()
            .map(|(label, value)| (tr(label).to_string(), *value));
        let ratings = RATINGS.iter().map(|least| (format!("{least}+"), *least));
        let decades = decades.into_iter().rev();
        let decades = decades.map(|start| (tr_with("{0}s", &[&start]), start));
        let genres = genres.into_iter().map(|genre| (genre.clone(), genre));
        let lists = [
            FilterList::new("Status", status, &filter.watched, |f| &mut f.watched, cx),
            FilterList::new("Rating", ratings, &filter.rating, |f| &mut f.rating, cx),
            FilterList::new("Year", decades, &filter.decade, |f| &mut f.decade, cx),
            FilterList::new("Genre", genres, &filter.genre, |f| &mut f.genre, cx),
        ];

        // What the window leaves below the button.
        let room = f32::from(window.viewport_size().height) - 100.;
        let mut menu = menu_box("filter-menu".into(), FILTER_MENU_W, room).p(px(FILTER_PAD));
        let mut open = None;
        for (index, list) in lists.into_iter().enumerate() {
            let title = list.title;
            let is_open = self.open_filter == Some(title);
            let place = list.chosen.as_ref().map(|(place, _)| *place);
            menu = menu.child(
                filter_row(format!("filter-{title}"), tr(title))
                    .when(is_open, |row| row.bg(rgb(theme().hover)))
                    .children(list.chosen.clone().map(|(_, chosen)| {
                        div()
                            .max_w(px(110.))
                            .truncate()
                            .text_color(rgb(theme().accent))
                            .child(chosen)
                    }))
                    .child(div().flex_none().text_color(rgb(theme().muted)).child("›"))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_filter(title, place, cx)))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.open_filter(title, place, cx);
                        }
                    })),
            );
            if is_open {
                let height = list.height().min(FILTER_LIST_MAX_H).min(room);
                open = Some(
                    menu_box(format!("filter-list-{title}"), FILTER_LIST_W, height)
                        .track_scroll(&self.filter_scroll)
                        .mt(px(list_top(index, height, room)))
                        .p(px(FILTER_PAD))
                        .children(list.rows),
                );
            }
        }
        // These act by themselves, so pointing at them closes the list.
        let no_list = |row: Stateful<Div>, cx: &mut Context<Self>| {
            row.on_hover(cx.listener(|this, over: &bool, _, cx| {
                if *over {
                    this.open_filter = None;
                    cx.notify();
                }
            }))
        };
        let downloaded = filter_row("filter-downloaded".into(), tr("Downloaded"))
            .when(filter.downloaded, |row| row.child(check_mark()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.change_filter(|filter| filter.downloaded = !filter.downloaded, cx)
            }));
        menu = menu.child(no_list(downloaded, cx));
        if !filter.is_empty() {
            let clear = filter_row("filter-clear".into(), tr("Clear filters"))
                .text_color(rgb(theme().muted))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.change_filter(|filter| *filter = Filter::default(), cx)
                }));
            menu = menu.child(no_list(clear, cx));
        }

        let menus = div()
            .flex()
            .items_start()
            .gap(px(FILTER_PAD))
            .children(open)
            .child(menu);
        Some(self.with_menu(button, ID, menus, window, cx))
    }

    pub(super) fn render_grid(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(page) = self.pages.last() else {
            return div().into_any_element();
        };
        let cols = self.cols.max(1);
        let shown = self.shown(page, cx);
        let rows = shown.len().div_ceil(cols);
        uniform_list(
            SharedString::from(format!("grid-{}", page.id)),
            rows,
            cx.processor(move |this, range: Range<usize>, _window, cx| {
                let (Some(page), Some(client)) = (this.pages.last(), this.client.clone()) else {
                    return Vec::new();
                };
                let square = !page.content.items.is_empty()
                    && page.content.items.iter().all(|i| i.is_square());
                let rows: Vec<Vec<Item>> = range
                    .map(|row| {
                        let end = ((row + 1) * cols).min(shown.len());
                        shown[(row * cols).min(end)..end]
                            .iter()
                            .filter_map(|index| page.content.items.get(*index).cloned())
                            .collect()
                    })
                    .collect();
                rows.into_iter()
                    .map(|row| {
                        div()
                            .flex()
                            .gap(px(CARD_GAP))
                            .pb(px(CARD_GAP))
                            .children(row.iter().map(|item| card(item, &client, square, cx)))
                    })
                    .collect()
            }),
        )
        .track_scroll(&page.scroll)
        .size_full()
        .into_any_element()
    }
}

/// A row in the filter menu, in one of its lists or in the sort menu.
fn filter_row(id: String, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .h(px(FILTER_ROW_H))
        .flex_none()
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded_md()
        .cursor_pointer()
        .hover(|row| row.bg(rgb(theme().hover)))
        .child(div().flex_1().min_w(px(0.)).truncate().child(label.into()))
}

fn check_mark() -> Div {
    div().flex_none().text_color(rgb(theme().accent)).child("✓")
}

/// Where a list of this height begins, next to the row at `row` of the
/// menu: level with it if there is room below, otherwise higher up.
fn list_top(row: usize, height: f32, room: f32) -> f32 {
    (row as f32 * FILTER_ROW_H).min(room - height).max(0.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_lists_stay_in_the_window() {
        // Room for it: level with its row.
        assert_eq!(list_top(2, 100., 600.), 2. * FILTER_ROW_H);
        // Not quite: as low as it fits.
        assert_eq!(list_top(3, 550., 600.), 50.);
        assert_eq!(list_top(3, 600., 600.), 0.);
    }
}

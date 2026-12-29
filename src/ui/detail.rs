//! The pages about one item: a film or an episode, a show, a season, an album.

use super::item_menu::with_item_menu;
use super::person::{credited, life};
use super::playback::clock;
use super::widgets::{
    Shape, action_button, art_width, card_with, episode_label, icon_button, lead_cell, list_row,
    play_art, poster, row_art, runtime_cell, watched_badge, watched_tip,
};
use super::{AppView, CARD_GAP, CARD_W, Content, EPISODE_ART, Kind, Page, PageData};
use crate::api::{Client, Details, Item, Named, Query, Unreachable, WebLink};
use crate::assets;
use crate::downloads::State;
use crate::images;
use crate::library::{self, Loaded};
use crate::sort::Sort;
use crate::text::{date, tr, tr_with};
use crate::theme::theme;
use crate::tooltip::Tip;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ObjectFit, SharedString, Window, div, img,
    linear_color_stop, linear_gradient, prelude::*, px, rgb,
};
use jiff::{SignedDuration, Zoned};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Height of the picture behind an item's page, and how much of it shows.
const BACKDROP_H: f32 = 480.;
const BACKDROP_OPACITY: f32 = 0.4;
/// Width of what stands before the links to genres, studios and so on.
const CREDIT_LABEL_W: f32 = 80.;
/// The most room an item's drawn name may take.
const LOGO_W: f32 = 320.;
const LOGO_H: f32 = 90.;

/// How much of a season, a show or an album is downloaded.
#[derive(Clone, Copy, Default)]
pub(super) struct Saved {
    /// Files on disk.
    saved: usize,
    /// Running or queued.
    waiting: usize,
    total: usize,
}

impl Saved {
    /// "2 of 6".
    fn label(&self) -> String {
        tr_with("{0} of {1}", &[&self.saved, &self.total])
    }
}

/// The number of the row of episodes to go on with, on a show's page, which
/// has no chapters.
const NEXT_UP_ROW: usize = 1;
const NEXT_UP_CARDS: usize = 12;

/// `item` and what follows it on `page`, if that lists it among others to
/// play one after the other. Otherwise just the item.
fn queue_from(page: Option<&Page>, item: &Item) -> (Vec<Item>, usize) {
    let list = page.filter(|page| matches!(page.kind, Kind::Season | Kind::Series | Kind::Album));
    list.and_then(|page| {
        let items = &page.content.items;
        let index = items.iter().position(|other| other.id == item.id)?;
        Some((items.clone(), index))
    })
    .unwrap_or_else(|| (vec![item.clone()], 0))
}

/// Where one of the names below an item's description leads.
enum Link {
    /// To everything that shares it.
    Query(Query),
    /// To a page of its own.
    Item(Box<Item>),
    /// To a page on the web, opened in the browser.
    Web(String),
}

/// Links to pages on the web. The addresses come from the server, so
/// nothing else is let through.
fn web_pages(links: &[WebLink]) -> Vec<(String, Link)> {
    let is_page = |url: &str| url.starts_with("https://") || url.starts_with("http://");
    let links = links.iter().filter(|link| is_page(&link.url));
    links
        .map(|link| (link.name.clone(), Link::Web(link.url.clone())))
        .collect()
}

impl AppView {
    pub(super) fn open_item(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        let target = item.clone();
        match item.kind.as_str() {
            "Series" => {
                let id = self.page(cx, Kind::Series, &item.name, Some(target.clone()));
                self.load_related(id, item, cx);
                let series_id = target.id.clone();
                self.load(
                    id,
                    format!("series:{}", target.id),
                    cx,
                    move || {
                        let (item, details) = saved_in_full(&series_id);
                        let content = Content {
                            seasons: library::saved_seasons(&series_id)?,
                            items: library::saved_episodes(&series_id, None)?,
                            details,
                            ..Content::default()
                        };
                        Some((item, content))
                    },
                    move |client| {
                        let seasons = library::seasons(&client, &target.id)?;
                        // Every episode: for the counts beside the seasons
                        // and for playing the show from here.
                        let episodes = library::episodes(&client, &target.id, None)?;
                        let (item, details) = in_full(&client, &target.id);
                        let content = Content {
                            seasons: seasons.data,
                            items: episodes.data,
                            details,
                            ..Content::default()
                        };
                        Ok(Loaded {
                            offline: seasons.offline || episodes.offline,
                            data: (item, content),
                        })
                    },
                );
            }
            "Season" => {
                let id = self.page(cx, Kind::Season, &item.name, Some(target.clone()));
                let season_id = target.id.clone();
                let series_id = target.series_id.clone().unwrap_or_default();
                let saved_in = series_id.clone();
                self.load(
                    id,
                    format!("season:{}", target.id),
                    cx,
                    move || {
                        let episodes = library::saved_episodes(&saved_in, Some(&season_id))?;
                        let (item, details) = saved_in_full(&season_id);
                        Some((item, Content::about(details, episodes)))
                    },
                    move |client| {
                        let episodes = library::episodes(&client, &series_id, Some(&target.id))?;
                        Ok(episodes.map(|episodes| {
                            let (item, details) = in_full(&client, &target.id);
                            // The page does without them if need be.
                            let missing = client.missing_episodes(&series_id, &target.id);
                            let content = Content {
                                missing: missing.unwrap_or_default(),
                                ..Content::about(details, episodes)
                            };
                            (item, content)
                        }))
                    },
                );
            }
            "MusicAlbum" => {
                let id = self.page(cx, Kind::Album, &item.name, Some(target.clone()));
                self.load_related(id, item, cx);
                let album_id = target.id.clone();
                self.load(
                    id,
                    format!("album:{}", target.id),
                    cx,
                    move || {
                        let tracks = library::saved_album(&album_id)?;
                        let (item, details) = saved_in_full(&album_id);
                        Some((item, Content::about(details, tracks)))
                    },
                    move |client| {
                        let tracks = library::album_tracks(&client, &target.id)?;
                        Ok(tracks.map(|tracks| {
                            let (item, details) = in_full(&client, &target.id);
                            (item, Content::about(details, tracks))
                        }))
                    },
                );
            }
            "MusicArtist" => self.open_artist(&target, cx),
            "Person" => self.open_person(&target, cx),
            "Audio" => self.play(vec![target], 0, false, window, cx),
            _ if item.is_video() => {
                let id = self.page(cx, Kind::Detail, &item.name, Some(target.clone()));
                self.load_related(id, item, cx);
                let item_id = target.id.clone();
                self.load(
                    id,
                    format!("item:{}", target.id),
                    cx,
                    move || {
                        let full = library::saved_full_item(&item_id)?;
                        Some((Some(full.item), Content::about(full.details, Vec::new())))
                    },
                    move |client| match library::full_item(&client, &target.id) {
                        Ok(full) => Ok(full.map(|full| {
                            (Some(full.item), Content::about(full.details, Vec::new()))
                        })),
                        // The page has enough to go by, and to play a
                        // download from.
                        Err(error) if error.is::<Unreachable>() => Ok(Loaded {
                            data: PageData::default(),
                            offline: true,
                        }),
                        Err(error) => Err(error),
                    },
                );
            }
            _ => self.open_library(item, false, cx),
        }
        cx.notify();
    }

    /// Draws the page of a film or an episode anew whenever the minute
    /// turns, for it says when the video would be over if started now. Runs
    /// for the lifetime of the view.
    pub(super) fn watch_clock(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let now = SystemTime::now().duration_since(UNIX_EPOCH);
                let into_minute = now.map_or(0, |now| now.as_secs() % 60);
                // A second past the turn, to be sure it has happened.
                let wait = Duration::from_secs(61 - into_minute);
                cx.background_executor().timer(wait).await;
                let shown = this.update(cx, |this, cx| {
                    if this.pages.last().is_some_and(|p| p.kind == Kind::Detail) {
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// How much of a set of episodes or tracks is downloaded.
    pub(super) fn saved<'a>(&self, items: impl Iterator<Item = &'a Item>, cx: &App) -> Saved {
        let downloads = self.downloads.read(cx);
        let mut have = Saved::default();
        for item in items {
            have.total += 1;
            match downloads.get(&item.id).map(|download| &download.state) {
                Some(State::Done) => have.saved += 1,
                Some(State::Active | State::Queued) => have.waiting += 1,
                _ => {}
            }
        }
        have
    }

    /// Goes up from an episode to its season, or from either to the show.
    /// If that page is already open further down, returns to it instead
    /// of opening it a second time.
    fn open_parent(&mut self, parent: &Item, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.pages.iter().rposition(|page| {
            matches!(page.kind, Kind::Series | Kind::Season)
                && page.item.as_ref().is_some_and(|item| item.id == parent.id)
        });
        // Those below the results of a search are only there to go back to.
        let results = self.results_at();
        match open.filter(|index| Some(*index) > results) {
            Some(index) => {
                self.clear_player_error(cx);
                self.pages.truncate(index + 1);
                cx.notify();
            }
            None => self.open_item(parent, window, cx),
        }
    }

    /// The path above an episode or a season, as links: the show, then for
    /// an episode its season. `quiet` links only stand out when pointed at.
    fn render_parents(&self, item: &Item, quiet: bool, cx: &mut Context<Self>) -> Option<Div> {
        let (series, season) = parents(item);
        // An album leads to who made it in the same way.
        let series = series.or_else(|| album_artist(item))?;
        let link = |id: &'static str, parent: Item, cx: &mut Context<Self>| {
            div()
                .id(id)
                .cursor_pointer()
                .text_color(rgb(if quiet { theme().muted } else { theme().accent }))
                .hover(move |style| {
                    style.text_color(rgb(if quiet {
                        theme().accent
                    } else {
                        theme().link_hover
                    }))
                })
                .child(parent.name.clone())
                .on_click(cx.listener(move |this, _, window, cx| {
                    // Not also a click on the row it may be in.
                    cx.stop_propagation();
                    this.open_parent(&parent, window, cx)
                }))
        };
        let separator = || div().flex_none().text_color(rgb(theme().muted)).child("›");
        let mut path = div().flex().items_center().gap_2().child(
            // The one to be cut short when there is little room.
            link("parent-series", series, cx).min_w(px(0.)).truncate(),
        );
        if let Some(season) = season {
            path = path
                .child(separator())
                .child(link("parent-season", season, cx).flex_none());
        }
        if let Some(episode) = episode_label(item) {
            path = path.child(separator()).child(
                div()
                    .flex_none()
                    .text_color(rgb(theme().muted))
                    .child(episode),
            );
        }
        Some(path)
    }

    /// An item's name, which opens its page, with links to what it belongs
    /// to below. Tracks have no page, so theirs is only text.
    pub(super) fn linked_name(&self, item: &Item, cx: &mut Context<Self>) -> (Div, Div) {
        let target = item.clone();
        let name = div()
            .id("name")
            .min_w(px(0.))
            .truncate()
            .child(item.name.clone())
            .when(item.is_video(), |name| {
                name.cursor_pointer()
                    .hover(|style| style.text_color(rgb(theme().accent)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        // The library's copy knows what was watched since.
                        let saved = library::saved_item(&target.id);
                        this.open_item(saved.as_ref().unwrap_or(&target), window, cx)
                    }))
            });
        let below = self.render_parents(item, true, cx).unwrap_or_else(|| {
            div()
                .text_color(rgb(theme().muted))
                .truncate()
                .child(item.subtitle())
        });
        // In a row of its own, so that only the text itself is the link.
        (div().flex().child(name), below)
    }

    /// What to play for an item opened from a list: the whole list, from
    /// that item on. Otherwise just the item.
    fn with_following(&self, item: &Item) -> (Vec<Item>, usize) {
        queue_from(self.pages.iter().rev().nth(1), item)
    }

    /// The same for an item in the list on screen.
    pub(super) fn with_listed(&self, item: &Item) -> (Vec<Item>, usize) {
        queue_from(self.pages.last(), item)
    }

    /// The wide picture behind the page of an item. It stays where it is
    /// while the page scrolls, faint enough to read text on.
    pub(super) fn render_backdrop(&self, cx: &mut App) -> Option<Div> {
        let page = self.pages.last()?;
        if !matches!(
            page.kind,
            Kind::Detail | Kind::Series | Kind::Season | Kind::Album | Kind::Artist
        ) {
            return None;
        }
        let url = self.client.as_ref()?.backdrop_url(page.item.as_ref()?)?;
        let image = images::get(&url, cx)?;
        let background = rgb(theme().background);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(BACKDROP_H))
                // The picture covers more than this where shapes differ.
                .overflow_hidden()
                .child(
                    img(image)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .opacity(BACKDROP_OPACITY),
                )
                // It fades into the page towards the bottom.
                .child(div().absolute().inset_0().bg(linear_gradient(
                    180.,
                    linear_color_stop(background.alpha(0.), 0.),
                    linear_color_stop(background, 1.),
                ))),
        )
    }

    /// An item's name, large: as its makers draw it, where the server has
    /// that, or else as text.
    fn render_name(&self, item: &Item, client: &Client, cx: &mut App) -> Div {
        let logo = client.logo_url(item).and_then(|url| images::get(&url, cx));
        match logo {
            Some(logo) => {
                let size = logo.size(0);
                let (width, height) = (size.width.0 as f32, size.height.0 as f32);
                let scale = (LOGO_W / width).min(LOGO_H / height);
                div().child(img(logo).w(px(width * scale)).h(px(height * scale)))
            }
            None => div().text_2xl().child(item.name.clone()),
        }
    }

    /// What an item is filed under, and who made it: a line of links for
    /// each, to everything else that shares it.
    fn render_credits(&self, item: &Item, details: &Details, cx: &mut Context<Self>) -> Div {
        // Music has genres and tags of its own.
        let types = if item.is_square() {
            "MusicAlbum"
        } else {
            "Movie,Series"
        };
        let alike = |parameter, value: &str| Query::of_types(types).with(parameter, value);
        let filed = |parameter, named: &[Named]| -> Vec<(String, Link)> {
            let links = named.iter();
            links
                .map(|named| {
                    let query = alike(parameter, &named.id);
                    (named.name.clone(), Link::Query(query))
                })
                .collect()
        };
        let made = |kind| -> Vec<(String, Link)> {
            let people = credited(&details.people, |person| person.kind == kind);
            let links = people.into_iter();
            links
                .map(|(person, _)| (person.name.clone(), Link::Item(Box::new(person.item()))))
                .collect()
        };
        let tags = details.tags.iter();
        let trailer = |link: &WebLink| WebLink {
            name: match link.name.as_str() {
                "" => tr("Trailer").to_string(),
                name => name.to_string(),
            },
            ..link.clone()
        };
        let trailers: Vec<WebLink> = details.remote_trailers.iter().map(trailer).collect();
        // What a list of everything that shares one of these is called.
        let title_of = |label: &str, name: &str| match label {
            "Genres" => tr_with("Genre: {0}", &[&name]),
            "Studios" => tr_with("Studio: {0}", &[&name]),
            "Tags" => tr_with("Tag: {0}", &[&name]),
            _ => name.to_string(),
        };
        let lines = [
            ("Genres", filed("GenreIds", &details.genre_items)),
            ("Directors", made("Director")),
            ("Writers", made("Writer")),
            ("Studios", filed("StudioIds", &details.studios)),
            (
                "Tags",
                tags.map(|tag| (tag.clone(), Link::Query(alike("Tags", tag))))
                    .collect(),
            ),
            ("Trailers", web_pages(&trailers)),
            ("Links", web_pages(&details.external_urls)),
        ];
        let mut credits = div().flex().flex_col().gap_1();
        for (label, links) in lines {
            if links.is_empty() {
                continue;
            }
            let last = links.len() - 1;
            let links = links.into_iter().enumerate().map(|(index, (name, link))| {
                let comma = if index < last { "," } else { "" };
                let title = title_of(label, &name);
                div()
                    .flex()
                    .child(
                        div()
                            .id((label, index))
                            .cursor_pointer()
                            .hover(|style| style.text_color(rgb(theme().accent)))
                            .child(name)
                            .on_click(cx.listener(move |this, _, window, cx| match &link {
                                Link::Query(query) => {
                                    this.open_query(&title, query.clone(), Sort::default(), cx)
                                }
                                Link::Item(item) => this.open_item(item, window, cx),
                                Link::Web(url) => cx.open_url(url),
                            })),
                    )
                    .child(comma)
            });
            credits = credits.child(
                div()
                    .flex()
                    .child(
                        div()
                            .w(px(CREDIT_LABEL_W))
                            .flex_none()
                            .text_color(rgb(theme().muted))
                            .child(tr(label)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_wrap()
                            .gap_x_1()
                            .children(links),
                    ),
            );
        }
        credits
    }

    pub(super) fn render_header(
        &self,
        item: &Item,
        details: &Details,
        client: &Client,
        cx: &mut Context<Self>,
    ) -> Div {
        let height = if item.is_wide() || item.is_square() {
            180.
        } else {
            270.
        };
        let width = art_width(item, height);
        let is_person = item.kind == "Person";
        let mut facts = if is_person {
            life(item, details)
        } else {
            Vec::new()
        };
        if !is_person {
            facts.extend(released(item));
        }
        if let Some(runtime) = item.runtime_secs() {
            facts.push(tr_with("{0} min", &[&(runtime / 60.0).round()]));
        }
        if let Some(rating) = &item.official_rating {
            facts.push(rating.clone());
        }
        if let Some(rating) = item.community_rating {
            facts.push(format!("★ {rating:.1}"));
        }
        if let Some(rating) = item.critic_rating {
            facts.push(tr_with("Critics {0}%", &[&rating.round()]));
        }
        if item.is_video()
            && let Some(runtime) = item.runtime_secs()
        {
            let left = (runtime - item.resume_secs()).max(0.);
            let end = Zoned::now().saturating_add(SignedDuration::from_secs(left as i64));
            facts.push(tr_with("Ends at {0}", &[&end.strftime("%H:%M")]));
        }
        // Episodes and seasons show where they belong as links instead.
        let parents = self.render_parents(item, false, cx);
        let subtitle = match item.kind.as_str() {
            "Episode" | "MusicAlbum" if parents.is_none() => item.subtitle(),
            _ => String::new(),
        };
        div()
            .flex()
            .gap_5()
            .child(
                poster(item, client, width, height, cx)
                    // Always visible here: there is no card to hover.
                    .children(watched_badge(item, None, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(self.render_name(item, client, cx))
                    .children(parents)
                    .when(!subtitle.is_empty(), |d| {
                        d.child(div().text_color(rgb(theme().muted)).child(subtitle))
                    })
                    .child(
                        div()
                            .text_color(rgb(theme().muted))
                            .child(facts.join("  ·  ")),
                    )
                    .when_some(details.taglines.first().cloned(), |d, tagline| {
                        d.child(div().max_w(px(720.)).italic().child(tagline))
                    })
                    .when_some(item.overview.clone(), |d, overview| {
                        d.child(div().max_w(px(720.)).line_clamp(8).child(overview))
                    })
                    .child(self.render_credits(item, details, cx)),
            )
    }

    pub(super) fn render_detail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (Some(page), Some(client)) = (self.pages.last(), self.client.clone()) else {
            return div().into_any_element();
        };
        let Some(item) = page.item.clone() else {
            return div().into_any_element();
        };
        let details = page.content.details.clone();
        let (queue, index) = self.with_following(&item);
        let chapters = self.render_chapters(&item, &details.chapters, &queue, index, cx);
        let resume = item.resume_secs();
        let mut actions = div().flex().items_center().gap_2().pt_2();
        if resume > 10.0 {
            let (queue, index) = (queue.clone(), index);
            actions = actions.child(
                action_button(
                    "resume",
                    assets::PLAY,
                    tr_with("Resume from {0}", &[&clock(resume)]),
                    true,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.play(queue.clone(), index, true, window, cx)
                })),
            );
        }
        let play = if resume > 10.0 {
            action_button("play", assets::PLAY, tr("Play from start"), false)
        } else {
            action_button("play", assets::PLAY, tr("Play"), true)
        };
        actions = actions
            .child(play.on_click(cx.listener(move |this, _, window, cx| {
                this.play(queue.clone(), index, false, window, cx)
            })))
            .child(self.download_controls(&item, cx))
            .child(
                icon_button("media-info", assets::INFO, tr("Media info")).on_click(cx.listener({
                    let item = item.clone();
                    move |this, _, window, cx| this.open_media_info(&item, window, cx)
                })),
            );
        div()
            .id("detail")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            .gap_3()
            .child(self.render_header(&item, &details, &client, cx))
            .child(actions)
            .children(chapters)
            .children(self.render_cast(&details.people, cx))
            .children(self.render_related(cx))
            .into_any_element()
    }

    /// Series and album pages: a header plus a list of episodes or tracks.
    pub(super) fn render_children(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(client) = self.client.clone() else {
            return div().into_any_element();
        };
        let Some(page) = self.pages.last() else {
            return div().into_any_element();
        };
        let Some(item) = page.item.clone() else {
            return div().into_any_element();
        };
        let (items, seasons) = (page.content.items.clone(), page.content.seasons.clone());
        let details = page.content.details.clone();
        let is_series = page.kind == Kind::Series;
        let is_season = page.kind == Kind::Season;

        let all = items.clone();
        // A show goes on where one left off.
        let next = if is_series { next_up(&all) } else { None };
        let start = next.unwrap_or(0);
        let begun_watching = all.iter().any(|e| e.played() || e.resume_secs() > 10.0);
        let resume = next.is_some_and(|next| all[next].resume_secs() > 10.0);
        let play_label = match next.filter(|_| begun_watching) {
            Some(next) if resume => tr_with("Resume {0}", &[&numbered(&all[next])]),
            Some(next) => tr_with("Play {0}", &[&numbered(&all[next])]),
            None => tr("Play").to_string(),
        };
        let up_next: Vec<Item> = match next.filter(|_| begun_watching) {
            Some(next) => all[next..].iter().take(NEXT_UP_CARDS).cloned().collect(),
            None => Vec::new(),
        };
        // One download button per level: the page's own item, whole. It
        // is there while it would still fetch something.
        let have = self.saved(items.iter(), cx);
        let begun = have.saved + have.waiting > 0;
        let download = (!begun || have.saved + have.waiting < have.total).then(|| {
            let label = if begun {
                "Download the rest"
            } else if is_series {
                "Download series"
            } else if is_season {
                "Download season"
            } else {
                "Download album"
            };
            let whole = item.clone();
            action_button("download-all", assets::DOWNLOAD, tr(label), false).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.downloads
                        .update(cx, |downloads, cx| downloads.enqueue(&whole, cx))
                },
            ))
        });
        let status = if have.waiting > 0 {
            Some(tr_with("Downloading  ·  {0} saved", &[&have.label()]))
        } else if begun && have.saved == have.total {
            Some(tr("Saved").to_string())
        } else {
            begun.then(|| tr_with("{0} saved", &[&have.label()]))
        };
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .pt_2()
            .child(
                action_button("play-all", assets::PLAY, play_label, true).on_click(cx.listener(
                    move |this, _, window, cx| this.play(all.clone(), start, resume, window, cx),
                )),
            )
            .children(download)
            .children(
                status.map(|status| div().pl_1().text_color(rgb(theme().muted)).child(status)),
            );

        let column = div()
            .id("children")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            .gap_3()
            .child(self.render_header(&item, &details, &client, cx))
            .child(actions);

        // A show lists its seasons as poster cells; each opens its own
        // page of episodes.
        if is_series {
            let mut list = div().flex().flex_wrap().gap(px(CARD_GAP)).pt_2();
            for mut season in seasons {
                season.series_name.get_or_insert_with(|| item.name.clone());
                season.series_id.get_or_insert_with(|| item.id.clone());
                // A season without art of its own shows the show's.
                if season.series_primary_image_tag.is_none() {
                    season.series_primary_image_tag = item.image_tags.get("Primary").cloned();
                }
                let art = poster(&season, &client, CARD_W, CARD_W * 1.5, cx);
                let episodes: Vec<&Item> = items
                    .iter()
                    .filter(|episode| episode.season_id.as_deref() == Some(season.id.as_str()))
                    .collect();
                let count = match episodes.len() {
                    1 => tr("1 episode").to_string(),
                    count => tr_with("{0} episodes", &[&count]),
                };
                let watched = !episodes.is_empty() && episodes.iter().all(|e| e.played());
                let name = season.name.clone();
                // The season's download button: an arrow until its episodes
                // are queued, then how many are saved, then "Saved".
                let have = self.saved(episodes.iter().copied(), cx);
                let download = if have.total > 0 && have.saved == have.total {
                    div().text_color(rgb(theme().muted)).child(tr("Saved"))
                } else if have.waiting > 0 {
                    div().text_color(rgb(theme().muted)).child(have.label())
                } else {
                    // A season saved in part says so on its button, which
                    // then fetches only what is missing.
                    let label = if have.saved > 0 {
                        have.label()
                    } else {
                        String::new()
                    };
                    let downloads = self.downloads.clone();
                    let whole = season.clone();
                    div().child(
                        action_button(
                            format!("season-dl-{}", season.id),
                            assets::DOWNLOAD,
                            label,
                            false,
                        )
                        .tip(if have.saved > 0 {
                            tr("Download the rest")
                        } else {
                            tr("Download season")
                        })
                        .px_2()
                        .py_1()
                        .on_click(move |_, _, cx| {
                            // Not also a click on the cell, which opens
                            // the season.
                            cx.stop_propagation();
                            downloads.update(cx, |downloads, cx| downloads.enqueue(&whole, cx))
                        }),
                    )
                };
                let cell = div().id(SharedString::from(format!("season-{}", season.id)));
                list = list.child(
                    with_item_menu(cell, &season, cx)
                        .w(px(CARD_W))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_item(&season, window, cx)
                        }))
                        .child(art)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().min_w(px(0.)).truncate().child(name))
                                .when(watched, |line| {
                                    line.child(div().text_color(rgb(theme().accent)).child("✓"))
                                }),
                        )
                        // The count and the download button share a line of
                        // fixed height, so cells line up whatever the button
                        // currently says.
                        .child(
                            div()
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .child(div().text_color(rgb(theme().muted)).truncate().child(count))
                                .child(div().flex_none().child(download)),
                        ),
                );
            }
            let up_next = (!up_next.is_empty()).then(|| {
                let cards = up_next.iter().map(|episode| {
                    let below = numbered(episode);
                    card_with(episode, below, &client, Shape::Wide, cx)
                });
                let cards = cards.collect();
                self.item_row(NEXT_UP_ROW, tr("Next up"), cards)
            });
            return column
                .children(up_next)
                .child(list)
                .children(self.render_cast(&details.people, cx))
                .children(self.render_related(cx))
                .into_any_element();
        }

        let mut list = div().flex().flex_col();
        // Episodes without a file stand where their numbers put them.
        let missing = self.pages.last().map(|page| page.content.missing.clone());
        let missing = missing.unwrap_or_default();
        let today = Zoned::now().strftime("%Y-%m-%d").to_string();
        let places: Vec<usize> = missing.iter().map(|m| place_among(m, &items)).collect();
        let absent_before = |index: usize| -> Vec<Div> {
            let here = missing.iter().zip(&places);
            let here = here.filter(|(_, place)| **place == index);
            here.map(|(episode, _)| missing_row(episode, &today))
                .collect()
        };
        let season_number = item.index_number.filter(|_| is_season);
        let discs = discs(&items);
        for (index, child) in items.iter().enumerate() {
            list = list.children(absent_before(index));
            if let Some(disc) = discs.get(&index) {
                list = list.child(
                    div()
                        .px_3()
                        .pt_3()
                        .pb_1()
                        .text_color(rgb(theme().muted))
                        .child(tr_with("Disc {0}", &[disc])),
                );
            }
            let queue = items.clone();
            let resume = child.resume_secs() > 10.0;
            let played = child.played();
            let state = if played {
                "✓".to_string()
            } else if let Some(fraction) = child.progress() {
                format!("{:.0}%", fraction * 100.)
            } else if child.is_video() {
                // A faint mark to click for marking the episode watched.
                "○".to_string()
            } else {
                String::new()
            };
            let toggle_id = child.id.clone();
            let can_toggle = child.is_video();
            // Episodes show their still; tracks share the album's cover
            // above and get none.
            let play = cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.play(queue.clone(), index, resume, window, cx)
            });
            let row = list_row(format!("row-{}", child.id))
                .group("row")
                .cursor_pointer();
            let row = with_item_menu(row, child, cx);
            // An episode plays from its picture, and the rest of its row
            // opens its page. A track has neither, so its row plays it.
            let (row, art) = if child.kind == "Episode" {
                let target = child.clone();
                let art = play_art(row_art(child, &client, cx), "row")
                    .id(SharedString::from(format!("play-{}", child.id)))
                    .on_click(play);
                let row = row.on_click(
                    cx.listener(move |this, _, window, cx| this.open_item(&target, window, cx)),
                );
                (row, Some(art))
            } else {
                (row.on_click(play), None)
            };
            list =
                list.child(
                    row.child(lead_cell(
                        // A special that is listed where it aired.
                        if child.parent_index_number == Some(0)
                            && season_number.is_some_and(|n| n != 0)
                        {
                            tr("SP").to_string()
                        } else {
                            let number = child.index_number.map(|n| n.to_string());
                            number.unwrap_or_default()
                        },
                    ))
                    .children(art)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(div().truncate().child(child.name.clone()))
                            .children(child.overview.clone().filter(|_| is_season).map(
                                |overview| {
                                    div()
                                        .text_sm()
                                        .text_color(rgb(theme().muted))
                                        .line_clamp(2)
                                        .child(overview)
                                },
                            )),
                    )
                    // The columns right of the name have fixed widths, so the
                    // runtime stays put when the watched mark or the download
                    // button's label changes.
                    .child(
                        div()
                            .id(SharedString::from(format!("played-{}", child.id)))
                            .w(px(44.))
                            .flex_none()
                            .flex()
                            .justify_end()
                            .text_color(rgb(if state == "○" {
                                theme().faint_hover
                            } else {
                                theme().accent
                            }))
                            .child(state)
                            // Clicking the mark toggles watched, without
                            // also starting playback of the row.
                            .when(can_toggle, |cell| {
                                cell.tip(watched_tip(played)).cursor_pointer().on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.set_played(&toggle_id, !played, cx)
                                    }),
                                )
                            }),
                    )
                    .child(runtime_cell(child))
                    .child(self.download_status(child, cx))
                    .child(self.download_action(child, cx)),
                );
        }
        list = list.children(absent_before(items.len()));
        column
            .child(list)
            .children(self.render_related(cx))
            .into_any_element()
    }
}

/// Who made an album, as an item that can be opened.
pub(super) fn album_artist(item: &Item) -> Option<Item> {
    let artist = item
        .album_artists
        .first()
        .filter(|_| item.kind == "MusicAlbum")?;
    Some(Item {
        id: artist.id.clone(),
        name: artist.name.clone(),
        kind: "MusicArtist".into(),
        ..Item::default()
    })
}

/// Where each disc of an album begins among its `tracks`, and its number.
/// Empty for an album of one disc.
fn discs(tracks: &[Item]) -> HashMap<usize, i32> {
    let mut starts = HashMap::new();
    let mut last = None;
    for (index, track) in tracks.iter().enumerate() {
        let disc = track.parent_index_number.filter(|_| track.is_audio());
        if let Some(disc) = disc.filter(|disc| last != Some(*disc)) {
            starts.insert(index, disc);
            last = Some(disc);
        }
    }
    if starts.len() < 2 {
        starts.clear();
    }
    starts
}

/// Before which of `episodes` one without a file belongs, by its number.
fn place_among(missing: &Item, episodes: &[Item]) -> usize {
    let later = |episode: &Item| {
        episode.parent_index_number == missing.parent_index_number
            && episode.index_number > missing.index_number
    };
    episodes.iter().position(later).unwrap_or(episodes.len())
}

/// Why an episode has no file: it is yet to come out, as of `today`
/// ("2026-12-29"), or it is not there.
fn absence(episode: &Item, today: &str) -> String {
    let day = episode.premiere_date.as_deref();
    let upcoming = day
        .and_then(|day| day.get(..10))
        .is_some_and(|day| day > today);
    match (upcoming, day.and_then(date)) {
        (true, Some(day)) => tr_with("Airs on {0}", &[&day]),
        (true, None) => tr("Upcoming").to_string(),
        (false, _) => tr("Missing").to_string(),
    }
}

/// The row of an episode there is no file for. Nothing can be done with it.
fn missing_row(episode: &Item, today: &str) -> Div {
    let number = episode.index_number.map(|number| number.to_string());
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .text_color(rgb(theme().muted))
        .child(lead_cell(number.unwrap_or_default()))
        // As wide as a still, so that the names line up.
        .child(div().w(px(EPISODE_ART.0)).flex_none())
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_0p5()
                .child(div().truncate().child(episode.name.clone()))
                .child(div().text_sm().child(absence(episode, today))),
        )
}

/// An episode in short, as in "S2:E5".
fn numbered(episode: &Item) -> String {
    match (episode.parent_index_number, episode.index_number) {
        (Some(season), Some(number)) => tr_with("S{0}:E{1}", &[&season, &number]),
        (None, Some(number)) => tr_with("Episode {0}", &[&number]),
        _ => episode.name.clone(),
    }
}

/// The episode of a show to go on with, by its place among `episodes`:
/// one that was begun, or else the first not yet watched after the last
/// that was. Specials are only next when there is nothing else. `None` when
/// all are watched.
fn next_up(episodes: &[Item]) -> Option<usize> {
    let regular = |episode: &Item| episode.parent_index_number != Some(0);
    let open = |episode: &Item| !episode.played();
    let last = episodes.iter().rposition(|e| regular(e) && e.played());
    let after = last.map_or(0, |last| last + 1);
    let from = |start: usize, wanted: &dyn Fn(&Item) -> bool| {
        let mut later = episodes.iter().enumerate().skip(start);
        later.find(|(_, e)| wanted(e)).map(|(index, _)| index)
    };
    from(after, &|e| open(e) && e.resume_secs() > 10.0)
        .or_else(|| from(after, &|e| open(e) && regular(e)))
        .or_else(|| from(0, &|e| open(e) && regular(e)))
        .or_else(|| from(0, &open))
}

/// When an item came out: the day of a film or an episode, the years a show
/// ran, and otherwise the year.
fn released(item: &Item) -> Option<String> {
    let year = item.production_year;
    match item.kind.as_str() {
        "Movie" | "Episode" => item.premiere_date.as_deref().and_then(date),
        "Series" => {
            let began = year?;
            let ended = item.end_date.as_deref().and_then(|end| end.get(..4));
            match (item.status.as_deref(), ended) {
                (Some("Continuing"), _) => Some(tr_with("{0} to today", &[&began])),
                // All in one year.
                (_, Some(ended)) if ended == began.to_string() => None,
                (_, Some(ended)) => Some(format!("{began} – {ended}")),
                _ => None,
            }
        }
        _ => None,
    }
    .or_else(|| year.map(|year| year.to_string()))
}

/// The show and the season an episode or a season belongs to, as items
/// that can be opened. They carry only what the child knows about them;
/// their pages fetch the rest.
pub(super) fn parents(item: &Item) -> (Option<Item>, Option<Item>) {
    if !matches!(item.kind.as_str(), "Episode" | "Season") {
        return (None, None);
    }
    let series = item.series_id.as_ref().map(|id| Item {
        id: id.clone(),
        name: item
            .series_name
            .clone()
            .unwrap_or_else(|| tr("Show").into()),
        kind: "Series".into(),
        ..Item::default()
    });
    let season = match (item.kind.as_str(), &item.season_id) {
        ("Episode", Some(id)) => Some(Item {
            id: id.clone(),
            name: match item.parent_index_number {
                Some(0) => tr("Specials").into(),
                Some(number) => tr_with("Season {0}", &[&number]),
                None => tr("Season").into(),
            },
            kind: "Season".into(),
            series_id: item.series_id.clone(),
            series_name: item.series_name.clone(),
            index_number: item.parent_index_number,
            ..Item::default()
        }),
        _ => None,
    };
    (series, season)
}

/// The complete item a page is about, which may have been opened from a
/// link that knows little more than its id and name, and its details. No
/// item if it cannot be fetched; the page then keeps what it has.
pub(super) fn in_full(client: &Client, item_id: &str) -> (Option<Item>, Details) {
    let full = library::full_item(client, item_id).ok();
    full.map(|full| (Some(full.data.item), full.data.details))
        .unwrap_or_default()
}

/// The same from what is saved on disk.
fn saved_in_full(item_id: &str) -> (Option<Item>, Details) {
    library::saved_full_item(item_id)
        .map(|full| (Some(full.item), full.details))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_show_goes_on_where_one_left_off() {
        let episode = |season, played: bool, seconds: f64| {
            let mut episode = Item {
                kind: "Episode".into(),
                parent_index_number: Some(season),
                ..Item::default()
            };
            episode.set_played(played);
            if seconds > 0.0 {
                episode.set_progress(seconds, 3000.0);
            }
            episode
        };
        let (seen, new) = (episode(1, true, 0.0), episode(1, false, 0.0));
        let special = episode(0, false, 0.0);
        // Nothing watched: the first that is no special.
        let fresh = [special.clone(), new.clone(), new.clone()];
        assert_eq!(next_up(&fresh), Some(1));
        // After the last one watched, even with one skipped before it.
        let skipped = [new.clone(), seen.clone(), new.clone()];
        assert_eq!(next_up(&skipped), Some(2));
        // One that was begun goes first.
        let begun = [seen.clone(), new.clone(), episode(1, false, 600.0)];
        assert_eq!(next_up(&begun), Some(2));
        // The last is watched: back to what was left out, then specials.
        assert_eq!(next_up(&[new.clone(), seen.clone()]), Some(0));
        assert_eq!(next_up(&[special, seen.clone()]), Some(0));
        assert_eq!(next_up(&[seen.clone(), seen]), None);
        assert_eq!(next_up(&[]), None);
    }

    #[test]
    fn discs_are_set_apart() {
        let track = |disc| Item {
            kind: "Audio".into(),
            parent_index_number: disc,
            ..Item::default()
        };
        let one = [track(Some(1)), track(Some(1)), track(None)];
        assert!(discs(&one).is_empty());
        let two = [
            track(Some(1)),
            track(Some(1)),
            track(Some(2)),
            track(Some(2)),
        ];
        assert_eq!(discs(&two), HashMap::from([(0, 1), (2, 2)]));
        let album = Item {
            kind: "MusicAlbum".into(),
            album_artists: vec![Named {
                id: "a1".into(),
                name: "The Lanterns".into(),
            }],
            ..Item::default()
        };
        assert_eq!(album_artist(&album).unwrap().kind, "MusicArtist");
        assert!(album_artist(&track(None)).is_none());
    }

    #[test]
    fn episodes_without_a_file() {
        let episode = |number, day: Option<&str>| Item {
            parent_index_number: Some(2),
            index_number: Some(number),
            premiere_date: day.map(String::from),
            ..Item::default()
        };
        let here = [episode(1, None), episode(2, None), episode(5, None)];
        assert_eq!(place_among(&episode(3, None), &here), 2);
        assert_eq!(place_among(&episode(6, None), &here), 3);
        let today = "2026-12-29";
        let aired = episode(3, Some("2026-12-29T00:00:00.0000000Z"));
        assert_eq!(absence(&aired, today), "Missing");
        let coming = episode(3, Some("2027-01-03T00:00:00.0000000Z"));
        assert_eq!(absence(&coming, today), "Airs on 3 January 2027");
        assert_eq!(absence(&episode(3, None), today), "Missing");
    }

    #[test]
    fn links_lead_only_to_web_pages() {
        let link = |url: &str| WebLink {
            name: "Somewhere".into(),
            url: url.into(),
        };
        let links = [
            "https://a.example",
            "file:///etc/hosts",
            "http://b.example",
            "",
        ];
        let pages = web_pages(&links.map(link));
        let pages: Vec<&str> = pages
            .iter()
            .map(|(_, link)| match link {
                Link::Web(url) => url.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(pages, ["https://a.example", "http://b.example"]);
    }

    #[test]
    fn shows_tell_the_years_they_ran() {
        let show = |status: &str, end: Option<&str>| {
            released(&Item {
                kind: "Series".into(),
                production_year: Some(2010),
                status: Some(status.into()),
                end_date: end.map(String::from),
                ..Item::default()
            })
        };
        let ended = show("Ended", Some("2016-03-01T00:00:00.0000000Z"));
        assert_eq!(ended.as_deref(), Some("2010 – 2016"));
        let one_year = show("Ended", Some("2010-12-01T00:00:00.0000000Z"));
        assert_eq!(one_year.as_deref(), Some("2010"));
        assert_eq!(show("Continuing", None).as_deref(), Some("2010 to today"));
        assert_eq!(show("Ended", None).as_deref(), Some("2010"));
    }
}

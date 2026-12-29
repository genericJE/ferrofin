//! The app's single root view: what it keeps, how it moves between pages, and
//! the frame drawn around them. The pages themselves are in the modules below,
//! each with the methods of `AppView` that belong to it.

mod artist;
mod chapters;
mod detail;
mod dialog;
mod download_list;
mod grid;
mod home;
mod item_menu;
mod listing;
mod media_info;
mod news;
mod person;
mod playback;
mod related;
mod search;
mod selectable;
mod session;
mod settings;
mod toast;
mod widgets;

use crate::api::{self, Client, Details, Item, Unauthorized, UserData};
use crate::config::Config;
use crate::downloads::{Downloads, State};
use crate::filter::Filter;
use crate::input::{FieldEvent, TextField};
use crate::library::{self, Loaded};
use crate::live::Live;
use crate::player::{Player, PlayerEvent};
use crate::preview::Preview;
use crate::synced::{self, Sorts};
use crate::text::{tr, tr_with};
use crate::theme::theme;
use crate::tooltip::Tip;
use anyhow::Result;
use dialog::Dialog;
use download_list::Dragging;
use gpui::{
    AnyElement, App, Axis, Context, Entity, FocusHandle, MouseButton, NativeView,
    NavigationDirection, ScrollEvent, ScrollHandle, SharedString, Subscription, Task,
    UniformListScrollHandle, Window, WindowBackgroundAppearance, div, prelude::*, px, rgb,
};
use item_menu::ItemMenu;
use listing::Listing;
use playback::Choosing;
use search::Search;
use selectable::Selectable;
use settings::Stats;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use widgets::{ScrollGrab, button, scroll_bar};

const SIDEBAR_W: f32 = 220.;
const CARD_W: f32 = 150.;
const CARD_GAP: f32 = 18.;
const PAGE_PAD: f32 = 24.;
/// How many pages to remember the content of.
const REMEMBERED_PAGES: usize = 60;
/// How long the server may take to take in a changed watch state.
const EDIT_GRACE: Duration = Duration::from_secs(5);
/// Side length of an icon button; matches the height of a text button.
const ICON_BUTTON: f32 = 32.;
/// A click this soon after its own press closed the menu is the same click.
const MENU_REOPEN_GUARD: Duration = Duration::from_millis(400);
/// Size of an episode's still in the list of a season's episodes.
const EPISODE_ART: (f32, f32) = (112., 63.);
/// The strip that takes presses for a scroll bar, and the thumb drawn in
/// its middle. The page's strip lies in its right padding and a card row's
/// in the gap under it, so neither covers anything.
const SCROLL_BAR_W: f32 = 16.;
const SCROLL_THUMB_W: f32 = 8.;

#[derive(PartialEq)]
enum Kind {
    Home,
    Grid,
    Series,
    /// One season of a show: its episodes as a list.
    Season,
    Album,
    Detail,
    /// Someone who took part in films and shows.
    Person,
    /// Someone who makes music.
    Artist,
    Downloads,
    Settings,
}

/// Rows of items, each with its title.
type Sections = Vec<(String, Vec<Item>)>;

/// What a page lists, as it comes from the server or is saved here.
#[derive(Clone, Default, PartialEq)]
struct Content {
    items: Vec<Item>,
    sections: Sections,
    seasons: Vec<Item>,
    /// More about the item the page is for.
    details: Details,
    /// The episodes of a season that the server has no file for.
    missing: Vec<Item>,
}

impl Content {
    fn of_items(items: Vec<Item>) -> Self {
        Self {
            items,
            ..Self::default()
        }
    }

    /// The content of an item's page.
    fn about(details: Details, items: Vec<Item>) -> Self {
        Self {
            details,
            ..Self::of_items(items)
        }
    }

    /// Every item in it, wherever it is listed.
    fn all_mut(&mut self) -> impl Iterator<Item = &mut Item> {
        let sectioned = self.sections.iter_mut().flat_map(|(_, items)| items);
        self.items
            .iter_mut()
            .chain(&mut self.seasons)
            .chain(sectioned)
    }
}

/// A page's content, and a more complete copy of the item it is about
/// where the one it was opened with says little.
type PageData = (Option<Item>, Content);

struct Page {
    id: u64,
    kind: Kind,
    title: String,
    item: Option<Item>,
    content: Content,
    /// Rows of items that have to do with the one the page is about.
    related: Content,
    /// How to get more of what it lists, if that comes in parts.
    listing: Option<Listing>,
    loading: bool,
    /// The content came from the local copy because the server is unreachable.
    offline: bool,
    error: Option<String>,
    scroll: UniformListScrollHandle,
    /// Scroll position of the non-grid page bodies.
    body: ScrollHandle,
    /// Scroll positions of the rows of cards on it.
    rows: Vec<ScrollHandle>,
    /// Which of its tabs is shown, for a page that has them.
    tab: usize,
}

impl Page {
    /// Replaces the page's item by a more complete copy, if there is one.
    fn set_item(&mut self, item: Option<Item>) {
        if let Some(item) = item {
            self.title = item.name.clone();
            self.item = Some(item);
        }
    }

    /// Takes over `data`, leaving alone what is the same. Says whether
    /// anything was not.
    fn show(&mut self, (item, content): &PageData) -> bool {
        let new_item = item.is_some() && *item != self.item;
        if new_item {
            self.set_item(item.clone());
        }
        let new_content = *content != self.content;
        if new_content {
            self.content = content.clone();
        }
        new_item || new_content
    }
}

pub struct AppView {
    config: Config,
    client: Option<Client>,
    player: Entity<Player>,
    downloads: Entity<Downloads>,
    server: Entity<TextField>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    search: Entity<TextField>,
    login_error: Option<String>,
    /// The token of the last session is being read.
    restoring: bool,
    saving_token: bool,
    busy: bool,
    /// The connection the server tells of changes over, and who listens.
    live: Option<(Live, Task<()>)>,
    /// Waits to refresh what is on screen after news from the server, and
    /// says whether the list of libraries is to be asked for as well.
    refresh_due: Option<(Task<()>, bool)>,
    views: Vec<Item>,
    pages: Vec<Page>,
    /// What pages opened earlier listed, by the key given to `load`, each
    /// with the number of `remember` calls at the time. Shown at once when such a
    /// page is opened again, while the server is asked for news.
    remembered: HashMap<String, (usize, PageData)>,
    remember_calls: usize,
    /// Watch states changed here, and when. An answer the server was
    /// already preparing then does not know of them yet.
    edited: HashMap<String, (Instant, UserData)>,
    /// The search whose results are among `pages`, if there is one.
    searching: Option<Search>,
    /// Counts changes to the search field, so that only the last of
    /// several in quick succession is acted on.
    search_edits: usize,
    /// What each library is narrowed down to, by its id; kept until the
    /// app is closed.
    filters: HashMap<String, Filter>,
    /// How each library is sorted, by its id; kept for good.
    sorts: Sorts,
    next_page: u64,
    cols: usize,
    /// A background copy of the library into the database is running.
    syncing: bool,
    /// Figures shown on the settings page, gathered off the main thread.
    stats: Option<Stats>,
    /// A manual connection check (the Retry button) is running.
    checking_connection: bool,
    /// The live subtitle preview on the settings page, with the
    /// subscription that redraws the page for each of its frames.
    preview: Option<(Entity<Preview>, Subscription)>,
    /// The fonts offered for subtitles: "Default", then the system's.
    subtitle_fonts: &'static [(&'static str, Option<&'static str>)],
    /// Which track menu is open in the video player: "sub" or "audio".
    track_menu: Option<&'static str>,
    /// What is open in front of the page.
    dialog: Option<Dialog>,
    /// What is selected of the text in it.
    dialog_text: Selectable,
    /// The menu open at the pointer.
    item_menu: Option<ItemMenu>,
    /// What was just done, and what will take the word on it away.
    toast: Option<(SharedString, Task<()>)>,
    /// Which dropdown menu is open, by its id.
    open_menu: Option<&'static str>,
    /// Which filter's choices are listed next to the filter menu.
    open_filter: Option<&'static str>,
    filter_scroll: ScrollHandle,
    /// The menu a press outside just closed, and when.
    menu_closed: Option<(&'static str, Instant)>,
    /// The queue row being dragged, once it has moved.
    dragging: Option<Dragging>,
    /// The current page's body scroll handle, refreshed on every render.
    body_scroll: ScrollHandle,
    /// The scroll bar whose thumb is being dragged.
    scroll_grab: ScrollGrab,
    focus: FocusHandle,
    show_video: bool,
    /// The player's own view of the video, where it draws that itself.
    video_view: Option<NativeView>,
    /// The window is see-through, for a video that lies beneath it.
    see_through: bool,
    controls_until: Instant,
    osd: Option<(String, Instant)>,
    /// How far from the window's left edge the pointer is over the video's
    /// seek bar, while it is.
    seek_hover: Option<f32>,
    /// What was chosen on a video's page about how to play it, and what
    /// there is to choose from.
    choosing: Option<Choosing>,
    /// The video shows what there is to know about the file and how it
    /// plays.
    show_stats: bool,
    _subscriptions: Vec<Subscription>,
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = Config::load();
        let downloads = cx.new(|_| {
            Downloads::new(
                config.download_dir(),
                config.download_quality,
                config.launch_paused,
            )
        });
        let player = cx.new(|cx| {
            Player::new(
                config.volume.unwrap_or(100.0),
                downloads.clone(),
                window,
                cx,
            )
        });
        #[cfg(all(gpu_video, target_os = "macos"))]
        let video_view = player.read(cx).video_view().and_then(|view| {
            // SAFETY: an `NSView` that is in no other view.
            let shown = unsafe { NativeView::new(view, window, cx) };
            if let Err(error) = &shown {
                eprintln!("ferrofin: cannot show the video: {error:#}");
            }
            shown.ok()
        });
        #[cfg(not(all(gpu_video, target_os = "macos")))]
        let video_view = None;
        let audio_language = config.audio_language();
        player.update(cx, |player, _| {
            player.set_audio_language(audio_language);
            player.set_subtitle_style(&config.subtitle_style);
            player.set_skips(config.skips);
            player.set_subtitles(config.subtitle_language(), config.subtitles_off());
            player.set_seek(f64::from(config.seek_back), f64::from(config.seek_forward));
            player.set_autoplay(config.autoplay);
        });
        // The system's fonts, for the subtitle font setting. Built once
        // and kept for the life of the app, as the dropdown wants.
        let subtitle_fonts: &'static [(&'static str, Option<&'static str>)] = {
            let mut names = cx.text_system().all_font_names();
            // Names starting with a dot are the system's internal fonts.
            names.retain(|name| !name.starts_with('.'));
            names.sort_by_key(|name| name.to_lowercase());
            names.dedup();
            let fonts = names.into_iter().map(|name| {
                let name: &'static str = name.leak();
                (name, Some(name))
            });
            std::iter::once(("Default", None))
                .chain(fonts)
                .collect::<Vec<_>>()
                .leak()
        };
        downloads.update(cx, |downloads, _| {
            downloads.set_audio_language(audio_language)
        });
        let server =
            cx.new(|cx| TextField::new(tr("Server, e.g. http://192.168.1.10:8096"), false, cx));
        let username = cx.new(|cx| TextField::new(tr("User name"), false, cx));
        let password = cx.new(|cx| TextField::new(tr("Password"), true, cx));
        let search = cx.new(|cx| TextField::new(tr("Search"), false, cx).clearable());
        server.update(cx, |field, cx| field.set_text(&config.server, cx));
        username.update(cx, |field, cx| field.set_text(&config.username, cx));

        // Closing the window quits the app, but destroys this view before
        // the quit hook above could run, so save the position here as well.
        window.on_window_should_close(cx, {
            let player = player.clone();
            move |_, cx| {
                player.read(cx).save_progress_now();
                true
            }
        });
        // The player outlives this view, and with it the window: what the
        // video is drawn with must go while the window is still there.
        cx.on_release({
            let player = player.clone();
            move |_, cx| player.read(cx).close_video()
        })
        .detach();

        let mut subscriptions = vec![
            cx.observe(&player, |this, player, cx| {
                if !player.read(cx).active {
                    this.show_video = false;
                }
                cx.notify();
            }),
            // Show the new resume point or watched mark right away on
            // whatever pages are open.
            cx.subscribe(&player, |this, _, event, cx| {
                let PlayerEvent::Progress {
                    item_id,
                    seconds,
                    duration,
                } = event;
                let (seconds, duration) = (*seconds, *duration);
                this.update_item(item_id, |item| item.set_progress(seconds, duration));
                cx.notify();
            }),
            // Quitting mid-playback (e.g. Cmd-Q): keep the position for the
            // next launch.
            cx.on_app_quit(|this, cx| {
                this.player.read(cx).save_progress_now();
                this.player.read(cx).close_video();
                async {}
            }),
            cx.observe(&downloads, |_, _, cx| cx.notify()),
            cx.subscribe_in(&search, window, |this, _, event, _, cx| match event {
                FieldEvent::Changed => this.search_changed(cx),
                FieldEvent::Submit => this.search_now(cx),
                FieldEvent::Tab { .. } => {}
            }),
        ];
        let fields = [server.clone(), username.clone(), password.clone()];
        for (index, field) in fields.iter().enumerate() {
            let next = fields[(index + 1) % fields.len()].clone();
            let previous = fields[(index + fields.len() - 1) % fields.len()].clone();
            subscriptions.push(cx.subscribe_in(
                field,
                window,
                move |this, _, event, window, cx| match event {
                    FieldEvent::Changed => {}
                    FieldEvent::Submit => this.login(cx),
                    FieldEvent::Tab { back } => {
                        let to = if *back { &previous } else { &next };
                        let focus = to.read(cx).focus.clone();
                        window.focus(&focus, cx)
                    }
                },
            ));
        }

        let mut this = Self {
            client: None,
            player,
            downloads,
            server,
            username,
            password,
            search,
            login_error: None,
            restoring: false,
            saving_token: false,
            busy: false,
            live: None,
            refresh_due: None,
            views: Vec::new(),
            pages: Vec::new(),
            remembered: HashMap::new(),
            remember_calls: 0,
            edited: HashMap::new(),
            searching: None,
            search_edits: 0,
            filters: HashMap::new(),
            sorts: synced::sorts(),
            next_page: 0,
            cols: 4,
            syncing: false,
            stats: None,
            checking_connection: false,
            track_menu: None,
            preview: None,
            subtitle_fonts,
            dialog: None,
            dialog_text: Selectable::default(),
            item_menu: None,
            toast: None,
            open_menu: None,
            open_filter: None,
            filter_scroll: ScrollHandle::new(),
            menu_closed: None,
            dragging: None,
            body_scroll: ScrollHandle::new(),
            scroll_grab: Rc::default(),
            focus: cx.focus_handle(),
            show_video: false,
            video_view,
            see_through: false,
            controls_until: Instant::now(),
            osd: None,
            show_stats: false,
            choosing: None,
            seek_hover: None,
            _subscriptions: subscriptions,
            config,
        };
        Self::watch_connection(cx);
        Self::watch_clock(cx);
        this.restore_session(cx);
        this
    }

    /// Records a failed request on its page; a rejected token ends the session.
    fn fail(&mut self, page_id: u64, error: anyhow::Error, cx: &mut Context<Self>) {
        if error.is::<Unauthorized>() {
            self.session_expired(cx);
        } else if let Some(page) = self.pages.iter_mut().find(|p| p.id == page_id) {
            page.loading = false;
            page.error = Some(error.to_string());
        }
    }

    fn page(&mut self, cx: &mut Context<Self>, kind: Kind, title: &str, item: Option<Item>) -> u64 {
        // A playback error belongs to the page it happened on.
        self.clear_player_error(cx);
        // Leaving Settings stops the subtitle preview.
        self.preview = None;
        self.item_menu = None;
        self.next_page += 1;
        self.pages.push(Page {
            id: self.next_page,
            loading: !matches!(kind, Kind::Detail | Kind::Downloads | Kind::Settings),
            kind,
            title: title.to_string(),
            item,
            content: Content::default(),
            related: Content::default(),
            listing: None,
            offline: false,
            error: None,
            scroll: UniformListScrollHandle::new(),
            body: ScrollHandle::new(),
            rows: Vec::new(),
            tab: 0,
        });
        self.next_page
    }

    /// Closes everything, the search included, before opening another part
    /// of the app.
    fn close_pages(&mut self, cx: &mut Context<Self>) {
        self.pages.clear();
        self.searching = None;
        self.search_edits += 1;
        self.search.update(cx, |field, cx| field.reset(cx));
    }

    /// Fills a page: at once with what it showed last time, or else with
    /// what is `saved` on disk, and then with what the server has, for
    /// which `live` asks on a background thread. `key` names the content.
    fn load(
        &mut self,
        page_id: u64,
        key: String,
        cx: &mut Context<Self>,
        saved: impl FnOnce() -> Option<PageData> + Send + 'static,
        live: impl FnOnce(Client) -> Result<Loaded<PageData>> + Send + 'static,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let known = self.show_remembered(page_id, &key);
        let started = Instant::now();
        let live = cx.background_spawn(async move { live(client) });
        let saved = (!known).then(|| cx.background_spawn(async move { saved() }));
        cx.spawn(async move |this, cx| {
            if let Some(saved) = saved
                && let Some(data) = saved.await
            {
                let _ = this.update(cx, |this, cx| this.show_saved(page_id, &data, cx));
            }
            let result = live.await;
            let _ = this.update(cx, |this, cx| {
                this.arrived(page_id, key, result, started, cx)
            });
        })
        .detach();
    }

    /// Shows what a page listed when it was last open in this session.
    fn show_remembered(&mut self, page_id: u64, key: &str) -> bool {
        let page = self.pages.iter_mut().find(|page| page.id == page_id);
        let (Some(page), Some((_, data))) = (page, self.remembered.get(key)) else {
            return false;
        };
        page.show(data);
        page.loading = false;
        true
    }

    /// Shows what is saved on disk, until the server has answered.
    fn show_saved(&mut self, page_id: u64, data: &PageData, cx: &mut Context<Self>) {
        if let Some(page) = self.pages.iter_mut().find(|page| page.id == page_id) {
            page.show(data);
            page.loading = false;
            cx.notify();
        }
    }

    /// Takes in the answer to a request made at `started`. If it says
    /// nothing new, the page is left as it is.
    fn arrived(
        &mut self,
        page_id: u64,
        key: String,
        result: Result<Loaded<PageData>>,
        started: Instant,
        cx: &mut Context<Self>,
    ) {
        let (mut data, offline) = match result {
            Ok(loaded) => (loaded.data, loaded.offline),
            Err(error) => {
                self.fail(page_id, error, cx);
                cx.notify();
                return;
            }
        };
        self.keep_edits(&mut data, started);
        if let Some(page) = self.pages.iter_mut().find(|page| page.id == page_id) {
            let news = page.loading || page.offline != offline || page.error.is_some();
            page.loading = false;
            page.offline = offline;
            page.error = None;
            if page.show(&data) || news {
                cx.notify();
            }
        }
        self.remember(key, data);
    }

    /// Puts back what was marked watched since `started`, when the answer
    /// in `data` was asked for: the server may not have known of it.
    fn keep_edits(&self, data: &mut PageData, started: Instant) {
        for item in data.0.iter_mut().chain(data.1.all_mut()) {
            if let Some((at, state)) = self.edited.get(&item.id)
                && *at + EDIT_GRACE > started
            {
                item.user_data = Some(state.clone());
            }
        }
    }

    fn remember(&mut self, key: String, data: PageData) {
        self.remember_calls += 1;
        self.remembered.insert(key, (self.remember_calls, data));
        if self.remembered.len() > REMEMBERED_PAGES {
            let oldest = self.remembered.iter().min_by_key(|(_, (call, _))| *call);
            if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
                self.remembered.remove(&oldest);
            }
        }
    }

    /// Applies `change` to every copy of an item held by the open pages
    /// and those remembered.
    fn update_item(&mut self, item_id: &str, change: impl Fn(&mut Item)) {
        let mut edit = None;
        self.each_copy(item_id, |item| {
            change(item);
            edit = item.user_data.clone().or(edit.take());
        });
        if let Some(state) = edit {
            self.edited
                .insert(item_id.to_string(), (Instant::now(), state));
        }
    }

    fn each_copy(&mut self, item_id: &str, mut change: impl FnMut(&mut Item)) {
        let open = self.pages.iter_mut().flat_map(|page| {
            // They are about no item of their own.
            [
                (page.item.as_mut(), &mut page.content),
                (None, &mut page.related),
            ]
        });
        let remembered = self
            .remembered
            .values_mut()
            .map(|(_, (item, content))| (item.as_mut(), content));
        for (about, content) in open.chain(remembered) {
            for item in about.into_iter().chain(content.all_mut()) {
                if item.id == item_id {
                    change(item);
                }
            }
        }
    }

    /// Marks an item watched or unwatched: on screen now, then in the
    /// saved library and on the server.
    fn set_played(&mut self, item_id: &str, played: bool, cx: &mut Context<Self>) {
        self.update_item(item_id, |item| item.set_played(played));
        if let Some(client) = self.client.clone() {
            let item_id = item_id.to_string();
            cx.background_spawn(async move { library::set_played(&client, &item_id, played) })
                .detach();
        }
        cx.notify();
    }

    /// Whether the view is exactly this sidebar destination: its page with
    /// nothing opened on top of it. Clicking the menu item for the page
    /// already on screen then does nothing, instead of loading it again.
    /// `item_id` tells the libraries apart, which all share one page kind.
    fn showing(&self, kind: &Kind, item_id: Option<&str>) -> bool {
        match self.pages.as_slice() {
            [page] => {
                page.kind == *kind && page.item.as_ref().map(|item| item.id.as_str()) == item_id
            }
            _ => false,
        }
    }

    fn clear_player_error(&mut self, cx: &mut Context<Self>) {
        if self.player.read(cx).error.is_some() {
            self.player.update(cx, |player, _| player.error = None);
        }
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.clear_player_error(cx);
        if self.pages.len() < 2 {
            return;
        }
        if self.results_at() == Some(self.pages.len() - 1) {
            // Back from the results, what was searched for is done with.
            self.search_edits += 1;
            self.search.update(cx, |field, cx| field.reset(cx));
            self.close_results(cx);
        } else {
            self.pages.pop();
            cx.notify();
        }
    }

    /// Whether the pages are what the window shows, rather than the login,
    /// a video or something in front of them.
    fn browsing(&self, cx: &App) -> bool {
        let video = self.show_video && self.player.read(cx).is_video();
        self.client.is_some() && !self.restoring && !video && self.dialog.is_none()
    }

    /// For the shortcut and the menu: one page back.
    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            self.close_dialog(cx);
        } else if self.item_menu.is_some() {
            self.close_item_menu(cx);
        } else if self.browsing(cx) {
            self.back(cx);
        }
    }

    /// For the shortcut and the menu: puts the cursor into the search field.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browsing(cx) {
            let search = self.search.read(cx).focus_handle();
            window.focus(&search, cx);
        }
    }

    /// For the shortcut and the menu: opens the settings.
    pub fn show_settings(&mut self, cx: &mut Context<Self>) {
        if self.browsing(cx) && !self.showing(&Kind::Settings, None) {
            self.open_settings(cx);
        }
    }

    /// For the shortcut and the menu: closes the window, and with it the
    /// app. Nothing asks the window whether it may close here, so what that
    /// would have saved is saved here.
    pub fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.player.read(cx).save_progress_now();
        window.remove_window();
    }

    /// The page body only scrolls while the cursor is over it. This forwards
    /// wheel events from the rest of the content pane (the padding around
    /// the body and the title row) so the page scrolls from there too.
    fn scroll_outside_body(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.pages.last() else {
            return;
        };
        let handle = if page.kind == Kind::Grid {
            page.scroll.0.borrow().base_handle.clone()
        } else {
            page.body.clone()
        };
        if handle.bounds().contains(&event.position) {
            return; // The body handles this one itself.
        }
        let delta = event.delta.pixel_delta(window.line_height());
        let mut offset = handle.offset();
        let lowest = -handle.max_offset().y;
        offset.y = (offset.y + delta.y).clamp(lowest.min(px(0.)), px(0.));
        handle.set_offset(offset);
        cx.notify();
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let entry = |id: SharedString, label: String| {
            div()
                .id(id)
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(theme().hover)))
                .truncate()
                .child(label)
        };
        let mut sidebar = div()
            .w(px(SIDEBAR_W))
            .h_full()
            .flex_none()
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .bg(rgb(theme().panel))
            .child(div().pb_2().child(self.search.clone()))
            .child(
                entry("nav-home".into(), tr("Home").into()).on_click(cx.listener(
                    |this, _, _, cx| {
                        if !this.showing(&Kind::Home, None) {
                            this.open_home(cx)
                        }
                    },
                )),
            );
        for view in self.views.clone() {
            let label = view.name.clone();
            sidebar = sidebar.child(entry(format!("nav-{}", view.id).into(), label).on_click(
                cx.listener(move |this, _, _, cx| {
                    if !this.showing(&Kind::Grid, Some(&view.id)) {
                        this.open_library(&view, true, cx)
                    }
                }),
            ));
        }
        let active = self
            .downloads
            .read(cx)
            .list
            .iter()
            .filter(|d| matches!(d.state, State::Active | State::Queued))
            .count();
        let downloads_label = if active > 0 {
            tr_with("Downloads ({0})", &[&active])
        } else {
            tr("Downloads").to_string()
        };
        sidebar
            .child(
                entry("nav-downloads".into(), downloads_label).on_click(cx.listener(
                    |this, _, _, cx| {
                        if !this.showing(&Kind::Downloads, None) {
                            this.open_downloads(cx)
                        }
                    },
                )),
            )
            .child(div().flex_1())
            .when(self.syncing, |sidebar| {
                sidebar.child(
                    div()
                        .px_3()
                        .pb_1()
                        .text_xs()
                        .text_color(rgb(theme().muted))
                        .child(tr("Saving library for offline…")),
                )
            })
            .child(
                div()
                    .px_3()
                    .text_xs()
                    .text_color(rgb(theme().muted))
                    .truncate()
                    .child(self.config.username.clone()),
            )
            .child(
                entry("nav-settings".into(), tr("Settings").into())
                    .text_color(rgb(theme().muted))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.showing(&Kind::Settings, None) {
                            this.open_settings(cx)
                        }
                    })),
            )
            .child(
                entry("nav-logout".into(), tr("Sign out").into())
                    .text_color(rgb(theme().muted))
                    .on_click(cx.listener(|this, _, _, cx| this.logout(cx))),
            )
    }

    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let width = f32::from(window.viewport_size().width) - SIDEBAR_W - 2. * PAGE_PAD;
        self.cols = (((width + CARD_GAP) / (CARD_W + CARD_GAP)).floor() as usize).max(1);

        if let Some(page) = self.pages.last() {
            self.body_scroll = page.body.clone();
        }
        let offline = self.pages.last().is_some_and(|p| p.offline);
        let checking = self.checking_connection;
        let (title, loading, error, count, kind_is) = match self.pages.last() {
            Some(page) => (
                page.title.clone(),
                page.loading,
                page.error.clone(),
                self.filtered(page, cx).len() + page.content.sections.len(),
                Some(&page.kind),
            ),
            None => (String::new(), false, None, 0, None),
        };
        let body = match kind_is {
            Some(Kind::Home) => self.render_home(cx),
            Some(Kind::Grid) => self.render_library(cx),
            Some(Kind::Series | Kind::Season | Kind::Album) => self.render_children(cx),
            Some(Kind::Detail) => self.render_detail(cx),
            Some(Kind::Person) => self.render_person(cx),
            Some(Kind::Artist) => self.render_artist(cx),
            Some(Kind::Downloads) => self.render_downloads(window, cx),
            Some(Kind::Settings) => self.render_settings(cx),
            None => div().into_any_element(),
        };
        let is_list = matches!(
            self.pages.last().map(|p| &p.kind),
            Some(Kind::Home | Kind::Grid)
        );
        let bar = self.pages.last().map(|page| {
            let handle = if page.kind == Kind::Grid {
                page.scroll.0.borrow().base_handle.clone()
            } else {
                page.body.clone()
            };
            // As far from the view's top and bottom as the thumb is from
            // its side.
            let edge = (PAGE_PAD - SCROLL_THUMB_W) / 2.;
            scroll_bar(0, Axis::Vertical, handle, self.scroll_grab.clone())
                .top(px(edge))
                .bottom(px(edge))
                .right(px((PAGE_PAD - SCROLL_BAR_W) / 2.))
                .w(px(SCROLL_BAR_W))
        });
        let player_error = self.player.read(cx).error.clone();
        let backdrop = self.render_backdrop(cx);

        let content = div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .relative()
            .on_scroll(cx.listener(Self::scroll_outside_body))
            .flex()
            .flex_col()
            .px(px(PAGE_PAD))
            .pt_4()
            .gap_3()
            // First, so that everything else is drawn over it.
            .children(backdrop)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .when(self.pages.len() > 1, |header| {
                        header.child(
                            button("back", "←").tip(tr("Back"))
                                .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                        )
                    })
                    .child(self.render_title(title, window, cx))
                    // What the list is narrowed down to, so that nobody
                    // takes it for all there is.
                    .children(self.render_narrowed(cx))
                    .when(loading, |header| {
                        header.child(div().text_color(rgb(theme().muted)).child(tr("Loading…")))
                    })
                    .when(offline, |header| {
                        header.child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .bg(rgb(theme().notice))
                                .text_xs()
                                .text_color(rgb(theme().on_notice))
                                .child(tr("Offline: saved copy")),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap_1()
                            .children(self.render_sort(window, cx))
                            .children(self.render_filters(window, cx)),
                    ),
            )
            .when(api::is_offline(), |content| {
                content.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(rgb(theme().notice))
                        .text_color(rgb(theme().on_notice))
                        .child(div().flex_1().child(
                            tr("No connection to the server. Showing saved data; downloads still play."),
                        ))
                        .child(
                            button(
                                "retry-connection",
                                if checking { tr("Checking…") } else { tr("Retry") },
                            )
                            .text_color(rgb(theme().text))
                            .on_click(cx.listener(|this, _, _, cx| this.retry_connection(cx))),
                        ),
                )
            })
            .when_some(error, |content, error| {
                content.child(div().text_color(rgb(theme().error)).child(error))
            })
            .when_some(player_error, |content, error| {
                content.child(div().text_color(rgb(theme().error)).child(error))
            })
            .when(is_list && !loading && count == 0, |content| {
                content.child(div().text_color(rgb(theme().muted)).child(tr("Nothing here.")))
            })
            .child(div().flex_1().min_h(px(0.)).child(body))
            // Last, so that the page is laid out when the bar reads its
            // size. It spans the whole height, the title row included.
            .children(bar);

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .child(self.render_sidebar(cx))
                    // The download banner sits under the page only, so the
                    // sidebar keeps its full height and its entries stay put.
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(div().flex_1().min_h(px(0.)).flex().child(content))
                            .children(self.render_download_banner(cx)),
                    ),
            )
            .children(self.render_now_playing(cx))
            .into_any_element()
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let video = self.show_video && self.player.read(cx).is_video();
        // A video beneath the window is seen through it.
        let beneath = video
            && !self.restoring
            && self.client.is_some()
            && self.player.read(cx).beneath_window();
        if beneath != self.see_through {
            self.see_through = beneath;
            window.set_background_appearance(if beneath {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            });
        }
        let body = if self.restoring {
            div().size_full().into_any_element()
        } else if self.client.is_none() {
            self.render_login(cx)
        } else if video {
            self.render_video(window, cx)
        } else {
            self.render_main(window, cx)
        };
        div()
            .size_full()
            .when(!beneath, |root| root.bg(rgb(theme().background)))
            .text_color(rgb(theme().text))
            .text_sm()
            // The mouse's button for going back.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _, cx| this.go_back(cx)),
            )
            .child(body)
            .children(self.render_item_menu(window, cx))
            .children(self.render_dialog(window, cx))
            .children(self.render_toast())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_reaches_every_item() {
        let item = |id: &str| Item {
            id: id.into(),
            ..Item::default()
        };
        let mut content = Content {
            items: vec![item("a")],
            sections: vec![("Next up".into(), vec![item("b"), item("a")])],
            seasons: vec![item("c")],
            ..Content::default()
        };
        let before = content.clone();
        for item in content.all_mut().filter(|item| item.id == "a") {
            item.set_played(true);
        }
        assert!(content != before);
        assert!(content.items[0].played());
        assert!(content.sections[0].1[1].played());
        assert!(!content.seasons[0].played());
    }
}

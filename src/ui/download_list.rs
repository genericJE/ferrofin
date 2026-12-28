//! The Downloads page with its queue, the banner that shows a running download,
//! and the download buttons of the other pages.

use super::widgets::{
    action_button, art_width, icon_button, lead_cell, list_row, play_art, poster, row_art,
    row_name, runtime_cell,
};
use super::{AppView, EPISODE_ART, ICON_BUTTON, Kind, PAGE_PAD, SIDEBAR_W};
use crate::api::{Client, Item};
use crate::assets;
use crate::config::SpeedUnit;
use crate::downloads::{self, State};
use crate::store;
use crate::text::{tr, tr_with};
use crate::theme::theme;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Div, DragMoveEvent, SharedString, Stateful,
    Window, div, prelude::*, px, relative, rgb,
};
use std::time::Duration;

/// Below this window width the download rows leave out the runtime.
const NARROW_W: f32 = 900.;
/// Wide enough for "Queued".
const DOWNLOAD_STATUS_W: f32 = 56.;
/// Height of a row in the download queue, the same for all: its picture
/// and the space above and below. Dragging relies on it.
const QUEUE_ROW_H: f32 = EPISODE_ART.1 + 16.;
/// How long rows take to make room for one that is dragged.
const MAKE_ROOM: Duration = Duration::from_millis(140);
/// Dragging this close to the top or bottom of the list scrolls it, up to
/// so many pixels per frame.
const SCROLL_EDGE: f32 = 70.;
const SCROLL_MAX: f32 = 14.;
/// Height of the picture next to the large speed graph.
const GRAPH_ART_H: f32 = 216.;

/// A waiting download being dragged to another place in the queue. Also
/// what is drawn under the pointer meanwhile: the row, lifted.
#[derive(Clone)]
struct QueueDrag {
    item: Item,
    client: Client,
}

impl Render for QueueDrag {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width) - SIDEBAR_W - 2. * PAGE_PAD;
        list_row("dragged-row".to_string())
            .w(px(width))
            .h(px(QUEUE_ROW_H))
            .bg(rgb(theme().hover))
            .shadow_lg()
            .opacity(0.9)
            .text_color(rgb(theme().text))
            .text_sm()
            .child(lead_cell("≡"))
            .child(row_art(&self.item, &self.client, cx))
            .child(row_name(&self.item))
    }
}

/// Where a dragged queue row is, and the place made for it.
#[derive(Clone)]
pub(super) struct Dragging {
    id: String,
    /// The pointer's height in the window.
    y: f32,
    /// Where the queue begins in the window when not scrolled.
    top: f32,
    /// The place the row would take now, and the one before that.
    slot: usize,
    before: usize,
    /// How often the place has changed; tells animations apart.
    moves: usize,
    /// The list is being scrolled because the row is held at its edge.
    scrolling: bool,
}

impl AppView {
    pub(super) fn open_downloads(&mut self, cx: &mut Context<Self>) {
        self.close_pages(cx);
        self.page(cx, Kind::Downloads, tr("Downloads"), None);
        cx.notify();
    }

    /// Ids of the rows in the queue, top to bottom.
    fn queue_ids(&self, cx: &App) -> Vec<String> {
        let downloads = self.downloads.read(cx);
        let current = downloads.activity().map(|activity| activity.item.id);
        downloads
            .list
            .iter()
            .filter(|d| d.state == State::Queued && Some(&d.item.id) != current.as_ref())
            .map(|d| d.item.id.clone())
            .collect()
    }

    /// The pointer moved with a queue row on it. `event.bounds` is the
    /// whole queue.
    fn queue_dragged(
        &mut self,
        event: &DragMoveEvent<QueueDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = event.drag(cx).item.id.clone();
        let Some(from) = self.queue_ids(cx).iter().position(|row| *row == id) else {
            return; // Its download has started in the meantime.
        };
        let top = event.bounds.top() - self.body_scroll.offset().y;
        let dragging = match self.dragging.take().filter(|dragging| dragging.id == id) {
            Some(dragging) => dragging,
            None => Dragging {
                id,
                y: 0.,
                top: 0.,
                slot: from,
                before: from,
                moves: 0,
                scrolling: false,
            },
        };
        self.dragging = Some(Dragging {
            y: f32::from(event.event.position.y),
            top: f32::from(top),
            ..dragging
        });
        self.update_slot(cx);
        self.scroll_at_edge(cx);
        cx.notify();
    }

    /// Finds the place in the queue the pointer is at.
    fn update_slot(&mut self, cx: &mut Context<Self>) {
        let rows = self.queue_ids(cx).len();
        let offset = f32::from(self.body_scroll.offset().y);
        if let Some(dragging) = &mut self.dragging {
            let slot = slot_at(dragging.y - dragging.top - offset, rows);
            if slot != dragging.slot {
                dragging.before = dragging.slot;
                dragging.slot = slot;
                dragging.moves += 1;
            }
        }
    }

    /// Keeps scrolling for as long as a row is held near the top or bottom
    /// of the list, also while the pointer rests.
    fn scroll_at_edge(&mut self, cx: &mut Context<Self>) {
        match &mut self.dragging {
            Some(dragging) if !dragging.scrolling => dragging.scrolling = true,
            _ => return,
        }
        cx.spawn(async move |this, cx| {
            loop {
                let scrolled = this.update(cx, |this, cx| {
                    let more = this.scroll_step(cx);
                    if let Some(dragging) = &mut this.dragging {
                        dragging.scrolling = more;
                    }
                    more
                });
                if !matches!(scrolled, Ok(true)) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
        })
        .detach();
    }

    /// Scrolls a little, and says whether there was anything to scroll.
    fn scroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(dragging) = self.dragging.as_ref().filter(|_| cx.has_active_drag()) else {
            return false;
        };
        let list = self.body_scroll.bounds();
        let speed = edge_speed(dragging.y, list.top().into(), list.bottom().into());
        let before = self.body_scroll.offset();
        let mut offset = before;
        let lowest = -self.body_scroll.max_offset().y;
        offset.y = (offset.y - px(speed)).clamp(lowest.min(px(0.)), px(0.));
        if offset.y == before.y {
            return false;
        }
        self.body_scroll.set_offset(offset);
        self.update_slot(cx);
        cx.notify();
        true
    }

    /// Puts the dragged row in the place that was made for it.
    fn queue_dropped(&mut self, drag: &QueueDrag, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(dragging) = self.dragging.take()
            && let Some(onto) = self.queue_ids(cx).get(dragging.slot)
        {
            self.downloads.update(cx, |downloads, cx| {
                downloads.move_queued(&drag.item.id, onto, cx)
            });
        }
        cx.notify();
    }

    /// What the download of an item is doing, in a word, and its colour.
    fn download_label(&self, item: &Item, cx: &App) -> Option<(String, u32)> {
        let download = self.downloads.read(cx).get(&item.id)?;
        Some(match &download.state {
            State::Queued => (tr("Queued").into(), theme().muted),
            State::Active => (
                format!("{:.0}%", download.fraction() * 100.),
                theme().accent,
            ),
            State::Done => (tr("Saved").into(), theme().muted),
            State::Failed(error) => (tr_with("Failed: {0}", &[error]), theme().muted),
        })
    }

    fn retry_button(&self, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let item = item.clone();
        icon_button(
            format!("dl-retry-{}", item.id),
            assets::RETRY,
            tr("Try again"),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.downloads
                .update(cx, |downloads, cx| downloads.enqueue(&item, cx))
        }))
    }

    /// The download controls on an item's own page: a button to download
    /// it or, once that is under way or done, how it stands and a button
    /// to take it off again.
    pub(super) fn download_controls(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let controls = div().min_w(px(0.)).flex().items_center().gap_3();
        let Some((label, color)) = self.download_label(item, cx) else {
            let target = item.clone();
            return controls.child(
                action_button("download", assets::DOWNLOAD, tr("Download"), false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.downloads
                            .update(cx, |downloads, cx| downloads.enqueue(&target, cx))
                    }),
                ),
            );
        };
        let (begun, failed, fraction) = match self.downloads.read(cx).get(&item.id) {
            Some(download) => {
                let fraction = download.fraction();
                let begun = match download.state {
                    State::Active => true,
                    State::Queued => fraction > 0.0,
                    _ => false,
                };
                (begun, matches!(download.state, State::Failed(_)), fraction)
            }
            None => (false, false, 0.0),
        };
        controls
            .pl_1()
            .when(begun, |controls| {
                controls.child(progress_bar(fraction).w(px(160.)))
            })
            .child(
                div()
                    // As wide as "100%", so that the button stays put.
                    .min_w(px(if begun { 40. } else { 0. }))
                    .truncate()
                    .text_color(rgb(color))
                    .child(label),
            )
            .when(failed, |controls| {
                controls.child(self.retry_button(item, cx))
            })
            .child(self.download_action(item, cx))
    }

    /// How an item's download stands, for a row: empty if there is none,
    /// and a button to try again if it failed.
    pub(super) fn download_status(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let failed = matches!(
            self.downloads.read(cx).get(&item.id).map(|d| &d.state),
            Some(State::Failed(_))
        );
        let cell = div()
            .w(px(DOWNLOAD_STATUS_W))
            .flex_none()
            .flex()
            .justify_end()
            .text_xs();
        match self.download_label(item, cx) {
            _ if failed => cell.child(self.retry_button(item, cx)),
            Some((label, color)) => cell.text_color(rgb(color)).child(label),
            None => cell,
        }
    }

    /// The button at the end of a row: downloads the item or, once that
    /// is under way or done, takes it off again.
    pub(super) fn download_action(&self, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = self.downloads.read(cx).get(&item.id).map(|d| &d.state);
        let remove = state.is_some();
        let (icon, tip) = match state {
            None => (assets::DOWNLOAD, tr("Download")),
            Some(State::Queued) => (assets::CLOSE, tr("Remove from the queue")),
            Some(State::Active) => (assets::CLOSE, tr("Cancel the download")),
            Some(State::Done) => (assets::CLOSE, tr("Delete the download")),
            Some(State::Failed(_)) => (assets::CLOSE, tr("Remove")),
        };
        let item = item.clone();
        icon_button(format!("dl-{}", item.id), icon, tip).on_click(cx.listener(
            move |this, _, _, cx| {
                cx.stop_propagation();
                this.downloads.update(cx, |downloads, cx| {
                    if remove {
                        downloads.remove(&item.id, cx)
                    } else {
                        downloads.enqueue(&item, cx)
                    }
                })
            },
        ))
    }

    pub(super) fn render_downloads(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Names matter more than runtimes when there is little room.
        let narrow = window.viewport_size().width < px(NARROW_W);
        let Some(client) = self.client.clone() else {
            return div().into_any_element();
        };
        let downloads = self.downloads.read(cx);
        let paused = downloads.paused();
        let activity = downloads.activity();
        // What is at the top of the page is not listed again below.
        let current = activity.as_ref().map(|activity| activity.item.id.clone());
        let rows: Vec<(Item, State, f32)> = downloads
            .list
            .iter()
            .filter(|d| Some(&d.item.id) != current.as_ref())
            .map(|d| (d.item.clone(), d.state.clone(), d.fraction()))
            .collect();
        let unit = self.config.speed_unit;
        let bars = speed_bars(downloads.speeds());
        // The running download: its picture and name, how fast it comes
        // in, and the buttons to cancel and to pause it.
        let graph =
            activity.map(|activity| {
                let item = &activity.item;
                let art = poster(item, &client, art_width(item, GRAPH_ART_H), GRAPH_ART_H, cx)
                    // In a narrow window the picture gives way to the graph.
                    .flex_shrink_1();
                let (name, below) = self.linked_name(item, cx);
                let title =
                    div()
                        .flex()
                        .gap_4()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(name.text_xl())
                                .child(below),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .flex_col()
                                .items_end()
                                .child(speed_label(activity.speed, unit))
                                .child(div().text_xs().text_color(rgb(theme().muted)).child(
                                    tr_with("Peak {0}", &[&speed_label(activity.peak, unit)]),
                                )),
                        );
                let graph = div()
                    .h(px(100.))
                    .flex()
                    .items_end()
                    .gap(px(2.))
                    .border_b_1()
                    .border_color(rgb(theme().hover))
                    .children(bars);
                let progress = progress_label(&activity);
                // The pause is for the whole queue: it stops this download
                // where it is and keeps the rest from starting.
                let (icon, tip) = if paused {
                    (assets::PLAY, tr("Resume"))
                } else {
                    (assets::PAUSE, tr("Pause"))
                };
                let controls = div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(progress_bar(activity.fraction).flex_1())
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme().muted))
                            .child(format!("{:.0}%", activity.fraction * 100.)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme().muted))
                            .child(if paused {
                                tr_with("Paused  ·  {0}", &[&progress])
                            } else {
                                progress
                            }),
                    )
                    .child(self.download_action(item, cx))
                    .child(
                        icon_button("downloads-pause", icon, tip).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.downloads
                                    .update(cx, |downloads, cx| downloads.set_paused(!paused, cx))
                            },
                        )),
                    );
                div()
                    .flex_none()
                    .mb_3()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme().panel))
                    // A waiting row dropped here is downloaded now.
                    .drag_over::<QueueDrag>(|style, _, _, _| style.bg(rgb(theme().drop_target)))
                    .on_drop(cx.listener(|this, drag: &QueueDrag, _, cx| {
                        this.dragging = None;
                        this.downloads
                            .update(cx, |downloads, cx| downloads.start_now(&drag.item.id, cx))
                    }))
                    .flex()
                    .gap_4()
                    .child(art)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(310.))
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(title)
                            .child(graph)
                            .child(controls),
                    )
            });
        let mut column = div()
            .id("downloads")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_col()
            // Anywhere on the page: the gap shows where the row will go.
            .on_drop(cx.listener(Self::queue_dropped))
            .children(graph);
        // What is waiting comes first, in the order it will run; those rows
        // can be dragged to change it.
        let (queue, rest): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .partition(|(_, state, _)| *state == State::Queued);
        let queued = queue.len();
        // A drag that ended elsewhere leaves nothing behind.
        if !cx.has_active_drag() {
            self.dragging = None;
        }
        let dragging = self
            .dragging
            .clone()
            .filter(|dragging| queue.iter().any(|(item, _, _)| item.id == dragging.id));
        let (mut queue_rows, mut done_rows) = (Vec::new(), Vec::new());
        let heading = |label: String| {
            div()
                .px_3()
                .pt_2()
                .pb_1()
                .text_color(rgb(theme().muted))
                .child(label)
        };
        for (index, (item, state, fraction)) in queue.into_iter().chain(rest).enumerate() {
            if index == queued && (queued > 0 || current.is_some()) {
                done_rows.push(heading(tr("Downloaded").to_string()).into_any_element());
            }
            if dragging.as_ref().is_some_and(|d| d.id == item.id) {
                continue; // It is under the pointer.
            }
            let done = state == State::Done;
            let target = item.clone();
            // Set aside for another download; what it has is kept.
            let begun = state == State::Queued && fraction > 0.0;
            // `download_status` says the rest: queued or saved.
            let status = match &state {
                State::Queued if begun => Some(format!("{:.0}%", fraction * 100.)),
                State::Failed(error) => Some(tr_with("Failed: {0}", &[error])),
                _ => None,
            };
            let grip = if state == State::Queued { "≡" } else { "" };
            let art = row_art(&item, &client, cx);
            let art = if done { play_art(art, "dlrow") } else { art };
            let (name, below) = self.linked_name(&item, cx);
            let row = list_row(format!("dlrow-{}", item.id))
                .group("dlrow")
                .flex_none()
                .when(done, |row| {
                    row.cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // The list holds the item as it was when it
                            // was downloaded; resume from where it is now.
                            let mut item = target.clone();
                            if let Some(state) = store::watch_state(&item.id) {
                                item.user_data = Some(state);
                            }
                            this.play(vec![item], 0, true, window, cx)
                        }))
                })
                .when(state == State::Queued, |row| {
                    let drag = QueueDrag {
                        item: item.clone(),
                        client: client.clone(),
                    };
                    row.h(px(QUEUE_ROW_H))
                        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                })
                .child(lead_cell(grip))
                .child(art)
                // The name gets most of the room it shares with a
                // progress bar.
                .child(
                    div()
                        .flex_1()
                        .flex_grow(3.)
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .child(name)
                        .child(below.text_xs()),
                )
                .when(begun, |row| {
                    row.child(progress_bar(fraction).flex_1().max_w(px(160.)))
                })
                .children(status.map(|status| {
                    div()
                        .max_w(px(260.))
                        .flex_none()
                        .truncate()
                        .text_color(rgb(theme().muted))
                        .child(status)
                }))
                .when(!narrow, |row| row.child(runtime_cell(&item)))
                .child(self.download_status(&item, cx))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .gap_2()
                        // Other rows leave its space empty, so that the
                        // columns line up.
                        .child(if state == State::Queued {
                            let id = item.id.clone();
                            icon_button(format!("dlnow-{id}"), assets::ARROW_UP, tr("Download now"))
                                .opacity(0.)
                                .group_hover("dlrow", |style| style.opacity(1.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.downloads
                                        .update(cx, |downloads, cx| downloads.start_now(&id, cx))
                                }))
                                .into_any_element()
                        } else {
                            div().size(px(ICON_BUTTON)).into_any_element()
                        })
                        .child(self.download_action(&item, cx)),
                );
            if state != State::Queued {
                done_rows.push(row.into_any_element());
                continue;
            }
            // Rows between the old and the new gap slide over to their new
            // place.
            let shift = dragging.as_ref().map_or(0, |dragging| {
                let place = |gap: usize| queue_rows.len() + usize::from(queue_rows.len() >= gap);
                place(dragging.before) as i32 - place(dragging.slot) as i32
            });
            queue_rows.push(if shift == 0 {
                row.into_any_element()
            } else {
                let moves = dragging.as_ref().map_or(0, |dragging| dragging.moves);
                row.relative()
                    .with_animation(
                        SharedString::from(format!("make-room-{}-{moves}", item.id)),
                        Animation::new(MAKE_ROOM).with_easing(gpui::ease_out_quint()),
                        move |row, done| row.top(px(shift as f32 * QUEUE_ROW_H * (1. - done))),
                    )
                    .into_any_element()
            });
        }
        if let Some(dragging) = &dragging {
            let gap = div().h(px(QUEUE_ROW_H)).flex_none();
            queue_rows.insert(dragging.slot.min(queue_rows.len()), gap.into_any_element());
        }
        if queued > 0 {
            column = column
                .child(heading(tr_with("Queue ({0})", &[&queued])))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .on_drag_move(cx.listener(Self::queue_dragged))
                        .children(queue_rows),
                );
        }
        column = column.children(done_rows);
        column.into_any_element()
    }

    /// A strip along the bottom while something is downloading: what it
    /// is, how fast it comes in, and a bar graph of the speed over the
    /// last minute, newest on the right.
    pub(super) fn render_download_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The Downloads page shows the same thing, larger.
        if self.showing(&Kind::Downloads, None) {
            return None;
        }
        let downloads = self.downloads.read(cx);
        let activity = downloads.activity()?;
        let unit = self.config.speed_unit;
        let state = if downloads.paused() {
            tr("Paused")
        } else {
            tr("Downloading")
        };
        let bars = speed_bars(downloads.speeds());
        let progress = progress_label(&activity);
        Some(
            div()
                .id("download-banner")
                .flex()
                .items_center()
                .gap_4()
                .px_4()
                .py_2()
                .bg(rgb(theme().panel))
                .border_t_1()
                .border_color(rgb(theme().hover))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.showing(&Kind::Downloads, None) {
                        this.open_downloads(cx)
                    }
                }))
                .child(
                    div()
                        .w(px(220.))
                        .flex()
                        .flex_col()
                        .child(div().text_xs().text_color(rgb(theme().muted)).child(
                            match activity.others {
                                0 => state.to_string(),
                                others => tr_with("{0}, {1} more to go", &[&state, &others]),
                            },
                        ))
                        .child(div().truncate().child(activity.item.name))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme().muted))
                                .child(progress),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(44.))
                        .flex()
                        .items_end()
                        .gap(px(1.))
                        .children(bars),
                )
                .child(
                    div()
                        .w(px(120.))
                        .flex()
                        .flex_col()
                        .items_end()
                        .child(div().text_base().child(speed_label(activity.speed, unit)))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme().muted))
                                .child(tr_with("Peak {0}", &[&speed_label(activity.peak, unit)])),
                        ),
                )
                .into_any_element(),
        )
    }
}

/// The place in a queue of `rows` rows at `y` below its top; the first or
/// the last when outside.
fn slot_at(y: f32, rows: usize) -> usize {
    ((y / QUEUE_ROW_H).max(0.) as usize).min(rows.saturating_sub(1))
}

/// How fast to scroll a list while something is dragged at height `y`:
/// down if positive, faster the closer to the edge or beyond it.
fn edge_speed(y: f32, top: f32, bottom: f32) -> f32 {
    let depth = |distance: f32| (distance / SCROLL_EDGE).clamp(0., 1.) * SCROLL_MAX;
    depth(y - (bottom - SCROLL_EDGE)) - depth(top + SCROLL_EDGE - y)
}

/// The speed graph: one bar per measurement over the last minute, newest
/// on the right, drawn against the highest speed in view. The parent
/// gives the height and lines the bars up along its bottom.
fn speed_bars(speeds: &std::collections::VecDeque<f64>) -> Vec<Div> {
    let scale = speeds.iter().copied().fold(1.0, f64::max);
    let empty = downloads::HISTORY - speeds.len().min(downloads::HISTORY);
    std::iter::repeat_n(0.0, empty)
        .chain(speeds.iter().copied())
        .map(|speed| {
            // Even a trickle shows as a sliver; a stall as nothing.
            let height = if speed > 0.0 {
                (speed / scale).max(0.04) as f32
            } else {
                0.0
            };
            div().flex_1().h(relative(height)).bg(rgb(theme().accent))
        })
        .collect()
}

/// How far something is, as a thin bar that also shows on a hovered row.
/// The caller gives the width.
fn progress_bar(fraction: f32) -> Div {
    div()
        .h(px(4.))
        .rounded_full()
        .bg(rgb(theme().raised))
        .child(
            div()
                .h_full()
                .rounded_full()
                .w(relative(fraction))
                .bg(rgb(theme().accent)),
        )
}

/// How much of the running downloads has arrived, as "85 of 160 MB".
fn progress_label(activity: &downloads::Activity) -> String {
    let megabytes = |bytes: u64| (bytes as f64 / 1_048_576.0).round();
    if activity.total > 0 {
        tr_with(
            "{0} of {1} MB",
            &[&megabytes(activity.done), &megabytes(activity.total)],
        )
    } else {
        tr_with("{0} MB", &[&megabytes(activity.done)])
    }
}

/// A download speed for display, from bytes per second. Bits count in
/// steps of 1000, as connections do; bytes in steps of 1024, as the file
/// sizes next to them do.
fn speed_label(speed: f64, unit: SpeedUnit) -> String {
    let (speed, step, small, large) = match unit {
        SpeedUnit::Bits => (speed * 8.0, 1000.0, "kbit/s", "Mbit/s"),
        SpeedUnit::Bytes => (speed, 1024.0, "KB/s", "MB/s"),
    };
    let kilo = speed / step;
    let mega = kilo / step;
    if mega >= 100.0 {
        format!("{mega:.0} {large}")
    } else if mega >= 1.0 {
        format!("{mega:.1} {large}")
    } else {
        format!("{kilo:.0} {small}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_finds_its_place_and_scrolls_at_the_edges() {
        assert_eq!(slot_at(-50., 3), 0);
        assert_eq!(slot_at(QUEUE_ROW_H * 1.5, 3), 1);
        assert_eq!(slot_at(QUEUE_ROW_H * 9., 3), 2);
        assert_eq!(slot_at(10., 0), 0);

        assert_eq!(edge_speed(300., 100., 600.), 0.);
        assert_eq!(edge_speed(50., 100., 600.), -SCROLL_MAX);
        assert_eq!(edge_speed(700., 100., 600.), SCROLL_MAX);
        assert!((1. ..SCROLL_MAX).contains(&edge_speed(570., 100., 600.)));
    }

    #[test]
    fn speeds_in_both_units() {
        let bits = |speed| speed_label(speed, SpeedUnit::Bits);
        assert_eq!(bits(50_000.0), "400 kbit/s");
        assert_eq!(bits(1_250_000.0), "10.0 Mbit/s");
        assert_eq!(bits(25_000_000.0), "200 Mbit/s");
        let bytes = |speed| speed_label(speed, SpeedUnit::Bytes);
        assert_eq!(bytes(51_200.0), "50 KB/s");
        assert_eq!(bytes(1_572_864.0), "1.5 MB/s");
    }
}

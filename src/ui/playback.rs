//! Starting playback, the video player with its controls, and the bar for what
//! is playing.

use super::settings::QUALITIES;
use super::widgets::{
    DROPDOWN_MAX_H, button, icon_button, menu_box, poster, primary, symbol_button,
};
use super::{AppView, MENU_REOPEN_GUARD};
use crate::api::{Item, MediaSource, MediaStream, SegmentKind, Wanted};
use crate::assets;
use crate::config::SkipMode;
use crate::images;
use crate::library;
use crate::player::{Dial, Player, Track};
use crate::text::{tr, tr_with};
use crate::theme::theme;
use crate::tooltip::Tip;
use gpui::{
    Anchor, AnyElement, ClickEvent, Context, Div, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ObjectFit, SharedString, Stateful, Window, anchored, deferred, div, img,
    prelude::*, px, relative, rgb, rgba,
};
use jiff::{SignedDuration, Zoned};
use std::time::{Duration, Instant};

const SEEK_PAD: f32 = 16.;
/// How wide a preview of a place in the video is shown, and how far above
/// the window's lower edge, clear of the seek bar.
const PREVIEW_W: f32 = 240.;
const PREVIEW_BOTTOM: f32 = 76.;
/// How far above the window's lower edge what the video offers stands,
/// clear of the controls.
const OFFER_BOTTOM: f32 = 120.;
/// Distance of the track menu from the window's bottom edge, clearing
/// the video controls.
const TRACK_MENU_BOTTOM: f32 = 84.;
/// Upper bound for the software-rendered video frame; larger frames cost
/// CPU time for scaling and upload without looking much better.
const MAX_VIDEO: (f32, f32) = (1920., 1200.);

impl AppView {
    pub(super) fn play(
        &mut self,
        items: Vec<Item>,
        index: usize,
        resume: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let first = items.get(index).filter(|_| resume);
        let start = first.map_or(0.0, |first| first.resume_secs());
        self.play_from(items, index, start, window, cx)
    }

    /// Plays a list from the item at `index` on, and that one from `start`
    /// seconds on.
    pub(super) fn play_from(
        &mut self,
        items: Vec<Item>,
        index: usize,
        start: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(client), Some(first)) = (self.client.clone(), items.get(index).cloned()) else {
            return;
        };
        // The player swaps in the downloaded file, if there is one, when
        // each track starts.
        let queue: Vec<Track> = items
            .into_iter()
            .map(|item| Track {
                // What was chosen on its page holds for that video alone.
                wanted: match &self.choosing {
                    Some(choosing) if choosing.item_id == item.id && item.id == first.id => {
                        choosing.wanted.clone()
                    }
                    _ => Wanted::default(),
                },
                stream: client.stream_url(&item),
                item,
            })
            .collect();
        self.player
            .update(cx, |player, cx| player.play(queue, index, start, cx));
        // Playback may have been refused, e.g. offline without a download.
        if first.is_video() && self.player.read(cx).active {
            self.show_video(window, cx);
        }
    }

    pub(super) fn show_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_video = true;
        self.controls_until = Instant::now() + Duration::from_secs(3);
        self.player.update(cx, |player, _| player.attended());
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn close_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.track_menu = None;
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.show_video = false;
        self.player.update(cx, |player, cx| player.stop(cx));
        cx.notify();
    }

    pub(super) fn change_volume(&mut self, delta: f64, cx: &mut Context<Self>) {
        let volume = self.player.update(cx, |player, cx| {
            player.set_volume(player.volume + delta, cx);
            player.volume
        });
        self.config.volume = Some(volume);
        self.config.save_volume();
        self.osd = Some((
            tr_with("Volume {0}%", &[&volume.round()]),
            Instant::now() + Duration::from_secs(2),
        ));
    }

    /// Turns one of the player's dials and says where it stands now.
    fn turn(&mut self, dial: Dial, steps: i32, cx: &mut Context<Self>) {
        let value = self.player.update(cx, |player, cx| {
            player.turn(dial, steps, cx);
            player.dial(dial)
        });
        let said = format!("{}: {}", tr(dial_name(dial)), dial.label(value));
        self.osd = Some((said, Instant::now() + Duration::from_secs(2)));
        cx.notify();
    }

    fn cycle(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        let label = self.player.update(cx, |player, _| player.cycle_track(kind));
        let name = if kind == "sub" {
            tr("Subtitles")
        } else {
            tr("Audio")
        };
        self.osd = Some((
            format!("{name}: {label}"),
            Instant::now() + Duration::from_secs(2),
        ));
        cx.notify();
    }

    fn video_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.controls_until = Instant::now() + Duration::from_secs(3);
        self.player.update(cx, |player, _| player.attended());
        let player = self.player.clone();
        match event.keystroke.key.as_str() {
            "space" | "k" => player.update(cx, |p, cx| p.toggle_pause(cx)),
            "left" | "j" => player.update(cx, |p, cx| p.back(cx)),
            "right" | "l" => player.update(cx, |p, cx| p.forward(cx)),
            "home" => player.update(cx, |p, cx| p.seek_to(0.0, cx)),
            // A tenth of the video for each of the digits.
            digit @ ("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") => {
                let tenths: f64 = digit.parse().unwrap_or(0.0);
                player.update(cx, |p, cx| p.seek_to(p.duration * tenths / 10.0, cx))
            }
            "pagedown" => player.update(cx, |p, cx| p.chapter_step(1, cx)),
            "pageup" => player.update(cx, |p, cx| p.chapter_step(-1, cx)),
            "n" => player.update(cx, |p, cx| p.skip(1, cx)),
            "p" => player.update(cx, |p, cx| p.skip(-1, cx)),
            "]" | ">" | "." => self.turn(Dial::Speed, 1, cx),
            "[" | "<" | "," => self.turn(Dial::Speed, -1, cx),
            "backspace" => self.turn(Dial::Speed, 0, cx),
            "x" => self.turn(Dial::SubtitleDelay, 1, cx),
            "z" => self.turn(Dial::SubtitleDelay, -1, cx),
            "m" => {
                let muted = player.update(cx, |p, cx| p.toggle_mute(cx));
                let said = if muted { tr("Muted") } else { tr("Sound on") };
                self.osd = Some((said.to_string(), Instant::now() + Duration::from_secs(2)));
            }
            "i" => self.show_stats = !self.show_stats,
            "up" => self.change_volume(5.0, cx),
            "down" => self.change_volume(-5.0, cx),
            "f" => window.toggle_fullscreen(),
            "s" => self.cycle("sub", cx),
            "a" => self.cycle("audio", cx),
            "escape" if self.track_menu.is_some() => self.track_menu = None,
            "escape" if window.is_fullscreen() => window.toggle_fullscreen(),
            "escape" => self.close_video(window, cx),
            _ => return,
        }
        cx.notify();
    }

    fn seek_click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let width = f32::from(window.viewport_size().width);
        let x = f32::from(event.position.x);
        let fraction = ((x - SEEK_PAD) / (width - 2. * SEEK_PAD)).clamp(0., 1.) as f64;
        self.player.update(cx, |player, cx| {
            player.seek_to(fraction * player.duration, cx)
        });
    }

    fn seek_bar(
        &self,
        position: f64,
        duration: f64,
        chapters: &[f64],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // A mark where each chapter begins, but for the first.
        let marks = chapters
            .iter()
            .filter(|start| **start > 1.0 && duration > 0.0);
        let marks: Vec<Div> = marks
            .map(|start| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative((start / duration).clamp(0.0, 1.0) as f32))
                    .w(px(2.))
                    .bg(rgba(0x000000b0))
            })
            .collect();
        let fraction = if duration > 0.0 {
            (position / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        div()
            .id("seek")
            .w_full()
            .h(px(14.))
            .px(px(SEEK_PAD))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::seek_click))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.seek_hover = Some(f32::from(event.position.x));
                cx.notify();
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !*over {
                    this.seek_hover = None;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .relative()
                    .rounded_full()
                    .bg(rgba(0xffffff30))
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .w(relative(fraction))
                            .bg(rgb(theme().accent)),
                    )
                    .children(marks),
            )
    }

    pub(super) fn render_now_playing(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let player = self.player.read(cx);
        let client = self.client.clone()?;
        let track = player.current()?.clone();
        let (position, duration, paused, video, local) = (
            player.position,
            player.duration,
            player.paused,
            player.is_video(),
            player.local,
        );
        let (speed, chapters) = (player.speed(), player.chapters.clone());
        let handle = self.player.clone();
        let control = move |button: Stateful<Div>,
                            tip: &'static str,
                            action: fn(&mut Player, &mut Context<Player>)| {
            let handle = handle.clone();
            button
                .tip(tip)
                .bg(rgb(theme().panel))
                .on_click(move |_, _, cx| handle.update(cx, action))
        };
        Some(
            div()
                .w_full()
                .flex_none()
                .bg(rgb(theme().panel))
                .border_t_1()
                .border_color(rgb(theme().hover))
                .flex()
                .flex_col()
                .child(self.seek_bar(position, duration, &chapters, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_4()
                        .pb_2()
                        .child(poster(&track.item, &client, 44., 44., cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .flex()
                                .flex_col()
                                .child(div().truncate().child(track.item.name.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme().muted))
                                        .truncate()
                                        .child(if local {
                                            tr_with(
                                                "{0} · from download",
                                                &[&track.item.subtitle()],
                                            )
                                        } else {
                                            track.item.subtitle()
                                        }),
                                ),
                        )
                        .child(control(
                            symbol_button("np-prev", assets::PREVIOUS),
                            tr("Previous"),
                            |p, cx| p.skip(-1, cx),
                        ))
                        .child(control(
                            symbol_button(
                                "np-toggle",
                                if paused { assets::PLAY } else { assets::PAUSE },
                            ),
                            if paused { tr("Play") } else { tr("Pause") },
                            |p, cx| p.toggle_pause(cx),
                        ))
                        .child(control(
                            symbol_button("np-next", assets::NEXT),
                            tr("Next"),
                            |p, cx| p.skip(1, cx),
                        ))
                        .child(
                            div()
                                .w(px(110.))
                                .text_xs()
                                .text_color(rgb(theme().muted))
                                .child(format!("{} / {}", clock(position), clock(duration))),
                        )
                        // Music is over soon enough.
                        .children(
                            ends_at(position, duration, speed)
                                .filter(|_| video)
                                .map(|end| {
                                    div()
                                        .w(px(90.))
                                        .text_xs()
                                        .text_color(rgb(theme().muted))
                                        .child(end)
                                }),
                        )
                        .child(
                            button("np-quieter", "−")
                                .tip(tr("Quieter"))
                                .bg(rgb(theme().panel))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.change_volume(-5.0, cx)),
                                ),
                        )
                        .child(
                            button("np-louder", "+")
                                .tip(tr("Louder"))
                                .bg(rgb(theme().panel))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.change_volume(5.0, cx)),
                                ),
                        )
                        .when(video, |bar| {
                            bar.child(button("np-video", tr("Show video")).on_click(
                                cx.listener(|this, _, window, cx| this.show_video(window, cx)),
                            ))
                        })
                        .child(control(button("np-stop", "✕"), tr("Stop"), |p, cx| {
                            p.stop(cx)
                        })),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_video(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fullscreen = window.is_fullscreen();
        let viewport = window.viewport_size();
        let scale = window.scale_factor();
        let target = (
            (f32::from(viewport.width) * scale).min(MAX_VIDEO.0) as u32,
            (f32::from(viewport.height) * scale).min(MAX_VIDEO.1) as u32,
        );
        self.player.update(cx, |player, _| {
            player.viewport = target;
            player.fit_video(viewport, scale);
        });

        let player = self.player.read(cx);
        let (frame, picture, beneath, buffering, position, duration, paused) = (
            player.frame.clone(),
            player.has_picture(),
            player.beneath_window(),
            player.buffering,
            player.position,
            player.duration,
            player.paused,
        );
        let (speed, chapters) = (player.speed(), player.chapters.clone());
        let title = player
            .current()
            .map(|t| {
                let subtitle = t.item.subtitle();
                let title = if t.item.kind == "Episode" && !subtitle.is_empty() {
                    format!("{subtitle} · {}", t.item.name)
                } else {
                    t.item.name.clone()
                };
                if player.local {
                    tr_with("{0} · from download", &[&title])
                } else {
                    title
                }
            })
            .unwrap_or_default();
        // What the video offers by itself, over its lower right corner.
        let asking = player.asking;
        let autoplay = player.autoplay();
        let next = player.up_next().map(|(item, left)| {
            let name = match (item.parent_index_number, item.index_number) {
                (Some(season), Some(number)) if item.kind == "Episode" => {
                    tr_with("S{0}:E{1} · {2}", &[&season, &number, &item.name])
                }
                _ => item.name.clone(),
            };
            (name, left)
        });
        let skippable = player.segment().and_then(|(_, segment, mode)| {
            (mode == SkipMode::Ask).then_some(match segment.kind {
                SegmentKind::Intro => tr("Skip intro"),
                SegmentKind::Outro => tr("Skip credits"),
                SegmentKind::Recap => tr("Skip recap"),
                SegmentKind::Preview => tr("Skip preview"),
                SegmentKind::Commercial => tr("Skip commercial"),
            })
        });
        let skipped = player.just_skipped().map(|kind| match kind {
            SegmentKind::Intro => tr("Intro skipped"),
            SegmentKind::Outro => tr("Credits skipped"),
            SegmentKind::Recap => tr("Recap skipped"),
            SegmentKind::Preview => tr("Preview skipped"),
            SegmentKind::Commercial => tr("Commercial skipped"),
        });
        let now = Instant::now();
        // An open track menu keeps the controls on screen.
        let controls = paused || now < self.controls_until || self.track_menu.is_some();
        let osd = self
            .osd
            .as_ref()
            .filter(|(_, until)| now < *until)
            .map(|(text, _)| text.clone());

        let handle = self.player.clone();
        let control = move |button: Stateful<Div>,
                            tip: &'static str,
                            action: fn(&mut Player, &mut Context<Player>)| {
            let handle = handle.clone();
            button
                .tip(tip)
                .bg(rgba(0xffffff18))
                .on_click(move |_, _, cx| handle.update(cx, action))
        };

        let mut root = div()
            .id("video")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::video_key))
            .on_mouse_move(cx.listener(|this, _, _, cx| {
                this.controls_until = Instant::now() + Duration::from_secs(3);
                this.player.update(cx, |player, _| player.attended());
                cx.notify();
            }))
            .size_full()
            .relative()
            // The video may lie beneath the window, which then shows it
            // by having nothing of its own there.
            .when(!beneath, |root| root.bg(gpui::black()))
            .text_color(rgb(theme().text));
        root = match (&self.video_view, frame) {
            // The view is only shown once the track has a frame, as it
            // keeps the last one of the track before.
            (Some(view), _) if picture => root.child(view.clone()).child(
                // The pointer over such a view is the view's affair, and
                // nothing behind it hears of it. This lies in front.
                div()
                    .id("video-pointer")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_move(cx.listener(|this, _, _, cx| {
                        this.controls_until = Instant::now() + Duration::from_secs(3);
                        this.player.update(cx, |player, _| player.attended());
                        cx.notify();
                    })),
            ),
            _ if beneath => root,
            (_, Some(frame)) => root.child(img(frame).size_full().object_fit(ObjectFit::Contain)),
            _ => root.child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(theme().muted))
                    .child(tr("Loading…")),
            ),
        };
        // Without a picture, tr("Loading…") says as much.
        if buffering && picture {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .px_3()
                            .py_1p5()
                            .rounded_md()
                            .bg(rgba(0x000000b0))
                            .child(tr("Buffering…")),
                    ),
            );
        }
        if let Some(osd) = osd {
            root = root.child(
                div()
                    .absolute()
                    .top_16()
                    .right_6()
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .bg(rgba(0x000000b0))
                    .child(osd),
            );
        }
        let offer = || {
            div()
                .absolute()
                .right_6()
                .bottom(px(OFFER_BOTTOM))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let panel = || div().p_3().rounded_md().bg(rgba(0x000000c8));
        if asking {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(0x00000080))
                    .occlude()
                    .child(
                        panel()
                            .p_5()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_4()
                            .child(div().text_lg().child(tr("Are you still watching?")))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(primary("still-watching", tr("Keep watching")).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.player.update(cx, |p, cx| p.keep_watching(cx))
                                        }),
                                    ))
                                    .child(button("stop-watching", tr("Stop")).on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.close_video(window, cx)
                                        }),
                                    )),
                            ),
                    ),
            );
        } else if let Some((name, left)) = next {
            // Without it starting by itself, there is no time to count.
            let when = if autoplay {
                tr_with("Next up in {0} s", &[&(left.ceil() as u64)])
            } else {
                tr("Next up").to_string()
            };
            root =
                root.child(
                    offer().child(
                        panel()
                            .w(px(300.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_sm().text_color(rgb(theme().muted)).child(when))
                            .child(div().truncate().child(name))
                            .child(div().flex().child(
                                primary("play-next", tr("Play now")).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.player.update(cx, |player, cx| player.skip(1, cx))
                                    },
                                )),
                            )),
                    ),
                );
        } else if let Some(skip) = skippable {
            root = root.child(
                offer().child(button("skip-segment", skip).bg(rgba(0x000000c8)).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.player.update(cx, |player, cx| player.skip_segment(cx))
                    }),
                )),
            );
        } else if let Some(skipped) = skipped {
            // Where the button to skip it would have been, but only a word.
            root = root.child(
                div()
                    .absolute()
                    .right_6()
                    .bottom(px(OFFER_BOTTOM))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgba(0x00000070))
                    .text_sm()
                    .text_color(rgba(0xffffffb0))
                    .child(skipped),
            );
        }
        if controls {
            root = root
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .p_4()
                        .flex()
                        .items_center()
                        .gap_3()
                        .bg(rgba(0x00000090))
                        .child(
                            button("video-close", "←")
                                .tip(tr("Back"))
                                .bg(rgba(0xffffff18))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.close_video(window, cx)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_lg()
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .pt_2()
                        .pb_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .bg(rgba(0x00000090))
                        .child(self.seek_bar(position, duration, &chapters, cx))
                        .child(
                            div()
                                .px_4()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(control(
                                    button("v-back", format!("−{}s", self.config.seek_back)),
                                    tr("Back"),
                                    |p, cx| p.back(cx),
                                ))
                                .child(control(
                                    symbol_button(
                                        "v-toggle",
                                        if paused { assets::PLAY } else { assets::PAUSE },
                                    ),
                                    if paused { tr("Play") } else { tr("Pause") },
                                    |p, cx| p.toggle_pause(cx),
                                ))
                                .child(control(
                                    button("v-fwd", format!("+{}s", self.config.seek_forward)),
                                    tr("Forward"),
                                    |p, cx| p.forward(cx),
                                ))
                                .child(control(
                                    symbol_button("v-next", assets::NEXT),
                                    tr("Next"),
                                    |p, cx| p.skip(1, cx),
                                ))
                                .child(div().px_2().child(format!(
                                    "{} / {}",
                                    clock(position),
                                    clock(duration)
                                )))
                                .children(ends_at(position, duration, speed).map(|end| {
                                    div().px_2().text_color(rgb(theme().muted)).child(end)
                                }))
                                .child(div().flex_1())
                                .child(self.track_menu_button("sub", tr("Subtitles"), cx))
                                .child(self.track_menu_button("audio", tr("Audio"), cx))
                                .child(self.track_menu_button(MORE, tr("More"), cx))
                                .child(
                                    icon_button(
                                        "v-full",
                                        if fullscreen {
                                            assets::FULLSCREEN_EXIT
                                        } else {
                                            assets::FULLSCREEN
                                        },
                                        if fullscreen {
                                            tr("Leave full screen")
                                        } else {
                                            tr("Full screen")
                                        },
                                    )
                                    .bg(rgba(0xffffff18))
                                    .on_click(|_, window, _| window.toggle_fullscreen()),
                                ),
                        ),
                );
        }
        // What is at the place of the seek bar that the pointer is over.
        if let Some(x) = self.seek_hover.filter(|_| controls && duration > 0.0) {
            let width = f32::from(viewport.width);
            let fraction = ((x - SEEK_PAD) / (width - 2. * SEEK_PAD)).clamp(0., 1.);
            let moment = f64::from(fraction) * duration;
            let pictures = self.player.read(cx).trickplay.clone();
            let picture = pictures
                .zip(self.client.clone())
                .and_then(|(pictures, client)| {
                    let (sheet, column, row) = pictures.place(moment);
                    let sheet = images::get(&client.trickplay_url(&pictures, sheet), cx)?;
                    // Shown at one size, whatever size the server made them.
                    let scale = PREVIEW_W / pictures.width as f32;
                    let (w, h) = (PREVIEW_W, pictures.height as f32 * scale);
                    Some(
                        div()
                            .w(px(w))
                            .h(px(h))
                            .relative()
                            .overflow_hidden()
                            .rounded_md()
                            .child(
                                img(sheet)
                                    .absolute()
                                    .left(px(-(column as f32) * w))
                                    .top(px(-(row as f32) * h))
                                    .w(px(pictures.columns as f32 * w))
                                    .h(px(pictures.rows as f32 * h)),
                            ),
                    )
                });
            let half = if picture.is_some() {
                PREVIEW_W / 2.
            } else {
                30.
            };
            let left = (x - half).clamp(SEEK_PAD, (width - 2. * half - SEEK_PAD).max(SEEK_PAD));
            root = root.child(
                div()
                    .absolute()
                    .left(px(left))
                    .bottom(px(PREVIEW_BOTTOM))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .children(picture)
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(rgba(0x000000c8))
                            .text_sm()
                            .child(clock(moment)),
                    ),
            );
        }
        if self.show_stats {
            let stats = self.player.read(cx).stats();
            let lines = stats.into_iter().map(|(label, value)| {
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .w(px(120.))
                            .text_color(rgb(theme().muted))
                            .child(label),
                    )
                    .child(value)
            });
            root = root.child(
                div()
                    .absolute()
                    .top_20()
                    .left_6()
                    .p_3()
                    .rounded_md()
                    .bg(rgba(0x000000c8))
                    .text_sm()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(lines),
            );
        }
        if let Some(kind) = self.track_menu {
            root = root.child(match kind {
                MORE => self.render_more_menu(cx),
                kind => self.render_track_menu(kind, cx),
            });
        }
        root.into_any_element()
    }

    /// A button in the video controls that opens the menu of subtitle or
    /// audio tracks.
    fn track_menu_button(
        &self,
        kind: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let open = self.track_menu == Some(kind);
        let id = match kind {
            "sub" => "v-subs",
            "audio" => "v-audio",
            _ => "v-more",
        };
        button(id, label)
            .bg(if open {
                rgba(0xffffff38)
            } else {
                rgba(0xffffff18)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                // As with the dropdowns: the press that closed this menu
                // must not reopen it when its click arrives.
                let just_closed = this
                    .menu_closed
                    .take()
                    .is_some_and(|(menu, at)| menu == kind && at.elapsed() < MENU_REOPEN_GUARD);
                this.track_menu = (!just_closed).then_some(kind);
                // FERROFIN_DEBUG_TRACKS=1 prints what the player knows
                // about the tracks whenever a menu is opened.
                if this.track_menu.is_some() && std::env::var_os("FERROFIN_DEBUG_TRACKS").is_some()
                {
                    this.player.read(cx).log_tracks(kind);
                }
                cx.notify();
            }))
    }

    /// The panel of what else can be done to a video while it plays, shown
    /// where the menus of tracks are.
    fn render_more_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let player = self.player.read(cx);
        let dials = Dial::ALL.map(|dial| (dial, dial.label(player.dial(dial))));
        let (aspect, deinterlaced) = (player.aspect(), player.deinterlaced());
        let (versions, version) = player.versions();
        let version = versions
            .get(version)
            .cloned()
            .filter(|_| versions.len() > 1);
        let limit = player.limit();
        let quality = QUALITIES.iter().find(|(_, bits)| *bits == limit);
        let quality = tr(quality.map_or("Original", |(name, _)| *name));
        let chapters = (player.chapter(), player.chapters.len());
        let small = |id: SharedString, label: &'static str| {
            div()
                .id(id)
                .w(px(26.))
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(rgba(0xffffff18))
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff38)))
                .child(label)
        };
        let line = |label: &'static str| {
            div()
                .px_3()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().child(tr(label)))
        };
        // A value between a button to lower it and one to raise it. A
        // click on the value puts it back.
        let stepper = |name: &'static str,
                       value: String,
                       step: fn(&mut Self, i32, &mut Context<Self>),
                       cx: &mut Context<Self>| {
            line(name)
                .child(
                    small(format!("{name}-less").into(), "−")
                        .on_click(cx.listener(move |this, _, _, cx| step(this, -1, cx))),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("{name}-value")))
                        .w(px(64.))
                        .flex()
                        .justify_center()
                        .cursor_pointer()
                        .child(value)
                        .on_click(cx.listener(move |this, _, _, cx| step(this, 0, cx))),
                )
                .child(
                    small(format!("{name}-more").into(), "+")
                        .on_click(cx.listener(move |this, _, _, cx| step(this, 1, cx))),
                )
        };
        let choice = |name: &'static str, value: String| {
            line(name).id(name).cursor_pointer().child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .bg(rgba(0xffffff18))
                    .child(value),
            )
        };
        let mut list = div().flex().flex_col().py_1();
        for (index, (dial, value)) in dials.into_iter().enumerate() {
            list = list.child(stepper(dial_name(dial), value, DIAL_STEPS[index], cx));
        }
        if chapters.1 > 1 {
            let of = tr_with("{0} of {1}", &[&chapters.0, &chapters.1]);
            let step: fn(&mut Self, i32, &mut Context<Self>) = |this, steps, cx| {
                // The value itself does nothing.
                if steps != 0 {
                    this.player
                        .update(cx, |player, cx| player.chapter_step(steps, cx));
                }
            };
            list = list.child(stepper("Chapter", of, step, cx));
        }
        let on_off = |on: bool| if on { tr("On") } else { tr("Off") }.to_string();
        // How much the stream may take: the next lighter one, and from the
        // lightest back to the file as it is.
        list = list.child(choice("Quality", quality.to_string()).on_click(cx.listener(
            |this, _, _, cx| {
                this.player.update(cx, |player, cx| {
                    let now = QUALITIES
                        .iter()
                        .position(|(_, bits)| *bits == player.limit());
                    let next = QUALITIES[(now.unwrap_or(0) + 1) % QUALITIES.len()].1;
                    player.set_limit(next, cx)
                })
            },
        )));
        if let Some(version) = version {
            list = list.child(choice("Version", version).on_click(cx.listener(
                |this, _, _, cx| this.player.update(cx, |player, cx| player.next_version(cx)),
            )));
        }
        list = list
            .child(
                choice("Picture shape", aspect.to_string()).on_click(cx.listener(
                    |this, _, _, cx| this.player.update(cx, |player, cx| player.next_aspect(cx)),
                )),
            )
            .child(
                choice("Deinterlace", on_off(deinterlaced)).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.player
                            .update(cx, |player, cx| player.toggle_deinterlace(cx))
                    },
                )),
            )
            .child(
                choice("Playback info", on_off(self.show_stats)).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.show_stats = !this.show_stats;
                        cx.notify();
                    },
                )),
            );
        div()
            .id("more-menu")
            .absolute()
            .right(px(SEEK_PAD))
            .bottom(px(TRACK_MENU_BOTTOM))
            .w(px(300.))
            .rounded_lg()
            .bg(rgba(0x0f1115c8))
            .border_1()
            .border_color(rgba(0xffffff26))
            .shadow_lg()
            .text_color(rgb(theme().text))
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                this.track_menu = None;
                this.menu_closed = Some((MORE, Instant::now()));
                cx.notify();
            }))
            .child(list)
            .into_any_element()
    }

    /// The translucent panel listing the tracks of one kind, shown above
    /// the controls in the bottom right corner of the video.
    fn render_track_menu(&mut self, kind: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let tracks = self.player.read(cx).tracks(kind);
        let none_selected = !tracks.iter().any(|track| track.selected);
        let title = if kind == "sub" {
            tr("Subtitles")
        } else {
            tr("Audio")
        };

        let option = |id: SharedString, label: String, selected: bool| {
            div()
                .id(id)
                .px_3()
                .py_1p5()
                .rounded_md()
                .flex()
                .items_center()
                .gap_3()
                .cursor_pointer()
                .hover(|style| style.bg(rgba(0xffffff1c)))
                .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                .child(
                    div()
                        .w(px(14.))
                        .text_color(rgb(theme().accent))
                        .child(if selected { "✓" } else { "" }),
                )
        };
        let pick = |track: Option<i64>| {
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.track_menu = None;
                this.player
                    .update(cx, |player, cx| player.select_track(kind, track, cx));
                cx.notify();
            })
        };

        let mut list = div().flex().flex_col();
        // Subtitles can be switched off; there is always some audio.
        if kind == "sub" {
            list = list.child(
                option("track-off".into(), tr("Off").into(), none_selected).on_click(pick(None)),
            );
        }
        for track in tracks {
            list = list.child(
                option(
                    format!("track-{}", track.id).into(),
                    track.label,
                    track.selected,
                )
                .on_click(pick(Some(track.id))),
            );
        }

        div()
            .id("track-menu")
            .absolute()
            .right(px(SEEK_PAD))
            .bottom(px(TRACK_MENU_BOTTOM))
            .w(px(280.))
            .max_h(px(360.))
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .p_1()
            .rounded_lg()
            // Dark but see-through, so the picture stays visible behind.
            .bg(rgba(0x0f1115c8))
            .border_1()
            .border_color(rgba(0xffffff26))
            .shadow_lg()
            .text_color(rgb(theme().text))
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                this.track_menu = None;
                this.menu_closed = Some((kind, Instant::now()));
                cx.notify();
            }))
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .text_xs()
                    .text_color(rgb(theme().muted))
                    .child(title),
            )
            .child(list)
            .into_any_element()
    }
}

/// What can be chosen on a video's page about how it is played: which of
/// its versions, and which sound and subtitles.
pub(super) struct Choosing {
    item_id: String,
    sources: Vec<MediaSource>,
    wanted: Wanted,
}

/// One of the things to choose.
#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Version,
    Audio,
    Subtitles,
}

/// What one of them is set to: a version, or a track by its number, with
/// none where the server is to pick and -1 for no subtitles.
#[derive(Clone, PartialEq)]
enum Pick {
    Source(String),
    Track(Option<i32>),
}

impl Choosing {
    /// The version that is chosen, or the one the server would take.
    fn source(&self) -> Option<&MediaSource> {
        let chosen = self.wanted.source.as_deref();
        let chosen = chosen.and_then(|id| self.sources.iter().find(|s| s.id == id));
        let own = self.sources.iter().find(|s| s.id == self.item_id);
        chosen.or(own).or(self.sources.first())
    }

    fn streams(&self, kind: &'static str) -> Vec<&MediaStream> {
        let streams = self.source().map(|source| source.media_streams.iter());
        streams
            .into_iter()
            .flatten()
            .filter(|s| s.kind == kind)
            .collect()
    }

    /// Whether there is anything to choose of it.
    fn offers(&self, choice: Choice) -> bool {
        match choice {
            Choice::Version => self.sources.len() > 1,
            Choice::Audio => self.streams("Audio").len() > 1,
            Choice::Subtitles => !self.streams("Subtitle").is_empty(),
        }
    }

    /// What one of them can be set to, each with its name.
    fn options(&self, choice: Choice) -> Vec<(String, Pick)> {
        // Leaving it to the server comes first.
        let tracks = |kind| {
            let usual = (tr("Default").to_string(), Pick::Track(None));
            let streams = self.streams(kind).into_iter();
            let tracks = streams.map(|s| (stream_name(s), Pick::Track(Some(s.index))));
            std::iter::once(usual).chain(tracks)
        };
        match choice {
            Choice::Version => {
                let named = |(place, source): (usize, &MediaSource)| {
                    let name = source.name.clone().filter(|name| !name.is_empty());
                    let name = name.unwrap_or_else(|| tr_with("Version {0}", &[&(place + 1)]));
                    (name, Pick::Source(source.id.clone()))
                };
                self.sources.iter().enumerate().map(named).collect()
            }
            Choice::Audio => tracks("Audio").collect(),
            Choice::Subtitles => {
                let off = (tr("Off").to_string(), Pick::Track(Some(-1)));
                let mut all: Vec<_> = tracks("Subtitle").collect();
                all.insert(1, off);
                all
            }
        }
    }

    /// What one of them is set to.
    fn picked(&self, choice: Choice) -> Pick {
        match choice {
            Choice::Version => {
                let source = self.source().map(|source| source.id.clone());
                Pick::Source(source.unwrap_or_default())
            }
            Choice::Audio => Pick::Track(self.wanted.audio),
            Choice::Subtitles => Pick::Track(self.wanted.subtitle),
        }
    }

    fn pick(&mut self, choice: Choice, pick: Pick) {
        match (choice, pick) {
            // The tracks of one version are not those of another.
            (Choice::Version, Pick::Source(id)) => {
                if self.picked(choice) != Pick::Source(id.clone()) {
                    self.wanted = Wanted {
                        source: Some(id),
                        ..Wanted::default()
                    };
                }
            }
            (Choice::Audio, Pick::Track(track)) => self.wanted.audio = track,
            (Choice::Subtitles, Pick::Track(track)) => self.wanted.subtitle = track,
            _ => {}
        }
    }
}

/// A track as it is named where one is chosen.
fn stream_name(stream: &MediaStream) -> String {
    let named = stream.display_title.clone().or(stream.title.clone());
    let named = named.or(stream.language.clone()).or(stream.codec.clone());
    named.unwrap_or_else(|| tr("Unknown").to_string())
}

impl AppView {
    /// Finds out what there is to choose for the video whose page was
    /// opened. Until then, and without the server, nothing is offered.
    pub(super) fn offer_choices(&mut self, item: &Item, cx: &mut Context<Self>) {
        self.choosing = None;
        let Some(client) = self.client.clone() else {
            return;
        };
        let id = item.id.clone();
        let work = cx.background_spawn({
            let id = id.clone();
            async move { library::media_sources(&client, &id) }
        });
        cx.spawn(async move |this, cx| {
            let Ok(sources) = work.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let shown = this.pages.last().and_then(|page| page.item.as_ref());
                if shown.is_some_and(|shown| shown.id == id) {
                    this.choosing = Some(Choosing {
                        item_id: id,
                        sources: sources.data,
                        wanted: Wanted::default(),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What can be chosen for the video on screen, each as a button that
    /// opens a menu of the choices below it.
    pub(super) fn render_choices(&self, item: &Item, cx: &mut Context<Self>) -> Vec<Div> {
        let Some(choosing) = self.choosing.as_ref().filter(|c| c.item_id == item.id) else {
            return Vec::new();
        };
        let all = [
            (Choice::Version, "Version", "choose-version"),
            (Choice::Audio, "Audio", "choose-audio"),
            (Choice::Subtitles, "Subtitles", "choose-subtitles"),
        ];
        let offered = all
            .into_iter()
            .filter(|(choice, ..)| choosing.offers(*choice));
        offered
            .map(|(choice, name, id)| {
                let options = choosing.options(choice);
                let picked = choosing.picked(choice);
                let chosen = options.iter().find(|(_, pick)| *pick == picked);
                let chosen = chosen.map_or_else(|| tr("Default").to_string(), |c| c.0.clone());
                let trigger = button(id, format!("{}: {chosen}", tr(name)))
                    .max_w(px(CHOICE_W))
                    .flex()
                    .gap_2()
                    .child(div().text_color(rgb(theme().muted)).child("▾"))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(id, cx)));
                let wrapper = div().relative().flex_none().child(trigger);
                if self.open_menu != Some(id) {
                    return wrapper;
                }
                let mut menu = menu_box(format!("{id}-menu"), CHOICE_W, DROPDOWN_MAX_H)
                    .p_1()
                    .on_mouse_down_out(cx.listener(move |this, _, _, cx| this.close_menu(id, cx)));
                for (index, (label, pick)) in options.into_iter().enumerate() {
                    let current = pick == picked;
                    menu = menu.child(
                        div()
                            .id(SharedString::from(format!("{id}-option-{index}")))
                            .px_2()
                            .py_1p5()
                            .rounded_md()
                            .flex()
                            .justify_between()
                            .gap_2()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(theme().hover)))
                            .child(div().min_w(px(0.)).truncate().child(label))
                            .when(current, |option| {
                                option.child(div().text_color(rgb(theme().accent)).child("✓"))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_menu = None;
                                if let Some(choosing) = &mut this.choosing {
                                    choosing.pick(choice, pick.clone());
                                }
                                cx.notify();
                            })),
                    );
                }
                let menu = anchored()
                    .anchor(Anchor::TopLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(menu);
                wrapper.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_full()
                        .mt_1()
                        .child(deferred(menu).with_priority(1)),
                )
            })
            .collect()
    }
}

/// How wide a choice on a video's page and its menu may get.
const CHOICE_W: f32 = 280.;

/// The menu in the video's controls of what else can be done.
const MORE: &str = "more";

/// What each of the player's dials is called.
fn dial_name(dial: Dial) -> &'static str {
    match dial {
        Dial::Speed => "Speed",
        Dial::SubtitleDelay => "Subtitle delay",
        Dial::AudioDelay => "Audio delay",
        Dial::SubtitlePosition => "Subtitle position",
        Dial::Zoom => "Zoom",
    }
}

/// Turning each of them from the menu, in the order of `Dial::ALL`.
const DIAL_STEPS: [fn(&mut AppView, i32, &mut Context<AppView>); 5] = [
    |this, steps, cx| this.turn(Dial::Speed, steps, cx),
    |this, steps, cx| this.turn(Dial::SubtitleDelay, steps, cx),
    |this, steps, cx| this.turn(Dial::AudioDelay, steps, cx),
    |this, steps, cx| this.turn(Dial::SubtitlePosition, steps, cx),
    |this, steps, cx| this.turn(Dial::Zoom, steps, cx),
];

/// When what plays will be over if it goes on from here, as in "Ends at
/// 21:45". Nothing while its length is not known.
fn ends_at(position: f64, duration: f64, speed: f64) -> Option<String> {
    if duration <= 0.0 {
        return None;
    }
    // Played faster, it is over sooner.
    let left = (duration - position).max(0.0) / speed.max(0.1);
    let end = Zoned::now().saturating_add(SignedDuration::from_secs(left as i64));
    Some(tr_with("Ends at {0}", &[&end.strftime("%H:%M")]))
}

pub(super) fn clock(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

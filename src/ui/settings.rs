//! The settings page.

use super::widgets::{button, toggle};
use super::{AppView, Kind};
use crate::api::{self, Quality, SegmentKind};
use crate::config::{self, SkipMode, SpeedUnit, SubtitleStyle};
use crate::images;
use crate::library;
use crate::preview::{self, Preview};
use crate::store;
use crate::synced::{self, Synced};
use crate::text::{tr, tr_with};
use crate::theme::theme;
use crate::tooltip::Tip;
use gpui::{
    AnyElement, Context, Div, PathPromptOptions, SharedString, div, img, prelude::*, px, rgb,
};
use std::path::PathBuf;
use std::sync::LazyLock;

/// Choices for the preferred audio language: the file's own default, then
/// every known language in alphabetical order.
/// When subtitles are shown, as the server calls each way.
static SUBTITLE_MODES: [(&str, &str); 5] = [
    ("As the file says", "Default"),
    ("Always", "Always"),
    ("Only forced ones", "OnlyForced"),
    ("When the sound is foreign", "Smart"),
    ("Never", "None"),
];

/// The most bits per second a video stream may take.
pub(super) static QUALITIES: [(&str, Option<u32>); 7] = [
    ("Original", None),
    ("20 Mbit/s", Some(20_000_000)),
    ("12 Mbit/s", Some(12_000_000)),
    ("8 Mbit/s", Some(8_000_000)),
    ("4 Mbit/s", Some(4_000_000)),
    ("2 Mbit/s", Some(2_000_000)),
    ("1 Mbit/s", Some(1_000_000)),
];

/// How far the keys and buttons that go back or forward in a video can go.
static SEEK_LENGTHS: [(&str, u32); 5] = [
    ("5 seconds", 5),
    ("10 seconds", 10),
    ("15 seconds", 15),
    ("30 seconds", 30),
    ("60 seconds", 60),
];

/// The choices for one kind of stretch that can be skipped.
const fn skip_choices(kind: SegmentKind) -> [(&'static str, (SegmentKind, SkipMode)); 3] {
    [
        ("Offer to skip", (kind, SkipMode::Ask)),
        ("Skip", (kind, SkipMode::Auto)),
        ("Do nothing", (kind, SkipMode::Off)),
    ]
}

type SkipChoices = [(&'static str, (SegmentKind, SkipMode)); 3];
/// A row of the settings for each, in the order of `SegmentKind::ALL`.
static SKIP_ROWS: [(&str, SkipChoices); 5] = [
    ("Intro", skip_choices(SegmentKind::Intro)),
    ("Credits", skip_choices(SegmentKind::Outro)),
    ("Recap", skip_choices(SegmentKind::Recap)),
    ("Preview", skip_choices(SegmentKind::Preview)),
    ("Commercials", skip_choices(SegmentKind::Commercial)),
];
const SKIP_IDS: [&str; 5] = [
    "skip-intro",
    "skip-outro",
    "skip-recap",
    "skip-preview",
    "skip-ads",
];

static AUDIO_LANGUAGES: LazyLock<Vec<(&'static str, Option<&'static str>)>> = LazyLock::new(|| {
    let mut languages: Vec<_> = api::LANGUAGES
        .iter()
        .map(|language| (language.name, Some(language.code)))
        .collect();
    languages.sort_by_key(|(name, _)| *name);
    std::iter::once(("File default", None))
        .chain(languages)
        .collect()
});
/// Colours offered for the subtitle background and outline.
const SWATCHES: [u32; 9] = [
    0x000000, 0xffffff, 0x808080, 0xffe000, 0xff3b30, 0x34c759, 0x0a84ff, 0x00d5ff, 0xff2d92,
];
/// Choices offered for downloaded video in Settings.
const RESOLUTIONS: [(&str, Option<u32>); 8] = [
    ("Original", None),
    ("2160p (4K)", Some(2160)),
    ("1440p", Some(1440)),
    ("1080p", Some(1080)),
    ("720p", Some(720)),
    ("576p", Some(576)),
    ("480p", Some(480)),
    ("360p", Some(360)),
];
const BITRATES: [(&str, Option<u32>); 19] = [
    ("Original", None),
    ("120 Mbps", Some(120_000_000)),
    ("100 Mbps", Some(100_000_000)),
    ("80 Mbps", Some(80_000_000)),
    ("60 Mbps", Some(60_000_000)),
    ("40 Mbps", Some(40_000_000)),
    ("30 Mbps", Some(30_000_000)),
    ("20 Mbps", Some(20_000_000)),
    ("15 Mbps", Some(15_000_000)),
    ("10 Mbps", Some(10_000_000)),
    ("8 Mbps", Some(8_000_000)),
    ("6 Mbps", Some(6_000_000)),
    ("4 Mbps", Some(4_000_000)),
    ("3 Mbps", Some(3_000_000)),
    ("2 Mbps", Some(2_000_000)),
    ("1.5 Mbps", Some(1_500_000)),
    ("1 Mbps", Some(1_000_000)),
    ("720 kbps", Some(720_000)),
    ("420 kbps", Some(420_000)),
];
/// Choices for how download speeds are shown.
const SPEED_UNITS: [(&str, SpeedUnit); 2] =
    [("Mbit/s", SpeedUnit::Bits), ("MB/s", SpeedUnit::Bytes)];
const DROPDOWN_W: f32 = 150.;
/// Font names are longer than the other choices.
const FONT_DROPDOWN_W: f32 = 230.;

/// Figures for the settings page.
pub(super) struct Stats {
    items: usize,
    last_sync: Option<i64>,
    posters: usize,
    poster_bytes: u64,
}

impl AppView {
    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.close_pages(cx);
        self.page(cx, Kind::Settings, tr("Settings"), None);
        self.start_preview(cx);
        self.refresh_stats(cx);
        cx.notify();
    }

    /// The subtitle preview runs a small player of its own, so it only
    /// exists while the settings are on screen.
    pub(super) fn start_preview(&mut self, cx: &mut Context<Self>) {
        let preview = cx.new(|cx| Preview::new(&self.config.subtitle_style, cx));
        let redraw = cx.observe(&preview, |_, _, cx| cx.notify());
        self.preview = Some((preview, redraw));
    }

    /// Recounts saved items and poster files in the background.
    pub(super) fn refresh_stats(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async move {
            let (posters, poster_bytes) = images::disk_usage();
            Stats {
                items: store::item_count(),
                last_sync: library::last_sync(),
                posters,
                poster_bytes,
            }
        });
        cx.spawn(async move |this, cx| {
            let stats = work.await;
            let _ = this.update(cx, |this, cx| {
                this.stats = Some(stats);
                cx.notify();
            });
        })
        .detach();
    }

    fn set_download_dir(&mut self, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        self.config.download_dir = dir;
        self.config.save_download_dir();
        let dir = self.config.download_dir();
        self.downloads.update(cx, |downloads, cx| {
            downloads.set_dir(dir);
            cx.notify();
        });
        cx.notify();
    }

    /// Sets the preferred audio language for playback and for the single
    /// audio track of converted downloads.
    pub(super) fn set_audio_language(
        &mut self,
        code: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.config.audio_language = code.map(String::from);
        self.apply_audio_language(cx);
        synced::change(Synced::AudioLanguage, code);
        self.send_settings(cx);
    }

    pub(super) fn apply_audio_language(&mut self, cx: &mut Context<Self>) {
        let language = self.config.audio_language();
        self.player
            .update(cx, |player, _| player.set_audio_language(language));
        self.downloads
            .update(cx, |downloads, _| downloads.set_audio_language(language));
        cx.notify();
    }

    fn set_autoplay(&mut self, autoplay: bool, cx: &mut Context<Self>) {
        self.config.autoplay = autoplay;
        self.player
            .update(cx, |player, _| player.set_autoplay(autoplay));
        synced::change(Synced::AutoPlay, Some(if autoplay { "1" } else { "0" }));
        self.send_settings(cx);
        cx.notify();
    }

    pub(super) fn apply_subtitles(&mut self, cx: &mut Context<Self>) {
        let (language, off) = (self.config.subtitle_language(), self.config.subtitles_off());
        self.player
            .update(cx, |player, _| player.set_subtitles(language, off));
        cx.notify();
    }

    fn set_subtitle_language(&mut self, code: Option<&'static str>, cx: &mut Context<Self>) {
        self.config.subtitle_language = code.map(String::from);
        synced::change(Synced::SubtitleLanguage, code);
        self.apply_subtitles(cx);
        self.send_settings(cx);
    }

    fn set_subtitle_mode(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        self.config.subtitle_mode = Some(mode.to_string());
        synced::change(Synced::SubtitleMode, Some(mode));
        self.apply_subtitles(cx);
        self.send_settings(cx);
    }

    fn set_quality_near(&mut self, limit: Option<u32>, cx: &mut Context<Self>) {
        self.config.quality_near = limit;
        self.apply_quality(cx);
    }

    fn set_quality_far(&mut self, limit: Option<u32>, cx: &mut Context<Self>) {
        self.config.quality_far = limit;
        self.apply_quality(cx);
    }

    fn apply_quality(&mut self, cx: &mut Context<Self>) {
        self.config.save_quality();
        let limit = self.config.quality(&self.config.server);
        self.player
            .update(cx, |player, cx| player.set_limit(limit, cx));
        cx.notify();
    }

    fn set_seek_back(&mut self, seconds: u32, cx: &mut Context<Self>) {
        self.config.seek_back = seconds;
        self.apply_seek(cx);
    }

    fn set_seek_forward(&mut self, seconds: u32, cx: &mut Context<Self>) {
        self.config.seek_forward = seconds;
        self.apply_seek(cx);
    }

    fn apply_seek(&mut self, cx: &mut Context<Self>) {
        self.config.save_seek();
        let (back, forward) = (self.config.seek_back, self.config.seek_forward);
        self.player.update(cx, |player, _| {
            player.set_seek(f64::from(back), f64::from(forward))
        });
        cx.notify();
    }

    fn set_skip(&mut self, (kind, mode): (SegmentKind, SkipMode), cx: &mut Context<Self>) {
        self.config.skips[kind as usize] = mode;
        self.config.save_skip(kind);
        let skips = self.config.skips;
        self.player.update(cx, |player, _| player.set_skips(skips));
        cx.notify();
    }

    /// Changes the subtitle look, keeps it in range, saves it and applies
    /// it to the player straight away.
    fn update_subtitle_style(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut SubtitleStyle),
    ) {
        let style = &mut self.config.subtitle_style;
        change(style);
        style.clamp();
        let style = style.clone();
        self.config.save_subtitle_style();
        self.player
            .update(cx, |player, _| player.set_subtitle_style(&style));
        if let Some((preview, _)) = &self.preview {
            preview.read(cx).set_style(&style);
        }
        cx.notify();
    }

    /// A value with a button on each side to lower and raise it.
    fn stepper(
        &self,
        id: &'static str,
        value: String,
        lower: fn(&mut SubtitleStyle),
        raise: fn(&mut SubtitleStyle),
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(
                button(format!("{id}-lower"), "−").on_click(
                    cx.listener(move |this, _, _, cx| this.update_subtitle_style(cx, lower)),
                ),
            )
            .child(div().w(px(48.)).flex().justify_center().child(value))
            .child(
                button(format!("{id}-raise"), "+").on_click(
                    cx.listener(move |this, _, _, cx| this.update_subtitle_style(cx, raise)),
                ),
            )
    }

    /// A row of colour dots to choose from; the current one has a ring.
    fn swatches(
        &self,
        id: &'static str,
        current: u32,
        pick: fn(&mut SubtitleStyle, u32),
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div().flex().flex_none().items_center().gap_2();
        for colour in SWATCHES {
            row = row.child(
                div()
                    .id(SharedString::from(format!("{id}-{colour:06x}")))
                    .size(px(22.))
                    .rounded_full()
                    .bg(rgb(colour))
                    .border_2()
                    .border_color(rgb(if colour == current {
                        theme().accent
                    } else {
                        theme().faint
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_subtitle_style(cx, |style| pick(style, colour))
                    })),
            );
        }
        row
    }

    fn set_download_quality(&mut self, quality: Quality, cx: &mut Context<Self>) {
        self.config.download_quality = quality;
        self.config.save_download_quality();
        self.downloads
            .update(cx, |downloads, _| downloads.set_quality(quality));
        cx.notify();
    }

    fn set_speed_unit(&mut self, unit: SpeedUnit, cx: &mut Context<Self>) {
        self.config.speed_unit = unit;
        self.config.save_speed_unit();
        cx.notify();
    }

    fn choose_download_dir(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("Use this folder").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.set_download_dir(Some(dir), cx));
            }
        })
        .detach();
    }

    fn clear_saved_library(&mut self, cx: &mut Context<Self>) {
        store::clear_library();
        store::set_setting("last_sync", None);
        self.remembered.clear();
        self.refresh_stats(cx);
    }

    fn clear_posters(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async move { images::clear_disk() });
        cx.spawn(async move |this, cx| {
            work.await;
            let _ = this.update(cx, |this, cx| this.refresh_stats(cx));
        })
        .detach();
    }

    pub(super) fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let section = |title: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_4()
                .rounded_lg()
                .bg(rgb(theme().panel))
                .child(div().text_lg().child(tr(title)))
        };
        // One setting: what it is, its current value, and its buttons.
        let row = |label: &'static str, value: String| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(150.))
                        .flex_none()
                        .text_color(rgb(theme().muted))
                        .child(tr(label)),
                )
                .child(div().flex_1().min_w(px(0.)).truncate().child(value))
        };

        let volume = self.player.read(cx).volume;
        let custom_dir = self.config.download_dir.is_some();
        let quality = self.config.download_quality;
        let style = self.config.subtitle_style.clone();
        // The dropdown compares against its own static names.
        let current_font = style.font.as_deref().and_then(|font| {
            self.subtitle_fonts
                .iter()
                .find_map(|(name, _)| (*name == font).then_some(*name))
        });
        let fonts = self.dropdown(
            "subtitle-font",
            self.subtitle_fonts,
            current_font,
            |this, font, cx| {
                this.update_subtitle_style(cx, |style| style.font = font.map(String::from))
            },
            FONT_DROPDOWN_W,
            cx,
        );
        let preview = self.preview.as_ref().map(|(preview, _)| {
            let preview = preview.read(cx);
            (preview.frame.clone(), preview.available())
        });
        let preview = div().flex().justify_center().py_1().child(
            div()
                .w(px(preview::WIDTH))
                .h(px(preview::HEIGHT))
                .rounded_md()
                .overflow_hidden()
                .bg(gpui::black())
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(theme().muted))
                .child(match preview {
                    Some((Some(frame), _)) => img(frame).size_full().into_any_element(),
                    Some((None, true)) => tr("Loading preview…").into_any_element(),
                    _ => tr("Preview needs playback support").into_any_element(),
                }),
        );
        let subtitles = section("Subtitles")
            .child(preview)
            .child(row("Font", String::new()).child(fonts))
            .child(row("Size", String::new()).child(self.stepper(
                "subtitle-size",
                format!("{:.0}", style.size),
                |style| style.size -= 2.0,
                |style| style.size += 2.0,
                cx,
            )))
            .child(row("Text", String::new()).child(self.swatches(
                "subtitle-color",
                style.color,
                |style, colour| style.color = colour,
                cx,
            )))
            .child(row("Background", String::new()).child(self.swatches(
                "subtitle-background",
                style.background,
                |style, colour| style.background = colour,
                cx,
            )))
            .child(row("Background opacity", String::new()).child(self.stepper(
                "subtitle-background-opacity",
                format!("{}%", style.background_opacity),
                |style| style.background_opacity = style.background_opacity.saturating_sub(10),
                |style| style.background_opacity += 10,
                cx,
            )))
            .child(row("Outline", String::new()).child(self.swatches(
                "subtitle-outline",
                style.outline,
                |style, colour| style.outline = colour,
                cx,
            )))
            .child(row("Outline thickness", String::new()).child(self.stepper(
                "subtitle-outline-size",
                format!("{:.1}", style.outline_size),
                |style| style.outline_size -= 0.5,
                |style| style.outline_size += 0.5,
                cx,
            )))
            .child(row("Outline opacity", String::new()).child(self.stepper(
                "subtitle-outline-opacity",
                format!("{}%", style.outline_opacity),
                |style| style.outline_opacity = style.outline_opacity.saturating_sub(10),
                |style| style.outline_opacity += 10,
                cx,
            )))
            .when(style != SubtitleStyle::default(), |section| {
                section.child(div().flex().justify_end().child(
                    button("subtitle-reset", tr("Reset to defaults")).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.update_subtitle_style(cx, |style| {
                                *style = SubtitleStyle::default()
                            })
                        },
                    )),
                ))
            });
        // What to do at the stretches of a video that can be skipped.
        let mut skipping = section("Intros and credits");
        for (index, (label, choices)) in SKIP_ROWS.iter().enumerate() {
            let current = (SegmentKind::ALL[index], self.config.skips[index]);
            let choice = self.dropdown(SKIP_IDS[index], choices, current, Self::set_skip, 190., cx);
            skipping = skipping.child(row(label, String::new()).child(choice));
        }
        let mode = self.config.subtitle_mode.as_deref().unwrap_or("Default");
        let mode = SUBTITLE_MODES.iter().find(|(_, known)| *known == mode);
        let subtitle_mode = self.dropdown(
            "subtitle-mode",
            &SUBTITLE_MODES,
            mode.map_or("Default", |(_, known)| *known),
            Self::set_subtitle_mode,
            190.,
            cx,
        );
        let subtitle_language = self.dropdown(
            "subtitle-language",
            &AUDIO_LANGUAGES,
            self.config
                .subtitle_language()
                .map(|language| language.code),
            Self::set_subtitle_language,
            DROPDOWN_W,
            cx,
        );
        let quality_near = self.dropdown(
            "quality-near",
            &QUALITIES,
            self.config.quality_near,
            Self::set_quality_near,
            DROPDOWN_W,
            cx,
        );
        let quality_far = self.dropdown(
            "quality-far",
            &QUALITIES,
            self.config.quality_far,
            Self::set_quality_far,
            DROPDOWN_W,
            cx,
        );
        let seek_back = self.dropdown(
            "seek-back",
            &SEEK_LENGTHS,
            self.config.seek_back,
            Self::set_seek_back,
            DROPDOWN_W,
            cx,
        );
        let seek_forward = self.dropdown(
            "seek-forward",
            &SEEK_LENGTHS,
            self.config.seek_forward,
            Self::set_seek_forward,
            DROPDOWN_W,
            cx,
        );
        let audio_languages = self.dropdown(
            "audio-language",
            &AUDIO_LANGUAGES,
            self.config.audio_language().map(|language| language.code),
            |this, code, cx| this.set_audio_language(code, cx),
            DROPDOWN_W,
            cx,
        );
        let resolutions = self.dropdown(
            "resolution",
            &RESOLUTIONS,
            quality.max_height,
            |this, max_height, cx| {
                let quality = Quality {
                    max_height,
                    ..this.config.download_quality
                };
                this.set_download_quality(quality, cx)
            },
            DROPDOWN_W,
            cx,
        );
        let bitrates = self.dropdown(
            "bitrate",
            &BITRATES,
            quality.max_bitrate,
            |this, max_bitrate, cx| {
                let quality = Quality {
                    max_bitrate,
                    ..this.config.download_quality
                };
                this.set_download_quality(quality, cx)
            },
            DROPDOWN_W,
            cx,
        );
        let speed_units = self.dropdown(
            "speed-unit",
            &SPEED_UNITS,
            self.config.speed_unit,
            |this, unit, cx| this.set_speed_unit(unit, cx),
            DROPDOWN_W,
            cx,
        );
        let download_dir = self.config.download_dir().to_string_lossy().into_owned();
        let (saved, synced, posters) = match &self.stats {
            Some(stats) => (
                tr_with("{0} items", &[&stats.items]),
                match stats.last_sync {
                    Some(when) => library::ago(when),
                    None => tr("never").to_string(),
                },
                tr_with(
                    "{0} files, {1} MB",
                    &[
                        &stats.posters,
                        &format!("{:.1}", stats.poster_bytes as f64 / 1_048_576.0),
                    ],
                ),
            ),
            None => ("…".into(), "…".into(), "…".into()),
        };
        let sync_label = if self.syncing {
            tr("Syncing…")
        } else {
            tr("Sync now")
        };

        div()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.body_scroll)
            .child(
                div()
                    .max_w(px(760.))
                    .pb_6()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        section("Account")
                            .child(row("Server", self.config.server.clone()))
                            .child(row("User", self.config.username.clone()).child(
                                button("settings-logout", tr("Sign out")).on_click(
                                    cx.listener(|this, _, _, cx| this.logout(cx)),
                                ),
                            )),
                    )
                    .child(
                        section("Playback")
                            .child(row("Audio language", String::new()).child(audio_languages))
                            .child(
                            row("Volume", format!("{volume:.0}%"))
                                .child(button("settings-quieter", "−").tip(tr("Quieter")).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.change_volume(-5.0, cx);
                                        cx.notify();
                                    },
                                )))
                                .child(button("settings-louder", "+").tip(tr("Louder")).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.change_volume(5.0, cx);
                                        cx.notify();
                                    },
                                ))),
                        )
                            .child(row("Subtitles", String::new()).child(subtitle_mode))
                            .child(row("Subtitle language", String::new()).child(subtitle_language))
                            .child(row("Quality at home", String::new()).child(quality_near))
                            .child(row("Quality away", String::new()).child(quality_far))
                            .child(row("Skip back", String::new()).child(seek_back))
                            .child(row("Skip forward", String::new()).child(seek_forward))
                            .child(row("Auto-play next episode", String::new()).child(
                                toggle("autoplay", self.config.autoplay).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let autoplay = !this.config.autoplay;
                                        this.set_autoplay(autoplay, cx)
                                    },
                                )),
                            )),
                    )
                    .child(skipping)
                    .child(subtitles)
                    .child(
                        section("Shows").child(
                            row("Missing and upcoming episodes", String::new()).child(
                                toggle("missing-episodes", self.config.missing_episodes).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        let show = !this.config.missing_episodes;
                                        this.config.missing_episodes = show;
                                        let value = show.then_some("1");
                                        synced::change(Synced::MissingEpisodes, value);
                                        this.send_settings(cx);
                                        cx.notify();
                                    }),
                                ),
                            ),
                        ),
                    )
                    .child(
                        section("Downloads")
                            .child(
                                row("Save to", download_dir)
                                    .child(button("settings-dir", tr("Change…")).on_click(
                                        cx.listener(|this, _, _, cx| this.choose_download_dir(cx)),
                                    ))
                                    .when(custom_dir, |row| {
                                        row.child(button("settings-dir-reset", tr("Use default")).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.set_download_dir(None, cx)
                                            }),
                                        ))
                                    }),
                            )
                            .child(row("Resolution", String::new()).child(resolutions))
                            .child(row("Bitrate", String::new()).child(bitrates))
                            .child(row("Speed unit", String::new()).child(speed_units))
                            .child(row("Resume on launch", String::new()).child(
                                toggle("resume-on-launch", !self.config.launch_paused).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.config.launch_paused = !this.config.launch_paused;
                                        this.config.save_launch_paused();
                                        cx.notify();
                                    }),
                                ),
                            )),
                    )
                    .child(
                        section("Offline library")
                            .child(
                                row("Saved", saved).child(
                                    button("settings-clear-library", tr("Clear")).on_click(
                                        cx.listener(|this, _, _, cx| this.clear_saved_library(cx)),
                                    ),
                                ),
                            )
                            .child(row("Last synced", synced).child(
                                button("settings-sync", sync_label).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.start_sync(true, cx);
                                        cx.notify();
                                    },
                                )),
                            ))
                            .child(row("Posters on disk", posters).child(
                                button("settings-clear-posters", tr("Clear")).on_click(
                                    cx.listener(|this, _, _, cx| this.clear_posters(cx)),
                                ),
                            ))
                            .child(div().text_xs().text_color(rgb(theme().muted)).child(
                                tr("The library is copied automatically when the saved copy is older than six hours."),
                            )),
                    )
                    .child(
                        section("About")
                            .child(row("Version", env!("CARGO_PKG_VERSION").to_string()))
                            .child(row(
                                "Data folder",
                                config::data_dir().to_string_lossy().into_owned(),
                            ))
                            .child(row(
                                "Cache folder",
                                config::cache_dir().to_string_lossy().into_owned(),
                            )),
                    ),
            )
            .into_any_element()
    }
}

//! What is known of an item's file: its size, and the video, sound and
//! subtitles in it.

use super::AppView;
use super::dialog::Dialog;
use super::selectable::Selectable;
use super::widgets::tabs;
use crate::api::{Item, MediaSource, MediaStream};
use crate::languages;
use crate::library;
use crate::player::{channel_layout, codec_name};
use crate::text::{tr, tr_with};
use crate::theme::theme;
use anyhow::Result;
use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, rgb};

const LABEL_W: f32 = 130.;

pub(super) struct MediaInfo {
    item: Item,
    /// One for each version of the item; nothing until they are known.
    sources: Option<Result<Vec<MediaSource>>>,
    /// Which version is shown.
    version: usize,
}

/// What is said about one thing, under its title.
struct Group {
    title: String,
    facts: Vec<(&'static str, String)>,
}

impl AppView {
    /// Shows what is known of an item's file.
    pub(super) fn open_media_info(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let info = MediaInfo {
            item: item.clone(),
            sources: None,
            version: 0,
        };
        self.open_dialog(Dialog::MediaInfo(info), window, cx);
        let id = item.id.clone();
        let work = cx.background_spawn({
            let id = id.clone();
            async move { library::media_sources(&client, &id) }
        });
        cx.spawn(async move |this, cx| {
            let sources = work.await;
            let _ = this.update(cx, |this, cx| {
                // It may be closed by now, or be about something else.
                if let Some(Dialog::MediaInfo(info)) = &mut this.dialog
                    && info.item.id == id
                {
                    info.sources = Some(sources.map(|loaded| loaded.data));
                    this.dialog_text.clear();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn pick_version(&mut self, version: usize, cx: &mut Context<Self>) {
        if let Some(Dialog::MediaInfo(info)) = &mut self.dialog {
            info.version = version;
            self.dialog_text.clear();
            cx.notify();
        }
    }
}

impl MediaInfo {
    pub(super) fn title(&self) -> String {
        self.item.name.clone()
    }

    pub(super) fn render(&self, text: &Selectable, cx: &mut Context<AppView>) -> AnyElement {
        let note = |note: String| {
            let note = text.piece(note, "\n");
            div()
                .text_color(rgb(theme().muted))
                .cursor_text()
                .child(note)
        };
        let sources = match &self.sources {
            None => return note(tr("Loading…").into()).into_any_element(),
            Some(Err(error)) => return note(error.to_string()).into_any_element(),
            Some(Ok(sources)) => sources,
        };
        let Some(source) = sources.get(self.version) else {
            return note(tr("Nothing is known of its file.").into()).into_any_element();
        };
        let mut body = div().flex().flex_col().gap_4();
        if sources.len() > 1 {
            let names: Vec<String> = sources
                .iter()
                .enumerate()
                .map(|(index, source)| match &source.name {
                    Some(name) if !name.is_empty() => name.clone(),
                    _ => tr_with("Version {0}", &[&(index + 1)]),
                })
                .collect();
            body = body.child(tabs(
                "version",
                &names,
                self.version,
                AppView::pick_version,
                cx,
            ));
        }
        for group in groups(source) {
            let title = text.piece(group.title, "\n");
            let last = group.facts.len().saturating_sub(1);
            let facts = group.facts.into_iter().enumerate();
            let facts = facts.map(|(index, (label, value))| {
                // An empty line between the groups, when copied.
                let end = if index == last { "\n\n" } else { "\n" };
                let (label, value) = (text.piece(tr(label), ": "), text.piece(value, end));
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .w(px(LABEL_W))
                            .flex_none()
                            .text_color(rgb(theme().muted))
                            .cursor_text()
                            .child(label),
                    )
                    // Wraps, as paths can be long.
                    .child(div().flex_1().min_w(px(0.)).cursor_text().child(value))
            });
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_text()
                            .child(title),
                    )
                    .children(facts),
            );
        }
        body.into_any_element()
    }
}

/// The file as a whole, and then each thing in it.
fn groups(source: &MediaSource) -> Vec<Group> {
    let mut file = Vec::new();
    let mut add = |label, value: Option<String>| {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            file.push((label, value));
        }
    };
    add("Path", source.path.clone());
    add("Container", source.container.clone());
    add("Size", source.size.map(size));
    add("Bitrate", source.bitrate.map(bitrate));
    let mut groups = vec![Group {
        title: tr("File").to_string(),
        facts: file,
    }];
    // Pictures in the file, such as a poster, are not told of.
    for (kind, title) in [
        ("Video", tr("Video")),
        ("Audio", tr("Audio")),
        ("Subtitle", tr("Subtitles")),
    ] {
        let streams: Vec<&MediaStream> = source
            .media_streams
            .iter()
            .filter(|stream| stream.kind == kind)
            .collect();
        for (index, stream) in streams.iter().enumerate() {
            let title = match streams.len() {
                1 => title.to_string(),
                _ => format!("{title} {}", index + 1),
            };
            let facts = facts(stream);
            groups.push(Group { title, facts });
        }
    }
    groups
}

fn facts(stream: &MediaStream) -> Vec<(&'static str, String)> {
    let mut facts = Vec::new();
    let mut add = |label, value: Option<String>| {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            facts.push((label, value));
        }
    };
    let language = stream.language.as_ref();
    let language = language.filter(|code| !languages::is_unspecified(code));
    add("Title", stream.title.clone());
    add(
        "Language",
        language.map(|code| languages::name(code).unwrap_or_else(|| code.clone())),
    );
    add("Codec", stream.codec.as_deref().map(codec_name));
    add("Profile", stream.profile.clone());
    let picture = stream.width.zip(stream.height);
    add(
        "Resolution",
        picture.map(|(width, height)| format!("{width} × {height}")),
    );
    add("Aspect ratio", stream.aspect_ratio.clone());
    add(
        "Frame rate",
        stream
            .average_frame_rate
            .map(|rate| tr_with("{0} per second", &[&short(rate, 3)])),
    );
    add(
        "Dynamic range",
        stream.video_range_type.as_deref().and_then(dynamic_range),
    );
    add("Channels", stream.channels.map(channel_layout));
    add(
        "Sample rate",
        stream
            .sample_rate
            .map(|rate| format!("{} kHz", short(f64::from(rate) / 1000.0, 1))),
    );
    add(
        "Bit depth",
        stream.bit_depth.map(|bits| tr_with("{0} bits", &[&bits])),
    );
    add("Bitrate", stream.bit_rate.map(bitrate));
    let marks = [
        (stream.is_default, tr("default")),
        (stream.is_forced, tr("forced")),
        (stream.is_external, tr("a file of its own")),
    ];
    let marks: Vec<&str> = marks
        .into_iter()
        .filter_map(|(set, mark)| set.then_some(mark))
        .collect();
    add("Marked", Some(marks.join(", ")));
    facts
}

fn dynamic_range(kind: &str) -> Option<String> {
    Some(match kind {
        "" | "Unknown" => return None,
        "HDR10Plus" => "HDR10+".into(),
        kind if kind.starts_with("DOVI") => "Dolby Vision".into(),
        kind => kind.into(),
    })
}

fn size(bytes: i64) -> String {
    let megabytes = bytes as f64 / 1024.0 / 1024.0;
    if megabytes >= 1024.0 {
        tr_with("{0} GB", &[&short(megabytes / 1024.0, 2)])
    } else {
        tr_with("{0} MB", &[&short(megabytes, 1)])
    }
}

fn bitrate(bits: i64) -> String {
    if bits >= 1_000_000 {
        format!("{} Mbit/s", short(bits as f64 / 1e6, 1))
    } else {
        format!("{} kbit/s", bits / 1000)
    }
}

/// A number with at most so many places, and no zeros at the end.
fn short(number: f64, places: usize) -> String {
    let text = format!("{number:.places$}");
    match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').into(),
        false => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_people_write_them() {
        assert_eq!(short(23.976024, 3), "23.976");
        assert_eq!(short(25.0, 3), "25");
        assert_eq!(short(100.0, 0), "100");
        assert_eq!(size(700 * 1024 * 1024), "700 MB");
        assert_eq!(size(4_724_464_025), "4.4 GB");
        assert_eq!(bitrate(8_240_000), "8.2 Mbit/s");
        assert_eq!(bitrate(640_000), "640 kbit/s");
    }

    #[test]
    fn a_file_and_what_is_in_it() {
        let audio = |language: &str| MediaStream {
            kind: "Audio".into(),
            language: Some(language.into()),
            codec: Some("eac3".into()),
            channels: Some(6),
            ..MediaStream::default()
        };
        let source = MediaSource {
            path: Some("/films/Amber Tide.mkv".into()),
            container: Some("mkv".into()),
            media_streams: vec![
                MediaStream {
                    kind: "Video".into(),
                    codec: Some("hevc".into()),
                    width: Some(3840),
                    height: Some(1600),
                    video_range_type: Some("DOVIWithHDR10".into()),
                    is_default: true,
                    ..MediaStream::default()
                },
                audio("ger"),
                audio("und"),
                MediaStream {
                    kind: "EmbeddedImage".into(),
                    ..MediaStream::default()
                },
            ],
            ..MediaSource::default()
        };
        let groups = groups(&source);
        let titles: Vec<&str> = groups.iter().map(|group| group.title.as_str()).collect();
        assert_eq!(titles, ["File", "Video", "Audio 1", "Audio 2"]);
        let video = &groups[1].facts;
        assert!(video.contains(&("Resolution", "3840 × 1600".into())));
        assert!(video.contains(&("Dynamic range", "Dolby Vision".into())));
        assert!(video.contains(&("Marked", "default".into())));
        assert_eq!(groups[2].facts[0], ("Language", "German".into()));
        // One of no known language does not say so.
        assert_eq!(groups[3].facts[0], ("Codec", "E-AC-3".into()));
    }
}

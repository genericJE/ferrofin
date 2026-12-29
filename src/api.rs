//! Blocking Jellyfin REST client. Call it from a background thread.

use crate::profile;
use crate::text::{tr, tr_with};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const TICKS_PER_SECOND: f64 = 10_000_000.0;
/// How far into an item playback must get for it to count as watched.
/// Matches Jellyfin's default.
const WATCHED_FRACTION: f64 = 0.9;

/// Whether stopping at `seconds` of `duration` counts as having watched it.
pub fn is_watched(seconds: f64, duration: f64) -> bool {
    duration > 0.0 && seconds >= duration * WATCHED_FRACTION
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct UserData {
    pub playback_position_ticks: i64,
    pub played: bool,
    pub played_percentage: Option<f64>,
    pub is_favorite: bool,
    pub play_count: i32,
    pub last_played_date: Option<String>,
    /// How many episodes of a show or season are left to watch.
    pub unplayed_item_count: Option<i32>,
}

/// Something with a page of its own that an item only names: an artist, a
/// studio, a genre.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Named {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    #[serde(rename = "Type")]
    pub kind: String,
    pub collection_type: Option<String>,
    pub overview: Option<String>,
    pub production_year: Option<i32>,
    pub run_time_ticks: Option<i64>,
    pub index_number: Option<i32>,
    pub parent_index_number: Option<i32>,
    pub series_name: Option<String>,
    pub series_id: Option<String>,
    pub season_id: Option<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub album_artist: Option<String>,
    pub album_artists: Vec<Named>,
    pub artists: Vec<String>,
    pub image_tags: HashMap<String, String>,
    pub album_primary_image_tag: Option<String>,
    pub series_primary_image_tag: Option<String>,
    pub backdrop_image_tags: Vec<String>,
    /// What the item belongs to that has a backdrop or a logo, for one that
    /// has none itself.
    pub parent_backdrop_item_id: Option<String>,
    pub parent_backdrop_image_tags: Vec<String>,
    pub parent_logo_item_id: Option<String>,
    pub parent_logo_image_tag: Option<String>,
    pub user_data: Option<UserData>,
    pub container: Option<String>,
    pub community_rating: Option<f64>,
    /// Out of a hundred, unlike the community's, which is out of ten.
    pub critic_rating: Option<f64>,
    pub official_rating: Option<String>,
    pub child_count: Option<i32>,
    pub genres: Vec<String>,
    /// When it was added to the library, and when it came out.
    pub date_created: Option<String>,
    pub premiere_date: Option<String>,
    /// When the last episode was added to a show.
    pub date_last_media_added: Option<String>,
    /// "Continuing" or "Ended", for a show, and when it ended.
    pub status: Option<String>,
    pub end_date: Option<String>,
    pub has_subtitles: bool,
    /// For what comes with a film or show: "Trailer", "DeletedScene", ...
    pub extra_type: Option<String>,
    /// "Virtual" for an episode the server knows of but has no file for.
    pub location_type: Option<String>,
}

impl Item {
    /// Whether it is an episode without a file: one that is missing, or
    /// has yet to come out.
    pub fn is_missing(&self) -> bool {
        self.location_type.as_deref() == Some("Virtual")
    }

    pub fn is_video(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "Movie" | "Episode" | "Video" | "MusicVideo" | "Trailer"
        )
    }

    pub fn is_audio(&self) -> bool {
        self.kind == "Audio"
    }

    pub fn is_playable(&self) -> bool {
        self.is_video() || self.is_audio()
    }

    pub fn runtime_secs(&self) -> Option<f64> {
        self.run_time_ticks.map(|t| t as f64 / TICKS_PER_SECOND)
    }

    pub fn resume_secs(&self) -> f64 {
        self.user_data
            .as_ref()
            .map(|d| d.playback_position_ticks as f64 / TICKS_PER_SECOND)
            .unwrap_or(0.0)
    }

    pub fn played(&self) -> bool {
        self.user_data.as_ref().is_some_and(|d| d.played)
    }

    /// Fraction watched, 0..1, if the item was started but not finished.
    pub fn progress(&self) -> Option<f32> {
        let pct = self.user_data.as_ref()?.played_percentage?;
        (pct > 0.5 && pct < 99.5).then_some((pct / 100.0) as f32)
    }

    /// Applies a playback position to the item's own watch state, the way
    /// the server would: near the end counts as watched and clears the
    /// resume point, anything else becomes the resume point.
    pub fn set_progress(&mut self, seconds: f64, duration: f64) {
        if is_watched(seconds, duration) {
            self.set_played(true);
            return;
        }
        let data = self.user_data.get_or_insert_with(Default::default);
        data.playback_position_ticks = (seconds.max(0.0) * TICKS_PER_SECOND) as i64;
        data.played_percentage = (duration > 0.0).then_some(seconds / duration * 100.0);
    }

    /// Marks the item watched or unwatched. Either way there is no resume
    /// point afterwards.
    pub fn set_played(&mut self, played: bool) {
        let data = self.user_data.get_or_insert_with(Default::default);
        data.played = played;
        data.playback_position_ticks = 0;
        data.played_percentage = None;
    }

    /// Secondary line shown under the title in grids and lists.
    pub fn subtitle(&self) -> String {
        match self.kind.as_str() {
            "Episode" => {
                let series = self.series_name.clone().unwrap_or_default();
                match (self.parent_index_number, self.index_number) {
                    (Some(s), Some(e)) => format!("{series} · S{s}E{e}"),
                    _ => series,
                }
            }
            "MusicAlbum" | "Audio" => self
                .album_artist
                .clone()
                .or_else(|| self.artists.first().cloned())
                .unwrap_or_default(),
            _ => self
                .production_year
                .map(|y| y.to_string())
                .unwrap_or_default(),
        }
    }

    /// Whether its picture is a still in the shape of the screen.
    pub fn is_wide(&self) -> bool {
        self.kind == "Episode" || self.extra_type.is_some()
    }

    pub fn is_square(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "MusicAlbum" | "Audio" | "MusicArtist" | "Playlist"
        )
    }
}

/// What only an item's own page shows. Listings do without it: it would
/// make them, and the saved copy of the library, several times as large.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Details {
    pub taglines: Vec<String>,
    pub genre_items: Vec<Named>,
    pub studios: Vec<Named>,
    pub tags: Vec<String>,
    /// The cast, in the order of the credits, and then the crew.
    pub people: Vec<Person>,
    /// Where a film was made, or a person was born.
    pub production_locations: Vec<String>,
    /// The item on other sites, such as IMDb.
    pub external_urls: Vec<WebLink>,
    /// Trailers on the web, mostly on YouTube.
    pub remote_trailers: Vec<WebLink>,
    pub chapters: Vec<Chapter>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Chapter {
    pub name: Option<String>,
    pub start_position_ticks: i64,
    /// Only if the server was told to make pictures of chapters.
    pub image_tag: Option<String>,
}

impl Chapter {
    pub fn start_secs(&self) -> f64 {
        self.start_position_ticks as f64 / TICKS_PER_SECOND
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct WebLink {
    pub name: String,
    pub url: String,
}

/// Someone who took part in an item, and as what.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Person {
    pub id: String,
    pub name: String,
    /// "Actor", "GuestStar", "Director", "Writer", ...
    #[serde(rename = "Type")]
    pub kind: String,
    /// Whom an actor plays.
    pub role: Option<String>,
    pub primary_image_tag: Option<String>,
}

impl Person {
    /// The person as an item, which is what the server has them as.
    pub fn item(&self) -> Item {
        let picture = self.primary_image_tag.clone();
        Item {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: "Person".into(),
            image_tags: picture
                .map(|tag| ("Primary".into(), tag))
                .into_iter()
                .collect(),
            ..Item::default()
        }
    }
}

/// Which items to ask the server for.
#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    parameters: Vec<(&'static str, String)>,
}

impl Query {
    /// Items of these types, separated by commas, wherever they are.
    pub fn of_types(types: &str) -> Self {
        Self::default()
            .with("IncludeItemTypes", types)
            .with("Recursive", "true")
    }

    /// Sets one of the parameters of `/Items`.
    pub fn with(mut self, parameter: &'static str, value: impl Into<String>) -> Self {
        self.parameters.retain(|(name, _)| *name != parameter);
        self.parameters.push((parameter, value.into()));
        self
    }

    /// The types it is limited to.
    pub fn types(&self) -> Option<&str> {
        let types = |(name, _): &&(&str, String)| *name == "IncludeItemTypes";
        let types = self.parameters.iter().find(types);
        types.map(|(_, types)| types.as_str())
    }

    /// Tells it from every other query.
    pub fn key(&self) -> String {
        let parts = self.parameters.iter();
        let parts: Vec<String> = parts
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        parts.join("&")
    }
}

/// By name, as listings are unless they say otherwise.
impl Default for Query {
    fn default() -> Self {
        Self {
            parameters: vec![
                ("SortBy", "SortName".into()),
                ("SortOrder", "Ascending".into()),
            ],
        }
    }
}

/// What a stretch of a video is, for those one may want to skip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SegmentKind {
    Intro,
    /// The credits at the end.
    Outro,
    Recap,
    Preview,
    Commercial,
}

impl SegmentKind {
    pub const ALL: [Self; 5] = [
        Self::Intro,
        Self::Outro,
        Self::Recap,
        Self::Preview,
        Self::Commercial,
    ];

    /// What the server calls it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Intro => "Intro",
            Self::Outro => "Outro",
            Self::Recap => "Recap",
            Self::Preview => "Preview",
            Self::Commercial => "Commercial",
        }
    }
}

/// A stretch of a video, in seconds from its start.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub kind: SegmentKind,
    pub start: f64,
    pub end: f64,
}

/// The stretches the server tells of, in the order they come in. Kinds
/// that are not known here, and ones that end before they begin, are left
/// out.
fn segments_from(answer: &Value) -> Vec<Segment> {
    let listed = answer["Items"].as_array().cloned().unwrap_or_default();
    let segment = |listed: &Value| {
        let kind = listed["Type"].as_str()?;
        let kind = SegmentKind::ALL.into_iter().find(|k| k.name() == kind)?;
        let seconds = |ticks: &Value| Some(ticks.as_i64()? as f64 / TICKS_PER_SECOND);
        let (start, end) = (
            seconds(&listed["StartTicks"])?,
            seconds(&listed["EndTicks"])?,
        );
        (end > start).then_some(Segment { kind, start, end })
    };
    let mut segments: Vec<Segment> = listed.iter().filter_map(segment).collect();
    segments.sort_by(|a, b| a.start.total_cmp(&b.start));
    segments
}

/// The small pictures of a video, one every few seconds, that show what is
/// where in it. They come in sheets of several.
#[derive(Clone, Debug, PartialEq)]
pub struct Trickplay {
    item_id: String,
    source_id: String,
    /// The size of one picture.
    pub width: u32,
    pub height: u32,
    /// How many are on a sheet, across and down.
    pub columns: u32,
    pub rows: u32,
    count: u32,
    /// The seconds from one to the next.
    interval: f64,
}

impl Trickplay {
    /// The set closest to 320 wide among those of the item's own version.
    fn from(item: &Value, item_id: &str) -> Option<Self> {
        let sets = item["Trickplay"].as_object()?;
        let (source_id, sizes) = sets.get_key_value(item_id).or(sets.iter().next())?;
        let number = |set: &Value, name: &str| set[name].as_u64().map(|n| n as u32);
        let sets = sizes.as_object()?.values().filter_map(|set| {
            Some(Self {
                item_id: item_id.to_string(),
                source_id: source_id.clone(),
                width: number(set, "Width")?,
                height: number(set, "Height")?,
                columns: number(set, "TileWidth")?.max(1),
                rows: number(set, "TileHeight")?.max(1),
                count: number(set, "ThumbnailCount")?,
                interval: f64::from(number(set, "Interval")?) / 1000.0,
            })
        });
        let usable = sets.filter(|set| set.interval > 0.0 && set.width > 0 && set.height > 0);
        usable.min_by_key(|set| set.width.abs_diff(320))
    }

    /// Where the picture for a moment of the video is: the number of its
    /// sheet, and its column and row on that.
    pub fn place(&self, seconds: f64) -> (u32, u32, u32) {
        let last = self.count.saturating_sub(1);
        let picture = ((seconds.max(0.0) / self.interval) as u32).min(last);
        let on_sheet = self.columns * self.rows;
        let within = picture % on_sheet;
        (
            picture / on_sheet,
            within % self.columns,
            within / self.columns,
        )
    }
}

/// What items can have in common that there are lists of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shared {
    Genre,
    Studio,
    Tag,
}

impl Shared {
    /// The parameter of `/Items` that asks for those that share one.
    pub fn parameter(self) -> &'static str {
        match self {
            Self::Genre => "GenreIds",
            Self::Studio => "StudioIds",
            Self::Tag => "Tags",
        }
    }
}

/// What the items of some types can be filtered by.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct FilterChoices {
    pub genres: Vec<String>,
    pub years: Vec<i32>,
}

impl FilterChoices {
    /// What occurs among `items`.
    pub fn of(items: &[Item]) -> Self {
        let genres: BTreeSet<&String> = items.iter().flat_map(|item| &item.genres).collect();
        let years: BTreeSet<i32> = items.iter().filter_map(|i| i.production_year).collect();
        Self {
            genres: genres.into_iter().cloned().collect(),
            years: years.into_iter().collect(),
        }
    }
}

/// An item with its details, as the server sends one asked for by its id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FullItem {
    #[serde(flatten)]
    pub item: Item,
    #[serde(flatten)]
    pub details: Details,
}

/// One version of an item: a file, and what is in it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct MediaSource {
    /// The item's own id for one of the versions, others for the rest.
    pub id: String,
    pub name: Option<String>,
    pub path: Option<String>,
    pub container: Option<String>,
    /// In bytes.
    pub size: Option<i64>,
    /// In bits per second, as those of the streams are.
    pub bitrate: Option<i64>,
    pub media_streams: Vec<MediaStream>,
    /// Where the server sends it from in another form, when asked how to
    /// play it and the file as it is will not do.
    pub transcoding_url: Option<String>,
    /// The tracks the account's settings pick, by their `index`. No
    /// subtitles are picked where there is none.
    pub default_audio_stream_index: Option<i32>,
    pub default_subtitle_stream_index: Option<i32>,
}

/// One track inside a media file: video, audio or subtitle.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct MediaStream {
    pub index: i32,
    /// "Video", "Audio", "Subtitle", ...
    #[serde(rename = "Type")]
    pub kind: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub codec: Option<String>,
    pub profile: Option<String>,
    pub bit_rate: Option<i64>,
    pub bit_depth: Option<i32>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub aspect_ratio: Option<String>,
    pub average_frame_rate: Option<f64>,
    /// "SDR", "HDR10", "DOVI", ...
    pub video_range_type: Option<String>,
    pub channels: Option<u32>,
    pub sample_rate: Option<i32>,
    pub is_default: bool,
    pub is_forced: bool,
    /// Stored as its own file on the server, not inside the media file.
    pub is_external: bool,
    /// Text-based, so it can be delivered as SRT or ASS. Picture-based
    /// subtitles (PGS, VobSub) cannot.
    pub is_text_subtitle_stream: bool,
    /// Where a subtitle file of its own is sent from.
    pub delivery_url: Option<String>,
    /// How the server would name it in a list.
    pub display_title: Option<String>,
}

/// A language the user can prefer for audio.
pub struct Language {
    /// The code the setting is stored under.
    pub code: &'static str,
    pub name: &'static str,
    /// Every code media files use for it: ISO 639-2 in both of its
    /// variants ("ger" and "deu") and the two-letter form.
    pub aliases: &'static [&'static str],
}

pub const LANGUAGES: [Language; 20] = [
    Language {
        code: "eng",
        name: "English",
        aliases: &["eng", "en"],
    },
    Language {
        code: "ger",
        name: "German",
        aliases: &["ger", "deu", "de"],
    },
    Language {
        code: "fre",
        name: "French",
        aliases: &["fre", "fra", "fr"],
    },
    Language {
        code: "spa",
        name: "Spanish",
        aliases: &["spa", "es"],
    },
    Language {
        code: "ita",
        name: "Italian",
        aliases: &["ita", "it"],
    },
    Language {
        code: "por",
        name: "Portuguese",
        aliases: &["por", "pt"],
    },
    Language {
        code: "dut",
        name: "Dutch",
        aliases: &["dut", "nld", "nl"],
    },
    Language {
        code: "swe",
        name: "Swedish",
        aliases: &["swe", "sv"],
    },
    Language {
        code: "dan",
        name: "Danish",
        aliases: &["dan", "da"],
    },
    Language {
        code: "nor",
        name: "Norwegian",
        aliases: &["nor", "nob", "nno", "no"],
    },
    Language {
        code: "fin",
        name: "Finnish",
        aliases: &["fin", "fi"],
    },
    Language {
        code: "pol",
        name: "Polish",
        aliases: &["pol", "pl"],
    },
    Language {
        code: "cze",
        name: "Czech",
        aliases: &["cze", "ces", "cs"],
    },
    Language {
        code: "rus",
        name: "Russian",
        aliases: &["rus", "ru"],
    },
    Language {
        code: "tur",
        name: "Turkish",
        aliases: &["tur", "tr"],
    },
    Language {
        code: "jpn",
        name: "Japanese",
        aliases: &["jpn", "ja"],
    },
    Language {
        code: "kor",
        name: "Korean",
        aliases: &["kor", "ko"],
    },
    Language {
        code: "chi",
        name: "Chinese",
        aliases: &["chi", "zho", "zh"],
    },
    Language {
        code: "hin",
        name: "Hindi",
        aliases: &["hin", "hi"],
    },
    Language {
        code: "ara",
        name: "Arabic",
        aliases: &["ara", "ar"],
    },
];

/// Looks a language up by the code it is stored under.
pub fn language(code: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|language| language.code == code)
}

/// Looks a language up by any of its codes.
pub fn language_of(code: &str) -> Option<&'static Language> {
    let mut languages = LANGUAGES.iter();
    languages.find(|language| language.aliases.contains(&code))
}

/// The audio track to use for `language`: the first one in that language,
/// preferring a regular track over a commentary. `None` if the file has
/// no track in that language.
pub fn pick_audio_stream(streams: &[MediaStream], language: &Language) -> Option<i32> {
    let mut matching = streams.iter().filter(|stream| {
        stream.kind == "Audio"
            && stream.language.as_deref().is_some_and(|code| {
                // "de-AT" is German too: compare the language part only.
                language
                    .aliases
                    .contains(&crate::languages::base(code).as_str())
            })
    });
    let commentary = |stream: &&MediaStream| {
        stream
            .title
            .as_deref()
            .is_some_and(|title| title.to_lowercase().contains("comment"))
    };
    let first = matching.clone().next();
    matching
        .find(|stream| !commentary(stream))
        .or(first)
        .map(|stream| stream.index)
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct StreamsResponse {
    media_streams: Vec<MediaStream>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct SourcesResponse {
    media_sources: Vec<MediaSource>,
}

/// What the server says when asked how an item can be played.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct PlaybackResponse {
    media_sources: Vec<MediaSource>,
    play_session_id: Option<String>,
}

/// What the server knows one playback by, from its start to its end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaySession {
    pub id: String,
    /// The version of the item that plays.
    pub source_id: String,
    /// The tracks that play, by their `index`, for the server to remember;
    /// -1 for no subtitles.
    pub audio: Option<i32>,
    pub subtitle: Option<i32>,
    /// The server sends it in another form than the file has.
    pub transcoding: bool,
}

/// How an item is to be played, where that is not left to the server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wanted {
    /// Which of its versions, by the id of the media source.
    pub source: Option<String>,
    /// Which tracks, by their `index`; -1 for no subtitles.
    pub audio: Option<i32>,
    pub subtitle: Option<i32>,
    /// The most bits per second the stream may take.
    pub max_bitrate: Option<u32>,
    /// Not the file as it is, which did not play.
    pub transcode: bool,
}

/// The server's answer to how an item can be played.
#[derive(Clone, Debug)]
pub struct Playback {
    pub session: PlaySession,
    /// The version that plays.
    pub source: MediaSource,
    /// Every version there is, by id and name.
    pub versions: Vec<(String, String)>,
    /// Where to stream it from, if not the file as it is.
    pub stream: Option<String>,
}

impl PlaybackResponse {
    fn playback(self, item_id: &str, wanted: &Wanted, base: &str) -> Option<Playback> {
        let sources = &self.media_sources;
        let chosen = wanted.source.as_deref();
        let chosen = chosen.and_then(|id| sources.iter().find(|s| s.id == id));
        // Otherwise the stream is that of the item's own file, wherever it
        // is listed.
        let own = sources.iter().find(|s| s.id == item_id);
        let source = chosen.or(own).or(sources.first())?.clone();
        let versions = sources.iter().enumerate().map(|(index, source)| {
            let name = source.name.clone().filter(|name| !name.is_empty());
            let name = name.unwrap_or_else(|| tr_with("Version {0}", &[&(index + 1)]));
            (source.id.clone(), name)
        });
        let stream = source.transcoding_url.as_ref();
        Some(Playback {
            session: PlaySession {
                source_id: source.id.clone(),
                id: self.play_session_id?,
                ..PlaySession::default()
            },
            versions: versions.collect(),
            stream: stream.map(|path| absolute(base, path)),
            source,
        })
    }
}

/// An address the server gave, which may leave out the server itself.
pub fn absolute(base: &str, address: &str) -> String {
    if address.starts_with("http://") || address.starts_with("https://") {
        address.to_string()
    } else {
        format!("{base}{address}")
    }
}

/// Whether the server at this address is on the network at hand, where
/// there is room for every stream, rather than out on the internet.
pub fn is_near(base: &str) -> bool {
    let host = base.split("://").nth(1).unwrap_or(base);
    let host = host.split(['/', '?']).next().unwrap_or(host);
    // An IPv6 address stands in brackets before its port.
    let host = match host.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or(bracketed),
        None => host.rsplit_once(':').map_or(host, |(host, _)| host),
    };
    if let Ok(address) = host.parse::<std::net::IpAddr>() {
        return match address {
            std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
            std::net::IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
        };
    }
    // A bare name is one the network at hand gave out.
    host == "localhost" || !host.contains('.') || host.ends_with(".local") || host.ends_with(".lan")
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct ItemsResponse {
    items: Vec<Item>,
    total_record_count: usize,
}

/// Limits for downloaded video. With neither set, the original file is
/// downloaded untouched; with either set, the server transcodes.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Quality {
    /// Maximum picture height in pixels, e.g. 720.
    pub max_height: Option<u32>,
    /// Maximum video bitrate in bits per second.
    pub max_bitrate: Option<u32>,
}

impl Quality {
    pub fn is_original(&self) -> bool {
        self.max_height.is_none() && self.max_bitrate.is_none()
    }

    /// The video bitrate to ask for: the chosen one, or a sensible default
    /// for the chosen height when only a resolution was picked.
    pub fn video_bitrate(&self) -> u32 {
        self.max_bitrate.unwrap_or(match self.max_height {
            Some(height) if height <= 360 => 1_000_000,
            Some(height) if height <= 480 => 1_500_000,
            Some(height) if height <= 576 => 2_500_000,
            Some(height) if height <= 720 => 4_000_000,
            Some(height) if height <= 1080 => 8_000_000,
            Some(height) if height <= 1440 => 16_000_000,
            _ => 40_000_000,
        })
    }

    pub fn audio_bitrate(&self) -> u32 {
        // More audio bits where the video budget is generous, since such
        // sources often carry surround sound.
        match self.video_bitrate() {
            15_000_000.. => 384_000,
            4_000_000.. => 192_000,
            _ => 128_000,
        }
    }
}

#[derive(Clone)]
pub struct Client {
    pub base: String,
    pub token: String,
    pub user_id: String,
    device_id: String,
    agent: ureq::Agent,
}

const FIELDS: &str =
    "Overview,PrimaryImageAspectRatio,ChildCount,Genres,DateCreated,DateLastMediaAdded";
/// What `Details` needs on top.
const DETAIL_FIELDS: &str =
    "Taglines,Studios,Tags,People,ProductionLocations,ExternalUrls,Chapters,RemoteTrailers";

/// Set when a request could not reach the server at all, cleared by the
/// next one that does. While set, requests fail at once instead of each
/// waiting for a connection timeout, so saved data shows up immediately.
static OFFLINE: AtomicBool = AtomicBool::new(false);

/// Whether the last attempt to reach the server failed.
pub fn is_offline() -> bool {
    OFFLINE.load(Ordering::Relaxed)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(30))
        .build()
}

pub fn normalize_server(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

/// The server rejected the access token: it expired, was revoked, or the
/// user was removed. The UI reacts by returning to the sign-in screen.
#[derive(Debug)]
pub struct Unauthorized;

impl std::fmt::Display for Unauthorized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(tr("The server no longer accepts this session."))
    }
}

impl std::error::Error for Unauthorized {}

/// The request never got an answer: no network, wrong address, or the
/// server is down. The library layer falls back to saved data on this.
#[derive(Debug)]
pub struct Unreachable(String);

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&tr_with("Cannot reach the server ({0}).", &[&self.0]))
    }
}

impl std::error::Error for Unreachable {}

/// Records what a response says about the connection, then passes it on.
fn track<T>(result: Result<T, ureq::Error>) -> Result<T, ureq::Error> {
    match &result {
        // Any answer, even an error status, means the server is there.
        Ok(_) | Err(ureq::Error::Status(..)) => OFFLINE.store(false, Ordering::Relaxed),
        Err(ureq::Error::Transport(transport)) => {
            use ureq::ErrorKind::{ConnectionFailed, Dns, Io};
            if matches!(transport.kind(), Dns | ConnectionFailed | Io) {
                OFFLINE.store(true, Ordering::Relaxed);
            }
        }
    }
    result
}

fn offline_error() -> anyhow::Error {
    anyhow::Error::new(Unreachable(tr("no connection").to_string()))
}

pub fn describe(err: ureq::Error) -> anyhow::Error {
    match err {
        ureq::Error::Status(401, _) => anyhow::Error::new(Unauthorized),
        ureq::Error::Status(code, resp) => {
            anyhow!(tr_with(
                "Server answered {0} {1}",
                &[&code, &resp.status_text()]
            ))
        }
        ureq::Error::Transport(t) => anyhow::Error::new(Unreachable(
            t.message().unwrap_or(tr("connection failed")).to_string(),
        )),
    }
}

impl Client {
    pub fn new(base: &str, token: &str, user_id: &str, device_id: &str) -> Self {
        Self {
            base: base.to_string(),
            token: token.to_string(),
            user_id: user_id.to_string(),
            device_id: device_id.to_string(),
            agent: agent(),
        }
    }

    pub fn login(server: &str, username: &str, password: &str, device_id: &str) -> Result<Self> {
        let mut client = Self::new(&normalize_server(server), "", "", device_id);
        let response: Value = client
            .agent
            .post(&format!("{}/Users/AuthenticateByName", client.base))
            .set("Authorization", &client.auth_header())
            .send_json(json!({ "Username": username, "Pw": password }))
            .map_err(|error| match error {
                ureq::Error::Status(401, _) => anyhow!(tr("Wrong user name or password.")),
                ureq::Error::Status(404, _) => {
                    anyhow!(tr("No Jellyfin server answered at that address."))
                }
                other => describe(other),
            })?
            .into_json()?;
        client.token = response["AccessToken"]
            .as_str()
            .ok_or_else(|| anyhow!(tr("Server sent no access token")))?
            .to_string();
        OFFLINE.store(false, Ordering::Relaxed);
        client.user_id = response["User"]["Id"]
            .as_str()
            .ok_or_else(|| anyhow!(tr("Server sent no user id")))?
            .to_string();
        Ok(client)
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// Tells the server what this app can do. It cannot be controlled from
    /// other devices yet, so none is offered that.
    pub fn announce(&self) -> Result<()> {
        let capabilities = json!({
            "PlayableMediaTypes": ["Audio", "Video"],
            "SupportedCommands": [],
            "SupportsMediaControl": false,
            "SupportsPersistentIdentifier": true,
            "DeviceProfile": profile::device_profile(),
        });
        self.post("/Sessions/Capabilities/Full", capabilities)
    }

    pub fn auth_header(&self) -> String {
        let device = std::env::consts::OS;
        let mut header = format!(
            "MediaBrowser Client=\"Ferrofin\", Device=\"{device}\", DeviceId=\"{}\", Version=\"{}\"",
            self.device_id,
            env!("CARGO_PKG_VERSION")
        );
        if !self.token.is_empty() {
            header.push_str(&format!(", Token=\"{}\"", self.token));
        }
        header
    }

    pub fn request(&self, method: &str, path: &str) -> ureq::Request {
        self.agent
            .request(method, &format!("{}{}", self.base, path))
            .set("Authorization", &self.auth_header())
    }

    fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        let mut request = self.request("GET", path);
        for (key, value) in query {
            request = request.query(key, value);
        }
        if is_offline() {
            return Err(offline_error());
        }
        Ok(track(request.call()).map_err(describe)?.into_json()?)
    }

    fn items(&self, path: &str, query: &[(&str, &str)]) -> Result<(Vec<Item>, usize)> {
        let mut query = query.to_vec();
        query.push(("userId", &self.user_id));
        query.push(("Fields", FIELDS));
        query.push(("EnableImageTypes", "Primary,Backdrop"));
        let response: ItemsResponse = self.get(path, &query)?;
        Ok((response.items, response.total_record_count))
    }

    pub fn post(&self, path: &str, body: Value) -> Result<()> {
        if is_offline() {
            return Err(offline_error());
        }
        track(self.request("POST", path).send_json(body)).map_err(describe)?;
        Ok(())
    }

    /// The settings of the account that all of Jellyfin's apps go by.
    pub fn user_configuration(&self) -> Result<Value> {
        let mut user: Value = self.get("/Users/Me", &[])?;
        Ok(user["Configuration"].take())
    }

    /// Replaces those settings, all of them.
    pub fn save_user_configuration(&self, configuration: Value) -> Result<()> {
        let path = format!("/Users/Configuration?userId={}", self.user_id);
        self.post(&path, configuration)
    }

    /// What the server keeps of this account for this app alone.
    pub fn display_preferences(&self) -> Result<Value> {
        self.get(&self.preferences_path(), &[])
    }

    pub fn save_display_preferences(&self, preferences: Value) -> Result<()> {
        self.post(&self.preferences_path(), preferences)
    }

    fn preferences_path(&self) -> String {
        // The first part is what Jellyfin's own apps call theirs.
        let user = &self.user_id;
        format!("/DisplayPreferences/usersettings?userId={user}&client=ferrofin")
    }

    /// Sets the item's watched flag on the server.
    pub fn set_played(&self, item_id: &str, played: bool) -> Result<()> {
        if is_offline() {
            return Err(offline_error());
        }
        let method = if played { "POST" } else { "DELETE" };
        let attempt = |path: String| {
            track(
                self.request(method, &path)
                    .query("userId", &self.user_id)
                    .call(),
            )
        };
        let result = match attempt(format!("/UserPlayedItems/{item_id}")) {
            // Servers before 10.9 only know the older path.
            Err(ureq::Error::Status(404, _)) => {
                attempt(format!("/Users/{}/PlayedItems/{item_id}", self.user_id))
            }
            other => other,
        };
        result.map_err(describe)?;
        Ok(())
    }

    /// Asks the server for its public info, ignoring the offline flag, to
    /// find out whether it can be reached again.
    pub fn probe(&self) -> bool {
        let request = self.agent.get(&format!("{}/System/Info/Public", self.base));
        // Any HTTP answer counts, even an error status from a proxy in
        // front of the server: only a failed connection means unreachable.
        !matches!(track(request.call()), Err(ureq::Error::Transport(_)))
    }

    /// Asks the server to invalidate this session's token.
    pub fn logout(&self) {
        let _ = self.request("POST", "/Sessions/Logout").call();
    }

    /// One page of what a query finds, and how many there are in all.
    pub fn list(&self, query: &Query, start: usize, limit: usize) -> Result<(Vec<Item>, usize)> {
        let (start, limit) = (start.to_string(), limit.to_string());
        let mut parameters = vec![("StartIndex", start.as_str()), ("Limit", limit.as_str())];
        parameters.extend(
            query
                .parameters
                .iter()
                .map(|(name, value)| (*name, value.as_str())),
        );
        self.items("/Items", &parameters)
    }

    /// The genres and years there are among items of the types that `query`
    /// is limited to.
    pub fn filter_choices(&self, query: &Query) -> Result<FilterChoices> {
        let mut parameters = vec![("userId", self.user_id.as_str())];
        parameters.extend(query.types().map(|types| ("includeItemTypes", types)));
        self.get("/Items/Filters", &parameters)
    }

    /// The small pictures that show what is where in a video, if the server
    /// has made any. Servers before 10.9 make none.
    pub fn trickplay(&self, item_id: &str) -> Result<Option<Trickplay>> {
        let item: Value = self.single(item_id, "Trickplay")?;
        Ok(Trickplay::from(&item, item_id))
    }

    /// Where one sheet of those pictures is fetched from.
    pub fn trickplay_url(&self, pictures: &Trickplay, sheet: u32) -> String {
        let Trickplay {
            item_id,
            source_id,
            width,
            ..
        } = pictures;
        format!(
            "{}/Videos/{item_id}/Trickplay/{width}/{sheet}.jpg?mediaSourceId={source_id}",
            self.base
        )
    }

    /// The intro, the credits and the like of a video, where the server
    /// knows them. Servers before 10.10 know none.
    pub fn segments(&self, item_id: &str) -> Result<Vec<Segment>> {
        let answer: Value = self.get(&format!("/MediaSegments/{item_id}"), &[])?;
        Ok(segments_from(&answer))
    }

    /// Every genre, studio or tag that items of these types have, by name.
    /// A tag is its own id.
    pub fn shared(&self, kind: Shared, types: &str) -> Result<Vec<Named>> {
        let path = match kind {
            Shared::Genre => "/Genres",
            Shared::Studio => "/Studios",
            Shared::Tag => {
                let query = [
                    ("userId", self.user_id.as_str()),
                    ("includeItemTypes", types),
                ];
                let filters: Value = self.get("/Items/Filters", &query)?;
                let tags = filters["Tags"].as_array().cloned().unwrap_or_default();
                let mut tags: Vec<String> = tags
                    .iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect();
                tags.sort_by_key(|tag| tag.to_lowercase());
                let named = |tag: String| Named {
                    id: tag.clone(),
                    name: tag,
                };
                return Ok(tags.into_iter().map(named).collect());
            }
        };
        let query = [("IncludeItemTypes", types), ("SortBy", "SortName")];
        let (found, _) = self.items(path, &query)?;
        let named = |item: Item| Named {
            id: item.id,
            name: item.name,
        };
        Ok(found.into_iter().map(named).collect())
    }

    /// Items like this one, as far as the server can tell.
    pub fn similar(&self, item_id: &str) -> Result<Vec<Item>> {
        let limit = [("limit", "16")];
        Ok(self.items(&format!("/Items/{item_id}/Similar"), &limit)?.0)
    }

    /// The trailers of an item that the server has as files.
    pub fn trailers(&self, item_id: &str) -> Result<Vec<Item>> {
        let user = [("userId", self.user_id.as_str())];
        self.get(&format!("/Items/{item_id}/LocalTrailers"), &user)
    }

    /// What else comes with an item: scenes left out, interviews, ...
    pub fn extras(&self, item_id: &str) -> Result<Vec<Item>> {
        let user = [("userId", self.user_id.as_str())];
        self.get(&format!("/Items/{item_id}/SpecialFeatures"), &user)
    }

    /// The collections that an item is in. Servers before 12 cannot say.
    pub fn collections_with(&self, item_id: &str) -> Result<Vec<Item>> {
        Ok(self.items(&format!("/Items/{item_id}/Collections"), &[])?.0)
    }

    /// The user's libraries (Movies, Shows, Music, ...).
    pub fn views(&self) -> Result<Vec<Item>> {
        Ok(self.items("/UserViews", &[])?.0)
    }

    /// One page of a library, filtered to the type that library is about.
    pub fn library_page(
        &self,
        view: &Item,
        start: usize,
        limit: usize,
    ) -> Result<(Vec<Item>, usize)> {
        let types = match view.collection_type.as_deref() {
            Some("movies") => Some("Movie"),
            Some("tvshows") => Some("Series"),
            Some("music") => Some("MusicAlbum"),
            _ => None,
        };
        let query = types.map_or_else(Query::default, Query::of_types);
        self.list(&query.with("ParentId", &view.id), start, limit)
    }

    /// Everything of the given types anywhere below `parent_id`, paged.
    /// Used by the offline sync to fetch all episodes or tracks at once.
    pub fn descendants(
        &self,
        parent_id: &str,
        types: &str,
        start: usize,
        limit: usize,
    ) -> Result<(Vec<Item>, usize)> {
        let query = Query::of_types(types).with("ParentId", parent_id);
        self.list(&query, start, limit)
    }

    pub fn artist_albums(&self, artist_id: &str) -> Result<Vec<Item>> {
        Ok(self
            .items(
                "/Items",
                &[
                    ("AlbumArtistIds", artist_id),
                    ("IncludeItemTypes", "MusicAlbum"),
                    ("Recursive", "true"),
                    ("SortBy", "ProductionYear,SortName"),
                ],
            )?
            .0)
    }

    /// The albums an artist plays on that are someone else's.
    pub fn artist_appears_on(&self, artist_id: &str) -> Result<Vec<Item>> {
        let query = [
            ("ContributingArtistIds", artist_id),
            ("IncludeItemTypes", "MusicAlbum"),
            ("Recursive", "true"),
            ("SortBy", "ProductionYear,SortName"),
        ];
        Ok(self.items("/Items", &query)?.0)
    }

    /// An artist's songs, those played most first.
    pub fn artist_songs(&self, artist_id: &str, limit: usize) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let query = [
            ("ArtistIds", artist_id),
            ("IncludeItemTypes", "Audio"),
            ("Recursive", "true"),
            ("SortBy", "PlayCount,SortName"),
            ("SortOrder", "Descending"),
            ("Limit", limit.as_str()),
        ];
        Ok(self.items("/Items", &query)?.0)
    }

    /// One page of the artists of a music library, and how many there are:
    /// those that have albums of their own, or everyone who plays on one.
    pub fn artists(
        &self,
        view_id: &str,
        with_albums: bool,
        start: usize,
        limit: usize,
    ) -> Result<(Vec<Item>, usize)> {
        let path = if with_albums {
            "/Artists/AlbumArtists"
        } else {
            "/Artists"
        };
        let (start, limit) = (start.to_string(), limit.to_string());
        let query = [
            ("ParentId", view_id),
            ("StartIndex", start.as_str()),
            ("Limit", limit.as_str()),
            ("SortBy", "SortName"),
        ];
        self.items(path, &query)
    }

    /// What the server says about one item. That is everything it knows,
    /// whatever `fields` are asked for; old servers go by them.
    fn single<T: DeserializeOwned>(&self, item_id: &str, fields: &str) -> Result<T> {
        let fields = ("Fields", fields);
        let legacy = self.get(
            &format!("/Users/{}/Items/{item_id}", self.user_id),
            &[fields],
        );
        match legacy {
            Err(error) if !error.is::<Unreachable>() && !error.is::<Unauthorized>() => {
                // Newer servers serve single items from this path instead.
                self.get(
                    &format!("/Items/{item_id}"),
                    &[("userId", &self.user_id), fields],
                )
            }
            answer => answer,
        }
    }

    /// One item by its id, with everything its page shows.
    pub fn full_item(&self, item_id: &str) -> Result<FullItem> {
        let full: FullItem = self.single(item_id, &format!("{FIELDS},{DETAIL_FIELDS}"))?;
        // Anything else is not the item: better to keep what is known.
        if full.item.id != item_id || full.item.name.is_empty() {
            bail!(tr("The server did not return the item asked for"));
        }
        Ok(full)
    }

    pub fn seasons(&self, series_id: &str) -> Result<Vec<Item>> {
        Ok(self.items(&format!("/Shows/{series_id}/Seasons"), &[])?.0)
    }

    /// The episodes there are files for.
    pub fn episodes(&self, series_id: &str, season_id: Option<&str>) -> Result<Vec<Item>> {
        self.episodes_where(series_id, season_id, false)
    }

    /// The episodes of a season that are missing or have yet to come out.
    /// The server only tells of them if the account's settings ask for it.
    pub fn missing_episodes(&self, series_id: &str, season_id: &str) -> Result<Vec<Item>> {
        self.episodes_where(series_id, Some(season_id), true)
    }

    fn episodes_where(
        &self,
        series_id: &str,
        season_id: Option<&str>,
        missing: bool,
    ) -> Result<Vec<Item>> {
        let mut query = vec![("isMissing", if missing { "true" } else { "false" })];
        if let Some(season_id) = season_id {
            query.push(("seasonId", season_id));
        }
        let path = format!("/Shows/{series_id}/Episodes");
        let (mut episodes, _) = self.items(&path, &query)?;
        // Should a server not know the question, its answer is all of them.
        episodes.retain(|episode| episode.is_missing() == missing);
        Ok(episodes)
    }

    pub fn album_tracks(&self, album_id: &str) -> Result<Vec<Item>> {
        Ok(self
            .items(
                "/Items",
                &[
                    ("ParentId", album_id),
                    ("IncludeItemTypes", "Audio"),
                    ("Recursive", "true"),
                    ("SortBy", "ParentIndexNumber,IndexNumber,SortName"),
                ],
            )?
            .0)
    }

    pub fn resume(&self) -> Result<Vec<Item>> {
        Ok(self
            .items(
                &format!("/Users/{}/Items/Resume", self.user_id),
                &[("Limit", "24"), ("MediaTypes", "Video")],
            )?
            .0)
    }

    pub fn next_up(&self) -> Result<Vec<Item>> {
        Ok(self.items("/Shows/NextUp", &[("Limit", "24")])?.0)
    }

    pub fn latest(&self, view_id: &str) -> Result<Vec<Item>> {
        self.get(
            &format!("/Users/{}/Items/Latest", self.user_id),
            &[
                ("ParentId", view_id),
                ("Limit", "24"),
                ("Fields", FIELDS),
                ("EnableImageTypes", "Primary,Backdrop"),
            ],
        )
    }

    pub fn search(&self, term: &str) -> Result<Vec<Item>> {
        Ok(self
            .items(
                "/Items",
                &[
                    ("searchTerm", term),
                    ("Recursive", "true"),
                    ("Limit", "100"),
                    (
                        "IncludeItemTypes",
                        "Movie,Series,Episode,MusicAlbum,Audio,MusicArtist",
                    ),
                ],
            )?
            .0)
    }

    /// URL of the poster or cover that best represents `item`, about `width` pixels wide.
    pub fn image_url(&self, item: &Item, width: u32) -> Option<String> {
        let (id, tag) = if let Some(tag) = item.image_tags.get("Primary") {
            (item.id.as_str(), tag.as_str())
        } else if let (Some(id), Some(tag)) = (&item.album_id, &item.album_primary_image_tag) {
            (id.as_str(), tag.as_str())
        } else if let (Some(id), Some(tag)) = (&item.series_id, &item.series_primary_image_tag) {
            (id.as_str(), tag.as_str())
        } else {
            return None;
        };
        Some(format!(
            "{}/Items/{id}/Images/Primary?fillWidth={width}&quality=90&tag={tag}",
            self.base
        ))
    }

    /// URL of the wide picture for behind an item's page, its own or that
    /// of the show it belongs to.
    pub fn backdrop_url(&self, item: &Item) -> Option<String> {
        let (id, tag) = match item.backdrop_image_tags.first() {
            Some(tag) => (&item.id, tag),
            None => (
                item.parent_backdrop_item_id.as_ref()?,
                item.parent_backdrop_image_tags.first()?,
            ),
        };
        Some(format!(
            "{}/Items/{id}/Images/Backdrop/0?maxWidth=1280&quality=80&tag={tag}",
            self.base
        ))
    }

    /// URL of the item's name as its makers draw it.
    pub fn logo_url(&self, item: &Item) -> Option<String> {
        let tag = item.image_tags.get("Logo")?;
        Some(format!(
            "{}/Items/{}/Images/Logo?maxWidth=640&quality=90&tag={tag}",
            self.base, item.id
        ))
    }

    /// URL of the picture of an item's chapter number `index`.
    pub fn chapter_url(&self, item_id: &str, index: usize, tag: &str) -> String {
        format!(
            "{}/Items/{item_id}/Images/Chapter/{index}?maxWidth=480&quality=80&tag={tag}",
            self.base
        )
    }

    /// The versions of an item, each with what is in its file.
    pub fn media_sources(&self, item_id: &str) -> Result<Vec<MediaSource>> {
        let response: SourcesResponse = self.single(item_id, "MediaSources")?;
        Ok(response.media_sources)
    }

    /// The tracks inside an item's media file.
    pub fn media_streams(&self, item_id: &str) -> Result<Vec<MediaStream>> {
        let response: StreamsResponse = self.single(item_id, "MediaStreams")?;
        Ok(response.media_streams)
    }

    /// A request for one subtitle track of a video, converted by the
    /// server to `format` ("srt" or "ass").
    pub fn subtitle_request(&self, item_id: &str, index: i32, format: &str) -> ureq::Request {
        self.request(
            "GET",
            &format!("/Videos/{item_id}/{item_id}/Subtitles/{index}/Stream.{format}"),
        )
    }

    /// A request for a server-side transcode of a video to H.264 and AAC in
    /// an MKV container, limited to `quality`. Parameter names follow the
    /// Jellyfin API's `/Videos/{itemId}/stream.{container}` endpoint.
    pub fn transcode_request(
        &self,
        item: &Item,
        quality: Quality,
        audio_stream: Option<i32>,
    ) -> ureq::Request {
        let mut request = self
            .request("GET", &format!("/Videos/{}/stream.mkv", item.id))
            .query("static", "false")
            .query("mediaSourceId", &item.id)
            .query("deviceId", &self.device_id)
            .query("videoCodec", "h264")
            .query("audioCodec", "aac")
            .query("videoBitRate", &quality.video_bitrate().to_string())
            .query("audioBitRate", &quality.audio_bitrate().to_string());
        if let Some(height) = quality.max_height {
            // Bound the width as well, for 16:9 at that height.
            let width = (height * 16 / 9 + 1) & !1;
            request = request
                .query("maxHeight", &height.to_string())
                .query("maxWidth", &width.to_string());
        }
        // The output has room for one audio track; without this the
        // server takes the file's first one.
        if let Some(index) = audio_stream {
            request = request.query("audioStreamIndex", &index.to_string());
        }
        request
    }

    /// Direct stream of the original file; mpv decodes every format itself,
    /// so the server never has to transcode.
    pub fn stream_url(&self, item: &Item) -> String {
        let kind = if item.is_audio() { "Audio" } else { "Videos" };
        format!("{}/{kind}/{}/stream?static=true", self.base, item.id)
    }

    /// Has the server end the work of sending a stream in another form.
    pub fn stop_encoding(&self, session_id: &str) {
        let request = self
            .request("DELETE", "/Videos/ActiveEncodings")
            .query("deviceId", &self.device_id)
            .query("playSessionId", session_id);
        let _ = request.call();
    }

    /// Tells the server that an item is about to be streamed and what this
    /// app can play, and gets the session to report on. `None` if the
    /// server knows of no file for it.
    pub fn playback_info(&self, item_id: &str, wanted: &Wanted) -> Result<Option<Playback>> {
        if is_offline() {
            return Err(offline_error());
        }
        let request = self
            .request("POST", &format!("/Items/{item_id}/PlaybackInfo"))
            .query("userId", &self.user_id);
        let mut body = json!({
            "UserId": self.user_id,
            "MaxStreamingBitrate": wanted.max_bitrate.unwrap_or(profile::MAX_BITRATE),
            "DeviceProfile": profile::device_profile(),
        });
        let chosen = [
            ("MediaSourceId", wanted.source.as_ref().map(|id| json!(id))),
            ("AudioStreamIndex", wanted.audio.map(|index| json!(index))),
            (
                "SubtitleStreamIndex",
                wanted.subtitle.map(|index| json!(index)),
            ),
        ];
        for (name, value) in chosen {
            if let Some(value) = value {
                body[name] = value;
            }
        }
        if wanted.transcode {
            body["EnableDirectPlay"] = json!(false);
            body["EnableDirectStream"] = json!(false);
        }
        let response = track(request.send_json(body)).map_err(describe)?;
        let response: PlaybackResponse = response.into_json()?;
        Ok(response.playback(item_id, wanted, &self.base))
    }

    fn report(
        &self,
        path: &str,
        item_id: &str,
        secs: f64,
        paused: bool,
        session: Option<&PlaySession>,
    ) -> Result<()> {
        self.post(path, playback_report(item_id, secs, paused, session))
    }

    pub fn report_start(&self, item_id: &str, secs: f64, session: Option<&PlaySession>) {
        let _ = self.report("/Sessions/Playing", item_id, secs, false, session);
    }

    pub fn report_progress(
        &self,
        item_id: &str,
        secs: f64,
        paused: bool,
        session: Option<&PlaySession>,
    ) -> Result<()> {
        let path = "/Sessions/Playing/Progress";
        self.report(path, item_id, secs, paused, session)
    }

    /// Tells the server where playback stopped, which is what sets the
    /// resume position there.
    pub fn report_stop(
        &self,
        item_id: &str,
        secs: f64,
        session: Option<&PlaySession>,
    ) -> Result<()> {
        self.report("/Sessions/Playing/Stopped", item_id, secs, false, session)
    }
}

fn playback_report(item_id: &str, secs: f64, paused: bool, session: Option<&PlaySession>) -> Value {
    let mut report = json!({
        "ItemId": item_id,
        "PositionTicks": (secs.max(0.0) * TICKS_PER_SECOND) as i64,
        "IsPaused": paused,
        "CanSeek": true,
        "PlayMethod": "DirectPlay",
    });
    if let Some(session) = session {
        report["PlaySessionId"] = json!(session.id);
        report["MediaSourceId"] = json!(session.source_id);
        if session.transcoding {
            report["PlayMethod"] = json!("Transcode");
        }
        // With these the server knows what to pick the next time.
        let tracks = [
            ("AudioStreamIndex", session.audio),
            ("SubtitleStreamIndex", session.subtitle),
        ];
        for (name, index) in tracks {
            if let Some(index) = index {
                report[name] = json!(index);
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_load_as_the_server_and_as_earlier_versions_wrote_them() {
        let show: Item = serde_json::from_value(json!({
            "Id": "s1",
            "Name": "Northern Line",
            "Type": "Series",
            "CriticRating": 84,
            "Status": "Ended",
            "DateLastMediaAdded": "2026-05-01T00:00:00Z",
            "ParentLogoItemId": "s1",
            "AlbumArtists": [{ "Name": "The Placeholders", "Id": "ar1" }],
            "UserData": { "IsFavorite": true, "PlayCount": 3, "UnplayedItemCount": 7 },
            "SomethingNew": { "Unknown": [1, 2] }
        }))
        .unwrap();
        assert_eq!(show.critic_rating, Some(84.0));
        assert_eq!(show.album_artists[0].id, "ar1");
        let data = show.user_data.clone().unwrap();
        assert!(data.is_favorite && !data.played);
        assert_eq!((data.play_count, data.unplayed_item_count), (3, Some(7)));

        // What is saved comes back the same.
        let saved = serde_json::to_string(&show).unwrap();
        assert_eq!(serde_json::from_str::<Item>(&saved).unwrap(), show);

        // Saved before those fields were known.
        let old = r#"{"Id":"m1","Name":"Amber Tide","Type":"Movie",
            "UserData":{"PlaybackPositionTicks":10,"Played":true,"PlayedPercentage":null}}"#;
        let old: Item = serde_json::from_str(old).unwrap();
        assert!(old.played() && !old.user_data.unwrap().is_favorite);
        assert!(old.album_artists.is_empty());
    }

    #[test]
    fn queries_keep_one_value_for_a_parameter() {
        let query = Query::of_types("Movie").with("SortBy", "PremiereDate");
        assert_eq!(query.key().matches("SortBy").count(), 1);
        assert!(query.key().contains("SortBy=PremiereDate"));
        assert_ne!(query.key(), Query::of_types("Movie").key());
    }

    #[test]
    fn a_full_item_is_an_item_with_details() {
        let full: FullItem = serde_json::from_value(json!({
            "Id": "m1",
            "Name": "Amber Tide",
            "RunTimeTicks": 10,
            "CommunityRating": 7,
            "Taglines": ["The sea remembers."],
            "People": [{ "Name": "Ada Example", "Id": "p1", "Role": "Keeper", "Type": "Actor" }],
            "SomethingNew": { "Unknown": [1, 2] }
        }))
        .unwrap();
        assert_eq!(full.item.name, "Amber Tide");
        assert_eq!(full.item.community_rating, Some(7.0));
        assert_eq!(full.details.taglines, ["The sea remembers."]);
        assert_eq!(full.details.people[0].kind, "Actor");
        let saved = serde_json::to_string(&full).unwrap();
        assert_eq!(serde_json::from_str::<FullItem>(&saved).unwrap(), full);
    }

    #[test]
    fn finds_the_picture_for_a_moment() {
        let item = json!({ "Trickplay": { "m1": {
            "640": { "Width": 640, "Height": 360, "TileWidth": 10, "TileHeight": 10,
                     "ThumbnailCount": 500, "Interval": 10000 },
            "320": { "Width": 320, "Height": 180, "TileWidth": 5, "TileHeight": 4,
                     "ThumbnailCount": 50, "Interval": 10000 },
        }}});
        let pictures = Trickplay::from(&item, "m1").unwrap();
        assert_eq!(
            (pictures.width, pictures.columns, pictures.rows),
            (320, 5, 4)
        );
        assert_eq!(pictures.place(0.0), (0, 0, 0));
        // The eighth picture: second row, third column.
        assert_eq!(pictures.place(75.0), (0, 2, 1));
        // Twenty to a sheet, so the twenty-third is on the second.
        assert_eq!(pictures.place(225.0), (1, 2, 0));
        // Past the end it is the last one there is.
        assert_eq!(pictures.place(9999.0), (2, 4, 1));
        assert!(Trickplay::from(&json!({}), "m1").is_none());
    }

    #[test]
    fn segments_come_in_order_and_whole() {
        let answer = json!({ "Items": [
            { "Type": "Outro", "StartTicks": 1_000_000_000, "EndTicks": 1_200_000_000 },
            { "Type": "Intro", "StartTicks": 50_000_000, "EndTicks": 150_000_000 },
            { "Type": "Unheard of", "StartTicks": 0, "EndTicks": 10_000_000 },
            { "Type": "Recap", "StartTicks": 30_000_000, "EndTicks": 30_000_000 },
        ]});
        let segments = segments_from(&answer);
        assert_eq!(segments.len(), 2);
        assert_eq!(
            (segments[0].kind, segments[0].start, segments[0].end),
            (SegmentKind::Intro, 5.0, 15.0)
        );
        assert_eq!(segments[1].kind, SegmentKind::Outro);
        assert!(segments_from(&json!({})).is_empty());
    }

    #[test]
    fn reports_name_the_session_of_the_items_own_file() {
        let response: PlaybackResponse = serde_json::from_value(json!({
            "MediaSources": [{ "Id": "m1b" }, { "Id": "m1", "SupportsDirectPlay": true }],
            "PlaySessionId": "abc",
        }))
        .unwrap();
        let playback = response.playback("m1", &Wanted::default(), "http://s");
        let playback = playback.unwrap();
        assert_eq!(playback.versions.len(), 2);
        assert_eq!(playback.stream, None);
        let mut session = playback.session;
        assert_eq!(session.source_id, "m1");
        let report = playback_report("m1", 2.0, false, Some(&session));
        assert_eq!(report["PlaySessionId"], "abc");
        assert_eq!(report["MediaSourceId"], "m1");
        assert_eq!(report["PositionTicks"], 20_000_000);
        // A downloaded file plays without one.
        let report = playback_report("m1", 2.0, false, None);
        assert!(report.get("PlaySessionId").is_none());
        assert!(report.get("AudioStreamIndex").is_none());
        let none = PlaybackResponse::default().playback("m1", &Wanted::default(), "");
        assert!(none.is_none());
        // What plays is told too, and that it is not the file as it is.
        (session.audio, session.subtitle, session.transcoding) = (Some(2), Some(-1), true);
        let report = playback_report("m1", 2.0, false, Some(&session));
        assert_eq!(report["AudioStreamIndex"], 2);
        assert_eq!(report["SubtitleStreamIndex"], -1);
        assert_eq!(report["PlayMethod"], "Transcode");
    }

    #[test]
    fn a_wanted_version_plays_and_may_come_in_another_form() {
        let response: PlaybackResponse = serde_json::from_value(json!({
            "MediaSources": [
                { "Id": "m1" },
                { "Id": "m1b", "Name": "4K", "TranscodingUrl": "/videos/m1b/main.m3u8?x=1" },
            ],
            "PlaySessionId": "abc",
        }))
        .unwrap();
        let wanted = Wanted {
            source: Some("m1b".into()),
            ..Wanted::default()
        };
        let playback = response.playback("m1", &wanted, "http://s").unwrap();
        assert_eq!(playback.session.source_id, "m1b");
        assert_eq!(playback.versions[1], ("m1b".to_string(), "4K".to_string()));
        assert_eq!(
            playback.stream.unwrap(),
            "http://s/videos/m1b/main.m3u8?x=1"
        );
        assert_eq!(absolute("http://s", "https://cdn/x"), "https://cdn/x");
    }

    #[test]
    fn servers_at_home_are_told_from_those_away() {
        for near in [
            "http://192.168.1.20:8096",
            "http://10.0.0.2",
            "http://localhost:8096",
            "https://nas.local/jellyfin",
            "http://nas:8096",
            "http://[::1]:8096",
            "http://[fd00::1]:8096",
        ] {
            assert!(is_near(near), "{near}");
        }
        for far in [
            "https://films.example.org",
            "http://8.8.8.8:8096",
            "https://[2001:db8::1]",
        ] {
            assert!(!is_near(far), "{far}");
        }
    }

    #[test]
    fn progress_updates_watch_state() {
        let mut item = Item::default();
        item.set_progress(600.0, 6000.0);
        let data = item.user_data.clone().unwrap();
        assert_eq!(data.playback_position_ticks, 6_000_000_000);
        assert_eq!(data.played_percentage, Some(10.0));
        assert!(!data.played);
        assert_eq!(item.resume_secs(), 600.0);

        // Past 90%: watched, and no resume point left.
        item.set_progress(5500.0, 6000.0);
        assert!(item.played());
        assert_eq!(item.resume_secs(), 0.0);
        assert_eq!(item.progress(), None);

        // Marked unwatched by hand, then watched again.
        item.set_played(false);
        assert!(!item.played());
        item.set_played(true);
        assert!(item.played());
        assert!(is_watched(54.0, 60.0));
        assert!(!is_watched(53.0, 60.0));
        assert!(!is_watched(10.0, 0.0));
    }

    #[test]
    fn audio_track_follows_the_preferred_language() {
        let audio = |index, language: &str, title: Option<&str>| MediaStream {
            index,
            kind: "Audio".into(),
            language: Some(language.into()),
            title: title.map(String::from),
            ..MediaStream::default()
        };
        let streams = [
            MediaStream {
                index: 0,
                kind: "Video".into(),
                ..MediaStream::default()
            },
            audio(1, "eng", None),
            audio(2, "deu", Some("Kommentar / Commentary")),
            audio(3, "DE-at", None),
            MediaStream {
                index: 4,
                kind: "Subtitle".into(),
                language: Some("ger".into()),
                ..MediaStream::default()
            },
        ];
        let german = language("ger").unwrap();
        // "deu" is German too; the commentary and the subtitle are passed over.
        assert_eq!(pick_audio_stream(&streams, german), Some(3));
        assert_eq!(
            pick_audio_stream(&streams, language("eng").unwrap()),
            Some(1)
        );
        assert_eq!(pick_audio_stream(&streams, language("jpn").unwrap()), None);
        // A commentary is still better than nothing in that language.
        assert_eq!(pick_audio_stream(&streams[..3], german), Some(2));
        assert!(language("xx").is_none());
    }

    #[test]
    fn quality_picks_bitrates() {
        assert!(Quality::default().is_original());

        // Only a resolution chosen: a default bitrate for that height.
        let res_only = |height| Quality {
            max_height: Some(height),
            max_bitrate: None,
        };
        assert_eq!(res_only(480).video_bitrate(), 1_500_000);
        assert_eq!(res_only(720).video_bitrate(), 4_000_000);
        assert_eq!(res_only(1080).video_bitrate(), 8_000_000);
        assert_eq!(res_only(360).video_bitrate(), 1_000_000);
        assert_eq!(res_only(576).video_bitrate(), 2_500_000);
        assert_eq!(res_only(1440).video_bitrate(), 16_000_000);
        assert_eq!(res_only(2160).video_bitrate(), 40_000_000);
        assert_eq!(res_only(2160).audio_bitrate(), 384_000);
        assert!(!res_only(720).is_original());

        // A chosen bitrate always wins, and low bitrates get lighter audio.
        let low = Quality {
            max_height: Some(1080),
            max_bitrate: Some(2_000_000),
        };
        assert_eq!(low.video_bitrate(), 2_000_000);
        assert_eq!(low.audio_bitrate(), 128_000);
        assert_eq!(res_only(1080).audio_bitrate(), 192_000);
    }

    #[test]
    fn transcode_request_carries_the_limits() {
        let client = Client::new("http://server", "token", "user", "device");
        let item = Item {
            id: "abc".into(),
            kind: "Movie".into(),
            ..Item::default()
        };
        let quality = Quality {
            max_height: Some(720),
            max_bitrate: Some(4_000_000),
        };
        let url = client
            .transcode_request(&item, quality, Some(2))
            .url()
            .to_string();
        assert!(url.starts_with("http://server/Videos/abc/stream.mkv?"));
        for part in [
            "static=false",
            "mediaSourceId=abc",
            "videoCodec=h264",
            "audioCodec=aac",
            "videoBitRate=4000000",
            "audioBitRate=192000",
            "maxHeight=720",
            "maxWidth=1280",
            "audioStreamIndex=2",
        ] {
            assert!(url.contains(part), "{part} missing from {url}");
        }
    }
}

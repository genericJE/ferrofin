//! What this app can play, in the server's terms. The server goes by it when
//! it decides whether a file can be sent as it is.

use serde_json::{Value, json};

/// Above anything a file has: how fast the connection is, is not known here.
pub const MAX_BITRATE: u32 = 1_000_000_000;

/// Subtitles in these formats are drawn by mpv, whether they are in the
/// file or next to it.
const SUBTITLES: [&str; 11] = [
    "srt", "subrip", "ass", "ssa", "vtt", "webvtt", "sub", "mov_text", "pgssub", "dvdsub", "dvbsub",
];

pub fn device_profile() -> Value {
    let subtitles = SUBTITLES.iter().flat_map(|format| {
        ["Embed", "External"].map(|method| json!({ "Format": format, "Method": method }))
    });
    json!({
        "Name": "Ferrofin",
        "MaxStreamingBitrate": MAX_BITRATE,
        "MaxStaticBitrate": MAX_BITRATE,
        "MusicStreamingTranscodingBitrate": 384_000,
        // No containers or codecs are named, which stands for all of them:
        // there is hardly a file mpv cannot play.
        "DirectPlayProfiles": [{ "Type": "Video" }, { "Type": "Audio" }],
        // For when the file itself is too much for the connection.
        "TranscodingProfiles": [
            {
                "Type": "Video",
                "Context": "Streaming",
                "Protocol": "hls",
                "Container": "ts",
                "VideoCodec": "h264",
                "AudioCodec": "aac,ac3,eac3",
                "MaxAudioChannels": "8",
                "BreakOnNonKeyFrames": true,
            },
            {
                "Type": "Audio",
                "Context": "Streaming",
                "Protocol": "http",
                "Container": "mp3",
                "AudioCodec": "mp3",
                "MaxAudioChannels": "2",
            },
        ],
        "ContainerProfiles": [],
        "CodecProfiles": [],
        "SubtitleProfiles": subtitles.collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_every_file_as_it_is() {
        let profile = device_profile();
        for direct in profile["DirectPlayProfiles"].as_array().unwrap() {
            assert!(direct.get("Container").is_none() && direct.get("VideoCodec").is_none());
        }
        // The server holds these as 32 bit numbers.
        assert!(i32::try_from(MAX_BITRATE).is_ok());
        let subtitles = profile["SubtitleProfiles"].as_array().unwrap();
        assert!(subtitles.contains(&json!({ "Format": "pgssub", "Method": "Embed" })));
    }
}

//! Turns the language codes found in media files into names for display.
//!
//! Files label tracks with ISO 639-1 ("hu"), either variant of ISO 639-2
//! ("hun", "ger"/"deu"), or an IETF tag with a script or region
//! ("zh-Hant", "pt-BR"). All of them should read as a language name.

/// Display name, then every code that means it.
const NAMES: &[(&str, &[&str])] = &[
    ("Afrikaans", &["af", "afr"]),
    ("Albanian", &["sq", "alb", "sqi"]),
    ("Arabic", &["ar", "ara"]),
    ("Armenian", &["hy", "arm", "hye"]),
    ("Azerbaijani", &["az", "aze"]),
    ("Basque", &["eu", "baq", "eus"]),
    ("Belarusian", &["be", "bel"]),
    ("Bengali", &["bn", "ben"]),
    ("Bosnian", &["bs", "bos"]),
    ("Bulgarian", &["bg", "bul"]),
    ("Burmese", &["my", "bur", "mya"]),
    ("Cantonese", &["yue"]),
    ("Catalan", &["ca", "cat"]),
    ("Chinese", &["zh", "chi", "zho"]),
    ("Croatian", &["hr", "hrv"]),
    ("Czech", &["cs", "cze", "ces"]),
    ("Danish", &["da", "dan"]),
    ("Dutch", &["nl", "dut", "nld"]),
    ("English", &["en", "eng"]),
    ("Esperanto", &["eo", "epo"]),
    ("Estonian", &["et", "est"]),
    ("Filipino", &["fil", "tl", "tgl"]),
    ("Finnish", &["fi", "fin"]),
    ("French", &["fr", "fre", "fra"]),
    ("Galician", &["gl", "glg"]),
    ("Georgian", &["ka", "geo", "kat"]),
    ("German", &["de", "ger", "deu"]),
    ("Greek", &["el", "gre", "ell"]),
    ("Gujarati", &["gu", "guj"]),
    ("Hebrew", &["he", "heb", "iw"]),
    ("Hindi", &["hi", "hin"]),
    ("Hungarian", &["hu", "hun"]),
    ("Icelandic", &["is", "ice", "isl"]),
    ("Indonesian", &["id", "ind", "in"]),
    ("Irish", &["ga", "gle"]),
    ("Italian", &["it", "ita"]),
    ("Japanese", &["ja", "jpn"]),
    ("Kannada", &["kn", "kan"]),
    ("Kazakh", &["kk", "kaz"]),
    ("Khmer", &["km", "khm"]),
    ("Korean", &["ko", "kor"]),
    ("Lao", &["lo", "lao"]),
    ("Latin", &["la", "lat"]),
    ("Latvian", &["lv", "lav"]),
    ("Lithuanian", &["lt", "lit"]),
    ("Luxembourgish", &["lb", "ltz"]),
    ("Macedonian", &["mk", "mac", "mkd"]),
    ("Malay", &["ms", "may", "msa"]),
    ("Malayalam", &["ml", "mal"]),
    ("Maltese", &["mt", "mlt"]),
    ("Mandarin", &["cmn"]),
    ("Marathi", &["mr", "mar"]),
    ("Mongolian", &["mn", "mon"]),
    ("Nepali", &["ne", "nep"]),
    ("Norwegian", &["no", "nor", "nb", "nob", "nn", "nno"]),
    ("Persian", &["fa", "per", "fas"]),
    ("Polish", &["pl", "pol"]),
    ("Portuguese", &["pt", "por"]),
    ("Punjabi", &["pa", "pan"]),
    ("Romanian", &["ro", "rum", "ron"]),
    ("Russian", &["ru", "rus"]),
    ("Serbian", &["sr", "srp"]),
    ("Sinhala", &["si", "sin"]),
    ("Slovak", &["sk", "slo", "slk"]),
    ("Slovenian", &["sl", "slv"]),
    ("Spanish", &["es", "spa"]),
    ("Swahili", &["sw", "swa"]),
    ("Swedish", &["sv", "swe"]),
    ("Tamil", &["ta", "tam"]),
    ("Telugu", &["te", "tel"]),
    ("Thai", &["th", "tha"]),
    ("Turkish", &["tr", "tur"]),
    ("Ukrainian", &["uk", "ukr"]),
    ("Urdu", &["ur", "urd"]),
    ("Vietnamese", &["vi", "vie"]),
    ("Welsh", &["cy", "wel", "cym"]),
];

/// The primary language part of a tag: "zh" from "zh-Hant", "pt" from
/// "pt_BR". Lower case.
pub fn base(tag: &str) -> String {
    tag.split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// What a script or region subtag says about a language, in words.
fn variant(language: &str, subtag: &str) -> Option<String> {
    let upper = subtag.to_ascii_uppercase();
    let name = match (language, upper.as_str()) {
        ("Chinese", "HANS" | "CN" | "SG") => "Simplified",
        ("Chinese", "HANT" | "TW" | "HK" | "MO") => "Traditional",
        (_, "BR") => "Brazil",
        (_, "PT") => "Portugal",
        (_, "419") => "Latin America",
        (_, "MX") => "Mexico",
        (_, "ES") => "Spain",
        (_, "CA") => "Canada",
        (_, "FR") => "France",
        (_, "GB") => "UK",
        (_, "US") => "US",
        (_, "AU") => "Australia",
        // A script that goes without saying, or nothing at all.
        (_, "LATN" | "CYRL" | "") => return None,
        _ => return Some(upper),
    };
    Some(name.to_string())
}

/// The display name for a language code or tag, e.g. "Hungarian" for
/// "hu" or "hun" and "Chinese (Traditional)" for "zh-Hant". `None` for
/// codes that mean "no particular language" and for unknown ones.
pub fn name(tag: &str) -> Option<String> {
    let base = base(tag);
    let (language, _) = NAMES
        .iter()
        .find(|(_, codes)| codes.contains(&base.as_str()))?;
    let variants: Vec<String> = tag
        .split(['-', '_'])
        .skip(1)
        .filter_map(|subtag| variant(language, subtag))
        .collect();
    Some(if variants.is_empty() {
        language.to_string()
    } else {
        format!("{language} ({})", variants.join(", "))
    })
}

/// Whether a code says "unknown" or "not applicable" instead of naming a
/// language: such tracks are better labelled by something else.
pub fn is_unspecified(tag: &str) -> bool {
    matches!(base(tag).as_str(), "" | "und" | "zxx" | "mis" | "mul")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_become_names() {
        for (code, expected) in [
            ("hu", "Hungarian"),
            ("hun", "Hungarian"),
            ("ro", "Romanian"),
            ("rum", "Romanian"),
            ("ron", "Romanian"),
            ("bg", "Bulgarian"),
            ("DEU", "German"),
            ("ger", "German"),
            ("zh", "Chinese"),
            ("zh-Hans", "Chinese (Simplified)"),
            ("zh-Hant", "Chinese (Traditional)"),
            ("zh-TW", "Chinese (Traditional)"),
            ("zh_CN", "Chinese (Simplified)"),
            ("pt-BR", "Portuguese (Brazil)"),
            ("es-419", "Spanish (Latin America)"),
            ("sr-Latn", "Serbian"),
            ("en-NZ", "English (NZ)"),
        ] {
            assert_eq!(name(code).as_deref(), Some(expected), "{code}");
        }
        assert_eq!(name("xx"), None);
        assert_eq!(name("und"), None);
        assert!(is_unspecified("und"));
        assert!(!is_unspecified("hu"));
    }

    #[test]
    fn every_code_is_listed_once() {
        let mut seen = std::collections::HashSet::new();
        for (language, codes) in NAMES {
            for code in *codes {
                assert!(seen.insert(*code), "{code} is listed twice ({language})");
            }
        }
    }
}

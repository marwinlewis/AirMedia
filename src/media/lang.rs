//! Language codes found in media files, their names, and readable audio track labels.

use super::probe::StreamInfo;

/// `(codes, name)`. The first code is ISO 639-1 and is what preferences store; files mostly use
/// the three-letter ones, some of which exist in two spellings.
pub const LANGUAGES: &[(&[&str], &str)] = &[
    (&["ar", "ara"], "Arabic"),
    (&["bn", "ben"], "Bengali"),
    (&["bg", "bul"], "Bulgarian"),
    (&["ca", "cat"], "Catalan"),
    (&["zh", "zho", "chi", "cmn", "yue"], "Chinese"),
    (&["hr", "hrv"], "Croatian"),
    (&["cs", "ces", "cze"], "Czech"),
    (&["da", "dan"], "Danish"),
    (&["nl", "nld", "dut"], "Dutch"),
    (&["en", "eng"], "English"),
    (&["et", "est"], "Estonian"),
    (&["fil", "tgl", "tl"], "Filipino"),
    (&["fi", "fin"], "Finnish"),
    (&["fr", "fra", "fre"], "French"),
    (&["de", "deu", "ger"], "German"),
    (&["el", "ell", "gre"], "Greek"),
    (&["gu", "guj"], "Gujarati"),
    (&["he", "heb"], "Hebrew"),
    (&["hi", "hin"], "Hindi"),
    (&["hu", "hun"], "Hungarian"),
    (&["is", "isl", "ice"], "Icelandic"),
    (&["id", "ind"], "Indonesian"),
    (&["it", "ita"], "Italian"),
    (&["ja", "jpn"], "Japanese"),
    (&["kn", "kan"], "Kannada"),
    (&["ko", "kor"], "Korean"),
    (&["lv", "lav"], "Latvian"),
    (&["lt", "lit"], "Lithuanian"),
    (&["ms", "msa", "may"], "Malay"),
    (&["ml", "mal"], "Malayalam"),
    (&["mr", "mar"], "Marathi"),
    (&["no", "nor", "nob", "nno", "nb", "nn"], "Norwegian"),
    (&["fa", "fas", "per"], "Persian"),
    (&["pl", "pol"], "Polish"),
    (&["pt", "por"], "Portuguese"),
    (&["pa", "pan"], "Punjabi"),
    (&["ro", "ron", "rum"], "Romanian"),
    (&["ru", "rus"], "Russian"),
    (&["sr", "srp"], "Serbian"),
    (&["sk", "slk", "slo"], "Slovak"),
    (&["sl", "slv"], "Slovenian"),
    (&["es", "spa"], "Spanish"),
    (&["sv", "swe"], "Swedish"),
    (&["ta", "tam"], "Tamil"),
    (&["te", "tel"], "Telugu"),
    (&["th", "tha"], "Thai"),
    (&["tr", "tur"], "Turkish"),
    (&["uk", "ukr"], "Ukrainian"),
    (&["ur", "urd"], "Urdu"),
    (&["vi", "vie"], "Vietnamese"),
];

fn entry(code: &str) -> Option<&'static (&'static [&'static str], &'static str)> {
    // `pt-BR` and `en_US` count as their base language.
    let base = code.split(['-', '_']).next()?.trim().to_lowercase();
    LANGUAGES.iter().find(|(codes, _)| codes.contains(&base.as_str()))
}

pub fn language_name(code: &str) -> Option<&'static str> {
    entry(code).map(|(_, name)| *name)
}

/// mpv `alang` value for the wanted languages, most wanted first: every spelling of each code.
pub fn alang_value<'a>(wanted: impl IntoIterator<Item = &'a str>) -> String {
    let mut codes: Vec<String> = Vec::new();
    for code in wanted {
        let spellings = entry(code).map_or_else(|| vec![code.to_string()], |(c, _)| c.iter().map(|s| s.to_string()).collect());
        for s in spellings {
            // The value is a comma-separated list; anything but a plain code would corrupt it.
            if !codes.contains(&s) && !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                codes.push(s);
            }
        }
    }
    codes.join(",")
}

fn channels_label(channels: u32) -> Option<String> {
    Some(match channels {
        0 => return None,
        1 => "Mono".into(),
        2 => "Stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => format!("{n} ch"),
    })
}

/// The language tag of a track, unless it is missing or "undetermined".
pub fn stream_language(stream: &StreamInfo) -> Option<&str> {
    let code = stream.tags.as_ref()?.get("language")?.as_str()?.trim();
    (!code.is_empty() && code != "und").then_some(code)
}

/// `Hindi · 5.1 · AC3`, `English · Director's commentary · Stereo · AAC`, `Track 2 · AAC`.
pub fn audio_label(stream: &StreamInfo, index: usize) -> String {
    let language = stream_language(stream).map(|c| language_name(c).map_or_else(|| c.to_uppercase(), str::to_string));
    let title = stream
        .tags
        .as_ref()
        .and_then(|t| t.get("title"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty());

    let mut parts: Vec<String> = Vec::new();
    match (language, title) {
        // Many files are titled "Hindi 5.1" already.
        (Some(l), Some(t)) if t.to_lowercase().contains(&l.to_lowercase()) => parts.push(t.to_string()),
        (Some(l), Some(t)) => parts.extend([l, t.to_string()]),
        (Some(l), None) => parts.push(l),
        (None, Some(t)) => parts.push(t.to_string()),
        (None, None) => parts.push(format!("Track {}", index + 1)),
    }
    if let Some(c) = stream.channels.and_then(channels_label).filter(|c| !parts.iter().any(|p| p.contains(c.as_str()))) {
        parts.push(c);
    }
    if let Some(codec) = &stream.codec_name {
        parts.push(codec.to_uppercase());
    }
    parts.join(" \u{00b7} ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stream(tags: serde_json::Value, channels: u32) -> StreamInfo {
        StreamInfo { codec_name: Some("ac3".into()), channels: Some(channels), tags: Some(tags), ..Default::default() }
    }

    #[test]
    fn labels_name_the_language() {
        assert_eq!(audio_label(&stream(json!({"language": "hin"}), 6), 0), "Hindi \u{00b7} 5.1 \u{00b7} AC3");
        assert_eq!(
            audio_label(&stream(json!({"language": "eng", "title": "Commentary"}), 2), 1),
            "English \u{00b7} Commentary \u{00b7} Stereo \u{00b7} AC3"
        );
        assert_eq!(audio_label(&stream(json!({"language": "tam", "title": "Tamil 5.1"}), 6), 2), "Tamil 5.1 \u{00b7} AC3");
        assert_eq!(audio_label(&stream(json!({"language": "und"}), 0), 1), "Track 2 \u{00b7} AC3");
        assert_eq!(audio_label(&stream(json!({"language": "xyz"}), 0), 1), "XYZ \u{00b7} AC3");
    }

    #[test]
    fn preferred_languages_cover_every_spelling() {
        assert_eq!(alang_value(["hi"]), "hi,hin");
        assert_eq!(alang_value(["ger", "en"]), "de,deu,ger,en,eng");
        assert_eq!(alang_value(["hi", "hin"]), "hi,hin");
        assert_eq!(alang_value(["a,b"]), "");
        assert_eq!(alang_value([]), "");
    }

    #[test]
    fn regional_codes_use_the_base_language() {
        assert_eq!(language_name("pt-BR"), Some("Portuguese"));
        assert_eq!(language_name("en_US"), Some("English"));
        assert_eq!(language_name("und"), None);
    }
}

//! Movie and show details from Cinemeta, Stremio's public catalogue keyed by IMDb ids. It needs
//! no account or API key. Everything specific to this source lives here, so it can be replaced.

use super::guess::Guess;
use super::{Candidate, Episode, TitleInfo};
use serde_json::Value;

const BASE: &str = "https://v3-cinemeta.strem.io";
const MAX_RESULTS_PER_KIND: usize = 5;
/// Share of words two titles must have in common to be considered the same.
const MIN_OVERLAP: f32 = 0.6;

/// Fetches a JSON document; `Ok(None)` means the server has nothing there (404).
pub type Fetch<'a> = &'a mut dyn FnMut(&str) -> Result<Option<Value>, String>;

fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// IMDb ids end up in URLs and file names, so nothing else is let through.
pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("tt").is_some_and(|d| (5..=12).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()))
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)?.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn list(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

/// `2008` from `2008`, `2008–2013` or `2008-`.
fn first_year(s: &str) -> Option<u16> {
    s.get(..4)?.parse().ok()
}

fn candidates(is_series: bool, query: &str, fetch: Fetch) -> Result<Vec<Candidate>, String> {
    let kind = if is_series { "series" } else { "movie" };
    let url = format!("{BASE}/catalog/{kind}/top/search={}.json", encode(query));
    let Some(doc) = fetch(&url)? else { return Ok(Vec::new()) };
    let metas = doc.get("metas").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(metas
        .iter()
        .filter_map(|m| {
            Some(Candidate {
                id: text(m, "id").filter(|id| valid_id(id))?,
                is_series,
                name: text(m, "name")?,
                year: text(m, "releaseInfo").and_then(|r| first_year(&r)),
            })
        })
        .collect())
}

/// Lower-case words without accents or punctuation, so "Amélie" equals "amelie".
fn words(s: &str) -> Vec<String> {
    let folded: String = s
        .to_lowercase()
        .replace('&', " and ")
        .chars()
        .filter(|c| !matches!(c, '\'' | '\u{2019}'))
        .map(|c| match c {
            'à'..='å' => 'a',
            'ç' => 'c',
            'è'..='ë' => 'e',
            'ì'..='ï' => 'i',
            'ñ' => 'n',
            'ò'..='ö' | 'ø' => 'o',
            'ù'..='ü' => 'u',
            c => c,
        })
        .collect();
    folded.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// 1.0 for the same title, less the fewer words are shared.
fn similarity(a: &str, b: &str) -> f32 {
    let (a, b) = (words(a), words(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a.concat() == b.concat() {
        return 1.0;
    }
    let shared = a.iter().filter(|w| b.contains(w)).count();
    // Capped so a reordered title never counts as an exact match.
    (shared as f32 / a.len().max(b.len()) as f32).min(0.95)
}

/// The best candidate, or `None` rather than a doubtful one: no info beats wrong info.
/// The source lists popular titles first, which settles ties.
fn pick(found: Vec<Candidate>, title: &str, year: Option<u16>) -> Option<Candidate> {
    let mut best: Option<(f32, Candidate)> = None;
    for c in found {
        let same = similarity(title, &c.name);
        let year_ok = matches!((year, c.year), (Some(a), Some(b)) if a.abs_diff(b) <= 1);
        let accepted = if c.is_series {
            same >= MIN_OVERLAP
        } else if year.is_some() {
            year_ok && same >= MIN_OVERLAP
        } else {
            same == 1.0
        };
        let exact_year = year.is_some() && year == c.year;
        let score = same + if year_ok { 0.5 } else { 0.0 } + if exact_year { 0.1 } else { 0.0 };
        if accepted && best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, c));
        }
    }
    best.map(|(_, c)| c)
}

/// Finds the title a file name refers to and loads its details.
pub fn lookup(guess: &Guess, fetch: Fetch) -> Result<Option<TitleInfo>, String> {
    let is_series = guess.episode.is_some();
    let mut found = pick(candidates(is_series, &guess.title, fetch)?, &guess.title, guess.year);
    if let (None, Some(year)) = (&found, guess.year) {
        let with_year = format!("{} {year}", guess.title);
        let more = candidates(is_series, &with_year, fetch)?;
        // The number may also be part of the name, as in "Wonder Woman 1984".
        found = pick(more.clone(), &guess.title, guess.year).or_else(|| pick(more, &with_year, None));
    }
    match found {
        Some(c) => details(&c, guess.episode, fetch).map(Some),
        None => Ok(None),
    }
}

/// Titles for the "change match" list: movies and shows, most relevant first.
pub fn search(query: &str, fetch: Fetch) -> Result<Vec<Candidate>, String> {
    let mut all = Vec::new();
    for is_series in [false, true] {
        let mut part = candidates(is_series, query, fetch)?;
        part.truncate(MAX_RESULTS_PER_KIND);
        all.extend(part);
    }
    let score = |c: &Candidate| similarity(query, &c.name);
    all.sort_by(|a, b| score(b).total_cmp(&score(a)));
    Ok(all)
}

/// Everything known about `c`. Some listed titles have no page of their own; those keep the name
/// and year from the search result.
pub fn details(c: &Candidate, episode: Option<(u32, u32)>, fetch: Fetch) -> Result<TitleInfo, String> {
    let kind = if c.is_series { "series" } else { "movie" };
    let doc = fetch(&format!("{BASE}/meta/{kind}/{}.json", c.id))?.unwrap_or_default();
    let meta = &doc["meta"];
    let mut info = TitleInfo {
        imdb_id: c.id.clone(),
        is_series: c.is_series,
        name: text(meta, "name").unwrap_or_else(|| c.name.clone()),
        year: text(meta, "releaseInfo").or_else(|| text(meta, "year")).or(c.year.map(|y| y.to_string())).unwrap_or_default(),
        overview: text(meta, "description").unwrap_or_default(),
        genres: list(meta, "genres"),
        rating: text(meta, "imdbRating"),
        runtime: text(meta, "runtime"),
        directors: list(meta, "director"),
        cast: list(meta, "cast"),
        episode: None,
        images: ["background", "poster"].iter().filter_map(|k| text(meta, k)).collect(),
        image_file: None,
    };
    if let (true, Some((season, number))) = (c.is_series, episode) {
        let is = |v: &Value, keys: [&str; 2], n: u32| keys.iter().any(|k| v.get(k).and_then(Value::as_u64) == Some(n as u64));
        let video = meta
            .get("videos")
            .and_then(Value::as_array)
            .and_then(|vs| vs.iter().find(|v| is(v, ["season", "season"], season) && is(v, ["episode", "number"], number)));
        info.episode = Some(Episode {
            season,
            number,
            name: video.and_then(|v| text(v, "name")).unwrap_or_default(),
            overview: video.and_then(|v| text(v, "overview").or_else(|| text(v, "description"))).unwrap_or_default(),
        });
        if let Some(thumb) = video.and_then(|v| text(v, "thumbnail")) {
            info.images.insert(0, thumb);
        }
    }
    info.images.retain(|u| u.starts_with("https://"));
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(id: &str, name: &str, year: &str) -> Value {
        json!({"id": id, "name": name, "releaseInfo": year})
    }

    fn guess(title: &str, year: Option<u16>, episode: Option<(u32, u32)>) -> Guess {
        Guess { title: title.into(), year, episode }
    }

    /// A pretend server: search results for every query, and one details page per id.
    fn server(results: Vec<Value>) -> impl FnMut(&str) -> Result<Option<Value>, String> {
        move |url| {
            if url.contains("/catalog/") {
                return Ok(Some(json!({ "metas": results })));
            }
            let id = url.rsplit('/').next().unwrap().trim_end_matches(".json").to_string();
            let hit = results.iter().find(|m| m["id"] == json!(id)).cloned();
            Ok(hit.map(|mut m| {
                m["videos"] = json!([{"season": 1, "episode": 2, "number": 2, "name": "Second", "overview": "Plot",
                    "thumbnail": "https://img.example/1/2.jpg"}]);
                m["background"] = json!("https://img.example/bg.jpg");
                m["poster"] = json!("http://insecure.example/p.jpg");
                json!({ "meta": m })
            }))
        }
    }

    #[test]
    fn year_selects_between_same_names() {
        let mut s = server(vec![meta("tt5074352", "Dangal", "2016"), meta("tt5224274", "Dangal", "1977")]);
        assert_eq!(lookup(&guess("Dangal", Some(1977), None), &mut s).unwrap().unwrap().imdb_id, "tt5224274");
        assert_eq!(lookup(&guess("Dangal", None, None), &mut s).unwrap().unwrap().imdb_id, "tt5074352");
        assert!(lookup(&guess("Dangal", Some(1950), None), &mut s).unwrap().is_none());
    }

    #[test]
    fn doubtful_movies_are_not_matched() {
        let mut s = server(vec![meta("tt0163978", "The Beach", "2000")]);
        assert!(lookup(&guess("Beach holiday", None, None), &mut s).unwrap().is_none());
        assert!(lookup(&guess("Beach", None, None), &mut s).unwrap().is_none());
    }

    #[test]
    fn year_can_belong_to_the_title() {
        let mut s = server(vec![meta("tt7126948", "Wonder Woman 1984", "2020"), meta("tt0451279", "Wonder Woman", "2017")]);
        let info = lookup(&guess("Wonder Woman", Some(1984), None), &mut s).unwrap().unwrap();
        assert_eq!(info.imdb_id, "tt7126948");
    }

    #[test]
    fn episodes_carry_their_own_name_and_picture() {
        let mut s = server(vec![meta("tt0386676", "The Office", "2005\u{2013}2013")]);
        let info = lookup(&guess("The Office US", None, Some((1, 2))), &mut s).unwrap().unwrap();
        let ep = info.episode.clone().unwrap();
        assert_eq!((ep.season, ep.number, ep.name.as_str()), (1, 2, "Second"));
        // Episode still first; the plain-http poster is dropped.
        assert_eq!(info.images, ["https://img.example/1/2.jpg", "https://img.example/bg.jpg"]);
        assert_eq!(info.full_title(), "The Office \u{00b7} S1 E2 \u{00b7} Second");
        // An episode the catalogue doesn't know still gets the show.
        let info = lookup(&guess("The Office", None, Some((9, 99))), &mut s).unwrap().unwrap();
        assert_eq!(info.full_title(), "The Office \u{00b7} S9 E99");
    }

    #[test]
    fn titles_without_a_page_keep_their_name() {
        let c = Candidate { id: "tt1234567".into(), is_series: false, name: "Obscure".into(), year: Some(1999) };
        let info = details(&c, None, &mut |_| Ok(None)).unwrap();
        assert_eq!((info.name.as_str(), info.year.as_str(), info.imdb_id.as_str()), ("Obscure", "1999", "tt1234567"));
        assert!(details(&c, None, &mut |_| Err("offline".into())).is_err());
    }

    #[test]
    fn titles_compare_without_accents_or_punctuation() {
        assert_eq!(similarity("Amelie", "Amélie"), 1.0);
        assert_eq!(similarity("Face Off", "Face/Off"), 1.0);
        assert_eq!(similarity("Schindlers List", "Schindler's List"), 1.0);
        assert!(similarity("Star Wars A New Hope", "Star Wars: Episode IV - A New Hope") >= MIN_OVERLAP);
        assert!(similarity("Home Video", "The Godfather") < MIN_OVERLAP);
    }

    #[test]
    fn only_imdb_ids_are_accepted() {
        assert!(valid_id("tt1375666"));
        for bad in ["", "tt", "../../x", "tt12/..", "kitsu:12"] {
            assert!(!valid_id(bad), "{bad}");
        }
        let mut s = server(vec![meta("../evil", "Dangal", "2016")]);
        assert!(lookup(&guess("Dangal", Some(2016), None), &mut s).unwrap().is_none());
    }

    #[test]
    fn queries_are_escaped() {
        assert_eq!(encode("face/off?"), "face%2Foff%3F");
        assert_eq!(encode("é"), "%C3%A9");
    }

    /// Talks to the real service: `cargo test live_lookup -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_lookup() {
        let mut http = super::super::Http::default();
        for (name, id) in [
            ("Inception.2010.1080p.mkv", "tt1375666"),
            ("Dangal (2016).mkv", "tt5074352"),
            ("Breaking.Bad.S01E01.mkv", "tt0903747"),
            ("Blade.Runner.2049.2017.mkv", "tt1856101"),
            ("Wonder Woman 1984.mkv", "tt7126948"),
            ("The.Office.US.S02E03.mkv", "tt0386676"),
            ("Amelie 2001.mkv", "tt0211915"),
        ] {
            let g = super::super::guess::guess(std::path::Path::new(name)).unwrap();
            let info = lookup(&g, &mut |u| http.json(u)).unwrap();
            println!("{name} -> {:?}", info.as_ref().map(|i| (i.full_title(), &i.year, &i.rating)));
            assert_eq!(info.map(|i| i.imdb_id).as_deref(), Some(id), "{name}");
        }
    }
}

//! Works out which movie or episode a file is from its name:
//! `The.Long.Road.2019.1080p.BluRay.x264.mkv` → "The Long Road" (2019).

use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guess {
    pub title: String,
    pub year: Option<u16>,
    /// `(season, episode)` for TV shows.
    pub episode: Option<(u32, u32)>,
}

/// Release-name words that never belong to a title. Words that are also plausible titles
/// ("web", "dual", "proper") are left out on purpose.
const TAGS: &[&str] = &[
    "480p", "576p", "720p", "1080p", "1080i", "1440p", "2160p", "4k", "uhd", "hdr", "hdr10", "bluray", "blu-ray", "brrip", "bdrip",
    "webrip", "web-dl", "webdl", "hdtv", "dvdrip", "hdrip", "dvdscr", "hdcam", "remux", "x264", "x265", "h264", "h265", "hevc", "avc",
    "xvid", "divx", "aac", "ac3", "eac3", "dts", "ddp5", "dd5", "10bit", "8bit", "unrated", "repack", "imax", "remastered",
];

/// Newest release year that is still believable, so "Blade Runner 2049" keeps its number.
fn max_year() -> u16 {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    1970 + (secs / 31_556_952) as u16 + 1
}

fn as_year(token: &str) -> Option<u16> {
    if token.len() != 4 || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    token.parse().ok().filter(|y| (1900..=max_year()).contains(y))
}

fn is_tag(token: &str) -> bool {
    let t = token.to_lowercase();
    // `x264-GROUP` counts as `x264`.
    TAGS.contains(&t.as_str()) || t.split_once('-').is_some_and(|(first, _)| TAGS.contains(&first))
}

/// Splits leading digits off `s`.
fn digits(s: &str) -> Option<(u32, &str)> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    if end == 0 || end > 4 {
        return None;
    }
    Some((s[..end].parse().ok()?, &s[end..]))
}

/// `S01E02`, `s1e2`, `S01E02E03`, `1x02`.
fn episode_token(token: &str) -> Option<(u32, u32)> {
    let t = token.to_lowercase();
    if let Some(rest) = t.strip_prefix('s') {
        let (season, rest) = digits(rest)?;
        let (episode, _) = digits(rest.strip_prefix('e')?)?;
        return Some((season, episode));
    }
    let (season, rest) = digits(&t)?;
    let (episode, rest) = digits(rest.strip_prefix('x')?)?;
    // Resolutions such as 1920x1080 look the same but have far bigger numbers.
    (rest.is_empty() && season < 100 && (1..1000).contains(&episode)).then_some((season, episode))
}

/// `S01` in the split form `S01 E02`, or `Season 1` / `Episode 2` with the word given.
fn split_episode(tokens: &[String], i: usize) -> Option<(u32, u32)> {
    let low = |k: usize| tokens.get(k).map(|t| t.to_lowercase());
    let number = |t: &str| digits(t).filter(|(_, rest)| rest.is_empty()).map(|(n, _)| n);
    let first = low(i)?;
    if first == "season" {
        if low(i + 2)? == "episode" {
            return Some((number(&low(i + 1)?)?, number(&low(i + 3)?)?));
        }
        return None;
    }
    let season = number(first.strip_prefix('s')?)?;
    let episode = number(low(i + 1)?.strip_prefix('e')?)?;
    Some((season, episode))
}

fn tokenize(name: &str) -> Vec<String> {
    // `[Group]` and `{id}` blocks are never part of the title.
    let mut clean = String::with_capacity(name.len());
    let mut depth = 0usize;
    for c in name.chars() {
        match c {
            '[' | '{' => depth += 1,
            ']' | '}' => {
                depth = depth.saturating_sub(1);
                clean.push(' ');
            }
            _ if depth > 0 => {}
            '.' | '_' | '(' | ')' => clean.push(' '),
            _ => clean.push(c),
        }
    }
    clean
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| matches!(c, '-' | ',' | '\u{2013}' | '\u{2014}')))
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse(name: &str) -> Guess {
    let tokens = tokenize(name);
    let mut episode = None;
    let mut end = tokens.len();
    for (i, token) in tokens.iter().enumerate() {
        if let Some(e) = episode_token(token).or_else(|| split_episode(&tokens, i)) {
            episode = Some(e);
            end = i;
            break;
        }
        if i > 0 && is_tag(token) {
            end = i;
            break;
        }
    }
    // The last year wins ("2012 2009" is the film *2012*); a leading one is the title itself.
    let year_at = (1..end).rev().find(|i| as_year(&tokens[*i]).is_some());
    let year = year_at.and_then(|i| as_year(&tokens[i]));
    Guess { title: tokens[..year_at.unwrap_or(end)].join(" "), year, episode }
}

/// `Season 1`, `S01`, `Specials`: folders that say nothing about the show's name.
fn is_season_folder(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    n == "specials"
        || n.strip_prefix("season").is_some_and(|r| r.trim().bytes().all(|b| b.is_ascii_digit()))
        || n.strip_prefix('s').is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
}

/// Best guess for the file at `path`, or `None` when the name holds no title at all.
pub fn guess(path: &Path) -> Option<Guess> {
    let mut g = parse(&path.file_stem()?.to_string_lossy());
    if g.title.is_empty() && g.episode.is_some() {
        // `Show Name/Season 1/S01E02.mkv`: the folders carry the title.
        let folder = path
            .ancestors()
            .skip(1)
            .filter_map(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .find(|n| !is_season_folder(n))?;
        let show = parse(&folder);
        g.title = show.title;
        g.year = show.year;
    }
    g.title.chars().any(char::is_alphanumeric).then_some(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(p: &str) -> (String, Option<u16>, Option<(u32, u32)>) {
        let g = guess(Path::new(p)).unwrap();
        (g.title, g.year, g.episode)
    }

    #[test]
    fn movies() {
        assert_eq!(g("Inception.2010.1080p.BluRay.x264-GRP.mkv"), ("Inception".into(), Some(2010), None));
        assert_eq!(g("The Long Road (2019) [1080p].mp4"), ("The Long Road".into(), Some(2019), None));
        assert_eq!(g("[Site] Dangal_2016_Hindi_720p.mkv"), ("Dangal".into(), Some(2016), None));
        assert_eq!(g("Spider-Man.No.Way.Home.2160p.WEB-DL.mkv").0, "Spider-Man No Way Home");
        assert_eq!(g("Plain Name.mkv"), ("Plain Name".into(), None, None));
    }

    #[test]
    fn numbers_in_titles() {
        assert_eq!(g("1917.mkv"), ("1917".into(), None, None));
        assert_eq!(g("1917.2019.mkv"), ("1917".into(), Some(2019), None));
        assert_eq!(g("2012 (2009).mkv"), ("2012".into(), Some(2009), None));
        assert_eq!(g("Blade.Runner.2049.2017.1080p.mkv"), ("Blade Runner 2049".into(), Some(2017), None));
        assert_eq!(g("Blade Runner 2049.mkv"), ("Blade Runner 2049".into(), None, None));
        assert_eq!(g("2001.A.Space.Odyssey.1968.mkv"), ("2001 A Space Odyssey".into(), Some(1968), None));
    }

    #[test]
    fn episodes() {
        assert_eq!(g("Breaking.Bad.S01E02.720p.mkv"), ("Breaking Bad".into(), None, Some((1, 2))));
        assert_eq!(g("Breaking Bad - 1x02 - Cat's in the Bag.mkv"), ("Breaking Bad".into(), None, Some((1, 2))));
        assert_eq!(g("Doctor Who 2005 s03e10e11.mkv"), ("Doctor Who".into(), Some(2005), Some((3, 10))));
        assert_eq!(g("Show Name S02 E05.mkv"), ("Show Name".into(), None, Some((2, 5))));
        assert_eq!(g("Show Season 2 Episode 5.mkv"), ("Show".into(), None, Some((2, 5))));
        assert_eq!(g("Clip 1920x1080.mkv").2, None);
    }

    #[test]
    fn show_name_from_folders() {
        assert_eq!(g("TV/Breaking Bad (2008)/Season 1/S01E02.mkv"), ("Breaking Bad".into(), Some(2008), Some((1, 2))));
        assert_eq!(g("TV/The Office/S02/S02E03 - The Fire.mkv"), ("The Office".into(), None, Some((2, 3))));
    }

    #[test]
    fn names_without_a_title() {
        assert_eq!(guess(Path::new("[abc].mkv")), None);
        assert_eq!(guess(Path::new("---.mkv")), None);
    }
}

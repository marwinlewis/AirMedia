//! Movie and show information for library items, looked up online by file name. One background
//! thread does the network work; answers are kept in `<config>/online_info.json` and pictures in
//! `<config>/online_art`, so every title is fetched once. Only the title, year and season/episode
//! guessed from the name leave the machine, and a private window never looks anything up.

pub mod cinemeta;
pub mod guess;

use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Without a season/episode in its name, only a feature-length video is looked up by itself, so
/// phone clips and home videos are never sent anywhere.
const MIN_FEATURE_SECS: f64 = 40.0 * 60.0;
/// Unknown titles are tried again after this long; new releases get added.
const RETRY_NOT_FOUND_SECS: u64 = 7 * 24 * 3600;
/// Pause after a network error, e.g. while offline.
const RETRY_ERROR: Duration = Duration::from_secs(120);
const SAVE_INTERVAL: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_JSON_BYTES: u64 = 8 << 20;
const MAX_IMAGE_BYTES: u64 = 12 << 20;
const MAX_CACHED_DOCS: usize = 24;
const IMAGE_WIDTH: u32 = 1280;

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Episode {
    pub season: u32,
    pub number: u32,
    pub name: String,
    pub overview: String,
}

impl Episode {
    pub fn label(&self) -> String {
        format!("S{} E{}", self.season, self.number)
    }
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TitleInfo {
    pub imdb_id: String,
    pub is_series: bool,
    /// The movie or the show.
    pub name: String,
    /// `2010`, or a range for shows.
    pub year: String,
    pub overview: String,
    pub genres: Vec<String>,
    pub rating: Option<String>,
    pub runtime: Option<String>,
    pub directors: Vec<String>,
    pub cast: Vec<String>,
    pub episode: Option<Episode>,
    /// Where pictures can be downloaded, best first.
    #[serde(skip)]
    pub images: Vec<String>,
    /// File name inside the picture folder.
    pub image_file: Option<String>,
}

impl TitleInfo {
    /// `Breaking Bad · S1 E1 · Pilot`, or just the name for movies.
    pub fn full_title(&self) -> String {
        let mut parts = vec![self.name.clone()];
        if let Some(e) = &self.episode {
            parts.push(e.label());
            if !e.name.is_empty() {
                parts.push(e.name.clone());
            }
        }
        parts.join(" \u{00b7} ")
    }

    /// The episode's plot when there is one, else the title's.
    pub fn plot(&self) -> &str {
        self.episode.as_ref().map(|e| e.overview.as_str()).filter(|o| !o.is_empty()).unwrap_or(&self.overview)
    }

    pub fn imdb_url(&self) -> String {
        format!("https://www.imdb.com/title/{}/", self.imdb_id)
    }

    /// Everything about the title the library search should find it by.
    pub fn search_text(&self) -> String {
        let mut s = self.full_title();
        for part in self.genres.iter().chain(&self.directors).chain(&self.cast) {
            s.push(' ');
            s.push_str(part);
        }
        s.to_lowercase()
    }
}

/// A search result the user can pick.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub is_series: bool,
    pub name: String,
    pub year: Option<u16>,
}

impl Candidate {
    pub fn label(&self) -> String {
        let year = self.year.map(|y| format!(" ({y})")).unwrap_or_default();
        format!("{}{year} \u{00b7} {}", self.name, if self.is_series { "TV show" } else { "Movie" })
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Record {
    Found(Box<TitleInfo>),
    NotFound { checked_unix: u64 },
    /// The user removed the info; don't look it up again.
    Removed,
}

enum Job {
    Lookup { path: PathBuf, guess: guess::Guess },
    Fetch { path: PathBuf, candidate: Candidate },
    Search { path: PathBuf, query: String },
}

enum Msg {
    Info { path: PathBuf, result: Result<Option<Box<TitleInfo>>, String> },
    Results { path: PathBuf, result: Result<Vec<Candidate>, String> },
}

/// The "find the right title" panel of the details view.
pub struct TitleSearch {
    pub path: PathBuf,
    pub query: String,
    pub busy: bool,
    pub results: Option<Result<Vec<Candidate>, String>>,
}

pub struct OnlineInfo {
    /// Look up titles as they appear (the user's preference).
    pub auto: bool,
    private: bool,
    store_path: Option<PathBuf>,
    records: HashMap<String, Record>,
    dirty: bool,
    last_save: Instant,
    /// Paths whose info changed since the last [`Self::poll`].
    changed: Vec<PathBuf>,
    in_flight: HashSet<PathBuf>,
    failed: HashMap<PathBuf, Instant>,
    pub search: Option<TitleSearch>,
    /// Background lookups, and jobs the user is waiting for, which go first.
    jobs: Option<(Sender<Job>, Sender<Job>)>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn art_dir() -> Option<PathBuf> {
    crate::persistence::config_dir().map(|d| d.join("online_art"))
}

impl OnlineInfo {
    /// `private` windows neither read, write nor request anything.
    pub fn new(private: bool) -> Self {
        let store_path = if private { None } else { crate::persistence::config_dir().map(|d| d.join("online_info.json")) };
        let records: HashMap<String, Record> = store_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(crate::persistence::strip_bom(&s)).ok())
            .unwrap_or_default();
        let changed = records.iter().filter(|(_, r)| matches!(r, Record::Found(_))).map(|(k, _)| PathBuf::from(k)).collect();
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            auto: true,
            private,
            store_path,
            records,
            dirty: false,
            last_save: Instant::now(),
            changed,
            in_flight: HashSet::new(),
            failed: HashMap::new(),
            search: None,
            jobs: None,
            tx,
            rx,
        }
    }

    /// Whether lookups are possible at all in this window.
    pub fn available(&self) -> bool {
        !self.private
    }

    pub fn info(&self, path: &Path) -> Option<&TitleInfo> {
        match self.records.get(path.to_string_lossy().as_ref()) {
            Some(Record::Found(info)) => Some(info),
            _ => None,
        }
    }

    /// The downloaded picture for `path`.
    pub fn image(&self, path: &Path) -> Option<PathBuf> {
        Some(art_dir()?.join(self.info(path)?.image_file.as_ref()?))
    }

    pub fn is_busy(&self, path: &Path) -> bool {
        self.in_flight.contains(path)
    }

    /// Whether `path` should be looked up without being asked to.
    fn wants_lookup(&self, path: &Path, duration_secs: f64) -> Option<guess::Guess> {
        if self.private || !self.auto || crate::media::is_url(path) || self.in_flight.contains(path) {
            return None;
        }
        match self.records.get(path.to_string_lossy().as_ref()) {
            Some(Record::NotFound { checked_unix }) if now_unix().saturating_sub(*checked_unix) >= RETRY_NOT_FOUND_SECS => {}
            Some(_) => return None,
            None => {}
        }
        if self.failed.get(path).is_some_and(|t| t.elapsed() < RETRY_ERROR) {
            return None;
        }
        guess::guess(path).filter(|g| g.episode.is_some() || duration_secs >= MIN_FEATURE_SECS)
    }

    /// Call for every video on screen; cheap when there is nothing to do.
    pub fn request(&mut self, path: &Path, duration_secs: Option<f64>) {
        if let Some(guess) = self.wants_lookup(path, duration_secs.unwrap_or(0.0)) {
            self.in_flight.insert(path.to_path_buf());
            self.send(Job::Lookup { path: path.to_path_buf(), guess }, false);
        }
    }

    fn send(&mut self, job: Job, urgent: bool) {
        if let Some((background, user)) = &self.jobs {
            let _ = if urgent { user.send(job) } else { background.send(job) };
        }
    }

    /// Opens the search panel for `path`, filled with the best guess.
    pub fn open_search(&mut self, path: &Path) {
        let query = guess::guess(path).map(|g| g.title).unwrap_or_default();
        self.search = Some(TitleSearch { path: path.to_path_buf(), query, busy: false, results: None });
        self.run_search();
    }

    pub fn run_search(&mut self) {
        let available = self.available();
        let Some(s) = &mut self.search else { return };
        let query = s.query.trim().to_string();
        if query.is_empty() || !available {
            return;
        }
        s.busy = true;
        let path = s.path.clone();
        self.send(Job::Search { path, query }, true);
    }

    /// Uses `candidate` for `path`, replacing whatever was matched before.
    pub fn choose(&mut self, path: &Path, candidate: Candidate) {
        self.search = None;
        if self.available() {
            self.in_flight.insert(path.to_path_buf());
            self.send(Job::Fetch { path: path.to_path_buf(), candidate }, true);
        }
    }

    /// Drops a wrong match and keeps it away.
    pub fn remove(&mut self, path: &Path) {
        self.set(path, Some(Record::Removed));
    }

    /// Forgets everything about `path`, including that it was ever looked up.
    pub fn forget(&mut self, path: &Path) {
        self.in_flight.remove(path);
        if self.records.contains_key(path.to_string_lossy().as_ref()) {
            self.set(path, None);
        }
    }

    fn set(&mut self, path: &Path, record: Option<Record>) {
        match record {
            Some(r) => self.records.insert(key(path), r),
            None => self.records.remove(&key(path)),
        };
        self.dirty = true;
        self.changed.push(path.to_path_buf());
    }

    /// Takes in finished lookups. Returns the paths whose info (and picture) changed.
    pub fn poll(&mut self, ctx: &egui::Context) -> Vec<PathBuf> {
        if self.jobs.is_none() && !self.private {
            let (background, background_rx) = crossbeam_channel::unbounded();
            let (user, user_rx) = crossbeam_channel::unbounded();
            let (tx, ctx) = (self.tx.clone(), ctx.clone());
            let spawned = std::thread::Builder::new()
                .name("online-info".into())
                .spawn(move || worker(background_rx, user_rx, tx, ctx));
            if spawned.is_ok() {
                self.jobs = Some((background, user));
            }
        }
        while let Ok(msg) = self.rx.try_recv() {
            self.receive(msg);
        }
        if self.dirty {
            // Bursts of results are written together.
            if self.in_flight.is_empty() || self.last_save.elapsed() >= SAVE_INTERVAL {
                self.save();
            }
        }
        std::mem::take(&mut self.changed)
    }

    fn receive(&mut self, msg: Msg) {
        match msg {
            Msg::Info { path, result } => {
                // Forgotten while the answer was on its way.
                if !self.in_flight.remove(&path) {
                    return;
                }
                match result {
                    Ok(Some(info)) => {
                        self.failed.remove(&path);
                        self.set(&path, Some(Record::Found(info)));
                    }
                    Ok(None) => self.set(&path, Some(Record::NotFound { checked_unix: now_unix() })),
                    Err(e) => {
                        log::info!("title lookup failed: {e}");
                        self.failed.insert(path, Instant::now());
                    }
                }
            }
            Msg::Results { path, result } => {
                if let Some(s) = self.search.as_mut().filter(|s| s.path == path) {
                    s.busy = false;
                    s.results = Some(result);
                }
            }
        }
    }

    fn save(&mut self) {
        self.dirty = false;
        self.last_save = Instant::now();
        let Some(path) = &self.store_path else { return };
        if let Ok(json) = serde_json::to_string(&self.records) {
            if let Err(e) = crate::persistence::write_atomic(path, &json) {
                log::warn!("cannot save {}: {e}", path.display());
            }
        }
    }
}

impl Drop for OnlineInfo {
    fn drop(&mut self) {
        if self.dirty {
            self.save();
        }
    }
}

/// HTTP client that remembers recent documents, so a season's episodes share one download.
pub struct Http {
    agent: ureq::Agent,
    docs: HashMap<String, Option<Value>>,
}

impl Default for Http {
    fn default() -> Self {
        Self { agent: crate::update::agent(), docs: HashMap::new() }
    }
}

impl Http {
    fn get(&self, url: &str, limit: u64) -> Result<Option<Vec<u8>>, String> {
        let request = self.agent.get(url).config().timeout_global(Some(REQUEST_TIMEOUT)).build();
        match request.call() {
            Ok(mut resp) => resp.body_mut().with_config().limit(limit).read_to_vec().map(Some).map_err(|e| e.to_string()),
            Err(ureq::Error::StatusCode(404)) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn json(&mut self, url: &str) -> Result<Option<Value>, String> {
        if let Some(doc) = self.docs.get(url) {
            return Ok(doc.clone());
        }
        let doc = match self.get(url, MAX_JSON_BYTES)? {
            Some(bytes) => Some(serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string())?),
            None => None,
        };
        if self.docs.len() >= MAX_CACHED_DOCS {
            self.docs.clear();
        }
        self.docs.insert(url.to_string(), doc.clone());
        Ok(doc)
    }

    /// Stores the first picture that loads as `<name>.jpg` in `dir`.
    fn picture(&self, urls: &[String], dir: &Path, name: &str) -> Option<String> {
        let file = format!("{name}.jpg");
        let target = dir.join(&file);
        if target.is_file() {
            return Some(file);
        }
        std::fs::create_dir_all(dir).ok()?;
        for url in urls {
            let Ok(Some(bytes)) = self.get(url, MAX_IMAGE_BYTES) else { continue };
            let Ok(img) = image::load_from_memory(&bytes) else { continue };
            let img = if img.width() > IMAGE_WIDTH { img.thumbnail(IMAGE_WIDTH, IMAGE_WIDTH) } else { img };
            let tmp = target.with_extension("tmp");
            if img.to_rgb8().save_with_format(&tmp, image::ImageFormat::Jpeg).is_ok() && std::fs::rename(&tmp, &target).is_ok() {
                return Some(file);
            }
            let _ = std::fs::remove_file(&tmp);
        }
        None
    }
}

fn worker(background: Receiver<Job>, user: Receiver<Job>, tx: Sender<Msg>, ctx: egui::Context) {
    let mut http = Http::default();
    let dir = art_dir();
    if let Some(dir) = &dir {
        crate::ui::artwork::trim_cache(dir);
    }
    loop {
        // Ends when the app drops its side of the channels.
        let job = crossbeam_channel::select_biased! {
            recv(user) -> j => j,
            recv(background) -> j => j,
        };
        let Ok(job) = job else { return };
        let with_picture = |http: &Http, found: Result<Option<TitleInfo>, String>| {
            found.map(|info| {
                info.map(|mut info| {
                    let name = match &info.episode {
                        Some(e) => format!("{}-{}-{}", info.imdb_id, e.season, e.number),
                        None => info.imdb_id.clone(),
                    };
                    info.image_file = dir.as_ref().and_then(|d| http.picture(&info.images, d, &name));
                    Box::new(info)
                })
            })
        };
        let msg = match job {
            Job::Lookup { path, guess } => {
                let found = cinemeta::lookup(&guess, &mut |u| http.json(u));
                Msg::Info { path, result: with_picture(&http, found) }
            }
            Job::Fetch { path, candidate } => {
                let episode = guess::guess(&path).and_then(|g| g.episode);
                let found = cinemeta::details(&candidate, episode, &mut |u| http.json(u)).map(Some);
                Msg::Info { path, result: with_picture(&http, found) }
            }
            Job::Search { path, query } => {
                let result = cinemeta::search(&query, &mut |u| http.json(u));
                Msg::Results { path, result }
            }
        };
        if tx.send(msg).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A service that touches neither the disk nor the network.
    fn offline(private: bool) -> OnlineInfo {
        let mut o = OnlineInfo::new(true);
        o.private = private;
        o
    }

    fn found(name: &str) -> TitleInfo {
        TitleInfo { imdb_id: "tt1375666".into(), name: name.into(), ..Default::default() }
    }

    const LONG: f64 = 2.0 * 3600.0;

    #[test]
    fn only_features_and_episodes_are_looked_up() {
        let o = offline(false);
        assert!(o.wants_lookup(Path::new("Inception 2010.mkv"), LONG).is_some());
        assert!(o.wants_lookup(Path::new("Show S01E01.mkv"), 0.0).is_some());
        assert!(o.wants_lookup(Path::new("Birthday party 2019.mp4"), 300.0).is_none(), "home videos stay private");
        assert!(o.wants_lookup(Path::new("https://example.com/Inception.mkv"), LONG).is_none());
    }

    #[test]
    fn private_windows_and_the_preference_stop_lookups() {
        assert!(offline(true).wants_lookup(Path::new("Inception 2010.mkv"), LONG).is_none());
        let mut o = offline(false);
        o.auto = false;
        assert!(o.wants_lookup(Path::new("Inception 2010.mkv"), LONG).is_none());
    }

    #[test]
    fn answers_are_remembered() {
        let mut o = offline(false);
        let p = PathBuf::from("Inception 2010.mkv");
        o.in_flight.insert(p.clone());
        o.receive(Msg::Info { path: p.clone(), result: Ok(Some(Box::new(found("Inception")))) });
        assert_eq!(o.info(&p).unwrap().name, "Inception");
        assert!(o.wants_lookup(&p, LONG).is_none());

        o.remove(&p);
        assert!(o.info(&p).is_none());
        assert!(o.wants_lookup(&p, LONG).is_none(), "a removed match must not come back");

        o.forget(&p);
        assert!(o.wants_lookup(&p, LONG).is_some());
    }

    #[test]
    fn unknown_titles_and_errors_are_retried_later() {
        let mut o = offline(false);
        let p = PathBuf::from("Inception 2010.mkv");
        o.in_flight.insert(p.clone());
        o.receive(Msg::Info { path: p.clone(), result: Ok(None) });
        assert!(o.wants_lookup(&p, LONG).is_none());
        o.set(&p, Some(Record::NotFound { checked_unix: now_unix() - RETRY_NOT_FOUND_SECS }));
        assert!(o.wants_lookup(&p, LONG).is_some());

        o.in_flight.insert(p.clone());
        o.receive(Msg::Info { path: p.clone(), result: Err("offline".into()) });
        assert!(o.wants_lookup(&p, LONG).is_none(), "no hammering while offline");
    }

    #[test]
    fn answers_for_forgotten_files_are_dropped() {
        let mut o = offline(false);
        let p = PathBuf::from("Inception 2010.mkv");
        o.in_flight.insert(p.clone());
        o.forget(&p);
        o.receive(Msg::Info { path: p.clone(), result: Ok(Some(Box::new(found("Inception")))) });
        assert!(o.info(&p).is_none());
    }

    #[test]
    fn records_survive_a_round_trip() {
        let mut records = HashMap::new();
        records.insert("a".to_string(), Record::Found(Box::new(found("Inception"))));
        records.insert("b".to_string(), Record::NotFound { checked_unix: 5 });
        records.insert("c".to_string(), Record::Removed);
        let back: HashMap<String, Record> = serde_json::from_str(&serde_json::to_string(&records).unwrap()).unwrap();
        assert!(matches!(&back["a"], Record::Found(i) if i.name == "Inception"));
        assert!(matches!(back["b"], Record::NotFound { checked_unix: 5 }));
        assert!(matches!(back["c"], Record::Removed));
    }
}

//! Cached mpv state, filled from observed properties by `Mpv::pump_events`.

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub lang: String,
    pub selected: bool,
    pub external: bool,
    pub codec: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PerfStats {
    pub est_vf_fps: f64,
    pub display_fps: f64,
    pub frame_drops: i64,
    pub decoder_drops: i64,
    pub delayed_frames: i64,
    pub mistimed: i64,
    pub avsync: f64,
    pub vsync_jitter: f64,
    pub hwdec_current: String,
    pub pixfmt: String,
    /// `"<gamma>/<primaries>"` of the current video params.
    pub gamma_primaries: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MpvState {
    pub time_pos: f64,
    pub duration: f64,
    pub paused: bool,
    pub eof: bool,
    pub speed: f64,
    pub volume: f64,
    pub muted: bool,
    /// Filled from `track-list`.
    pub tracks: Vec<Track>,
    /// Incremented on every `file-loaded` event.
    pub file_loaded_seq: u64,
    /// Message of the last `end-file` with an error reason, until taken.
    pub end_error: Option<String>,
    pub video_w: u32,
    pub video_h: u32,
    pub stats: PerfStats,
}

impl Default for MpvState {
    fn default() -> Self {
        Self {
            time_pos: 0.0,
            duration: 0.0,
            paused: false,
            eof: false,
            speed: 1.0,
            volume: 100.0,
            muted: false,
            tracks: Vec::new(),
            file_loaded_seq: 0,
            end_error: None,
            video_w: 0,
            video_h: 0,
            stats: PerfStats::default(),
        }
    }
}

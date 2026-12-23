pub mod clip_export;
pub mod dependency;
pub mod hwaccel;
pub mod lang;
pub mod mpv;
pub mod probe;
pub mod subtitle;

pub use clip_export::{show_in_folder, ClipExportJob, ClipExportPoll};

pub use hwaccel::HwAccelMode;

use crate::ui::canvas::AspectRatioMode;
use mpv::{build_headless_options, build_init_options, Mpv, PlaybackPrefs, Track};
use probe::MediaInfo;
use subtitle::SubtitleTrack;

pub use dependency::{
    check_dependencies, locate_binary, resolve_binary_path, CodecDownloader, CodecLocation,
    DependencyStatus, DownloadState,
};

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Largest frame edge accepted from container metadata. Anything larger is treated as a
/// corrupt or malicious header instead of allocating a multi-gigabyte frame buffer.
pub const MAX_VIDEO_DIMENSION: u32 = 8192;

/// Protocols ffmpeg may use while reading a local file. Keeps crafted playlists/containers
/// (HLS, concat, ...) from reaching out to the network.
const LOCAL_PROTOCOLS: &str = "file,crypto,data";
/// Protocols allowed for user-entered network streams. `file` is deliberately excluded so a
/// remote manifest cannot point ffmpeg at local files.
const NETWORK_PROTOCOLS: &str = "http,https,tcp,tls,crypto,data,hls,rtmp,rtmps,rtsp,udp,rtp,srtp";
/// Network read timeout handed to ffmpeg, in microseconds.
const NETWORK_TIMEOUT_US: &str = "10000000";

/// Returns true when `input` looks like a `scheme://` URL rather than a filesystem path.
pub fn is_url(input: &Path) -> bool {
    let s = input.to_string_lossy();
    match s.find("://") {
        Some(i) if i >= 2 => s[..i]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.'),
        _ => false,
    }
}

/// Input options for every ffmpeg/ffprobe invocation: a protocol whitelist, a network timeout
/// for streams, and an explicit `-i` so inputs starting with `-` are never parsed as options.
/// Local paths are made absolute so a relative name like `concat:a|b` stays a plain file.
pub fn ffmpeg_input_args(input: &Path) -> Vec<String> {
    let mut args = Vec::with_capacity(6);
    let input_str = if is_url(input) {
        args.extend([
            "-protocol_whitelist".to_string(),
            NETWORK_PROTOCOLS.to_string(),
            "-rw_timeout".to_string(),
            NETWORK_TIMEOUT_US.to_string(),
        ]);
        input.to_string_lossy().to_string()
    } else {
        args.extend(["-protocol_whitelist".to_string(), LOCAL_PROTOCOLS.to_string()]);
        std::path::absolute(input)
            .unwrap_or_else(|_| input.to_path_buf())
            .to_string_lossy()
            .to_string()
    };
    args.push("-i".to_string());
    args.push(input_str);
    args
}

/// Runs `cmd` capturing stdout, killing it if it has not exited within `timeout`.
pub fn output_with_timeout(mut cmd: Command, timeout: Duration) -> Result<Output, String> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stdout.as_mut() {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stderr.as_mut() {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out after {}s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(e.to_string()),
        }
    };

    Ok(Output {
        status,
        stdout: out_reader.join().unwrap_or_default(),
        stderr: err_reader.join().unwrap_or_default(),
    })
}

/// Octave-band centre frequencies for the 10-band equalizer.
pub const EQ_BANDS_HZ: [u32; 10] = [31, 63, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

/// Builds an ffmpeg audio filter chain for the equalizer, or `None` when it would be a no-op.
pub fn equalizer_filter(preamp_db: f32, gains_db: &[f32; 10]) -> Option<String> {
    let mut parts = Vec::new();
    if preamp_db.abs() >= 0.05 {
        parts.push(format!("volume={preamp_db:.1}dB"));
    }
    for (hz, gain) in EQ_BANDS_HZ.iter().zip(gains_db) {
        if gain.abs() >= 0.05 {
            parts.push(format!("equalizer=f={hz}:t=o:w=1:g={gain:.1}"));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(","))
    }
}

/// Builds an ffmpeg `eq` video filter, or `None` when every value is at its default.
pub fn video_adjust_filter(brightness: f32, contrast: f32, saturation: f32, gamma: f32) -> Option<String> {
    let is_default = brightness.abs() < 0.005
        && (contrast - 1.0).abs() < 0.005
        && (saturation - 1.0).abs() < 0.005
        && (gamma - 1.0).abs() < 0.005;
    if is_default {
        None
    } else {
        Some(format!(
            "eq=brightness={brightness:.3}:contrast={contrast:.3}:saturation={saturation:.3}:gamma={gamma:.3}"
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ScreenshotFormat {
    #[default]
    Jpg,
    Png,
    Bmp,
}

impl ScreenshotFormat {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Jpg => "jpg",
            Self::Png => "png",
            Self::Bmp => "bmp",
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Jpg => "JPEG (.jpg)",
            Self::Png => "PNG (.png)",
            Self::Bmp => "BMP (.bmp)",
        }
    }

    pub const ALL: [ScreenshotFormat; 3] = [
        ScreenshotFormat::Jpg,
        ScreenshotFormat::Png,
        ScreenshotFormat::Bmp,
    ];
}

pub fn default_pictures_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let p = PathBuf::from(profile).join("Pictures");
            if p.exists() || std::fs::create_dir_all(&p).is_ok() {
                return p;
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(home) = std::env::var("HOME") {
            let p = PathBuf::from(home).join("Pictures");
            if p.exists() || std::fs::create_dir_all(&p).is_ok() {
                return p;
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn create_hidden_command(program: &str) -> Command {
    let resolved = resolve_binary_path(program);
    #[allow(unused_mut)]
    let mut cmd = Command::new(resolved);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Wraps an ffmpeg audio filter chain for mpv's `af` property.
pub fn mpv_af_value(filter: Option<&str>) -> String {
    match filter {
        Some(f) if !f.is_empty() => format!("lavfi=[{f}]"),
        _ => String::new(),
    }
}

/// mpv-native colour adjustments, each in mpv's -100..=100 range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VideoAdjust {
    pub brightness: i64,
    pub contrast: i64,
    pub saturation: i64,
    pub gamma: i64,
}

/// Splits an ffmpeg video filter chain into the `eq` colour adjustment (mapped to mpv's native
/// brightness/contrast/saturation/gamma, which keeps hardware decoding zero-copy) and the
/// remaining filters, wrapped for mpv's `vf` property as `lavfi=[...]`.
pub fn translate_video_filter(filter: Option<&str>) -> (VideoAdjust, String) {
    let mut adjust = VideoAdjust::default();
    let mut rest: Vec<&str> = Vec::new();
    for part in filter.unwrap_or("").split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match part.strip_prefix("eq=") {
            Some(args) => {
                for kv in args.split(':') {
                    let Some((k, v)) = kv.split_once('=') else { continue };
                    let Ok(v) = v.parse::<f64>() else { continue };
                    let clamp = |x: f64| x.round().clamp(-100.0, 100.0) as i64;
                    match k {
                        "brightness" => adjust.brightness = clamp(v * 100.0),
                        "contrast" => adjust.contrast = clamp((v - 1.0) * 100.0),
                        "saturation" => adjust.saturation = clamp((v - 1.0) * 100.0),
                        // mpv's gamma factor is 8^(value/100).
                        "gamma" if v > 0.0 => adjust.gamma = clamp(100.0 * v.ln() / 8f64.ln()),
                        _ => {}
                    }
                }
            }
            None => rest.push(part),
        }
    }
    let vf = if rest.is_empty() { String::new() } else { format!("lavfi=[{}]", rest.join(",")) };
    (adjust, vf)
}

pub struct MediaPlayer {
    pub current_file: Option<PathBuf>,
    pub media_info: Option<MediaInfo>,
    /// Subtitle tracks as reported by mpv (cues are not kept: mpv renders them).
    pub subtitles: Vec<SubtitleTrack>,
    pub active_subtitle_track: Option<usize>,
    pub subtitle_delay_ms: i64,
    pub active_audio_track: usize,
    /// Language code of the audio track to start with when a file has several (preference).
    pub preferred_audio: Option<String>,
    /// Language the user last switched to; the next files (e.g. episodes) follow it.
    chosen_audio: Option<String>,
    pub duration_secs: f64,
    pub playback_speed: f32,
    pub hw_accel: HwAccelMode,
    pub is_playing: bool,
    /// ffmpeg audio filter chain (equalizer); applied through mpv's `af`.
    pub audio_filter: Option<String>,
    /// ffmpeg video filter chain (colour adjustments); mapped to mpv properties / `vf`.
    pub video_filter: Option<String>,
    aspect_mode: AspectRatioMode,
    subtitle_position: i64,
    /// When the current file was loaded; used to detect media that fails instantly.
    pub playback_started_at: Instant,
    last_error: Option<String>,
    mpv: Option<Mpv>,
    window_id: Option<i64>,
    wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    extra_options: Vec<(String, String)>,
    volume: f32,
    muted: bool,
    audio_delay_ms: i64,
    audio_ids: Vec<i64>,
    sub_ids: Vec<i64>,
    last_tracks: Vec<Track>,
    pending_sidecars: Vec<PathBuf>,
    pending_seek: Option<f64>,
    seen_loaded_seq: u64,
    loaded: bool,
    at_eof: bool,
    time_secs: f64,
    hwdec_current: String,
}

impl Default for MediaPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaPlayer {
    pub fn new() -> Self {
        Self {
            current_file: None,
            media_info: None,
            subtitles: Vec::new(),
            active_subtitle_track: None,
            subtitle_delay_ms: 0,
            active_audio_track: 0,
            preferred_audio: None,
            chosen_audio: None,
            duration_secs: 0.0,
            playback_speed: 1.0,
            hw_accel: HwAccelMode::Auto,
            is_playing: false,
            audio_filter: None,
            video_filter: None,
            aspect_mode: AspectRatioMode::default(),
            subtitle_position: 100,
            playback_started_at: Instant::now(),
            last_error: None,
            mpv: None,
            window_id: None,
            wakeup: None,
            extra_options: Vec::new(),
            volume: 1.0,
            muted: false,
            audio_delay_ms: 0,
            audio_ids: Vec::new(),
            sub_ids: Vec::new(),
            last_tracks: Vec::new(),
            pending_sidecars: Vec::new(),
            pending_seek: None,
            seen_loaded_seq: 0,
            loaded: false,
            at_eof: false,
            time_secs: 0.0,
            hwdec_current: String::new(),
        }
    }

    /// Native window (HWND/XID) mpv should draw into. Must be called before the first load;
    /// without it mpv runs headless (`vo=null`).
    pub fn attach_window(&mut self, wid: i64) {
        if self.mpv.is_some() && self.window_id != Some(wid) {
            log::warn!("attach_window ignored: mpv is already running");
            return;
        }
        self.window_id = Some(wid);
    }

    /// Called from an mpv thread when events are pending (e.g. `ctx.request_repaint()`).
    pub fn set_wakeup(&mut self, f: Arc<dyn Fn() + Send + Sync>) {
        if let Some(m) = &self.mpv {
            let f2 = f.clone();
            m.set_wakeup(Box::new(move || f2()));
        }
        self.wakeup = Some(f);
    }

    /// Extra mpv option applied when the engine is created (e.g. `ao=null` in tests).
    pub fn set_init_option(&mut self, key: &str, value: &str) {
        self.extra_options.push((key.to_string(), value.to_string()));
    }

    /// Whether the engine could be created (libmpv found). Creates it on first call.
    pub fn engine_available(&mut self) -> Result<(), String> {
        self.ensure_mpv().map(|_| ())
    }

    /// Live perf counters from mpv (for the P3 overlay).
    pub fn perf_stats(&self) -> Option<mpv::PerfStats> {
        self.mpv.as_ref().map(|m| m.state().stats)
    }

    fn ensure_mpv(&mut self) -> Result<&Mpv, String> {
        if self.mpv.is_none() {
            let prefs = PlaybackPrefs { hwdec: self.hw_accel.mpv_value().into(), ..Default::default() };
            let mut opts: Vec<(&str, String)> = match self.window_id {
                Some(w) => build_init_options(&prefs, Some(w)),
                None => build_headless_options(&prefs),
            };
            for (k, v) in &self.extra_options {
                opts.push((k.as_str(), v.clone()));
            }
            mpv::debug_log(&format!("Mpv::new opts: {opts:?}"));
            let mpv = Mpv::new(&opts).map_err(|e| {
                mpv::debug_log(&format!("Mpv::new error: {e}"));
                format!("Playback engine unavailable: {e}")
            })?;
            if let Some(f) = &self.wakeup {
                let f = f.clone();
                mpv.set_wakeup(Box::new(move || f()));
            }
            let _ = mpv.set("volume", (self.volume * 100.0) as f64);
            let _ = mpv.set("mute", self.muted);
            if (self.playback_speed - 1.0).abs() > f32::EPSILON {
                let _ = mpv.set("speed", self.playback_speed as f64);
            }
            if self.audio_delay_ms != 0 {
                let _ = mpv.set("audio-delay", self.audio_delay_ms as f64 / 1000.0);
            }
            self.mpv = Some(mpv);
            self.apply_audio_filter();
            self.apply_video_filter();
            self.apply_aspect_mode();
            self.apply_subtitle_position();
        }
        Ok(self.mpv.as_ref().expect("mpv created above"))
    }

    fn apply_audio_filter(&self) {
        if let Some(m) = &self.mpv {
            let _ = m.set("af", mpv_af_value(self.audio_filter.as_deref()));
        }
    }

    /// How the picture is fitted into the video area. Cheap to call every frame.
    pub fn set_aspect_mode(&mut self, mode: AspectRatioMode) {
        if self.aspect_mode != mode {
            self.aspect_mode = mode;
            self.apply_aspect_mode();
        }
    }

    /// Vertical subtitle position in percent (100 = bottom), so they can clear visible controls.
    pub fn set_subtitle_position(&mut self, percent: i64) {
        if self.subtitle_position != percent {
            self.subtitle_position = percent;
            self.apply_subtitle_position();
        }
    }

    fn apply_subtitle_position(&self) {
        if let Some(m) = &self.mpv {
            let _ = m.set("sub-pos", self.subtitle_position as f64);
        }
    }

    fn apply_aspect_mode(&self) {
        if let Some(m) = &self.mpv {
            let (aspect, keep, panscan, unscaled) = self.aspect_mode.mpv_values();
            let _ = m.set("video-aspect-override", aspect.to_string());
            let _ = m.set("keepaspect", keep);
            let _ = m.set("panscan", panscan);
            let _ = m.set("video-unscaled", unscaled.to_string());
        }
    }

    fn apply_video_filter(&self) {
        if let Some(m) = &self.mpv {
            let (adj, vf) = translate_video_filter(self.video_filter.as_deref());
            let _ = m.set("brightness", adj.brightness);
            let _ = m.set("contrast", adj.contrast);
            let _ = m.set("saturation", adj.saturation);
            let _ = m.set("gamma", adj.gamma);
            let _ = m.set("vf", vf);
        }
    }

    /// Returns (and clears) the most recent load/playback error, for the UI to show.
    pub fn take_error(&mut self) -> Option<String> {
        self.last_error.take()
    }

    pub fn load_file<P: AsRef<Path>>(&mut self, path: P) -> Result<(), String> {
        let path_buf = path.as_ref().to_path_buf();
        let result = self.load_file_inner(path_buf.clone());
        mpv::debug_log(&format!("load_file({}) -> {:?}", path_buf.display(), result));
        if let Err(e) = &result {
            // Don't keep playing the previous file under the new playlist selection.
            self.unload();
            let name = path_buf
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path_buf.to_string_lossy().to_string());
            self.last_error = Some(format!("Cannot open {name}: {e}"));
        }
        result
    }

    fn load_file_inner(&mut self, path_buf: PathBuf) -> Result<(), String> {
        let info = MediaInfo::probe(&path_buf)?;
        info.validate()?;
        self.ensure_mpv()?;

        self.current_file = Some(path_buf.clone());
        self.duration_secs = info.duration_seconds();
        self.media_info = Some(info);
        self.subtitles.clear();
        self.sub_ids.clear();
        self.audio_ids.clear();
        self.last_tracks.clear();
        self.active_subtitle_track = None;
        self.active_audio_track = 0;
        self.loaded = false;
        self.at_eof = false;
        self.time_secs = 0.0;
        self.pending_seek = None;
        self.pending_sidecars =
            if is_url(&path_buf) { Vec::new() } else { subtitle::find_sidecar_subtitles(&path_buf) };

        let target = if is_url(&path_buf) {
            path_buf.to_string_lossy().to_string()
        } else {
            std::path::absolute(&path_buf).unwrap_or(path_buf).to_string_lossy().to_string()
        };
        let mpv = self.mpv.as_ref().expect("ensure_mpv succeeded");
        let _ = mpv.set("pause", false);
        let wanted = [&self.chosen_audio, &self.preferred_audio];
        let _ = mpv.set("alang", lang::alang_value(wanted.into_iter().flatten().map(String::as_str)));
        let _ = mpv.set("aid", "auto".to_string());
        let _ = mpv.set("sid", "auto".to_string());
        mpv.command(&["loadfile", &target, "replace"]).map_err(|e| e.to_string())?;
        self.playback_started_at = Instant::now();
        self.is_playing = true;
        Ok(())
    }

    /// Pumps mpv events and mirrors the cached state into the public fields.
    /// Call once per frame (cheap).
    pub fn poll_background(&mut self) {
        self.sync();
    }

    fn sync(&mut self) {
        let Some(mpv) = self.mpv.as_ref() else { return };
        mpv.pump_events();
        let st = mpv.state();

        if st.file_loaded_seq != self.seen_loaded_seq {
            self.seen_loaded_seq = st.file_loaded_seq;
            self.loaded = true;
            let sidecars = std::mem::take(&mut self.pending_sidecars);
            for (i, p) in sidecars.iter().enumerate() {
                let flag = if i == 0 { "select" } else { "auto" };
                if let Err(e) = mpv.command(&["sub-add", &p.to_string_lossy(), flag]) {
                    log::warn!("sub-add {} failed: {e}", p.display());
                }
            }
            // Same default as before: show the first subtitle when nothing else is selected.
            if sidecars.is_empty() && !st.tracks.iter().any(|t| t.kind == "sub" && t.selected) {
                if let Some(t) = st.tracks.iter().find(|t| t.kind == "sub") {
                    let _ = mpv.set("sid", t.id);
                }
            }
            if let Some(t) = self.pending_seek.take() {
                let _ = mpv.command(&["seek", &format!("{t:.3}"), "absolute+exact"]);
            }
        }

        if self.loaded {
            if st.duration > 0.0 {
                self.duration_secs = st.duration;
            }
            self.time_secs = st.time_pos;
        }
        self.at_eof = st.eof;
        self.hwdec_current = st.stats.hwdec_current.clone();

        if st.tracks != self.last_tracks {
            self.last_tracks = st.tracks.clone();
            self.audio_ids.clear();
            self.sub_ids.clear();
            self.subtitles.clear();
            self.active_subtitle_track = None;
            for t in &st.tracks {
                match t.kind.as_str() {
                    "audio" => {
                        if t.selected {
                            self.active_audio_track = self.audio_ids.len();
                        }
                        self.audio_ids.push(t.id);
                    }
                    "sub" => {
                        if t.selected {
                            self.active_subtitle_track = Some(self.sub_ids.len());
                        }
                        let n = self.sub_ids.len() + 1;
                        self.subtitles.push(SubtitleTrack {
                            id: t.id as usize,
                            name: if !t.title.is_empty() {
                                t.title.clone()
                            } else if t.external {
                                "External subtitle".to_string()
                            } else {
                                format!("Track {n}")
                            },
                            language: if !t.lang.is_empty() {
                                t.lang.clone()
                            } else if t.external {
                                "External".to_string()
                            } else {
                                "Unknown".to_string()
                            },
                            is_external: t.external,
                            cues: Vec::new(),
                        });
                        self.sub_ids.push(t.id);
                    }
                    _ => {}
                }
            }
        }

        if let Some(msg) = mpv.take_end_error() {
            let name = self
                .current_file
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            self.last_error = Some(format!("Cannot play {name}: {msg}"));
            self.unload();
        }
    }

    /// True once the current item has played to the end.
    pub fn is_finished(&self) -> bool {
        self.current_file.is_some() && self.loaded && self.at_eof
    }

    /// The decoder actually in use, which differs from `hw_accel` after a software fallback.
    pub fn effective_hw_accel(&self) -> HwAccelMode {
        if self.loaded && self.hwdec_current == "no" {
            HwAccelMode::Software
        } else {
            self.hw_accel
        }
    }

    /// Sets the equalizer filter chain (applied live through mpv's `af`).
    pub fn set_audio_filter(&mut self, filter: Option<String>) {
        if self.audio_filter == filter {
            return;
        }
        self.audio_filter = filter;
        self.apply_audio_filter();
    }

    /// Sets the colour-adjustment filter chain (applied live).
    pub fn set_video_filter(&mut self, filter: Option<String>) {
        if self.video_filter == filter {
            return;
        }
        self.video_filter = filter;
        self.apply_video_filter();
    }

    pub fn toggle_play(&mut self) {
        if self.is_playing {
            self.pause();
        } else {
            self.resume();
        }
    }

    pub fn pause(&mut self) {
        self.is_playing = false;
        if let Some(m) = &self.mpv {
            let _ = m.set("pause", true);
        }
    }

    pub fn resume(&mut self) {
        self.is_playing = true;
        if let Some(m) = &self.mpv {
            let _ = m.set("pause", false);
        }
    }

    pub fn stop(&mut self) {
        self.is_playing = false;
        self.loaded = false;
        self.at_eof = false;
        self.time_secs = 0.0;
        self.pending_seek = None;
        if let Some(m) = &self.mpv {
            let _ = m.command(&["stop"]);
        }
    }

    /// Stops playback and forgets the current file, leaving the player idle.
    pub fn unload(&mut self) {
        self.stop();
        self.current_file = None;
        self.media_info = None;
        self.duration_secs = 0.0;
        self.subtitles.clear();
        self.sub_ids.clear();
        self.audio_ids.clear();
        self.last_tracks.clear();
        self.active_subtitle_track = None;
        self.pending_sidecars.clear();
    }

    fn seek_with(&mut self, target_secs: f64, mode: &str) {
        let max = if self.duration_secs > 0.0 { self.duration_secs } else { f64::MAX };
        let t = target_secs.clamp(0.0, max);
        self.time_secs = t;
        if !self.loaded {
            self.pending_seek = Some(t);
            return;
        }
        if let Some(m) = &self.mpv {
            let _ = m.command(&["seek", &format!("{t:.3}"), mode]);
        }
    }

    /// Frame-accurate seek.
    pub fn seek(&mut self, target_secs: f64) {
        self.seek_with(target_secs, "absolute+exact");
    }

    /// Keyframe seek for scrubbing: fast, lands on the nearest keyframe.
    pub fn seek_fast(&mut self, target_secs: f64) {
        self.seek_with(target_secs, "absolute+keyframes");
    }

    pub fn step_frame(&mut self, forward: bool) {
        if self.is_playing {
            self.pause();
        }
        if !self.loaded {
            return;
        }
        if let Some(m) = &self.mpv {
            let _ = m.command(&[if forward { "frame-step" } else { "frame-back-step" }]);
        }
    }

    pub fn set_speed(&mut self, speed: f32) {
        let speed = speed.clamp(0.25, 3.0);
        self.playback_speed = speed;
        if let Some(m) = &self.mpv {
            let _ = m.set("speed", speed as f64);
        }
    }

    pub fn set_hw_accel(&mut self, mode: HwAccelMode) {
        self.hw_accel = mode;
        if let Some(m) = &self.mpv {
            let _ = m.set("hwdec", mode.mpv_value().to_string());
        }
    }

    pub fn set_volume(&mut self, vol: f32) {
        self.volume = vol.clamp(0.0, 2.0);
        if let Some(m) = &self.mpv {
            let _ = m.set("volume", (self.volume * 100.0) as f64);
        }
    }

    pub fn get_volume(&self) -> f32 {
        self.volume
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        if let Some(m) = &self.mpv {
            let _ = m.set("mute", self.muted);
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn set_audio_delay(&mut self, delay_ms: i64) {
        self.audio_delay_ms = delay_ms;
        if let Some(m) = &self.mpv {
            let _ = m.set("audio-delay", delay_ms as f64 / 1000.0);
        }
    }

    pub fn get_audio_delay(&self) -> i64 {
        self.audio_delay_ms
    }

    pub fn set_subtitle_delay(&mut self, delay_ms: i64) {
        self.subtitle_delay_ms = delay_ms;
        if let Some(m) = &self.mpv {
            let _ = m.set("sub-delay", delay_ms as f64 / 1000.0);
        }
    }

    pub fn get_subtitle_delay(&self) -> i64 {
        self.subtitle_delay_ms
    }

    pub fn load_external_subtitle<P: AsRef<Path>>(&mut self, path: P) -> Result<(), String> {
        let path = path.as_ref();
        let result = if !path.is_file() {
            Err(format!("Subtitle file not found: {}", path.display()))
        } else if self.mpv.is_none() || !self.loaded {
            Err("Open a video before loading subtitles".to_string())
        } else {
            self.mpv
                .as_ref()
                .expect("checked above")
                .command(&["sub-add", &path.to_string_lossy(), "select"])
                .map_err(|e| format!("Failed to load subtitle: {e}"))
        };
        result.inspect_err(|e| self.last_error = Some(e.clone()))
    }

    /// Sets the language files start in from now on; replaces an earlier manual choice.
    pub fn set_preferred_audio(&mut self, code: Option<String>) {
        self.preferred_audio = code;
        self.chosen_audio = None;
    }

    /// Labels of the audio tracks, in the order [`Self::select_audio_track`] counts them.
    pub fn audio_track_labels(&self) -> Vec<String> {
        let streams = self.media_info.as_ref().map(|i| i.audio_streams()).unwrap_or_default();
        streams.iter().enumerate().map(|(i, s)| lang::audio_label(s, i)).collect()
    }

    /// Switches to the next audio track and returns its label; `None` when there is no other.
    pub fn cycle_audio_track(&mut self) -> Option<String> {
        let labels = self.audio_track_labels();
        if labels.len() < 2 {
            return None;
        }
        let next = (self.active_audio_track + 1) % labels.len();
        self.select_audio_track(next);
        labels.into_iter().nth(next)
    }

    pub fn select_audio_track(&mut self, track_idx: usize) {
        self.active_audio_track = track_idx;
        let streams = self.media_info.as_ref().map(|i| i.audio_streams()).unwrap_or_default();
        if let Some(code) = streams.get(track_idx).and_then(|s| lang::stream_language(s)) {
            self.chosen_audio = Some(code.to_string());
        }
        // Audio ids come from the track list; before it arrives mpv numbers them from 1.
        let id = self.audio_ids.get(track_idx).copied().unwrap_or(track_idx as i64 + 1);
        if let Some(m) = &self.mpv {
            let _ = m.set("aid", id);
        }
    }

    pub fn select_subtitle_track(&mut self, track_idx: Option<usize>) {
        self.active_subtitle_track = track_idx;
        let Some(m) = &self.mpv else { return };
        match track_idx.and_then(|i| self.sub_ids.get(i).copied()) {
            Some(id) => {
                let _ = m.set("sid", id);
            }
            None => {
                let _ = m.set("sid", "no".to_string());
            }
        }
    }

    pub fn current_time_secs(&mut self) -> f64 {
        self.sync();
        let max = if self.duration_secs > 0.0 { self.duration_secs } else { f64::MAX };
        self.time_secs.clamp(0.0, max)
    }

    /// Subtitles are rendered by mpv, so the app has no text to paint.
    pub fn get_active_subtitle_text(&mut self) -> Option<String> {
        None
    }

    pub fn get_visualizer(&self) -> [f32; 16] {
        // P2: lavfi-complex visualizer (showfreqs/showwaves) drawn by mpv.
        [0.0; 16]
    }

    pub fn take_screenshot(&self, output_dir: &Path, format: ScreenshotFormat) -> Result<PathBuf, String> {
        let mpv = self.mpv.as_ref().filter(|_| self.loaded).ok_or("No video frame available to screenshot")?;
        if !output_dir.exists() {
            std::fs::create_dir_all(output_dir)
                .map_err(|e| format!("Failed to create folder {}: {e}", output_dir.display()))?;
        }
        let prefix = self
            .current_file
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("snapshot");
        let safe_prefix: String = prefix
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();

        use std::time::{SystemTime, UNIX_EPOCH};
        let epoch_millis = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let stem = format!("{safe_prefix}_{:.2}s_{epoch_millis}", self.time_secs);
        let path = output_dir.join(format!("{stem}.{}", format.extension()));

        // mpv writes jpg/png; BMP is converted from a PNG.
        let (mpv_fmt, mpv_path) = match format {
            ScreenshotFormat::Jpg => ("jpg", path.clone()),
            ScreenshotFormat::Png => ("png", path.clone()),
            ScreenshotFormat::Bmp => ("png", output_dir.join(format!("{stem}.tmp.png"))),
        };
        let _ = mpv.set("screenshot-format", mpv_fmt.to_string());
        mpv.command(&["screenshot-to-file", &mpv_path.to_string_lossy(), "video"])
            .map_err(|e| format!("Screenshot failed: {e}"))?;
        if format == ScreenshotFormat::Bmp {
            let img = image::open(&mpv_path).map_err(|e| format!("Failed to read screenshot: {e}"))?;
            let res = img
                .to_rgb8()
                .save_with_format(&path, image::ImageFormat::Bmp)
                .map_err(|e| format!("Failed to save BMP screenshot: {e}"));
            let _ = std::fs::remove_file(&mpv_path);
            res?;
        }
        if !path.exists() {
            return Err("Screenshot failed: no file was written".to_string());
        }
        Ok(path)
    }

    pub fn take_snapshot(&self) -> Result<PathBuf, String> {
        self.take_screenshot(&default_pictures_dir(), ScreenshotFormat::Jpg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn af_wraps_in_lavfi() {
        assert_eq!(mpv_af_value(None), "");
        assert_eq!(
            mpv_af_value(Some("volume=-2.0dB,equalizer=f=31:t=o:w=1:g=6.0")),
            "lavfi=[volume=-2.0dB,equalizer=f=31:t=o:w=1:g=6.0]"
        );
    }

    #[test]
    fn eq_maps_to_native_adjustments() {
        let f = video_adjust_filter(0.1, 1.2, 0.5, 1.0);
        let (adj, vf) = translate_video_filter(f.as_deref());
        assert_eq!(vf, "");
        assert_eq!(adj, VideoAdjust { brightness: 10, contrast: 20, saturation: -50, gamma: 0 });
        let (adj, _) = translate_video_filter(Some("eq=gamma=8.0"));
        assert_eq!(adj.gamma, 100);
        assert_eq!(translate_video_filter(None), (VideoAdjust::default(), String::new()));
    }

    #[test]
    fn other_filters_go_to_lavfi() {
        let (adj, vf) = translate_video_filter(Some("eq=contrast=1.5,hflip,unsharp"));
        assert_eq!(adj.contrast, 50);
        assert_eq!(vf, "lavfi=[hflip,unsharp]");
    }
}

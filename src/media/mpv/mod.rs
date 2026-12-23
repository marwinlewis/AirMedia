//! Safe wrapper over libmpv (loaded at runtime, see `ffi`).

pub mod ffi;
pub mod options;
pub mod state;

pub use options::{build_headless_options, build_init_options, HdrMode, PlaybackPrefs};
pub use state::{MpvState, PerfStats, Track};

use ffi::MpvLib;
use parking_lot::Mutex;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::fmt;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum MpvError {
    LibraryNotFound(String),
    AbiMismatch { found_major: u32 },
    MissingSymbol(String),
    CreateFailed,
    InvalidArg(String),
    Api { code: i32, message: String },
}

impl fmt::Display for MpvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LibraryNotFound(d) => write!(f, "The playback engine (libmpv-2.dll) is missing. Please reinstall AirMedia Player ({d})"),
            Self::AbiMismatch { found_major } => {
                write!(f, "The playback engine (libmpv) is an unsupported version (major {found_major}, need 2). Please reinstall AirMedia Player")
            }
            Self::MissingSymbol(s) => write!(f, "libmpv is missing symbol {s}"),
            Self::CreateFailed => write!(f, "mpv_create failed"),
            Self::InvalidArg(a) => write!(f, "invalid argument: {a}"),
            Self::Api { code, message } => write!(f, "mpv error {code}: {message}"),
        }
    }
}

impl std::error::Error for MpvError {}

fn cstr(s: &str) -> Result<CString, MpvError> {
    CString::new(s).map_err(|_| MpvError::InvalidArg(s.to_string()))
}

fn check(lib: &MpvLib, code: c_int) -> Result<(), MpvError> {
    if code >= 0 {
        return Ok(());
    }
    let message = unsafe {
        let p = (lib.error_string)(code);
        if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
    };
    Err(MpvError::Api { code, message })
}

/// A Rust type that maps to an mpv property format.
pub trait MpvValue: Sized {
    fn set_on(self, mpv: &Mpv, name: &CStr) -> c_int;
    fn get_from(mpv: &Mpv, name: &CStr) -> Result<Self, MpvError>;
}

macro_rules! scalar_value {
    ($t:ty, $fmt:expr, $c:ty, $to:expr, $from:expr, $zero:expr) => {
        impl MpvValue for $t {
            fn set_on(self, mpv: &Mpv, name: &CStr) -> c_int {
                let mut v: $c = $to(self);
                unsafe {
                    (mpv.lib.set_property)(mpv.handle, name.as_ptr(), $fmt, &mut v as *mut $c as *mut c_void)
                }
            }
            fn get_from(mpv: &Mpv, name: &CStr) -> Result<Self, MpvError> {
                let mut v: $c = $zero;
                let code = unsafe {
                    (mpv.lib.get_property)(mpv.handle, name.as_ptr(), $fmt, &mut v as *mut $c as *mut c_void)
                };
                check(mpv.lib, code)?;
                Ok($from(v))
            }
        }
    };
}
scalar_value!(f64, ffi::FORMAT_DOUBLE, f64, |x| x, |x| x, 0.0);
scalar_value!(i64, ffi::FORMAT_INT64, i64, |x| x, |x| x, 0);
scalar_value!(bool, ffi::FORMAT_FLAG, c_int, |x: bool| x as c_int, |x: c_int| x != 0, 0);

impl MpvValue for String {
    fn set_on(self, mpv: &Mpv, name: &CStr) -> c_int {
        match CString::new(self) {
            Ok(v) => unsafe { (mpv.lib.set_property_string)(mpv.handle, name.as_ptr(), v.as_ptr()) },
            Err(_) => -1, // interior NUL: MPV_ERROR_INVALID_PARAMETER is -4, any negative is reported
        }
    }
    fn get_from(mpv: &Mpv, name: &CStr) -> Result<Self, MpvError> {
        unsafe {
            let p = (mpv.lib.get_property_string)(mpv.handle, name.as_ptr());
            if p.is_null() {
                return Err(MpvError::Api { code: -8, message: "property unavailable".into() });
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (mpv.lib.free)(p as *mut c_void);
            Ok(s)
        }
    }
}

type WakeupFn = Box<dyn Fn() + Send + Sync>;

unsafe extern "C" fn wakeup_trampoline(data: *mut c_void) {
    // `data` points at the heap-allocated `WakeupFn` owned by `Mpv::wakeup`.
    let f = &*(data as *const WakeupFn);
    f();
}

pub struct Mpv {
    lib: &'static MpvLib,
    handle: *mut c_void,
    state: Arc<Mutex<MpvState>>,
    /// Boxed twice so the inner fat pointer has a stable address for the C callback.
    wakeup: Mutex<Option<Box<WakeupFn>>>,
}

// SAFETY: the libmpv client API is documented as thread-safe: a `mpv_handle` may be used from
// any thread concurrently. All our mutable Rust state is behind mutexes.
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

const OBSERVED: &[(&str, c_int)] = &[
    ("time-pos", ffi::FORMAT_DOUBLE),
    ("duration", ffi::FORMAT_DOUBLE),
    ("pause", ffi::FORMAT_FLAG),
    ("eof-reached", ffi::FORMAT_FLAG),
    ("speed", ffi::FORMAT_DOUBLE),
    ("volume", ffi::FORMAT_DOUBLE),
    ("mute", ffi::FORMAT_FLAG),
    ("dwidth", ffi::FORMAT_INT64),
    ("dheight", ffi::FORMAT_INT64),
    ("estimated-vf-fps", ffi::FORMAT_DOUBLE),
    ("display-fps", ffi::FORMAT_DOUBLE),
    ("frame-drop-count", ffi::FORMAT_INT64),
    ("decoder-frame-drop-count", ffi::FORMAT_INT64),
    ("vo-delayed-frame-count", ffi::FORMAT_INT64),
    ("mistimed-frame-count", ffi::FORMAT_INT64),
    ("avsync", ffi::FORMAT_DOUBLE),
    ("vsync-jitter", ffi::FORMAT_DOUBLE),
    ("track-list", ffi::FORMAT_NONE),
    ("hwdec-current", ffi::FORMAT_STRING),
    ("video-params/pixelformat", ffi::FORMAT_STRING),
    ("video-params/gamma", ffi::FORMAT_STRING),
    ("video-params/primaries", ffi::FORMAT_STRING),
];

/// True when `AIRMEDIA_DEBUG=1`.
pub fn debug_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("AIRMEDIA_DEBUG").is_ok_and(|v| v == "1"))
}

/// Appends a line to `%TEMP%\airmedia-debug.log` when `AIRMEDIA_DEBUG=1`; otherwise a no-op.
pub fn debug_log(msg: &str) {
    if !debug_enabled() {
        return;
    }
    use std::io::Write;
    let path = std::env::temp_dir().join("airmedia-debug.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{msg}");
    }
}

impl Mpv {
    /// Loads libmpv, applies `opts` (pre-init), initializes and starts observing properties.
    pub fn new(opts: &[(&str, String)]) -> Result<Self, MpvError> {
        let lib = ffi::lib()?;
        let handle = unsafe { (lib.create)() };
        if handle.is_null() {
            return Err(MpvError::CreateFailed);
        }
        let mpv = Mpv {
            lib,
            handle,
            state: Arc::new(Mutex::new(MpvState::default())),
            wakeup: Mutex::new(None),
        };
        // On any early error `mpv` drops and destroys the handle.
        for (k, v) in opts {
            let (k, v) = (cstr(k)?, cstr(v)?);
            let code = unsafe { (lib.set_option_string)(handle, k.as_ptr(), v.as_ptr()) };
            if let Err(e) = check(lib, code) {
                log::warn!("mpv option {:?} rejected: {e}", k);
            }
        }
        if debug_enabled() {
            let lvl = cstr("v")?;
            unsafe { (lib.request_log_messages)(handle, lvl.as_ptr()) };
        }
        if let Err(e) = check(lib, unsafe { (lib.initialize)(handle) }) {
            debug_log(&format!("mpv_initialize failed: {e}"));
            return Err(e);
        }
        debug_log("mpv initialized");
        for (i, (name, fmt)) in OBSERVED.iter().enumerate() {
            let n = cstr(name)?;
            check(lib, unsafe { (lib.observe_property)(handle, i as u64 + 1, n.as_ptr(), *fmt) })?;
        }
        Ok(mpv)
    }

    pub fn command(&self, args: &[&str]) -> Result<(), MpvError> {
        let owned: Vec<CString> = args.iter().map(|a| cstr(a)).collect::<Result<_, _>>()?;
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        check(self.lib, unsafe { (self.lib.command)(self.handle, ptrs.as_ptr()) })
    }

    pub fn set<T: MpvValue>(&self, name: &str, v: T) -> Result<(), MpvError> {
        let n = cstr(name)?;
        check(self.lib, v.set_on(self, &n))
    }

    pub fn get<T: MpvValue>(&self, name: &str) -> Result<T, MpvError> {
        let n = cstr(name)?;
        T::get_from(self, &n)
    }

    /// Registers a callback invoked from an mpv thread when events are pending.
    /// It must be cheap and non-blocking (e.g. `ctx.request_repaint()`).
    pub fn set_wakeup(&self, f: Box<dyn Fn() + Send + Sync>) {
        let boxed: Box<WakeupFn> = Box::new(f);
        let ptr = &*boxed as *const WakeupFn as *mut c_void;
        let mut slot = self.wakeup.lock();
        unsafe { (self.lib.set_wakeup_callback)(self.handle, Some(wakeup_trampoline), ptr) };
        // The previous closure is dropped only after mpv points at the new one.
        *slot = Some(boxed);
    }

    /// Drains pending events (non-blocking) and refreshes the cached `MpvState`.
    pub fn pump_events(&self) {
        let mut st = self.state.lock();
        let mut tracks_dirty = false;
        loop {
            let ev = unsafe { &*(self.lib.wait_event)(self.handle, 0.0) };
            match ev.event_id {
                ffi::EVENT_NONE => break,
                ffi::EVENT_SHUTDOWN => break,
                ffi::EVENT_LOG_MESSAGE if !ev.data.is_null() => {
                    let m = unsafe { &*(ev.data as *const ffi::MpvEventLogMessage) };
                    if !m.text.is_null() && !m.prefix.is_null() {
                        let (p, t) = unsafe { (CStr::from_ptr(m.prefix), CStr::from_ptr(m.text)) };
                        debug_log(&format!("[mpv:{}] {}", p.to_string_lossy(), t.to_string_lossy().trim_end()));
                    }
                }
                ffi::EVENT_START_FILE => debug_log("event: start-file"),
                ffi::EVENT_VIDEO_RECONFIG => debug_log("event: video-reconfig"),
                ffi::EVENT_PROPERTY_CHANGE if !ev.data.is_null() => {
                    let p = unsafe { &*(ev.data as *const ffi::MpvEventProperty) };
                    if !p.name.is_null() && unsafe { CStr::from_ptr(p.name) }.to_bytes() == b"track-list" {
                        tracks_dirty = true;
                    }
                    apply_property(&mut st, p);
                }
                ffi::EVENT_FILE_LOADED => {
                    debug_log("event: file-loaded");
                    st.file_loaded_seq += 1
                }
                ffi::EVENT_END_FILE if !ev.data.is_null() => {
                    let e = unsafe { &*(ev.data as *const ffi::MpvEventEndFile) };
                    if e.reason == ffi::END_FILE_ERROR {
                        let message = check(self.lib, e.error.min(-1)).err().map(|e| match e {
                            MpvError::Api { message, .. } => message,
                            other => other.to_string(),
                        });
                        st.end_error = Some(message.unwrap_or_else(|| "playback failed".into()));
                    }
                }
                _ => {}
            }
        }
        if tracks_dirty {
            st.tracks = match String::get_from(self, c"track-list") {
                Ok(json) => parse_track_list(&json),
                Err(_) => Vec::new(),
            };
        }
    }

    /// Returns (and clears) the error of the last failed `end-file`.
    pub fn take_end_error(&self) -> Option<String> {
        self.state.lock().end_error.take()
    }

    pub fn state(&self) -> MpvState {
        self.state.lock().clone()
    }
}

/// Parses mpv's JSON `track-list` property.
pub fn parse_track_list(json: &str) -> Vec<Track> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|t| {
            let text = |k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let flag = |k: &str| t.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
            Track {
                id: t.get("id").and_then(|v| v.as_i64()).unwrap_or(0),
                kind: text("type"),
                title: text("title"),
                lang: text("lang"),
                selected: flag("selected"),
                external: flag("external"),
                codec: text("codec"),
            }
        })
        .collect()
}

unsafe fn read<T: Copy>(p: &ffi::MpvEventProperty, fmt: c_int) -> Option<T> {
    if p.format == fmt && !p.data.is_null() { Some(*(p.data as *const T)) } else { None }
}

unsafe fn read_str(p: &ffi::MpvEventProperty) -> Option<String> {
    if p.format != ffi::FORMAT_STRING || p.data.is_null() {
        return None;
    }
    let s = *(p.data as *const *const c_char);
    if s.is_null() { None } else { Some(CStr::from_ptr(s).to_string_lossy().into_owned()) }
}

fn apply_property(st: &mut MpvState, p: &ffi::MpvEventProperty) {
    if p.name.is_null() {
        return;
    }
    let name = unsafe { CStr::from_ptr(p.name) }.to_string_lossy();
    // Unavailable properties arrive with FORMAT_NONE and fall back to the default value.
    unsafe {
        let f = || read::<f64>(p, ffi::FORMAT_DOUBLE);
        let i = || read::<i64>(p, ffi::FORMAT_INT64);
        let b = || read::<c_int>(p, ffi::FORMAT_FLAG).map(|v| v != 0);
        match &*name {
            "time-pos" => st.time_pos = f().unwrap_or(0.0),
            "duration" => st.duration = f().unwrap_or(0.0),
            "pause" => st.paused = b().unwrap_or(false),
            "eof-reached" => st.eof = b().unwrap_or(false),
            "speed" => st.speed = f().unwrap_or(1.0),
            "volume" => st.volume = f().unwrap_or(100.0),
            "mute" => st.muted = b().unwrap_or(false),
            "dwidth" => st.video_w = i().unwrap_or(0).max(0) as u32,
            "dheight" => st.video_h = i().unwrap_or(0).max(0) as u32,
            "estimated-vf-fps" => st.stats.est_vf_fps = f().unwrap_or(0.0),
            "display-fps" => st.stats.display_fps = f().unwrap_or(0.0),
            "frame-drop-count" => st.stats.frame_drops = i().unwrap_or(0),
            "decoder-frame-drop-count" => st.stats.decoder_drops = i().unwrap_or(0),
            "vo-delayed-frame-count" => st.stats.delayed_frames = i().unwrap_or(0),
            "mistimed-frame-count" => st.stats.mistimed = i().unwrap_or(0),
            "avsync" => st.stats.avsync = f().unwrap_or(0.0),
            "vsync-jitter" => st.stats.vsync_jitter = f().unwrap_or(0.0),
            "hwdec-current" => st.stats.hwdec_current = read_str(p).unwrap_or_default(),
            "video-params/pixelformat" => st.stats.pixfmt = read_str(p).unwrap_or_default(),
            "video-params/gamma" | "video-params/primaries" => {
                let v = read_str(p).unwrap_or_default();
                let (mut gamma, mut prim) = {
                    let mut it = st.stats.gamma_primaries.splitn(2, '/');
                    (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string())
                };
                if &*name == "video-params/gamma" { gamma = v } else { prim = v }
                st.stats.gamma_primaries = format!("{gamma}/{prim}");
            }
            _ => {}
        }
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe {
            (self.lib.set_wakeup_callback)(self.handle, None, std::ptr::null_mut());
            (self.lib.terminate_destroy)(self.handle);
        }
        // `wakeup` closure drops after the handle is gone.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_track_list_json() {
        let json = r#"[{"id":1,"type":"video","codec":"h264","selected":true},
            {"id":2,"type":"audio","lang":"eng","title":"Main","selected":true,"codec":"aac"},
            {"id":1,"type":"sub","external":true,"selected":false}]"#;
        let t = parse_track_list(json);
        assert_eq!(t.len(), 3);
        assert_eq!((t[1].kind.as_str(), t[1].lang.as_str(), t[1].selected), ("audio", "eng", true));
        assert!(t[2].external && !t[2].selected);
        assert!(parse_track_list("garbage").is_empty());
    }

    #[test]
    fn loads_libmpv_and_reads_version() {
        let mpv = match Mpv::new(&[("vo", "null".to_string()), ("ao", "null".to_string())]) {
            Ok(m) => m,
            Err(e @ (MpvError::LibraryNotFound(_) | MpvError::AbiMismatch { .. })) => {
                eprintln!("skipping: {e}");
                return;
            }
            Err(e) => panic!("mpv init failed: {e}"),
        };
        let v: String = mpv.get("mpv-version").expect("mpv-version");
        assert!(v.starts_with("mpv"), "unexpected version: {v}");
        mpv.pump_events();
    }
}

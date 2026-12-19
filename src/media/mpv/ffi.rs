//! Runtime-loaded libmpv bindings (client API v2). No link-time dependency: a missing
//! library yields `MpvError::LibraryNotFound` instead of a startup crash.

use libloading::Library;
use std::ffi::{c_char, c_double, c_int, c_ulong, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;

use super::MpvError;

pub type MpvHandle = *mut c_void;
pub type RenderContext = *mut c_void;

// mpv_format
pub const FORMAT_NONE: c_int = 0;
pub const FORMAT_STRING: c_int = 1;
pub const FORMAT_OSD_STRING: c_int = 2;
pub const FORMAT_FLAG: c_int = 3;
pub const FORMAT_INT64: c_int = 4;
pub const FORMAT_DOUBLE: c_int = 5;
pub const FORMAT_NODE: c_int = 6;
pub const FORMAT_NODE_ARRAY: c_int = 7;
pub const FORMAT_NODE_MAP: c_int = 8;
pub const FORMAT_BYTE_ARRAY: c_int = 9;

// mpv_event_id
pub const END_FILE_ERROR: c_int = 4;
pub const EVENT_NONE: c_int = 0;
pub const EVENT_SHUTDOWN: c_int = 1;
pub const EVENT_LOG_MESSAGE: c_int = 2;
pub const EVENT_GET_PROPERTY_REPLY: c_int = 3;
pub const EVENT_SET_PROPERTY_REPLY: c_int = 4;
pub const EVENT_COMMAND_REPLY: c_int = 5;
pub const EVENT_START_FILE: c_int = 6;
pub const EVENT_END_FILE: c_int = 7;
pub const EVENT_FILE_LOADED: c_int = 8;
pub const EVENT_CLIENT_MESSAGE: c_int = 16;
pub const EVENT_VIDEO_RECONFIG: c_int = 17;
pub const EVENT_AUDIO_RECONFIG: c_int = 18;
pub const EVENT_SEEK: c_int = 20;
pub const EVENT_PLAYBACK_RESTART: c_int = 21;
pub const EVENT_PROPERTY_CHANGE: c_int = 22;
pub const EVENT_QUEUE_OVERFLOW: c_int = 24;
pub const EVENT_HOOK: c_int = 25;

// mpv_render_param_type
pub const RENDER_PARAM_INVALID: c_int = 0;
pub const RENDER_PARAM_API_TYPE: c_int = 1;
pub const RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const RENDER_PARAM_FLIP_Y: c_int = 4;
pub const RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;

#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvEventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct MpvEventEndFile {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
}

#[repr(C)]
pub struct MpvByteArray {
    pub data: *mut c_void,
    pub size: usize,
}

#[repr(C)]
pub struct MpvNodeList {
    pub num: c_int,
    pub values: *mut MpvNode,
    pub keys: *mut *mut c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union MpvNodeUnion {
    pub string: *mut c_char,
    pub flag: c_int,
    pub int64: i64,
    pub double_: c_double,
    pub list: *mut MpvNodeList,
    pub ba: *mut MpvByteArray,
}

#[repr(C)]
pub struct MpvNode {
    pub u: MpvNodeUnion,
    pub format: c_int,
}

#[repr(C)]
pub struct MpvRenderParam {
    pub type_: c_int,
    pub data: *mut c_void,
}

pub type WakeupCb = unsafe extern "C" fn(*mut c_void);

type FnApiVersion = unsafe extern "C" fn() -> c_ulong;
type FnCreate = unsafe extern "C" fn() -> MpvHandle;
type FnInitialize = unsafe extern "C" fn(MpvHandle) -> c_int;
type FnDestroy = unsafe extern "C" fn(MpvHandle);
type FnSetOptionString = unsafe extern "C" fn(MpvHandle, *const c_char, *const c_char) -> c_int;
type FnCommand = unsafe extern "C" fn(MpvHandle, *const *const c_char) -> c_int;
type FnCommandAsync = unsafe extern "C" fn(MpvHandle, u64, *const *const c_char) -> c_int;
type FnSetProperty = unsafe extern "C" fn(MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnSetPropertyString = unsafe extern "C" fn(MpvHandle, *const c_char, *const c_char) -> c_int;
type FnGetProperty = unsafe extern "C" fn(MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnGetPropertyString = unsafe extern "C" fn(MpvHandle, *const c_char) -> *mut c_char;
type FnObserveProperty = unsafe extern "C" fn(MpvHandle, u64, *const c_char, c_int) -> c_int;
type FnWaitEvent = unsafe extern "C" fn(MpvHandle, c_double) -> *mut MpvEvent;
type FnSetWakeup = unsafe extern "C" fn(MpvHandle, Option<WakeupCb>, *mut c_void);
type FnRequestLog = unsafe extern "C" fn(MpvHandle, *const c_char) -> c_int;

#[repr(C)]
pub struct MpvEventLogMessage {
    pub prefix: *const c_char,
    pub level: *const c_char,
    pub text: *const c_char,
}

type FnFree = unsafe extern "C" fn(*mut c_void);
type FnErrorString = unsafe extern "C" fn(c_int) -> *const c_char;
type FnRenderCreate = unsafe extern "C" fn(*mut RenderContext, MpvHandle, *mut MpvRenderParam) -> c_int;
type FnRenderFree = unsafe extern "C" fn(RenderContext);
type FnRenderRender = unsafe extern "C" fn(RenderContext, *mut MpvRenderParam) -> c_int;
type FnRenderSetUpdateCb = unsafe extern "C" fn(RenderContext, Option<WakeupCb>, *mut c_void);
type FnRenderReportSwap = unsafe extern "C" fn(RenderContext);

/// Function table of a loaded libmpv. The `Library` is kept alive for the process lifetime
/// (the table lives in a `static`), so the fn pointers never dangle.
pub struct MpvLib {
    _lib: Library,
    pub client_api_version: FnApiVersion,
    pub create: FnCreate,
    pub initialize: FnInitialize,
    pub terminate_destroy: FnDestroy,
    pub set_option_string: FnSetOptionString,
    pub command: FnCommand,
    pub command_async: FnCommandAsync,
    pub set_property: FnSetProperty,
    pub set_property_string: FnSetPropertyString,
    pub get_property: FnGetProperty,
    pub get_property_string: FnGetPropertyString,
    pub observe_property: FnObserveProperty,
    pub wait_event: FnWaitEvent,
    pub set_wakeup_callback: FnSetWakeup,
    pub request_log_messages: FnRequestLog,
    pub free: FnFree,
    pub error_string: FnErrorString,
    pub render_context_create: Option<FnRenderCreate>,
    pub render_context_free: Option<FnRenderFree>,
    pub render_context_render: Option<FnRenderRender>,
    pub render_context_set_update_callback: Option<FnRenderSetUpdateCb>,
    pub render_context_report_swap: Option<FnRenderReportSwap>,
}

#[cfg(windows)]
const LIB_NAMES: &[&str] = &["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"];
#[cfg(target_os = "macos")]
const LIB_NAMES: &[&str] = &["libmpv.2.dylib", "libmpv.dylib"];
#[cfg(all(not(windows), not(target_os = "macos")))]
const LIB_NAMES: &[&str] = &["libmpv.so.2", "libmpv.so"];

/// Mirrors the per-user bin dir used by `dependency::locate_binary`.
fn user_bin_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("AirMedia").join("bin"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(".local").join("share").join("airmedia").join("bin"))
    }
}

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        dirs.push(exe_dir.join(crate::media::dependency::PORTABLE_CODECS_DIR));
        // Test executables live in `target/<profile>/deps`; the DLL sits one level up.
        if let Some(up) = exe_dir.parent() {
            dirs.push(up.to_path_buf());
        }
        dirs.insert(0, exe_dir);
    }
    if let Some(d) = user_bin_dir() {
        dirs.push(d);
    }
    dirs
}

fn open_path(path: &std::path::Path) -> Result<Library, libloading::Error> {
    #[cfg(windows)]
    {
        // LOAD_WITH_ALTERED_SEARCH_PATH: resolve mpv's own dependent DLLs from its directory.
        let lib = unsafe { libloading::os::windows::Library::load_with_flags(path, 0x8)? };
        Ok(lib.into())
    }
    #[cfg(not(windows))]
    {
        unsafe { Library::new(path) }
    }
}

fn open_library() -> Result<Library, MpvError> {
    for dir in search_dirs() {
        for name in LIB_NAMES {
            let candidate = dir.join(name);
            if candidate.is_file() {
                if let Ok(lib) = open_path(&candidate) {
                    return Ok(lib);
                }
            }
        }
    }
    // System default search.
    for name in LIB_NAMES {
        if let Ok(lib) = unsafe { Library::new(name) } {
            return Ok(lib);
        }
    }
    Err(MpvError::LibraryNotFound(format!("tried {}", LIB_NAMES.join(", "))))
}

macro_rules! sym {
    ($lib:expr, $name:literal) => {
        match unsafe { $lib.get(concat!($name, "\0").as_bytes()) } {
            Ok(s) => *s,
            Err(_) => return Err(MpvError::MissingSymbol($name.to_string())),
        }
    };
}

macro_rules! opt_sym {
    ($lib:expr, $name:literal) => {
        unsafe { $lib.get(concat!($name, "\0").as_bytes()) }.ok().map(|s| *s)
    };
}

fn load() -> Result<MpvLib, MpvError> {
    let lib = open_library()?;
    let client_api_version: FnApiVersion = sym!(lib, "mpv_client_api_version");
    let version = unsafe { client_api_version() } as u32;
    let major = version >> 16;
    if major != 2 {
        return Err(MpvError::AbiMismatch { found_major: major });
    }
    Ok(MpvLib {
        client_api_version,
        create: sym!(lib, "mpv_create"),
        initialize: sym!(lib, "mpv_initialize"),
        terminate_destroy: sym!(lib, "mpv_terminate_destroy"),
        set_option_string: sym!(lib, "mpv_set_option_string"),
        command: sym!(lib, "mpv_command"),
        command_async: sym!(lib, "mpv_command_async"),
        set_property: sym!(lib, "mpv_set_property"),
        set_property_string: sym!(lib, "mpv_set_property_string"),
        get_property: sym!(lib, "mpv_get_property"),
        get_property_string: sym!(lib, "mpv_get_property_string"),
        observe_property: sym!(lib, "mpv_observe_property"),
        wait_event: sym!(lib, "mpv_wait_event"),
        set_wakeup_callback: sym!(lib, "mpv_set_wakeup_callback"),
        request_log_messages: sym!(lib, "mpv_request_log_messages"),
        free: sym!(lib, "mpv_free"),
        error_string: sym!(lib, "mpv_error_string"),
        render_context_create: opt_sym!(lib, "mpv_render_context_create"),
        render_context_free: opt_sym!(lib, "mpv_render_context_free"),
        render_context_render: opt_sym!(lib, "mpv_render_context_render"),
        render_context_set_update_callback: opt_sym!(lib, "mpv_render_context_set_update_callback"),
        render_context_report_swap: opt_sym!(lib, "mpv_render_context_report_swap"),
        _lib: lib,
    })
}

static LIB: OnceLock<Result<MpvLib, MpvError>> = OnceLock::new();

/// Loads libmpv once per process; later calls return the cached result.
pub fn lib() -> Result<&'static MpvLib, MpvError> {
    LIB.get_or_init(load).as_ref().map_err(|e| e.clone())
}

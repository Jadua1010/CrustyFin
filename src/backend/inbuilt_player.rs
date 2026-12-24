#![allow(dead_code)]

use std::ffi::{CStr, CString, c_char, c_double, c_int, c_ulong, c_void};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use libloading::{Library, Symbol};

use super::models::SubtitleStyleSettings;
use super::mpv_runner::libmpv_candidates;
use super::wake_lock::{WakeLockGuard, wake_mode_for};

// ── libmpv C ABI constants & structs (verified against libmpv v0.42.0 headers) ──

const MPV_FORMAT_STRING: c_int = 1;
const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;

const MPV_EVENT_NONE: c_int = 0;
const MPV_EVENT_SHUTDOWN: c_int = 1;
const MPV_EVENT_LOG_MESSAGE: c_int = 2;
const MPV_EVENT_END_FILE: c_int = 7;
const MPV_EVENT_FILE_LOADED: c_int = 8;
const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

const MPV_END_FILE_REASON_EOF: c_int = 0;
const MPV_END_FILE_REASON_ERROR: c_int = 4;

const MPV_RENDER_PARAM_INVALID: c_int = 0;
const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
const MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;
const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;
const MPV_RENDER_PARAM_D3D11_INIT_PARAMS: c_int = 21;
const MPV_RENDER_PARAM_D3D11_FBO: c_int = 22;

const MPV_RENDER_UPDATE_FRAME: u64 = 1 << 0;

#[repr(C)]
struct MpvD3d11InitParams {
    device: *mut c_void,
}

#[repr(C)]
struct MpvD3d11Fbo {
    tex: *mut c_void,
}

#[repr(C)]
struct MpvHandle {
    _private: [u8; 0],
}

#[repr(C)]
struct MpvRenderContext {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MpvRenderParam {
    param_type: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct MpvEventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct MpvEventLogMessage {
    prefix: *const c_char,
    level: *const c_char,
    text: *const c_char,
    log_level: c_int,
}

#[repr(C)]
struct MpvEventEndFile {
    reason: c_int,
    error: c_int,
    playlist_entry_id: i64,
    playlist_insert_id: i64,
    playlist_insert_num_entries: c_int,
}

type FnMpvClientApiVersion = unsafe extern "C" fn() -> c_ulong;
type FnMpvErrorString = unsafe extern "C" fn(c_int) -> *const c_char;
type FnMpvFree = unsafe extern "C" fn(*mut c_void);
type FnMpvCreate = unsafe extern "C" fn() -> *mut MpvHandle;
type FnMpvInitialize = unsafe extern "C" fn(*mut MpvHandle) -> c_int;
type FnMpvTerminateDestroy = unsafe extern "C" fn(*mut MpvHandle);
type FnMpvSetOptionString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnMpvCommand = unsafe extern "C" fn(*mut MpvHandle, *const *const c_char) -> c_int;
type FnMpvSetProperty =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnMpvSetPropertyString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnMpvGetProperty =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnMpvGetPropertyString = unsafe extern "C" fn(*mut MpvHandle, *const c_char) -> *mut c_char;
type FnMpvObserveProperty =
    unsafe extern "C" fn(*mut MpvHandle, u64, *const c_char, c_int) -> c_int;
type FnMpvWaitEvent = unsafe extern "C" fn(*mut MpvHandle, c_double) -> *mut MpvEvent;
type FnMpvWakeup = unsafe extern "C" fn(*mut MpvHandle);
type FnMpvRequestLogMessages = unsafe extern "C" fn(*mut MpvHandle, *const c_char) -> c_int;

type MpvRenderUpdateFn = Option<unsafe extern "C" fn(*mut c_void)>;
type FnMpvRenderContextCreate =
    unsafe extern "C" fn(*mut *mut MpvRenderContext, *mut MpvHandle, *mut MpvRenderParam) -> c_int;
type FnMpvRenderContextSetUpdateCallback =
    unsafe extern "C" fn(*mut MpvRenderContext, MpvRenderUpdateFn, *mut c_void);
type FnMpvRenderContextUpdate = unsafe extern "C" fn(*mut MpvRenderContext) -> u64;
type FnMpvRenderContextRender =
    unsafe extern "C" fn(*mut MpvRenderContext, *mut MpvRenderParam) -> c_int;
type FnMpvRenderContextFree = unsafe extern "C" fn(*mut MpvRenderContext);

struct LibMpvApi {
    _lib: Library,
    client_api_version: FnMpvClientApiVersion,
    error_string: FnMpvErrorString,
    free: FnMpvFree,
    create: FnMpvCreate,
    initialize: FnMpvInitialize,
    terminate_destroy: FnMpvTerminateDestroy,
    set_option_string: FnMpvSetOptionString,
    command: FnMpvCommand,
    set_property: FnMpvSetProperty,
    set_property_string: FnMpvSetPropertyString,
    get_property: FnMpvGetProperty,
    get_property_string: FnMpvGetPropertyString,
    observe_property: FnMpvObserveProperty,
    wait_event: FnMpvWaitEvent,
    wakeup: FnMpvWakeup,
    request_log_messages: FnMpvRequestLogMessages,
    render_context_create: FnMpvRenderContextCreate,
    render_context_set_update_callback: FnMpvRenderContextSetUpdateCallback,
    render_context_update: FnMpvRenderContextUpdate,
    render_context_render: FnMpvRenderContextRender,
    render_context_free: FnMpvRenderContextFree,
}

unsafe impl Send for LibMpvApi {}
unsafe impl Sync for LibMpvApi {}

const LIBMPV_NOT_INSTALLED: &str = "Inbuilt MPV library (libmpv) is not installed. Install it from Settings -> MPV Engine & Hardware.";

/// The first libmpv on this machine that loads, so a broken copy doesn't hide a good one further
/// down the list.
fn load_installed_libmpv() -> Result<Arc<LibMpvApi>> {
    let candidates = libmpv_candidates();
    first_that_loads(
        candidates.iter().map(|(path, _)| path.as_path()),
        LibMpvApi::load,
    )
}

/// Tries `load` on each path in turn and returns the first success. When none load, the error is
/// the first path's: the copy the app prefers, and the one the user would fix.
fn first_that_loads<'a, T>(
    paths: impl IntoIterator<Item = &'a Path>,
    load: impl Fn(&Path) -> Result<T>,
) -> Result<T> {
    let mut first_error = None;
    for path in paths {
        match load(path) {
            Ok(loaded) => return Ok(loaded),
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| anyhow!(LIBMPV_NOT_INSTALLED)))
}

/// Why a library didn't load, on one short line: Windows' OS error, or the first line of dlopen's
/// message without the "dlopen(<path>, <flags>): " it starts with.
fn load_failure_reason(err: &libloading::Error) -> String {
    match std::error::Error::source(err) {
        Some(os_error) => loader_reason(&os_error.to_string()),
        None => loader_reason(&err.to_string()),
    }
}

fn loader_reason(text: &str) -> String {
    const MAX_CHARS: usize = 120;
    let first = text.lines().next().unwrap_or_default().trim();
    let reason = first
        .strip_prefix("dlopen(")
        .and_then(|rest| rest.split_once("): "))
        .map_or(first, |(_, reason)| reason)
        .trim();
    if reason.chars().count() > MAX_CHARS {
        format!("{}…", reason.chars().take(MAX_CHARS).collect::<String>())
    } else {
        reason.to_string()
    }
}

impl LibMpvApi {
    fn load(path: &Path) -> Result<Arc<Self>> {
        unsafe {
            let lib = Library::new(path).map_err(|e| {
                log::warn!("Couldn't load libmpv from {}: {e}", path.display());
                anyhow!(
                    "Couldn't load libmpv from {} ({}). Reinstall it from Settings -> MPV Engine & Hardware.",
                    path.display(),
                    load_failure_reason(&e)
                )
            })?;

            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    let s: Symbol<$ty> = lib
                        .get($name)
                        .with_context(|| format!("Missing libmpv symbol {:?}", $name))?;
                    *s
                }};
            }

            Ok(Arc::new(Self {
                client_api_version: sym!(b"mpv_client_api_version\0", FnMpvClientApiVersion),
                error_string: sym!(b"mpv_error_string\0", FnMpvErrorString),
                free: sym!(b"mpv_free\0", FnMpvFree),
                create: sym!(b"mpv_create\0", FnMpvCreate),
                initialize: sym!(b"mpv_initialize\0", FnMpvInitialize),
                terminate_destroy: sym!(b"mpv_terminate_destroy\0", FnMpvTerminateDestroy),
                set_option_string: sym!(b"mpv_set_option_string\0", FnMpvSetOptionString),
                command: sym!(b"mpv_command\0", FnMpvCommand),
                set_property: sym!(b"mpv_set_property\0", FnMpvSetProperty),
                set_property_string: sym!(b"mpv_set_property_string\0", FnMpvSetPropertyString),
                get_property: sym!(b"mpv_get_property\0", FnMpvGetProperty),
                get_property_string: sym!(b"mpv_get_property_string\0", FnMpvGetPropertyString),
                observe_property: sym!(b"mpv_observe_property\0", FnMpvObserveProperty),
                wait_event: sym!(b"mpv_wait_event\0", FnMpvWaitEvent),
                wakeup: sym!(b"mpv_wakeup\0", FnMpvWakeup),
                request_log_messages: sym!(b"mpv_request_log_messages\0", FnMpvRequestLogMessages),
                render_context_create: sym!(
                    b"mpv_render_context_create\0",
                    FnMpvRenderContextCreate
                ),
                render_context_set_update_callback: sym!(
                    b"mpv_render_context_set_update_callback\0",
                    FnMpvRenderContextSetUpdateCallback
                ),
                render_context_update: sym!(
                    b"mpv_render_context_update\0",
                    FnMpvRenderContextUpdate
                ),
                render_context_render: sym!(
                    b"mpv_render_context_render\0",
                    FnMpvRenderContextRender
                ),
                render_context_free: sym!(b"mpv_render_context_free\0", FnMpvRenderContextFree),
                _lib: lib,
            }))
        }
    }

    fn err_msg(&self, code: c_int) -> String {
        unsafe {
            let ptr = (self.error_string)(code);
            if ptr.is_null() {
                format!("error code {}", code)
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        }
    }

    unsafe fn set_opt(&self, mpv: *mut MpvHandle, name: &str, val: &str) -> Result<()> {
        let cname = CString::new(name)?;
        let cval = CString::new(val)?;
        let rc = unsafe { (self.set_option_string)(mpv, cname.as_ptr(), cval.as_ptr()) };
        if rc < 0 {
            bail!("mpv option {}={} failed: {}", name, val, self.err_msg(rc));
        }
        Ok(())
    }

    unsafe fn get_prop_str(&self, mpv: *mut MpvHandle, name: &str) -> Option<String> {
        let cname = CString::new(name).ok()?;
        let ptr = unsafe { (self.get_property_string)(mpv, cname.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        let s = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { (self.free)(ptr as *mut c_void) };
        Some(s)
    }

    unsafe fn get_prop_i64(&self, mpv: *mut MpvHandle, name: &str) -> Option<i64> {
        let cname = CString::new(name).ok()?;
        let mut out: i64 = 0;
        let rc = unsafe {
            (self.get_property)(
                mpv,
                cname.as_ptr(),
                MPV_FORMAT_INT64,
                (&mut out as *mut i64) as *mut c_void,
            )
        };
        if rc >= 0 { Some(out) } else { None }
    }

    unsafe fn get_prop_flag(&self, mpv: *mut MpvHandle, name: &str) -> Option<bool> {
        let cname = CString::new(name).ok()?;
        let mut out: c_int = 0;
        let rc = unsafe {
            (self.get_property)(
                mpv,
                cname.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut out as *mut c_int) as *mut c_void,
            )
        };
        if rc >= 0 { Some(out != 0) } else { None }
    }

    unsafe fn get_prop_f64(&self, mpv: *mut MpvHandle, name: &str) -> Option<f64> {
        let cname = CString::new(name).ok()?;
        let mut out: c_double = 0.0;
        let rc = unsafe {
            (self.get_property)(
                mpv,
                cname.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut out as *mut c_double) as *mut c_void,
            )
        };
        if rc >= 0 && out.is_finite() {
            Some(out)
        } else {
            None
        }
    }

    unsafe fn observe(&self, mpv: *mut MpvHandle, userdata: u64, name: &str, fmt: c_int) {
        if let Ok(cname) = CString::new(name) {
            unsafe { (self.observe_property)(mpv, userdata, cname.as_ptr(), fmt) };
        }
    }
}

// ── Public Player Types ───────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerTrack {
    pub id: i64,
    pub track_type: String, // "video", "audio", "sub"
    pub title: Option<String>,
    pub lang: Option<String>,
    pub selected: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PlayerStreamStats {
    pub file_format: Option<String>,
    pub file_size_bytes: Option<i64>,
    pub video_codec: Option<String>,
    pub video_format: Option<String>,
    pub video_width: Option<i64>,
    pub video_height: Option<i64>,
    pub video_fps: Option<f64>,
    pub video_bitrate: Option<i64>,
    pub video_primaries: Option<String>,
    pub video_gamma: Option<String>,
    pub video_pixel_fmt: Option<String>,
    pub hwdec_current: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_channels: Option<i64>,
    pub audio_samplerate: Option<i64>,
    pub audio_bitrate: Option<i64>,
    pub cache_fw_bytes: Option<i64>,
    pub dropped_frames: Option<i64>,
    pub decoder_dropped_frames: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct PlayerSnapshot {
    pub item_id: String,
    pub title: String,
    pub paused: bool,
    pub buffering: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub cache_duration_secs: f64,
    pub cache_end_secs: f64,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub aid: String,
    pub sid: String,
    /// mpv's `sub-visibility`: false hides the selected subtitle track without turning it off,
    /// so showing it again needs no fresh read of the stream.
    pub sub_visible: bool,
    pub tracks: Vec<PlayerTrack>,
    pub stats: PlayerStreamStats,
    pub file_loaded: bool,
    pub eof_reached: bool,
    pub error: Option<String>,
    /// The video's display aspect ratio (width / height, pixel aspect applied), once mpv knows it.
    pub video_aspect: Option<f64>,
    /// Clockwise rotation from the file's metadata, in degrees. mpv applies it when drawing.
    pub video_rotate: i64,
}

impl PlayerSnapshot {
    /// Width / height of the picture as shown, with any 90-degree rotation applied.
    pub fn shown_aspect(&self) -> Option<f64> {
        let aspect = self
            .video_aspect
            .filter(|a| a.is_finite() && *a > 0.01 && *a < 100.0)?;
        Some(if self.video_rotate.rem_euclid(180) == 90 {
            1.0 / aspect
        } else {
            aspect
        })
    }
}

pub struct RawVideoFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// A subtitle file the server delivers apart from the video stream (an `.srt` next to the video).
/// mpv only sees the tracks inside the stream, so these are added once the file has loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalSubtitle {
    pub url: String,
    pub title: String,
    pub lang: Option<String>,
    /// The id mpv gives it: external tracks are numbered after the stream's own subtitle tracks.
    pub mpv_track_id: usize,
    /// Show this track when playback starts.
    pub select: bool,
}

pub struct InbuiltPlaybackRequest {
    pub item_id: String,
    pub stream_url: String,
    pub title: String,
    pub start_seconds: Option<u64>,
    pub hwdec: String,
    pub cache_size: String,
    pub audio_passthrough: bool,
    pub token: Option<String>,
    pub audio_id: Option<String>,
    pub subtitle_id: Option<String>,
    /// Start with the `subtitle_id` track loaded but hidden (mpv's `sub-visibility=no`), so
    /// turning subtitles on later does not make mpv read the stream again for it.
    pub subtitle_hidden: bool,
    pub audio_lang: Option<String>,
    pub subtitle_lang: Option<String>,
    pub subtitle_style: SubtitleStyleSettings,
    pub external_subtitles: Vec<ExternalSubtitle>,
    pub audio_only: bool,
    pub initial_volume: Option<f64>,
    pub initial_muted: bool,
}

enum PlayerCmd {
    TogglePause,
    SetPaused(bool),
    SeekAbsolute(f64),
    SeekRelative(f64),
    SetVolume(f64),
    ToggleMute,
    SetMuted(bool),
    SetSpeed(f64),
    /// One frame on (true) or back, pausing.
    FrameStep(bool),
    SetPropertyStr(&'static str, String),
    SetPropertyDouble(&'static str, f64),
    RefreshStats,
    StopPlayback,
    Stop,
}

struct SendMpvHandle(*mut MpvHandle);
unsafe impl Send for SendMpvHandle {}

struct SendRenderCtx(*mut MpvRenderContext);
unsafe impl Send for SendRenderCtx {}

struct RenderSignal {
    lock: Mutex<bool>,
    cv: Condvar,
}

impl RenderSignal {
    fn new() -> Self {
        Self {
            lock: Mutex::new(false),
            cv: Condvar::new(),
        }
    }

    fn signal(&self) {
        if let Ok(mut dirty) = self.lock.lock() {
            *dirty = true;
            self.cv.notify_all();
        }
    }
}

unsafe extern "C" fn on_mpv_render_update(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    let sig = unsafe { &*(ctx as *const RenderSignal) };
    sig.signal();
}

// The handle and the library providing its wakeup function become available
// together. Commands sent before initialization stay queued on the channel.
struct MpvHandleCell(Mutex<Option<(SendMpvHandle, Arc<LibMpvApi>)>>);

/// Counts rendered frames and wakes the view that shows them, so the UI redraws once per
/// video frame instead of polling every display refresh.
pub struct FrameSignal {
    seq: AtomicU64,
    waker: Mutex<Option<futures::channel::mpsc::Sender<()>>>,
}

impl FrameSignal {
    fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            waker: Mutex::new(None),
        }
    }

    fn publish(&self) {
        self.seq.fetch_add(1, Ordering::Release);
        if let Ok(mut waker) = self.waker.lock()
            && let Some(tx) = waker.as_mut()
        {
            // Full means a wake is already pending; the view takes the newest frame anyway.
            let _ = tx.try_send(());
        }
    }
}

pub struct InbuiltMpvPlayer {
    snapshot: Arc<Mutex<PlayerSnapshot>>,
    latest_frame: Arc<Mutex<Option<RawVideoFrame>>>,
    frame_seq: Arc<FrameSignal>,
    target_w: Arc<AtomicU32>,
    target_h: Arc<AtomicU32>,
    stats_enabled: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    render_signal: Arc<RenderSignal>,
    mpv_cell: Arc<MpvHandleCell>,
    cmd_tx: Sender<PlayerCmd>,
    ctrl_thread: Mutex<Option<JoinHandle<()>>>,
}

pub fn inbuilt_hwdec_option(hwdec: &str) -> String {
    let l = hwdec.trim().to_ascii_lowercase();
    match l.as_str() {
        "" | "auto" | "auto-safe" | "auto-copy" => "auto-copy".to_string(),
        "no" | "off" => "no".to_string(),
        "nvdec" => "nvdec-copy".to_string(),
        "d3d11va" => "d3d11va-copy".to_string(),
        "videotoolbox" => "videotoolbox-copy".to_string(),
        "vaapi" => "vaapi-copy".to_string(),
        "vulkan" => "vulkan-copy".to_string(),
        _ if l.ends_with("-copy") => l,
        _ => "auto-copy".to_string(),
    }
}

/// Hardware decoding mode for the Direct3D 11 GPU renderer backend (`d3d11`).
/// Preserves zero-copy `d3d11va`/`auto-safe` while safely using copyback for CUDA/Vulkan.
pub fn inbuilt_hwdec_option_for_d3d11(hwdec: &str) -> String {
    let l = hwdec.trim().to_ascii_lowercase();
    match l.as_str() {
        "" | "auto" | "auto-safe" => "auto-safe".to_string(),
        "d3d11va" => "d3d11va".to_string(),
        "no" | "off" => "no".to_string(),
        "nvdec" | "nvdec-copy" => "nvdec-copy".to_string(),
        "vulkan" | "vulkan-copy" => "vulkan-copy".to_string(),
        _ => inbuilt_hwdec_option(hwdec),
    }
}

/// Output scalers for the inbuilt player (both render paths).
const SCALER_OPTIONS: &[(&str, &str)] = &[
    ("scale", "spline36"),
    ("cscale", "spline36"),
    ("dscale", "mitchell"),
    ("correct-downscaling", "yes"),
    ("linear-downscaling", "yes"),
    ("sigmoid-upscaling", "yes"),
    ("dither-depth", "auto"),
];

/// Extra quality options for the software render path (used when D3D11 isn't available).
const SW_SCALER_OPTIONS: &[(&str, &str)] = &[
    ("sws-allow-zimg", "yes"),
    ("sws-scaler", "lanczos"),
    ("sws-fast", "no"),
];

/// Largest frame the GPU (D3D11) path renders: 4K UHD keeps 1440p/4K/HiDPI displays sharp.
const GPU_RENDER_MAX: (u32, u32) = (3840, 2160);

/// Largest frame the software path renders. Every frame is drawn and copied on the CPU there
/// (always the case on macOS and Linux), so stay at 1080p and let the GPU scale it up.
const SW_RENDER_MAX: (u32, u32) = (1920, 1080);

pub fn clamp_render_dimensions(raw_w: u32, raw_h: u32, max: (u32, u32)) -> (u32, u32) {
    let w = raw_w.max(320);
    let h = raw_h.max(180);
    let scale = (max.0 as f64 / w as f64)
        .min(max.1 as f64 / h as f64)
        .min(1.0);
    let scaled_w = ((w as f64 * scale).round() as u32).max(320);
    let scaled_h = ((h as f64 * scale).round() as u32).max(180);
    // Keep even dimensions without rounding width to 16px so exact viewport aspect ratio is preserved.
    let even_w = (scaled_w & !1).max(320);
    let even_h = (scaled_h & !1).max(180);
    (even_w, even_h)
}

pub fn sw_stride_for_width(w: u32) -> usize {
    ((w as usize) * 4).div_ceil(64) * 64
}

impl InbuiltMpvPlayer {
    pub fn start(req: InbuiltPlaybackRequest) -> Result<Self> {
        Self::start_with_loader(req, load_installed_libmpv)
    }

    fn start_with_loader(
        req: InbuiltPlaybackRequest,
        load: impl FnOnce() -> Result<Arc<LibMpvApi>> + Send + 'static,
    ) -> Result<Self> {
        let url = url::Url::parse(&req.stream_url).ok();
        if req.stream_url.contains('\0')
            || !url
                .is_some_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
        {
            bail!("Refusing invalid playback stream URL");
        }
        let snapshot = Arc::new(Mutex::new(PlayerSnapshot {
            item_id: req.item_id.clone(),
            title: req.title.clone(),
            paused: false,
            buffering: true,
            position_secs: req.start_seconds.unwrap_or(0) as f64,
            duration_secs: 0.0,
            cache_duration_secs: 0.0,
            cache_end_secs: req.start_seconds.unwrap_or(0) as f64,
            volume: 100.0,
            muted: false,
            speed: 1.0,
            aid: req.audio_id.clone().unwrap_or_else(|| "auto".into()),
            sid: req.subtitle_id.clone().unwrap_or_else(|| "no".into()),
            sub_visible: !req.subtitle_hidden,
            tracks: Vec::new(),
            stats: PlayerStreamStats::default(),
            file_loaded: false,
            eof_reached: false,
            error: None,
            video_aspect: None,
            video_rotate: 0,
        }));

        let latest_frame = Arc::new(Mutex::new(None));
        let frame_seq = Arc::new(FrameSignal::new());
        let target_w = Arc::new(AtomicU32::new(1280));
        let target_h = Arc::new(AtomicU32::new(720));
        let stats_enabled = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let render_signal = Arc::new(RenderSignal::new());
        let mpv_cell = Arc::new(MpvHandleCell(Mutex::new(None)));

        let (cmd_tx, cmd_rx) = mpsc::channel::<PlayerCmd>();
        let snap_t = snapshot.clone();
        let frame_t = latest_frame.clone();
        let seq_t = frame_seq.clone();
        let tw_t = target_w.clone();
        let th_t = target_h.clone();
        let st_t = stats_enabled.clone();
        let stop_t = stop_flag.clone();
        let sig_t = render_signal.clone();
        let cell_t = mpv_cell.clone();

        let ctrl_thread = thread::Builder::new()
            .name("crustyfin-inbuilt-mpv".into())
            .spawn(move || {
                // Never wait for dynamic linking, GPU setup or loadfile on the
                // UI thread. The player already displays buffering and errors
                // from this snapshot, and reports Start only after FILE_LOADED.
                let result = load().and_then(|api| {
                    if stop_t.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    run_mpv_session(
                        req,
                        api,
                        snap_t.clone(),
                        frame_t,
                        seq_t,
                        tw_t,
                        th_t,
                        st_t,
                        stop_t.clone(),
                        sig_t,
                        cell_t,
                        cmd_rx,
                    )
                });
                if let Err(err) = result {
                    if let Ok(mut snap) = snap_t.lock() {
                        snap.buffering = false;
                        snap.error = Some(super::jellyfin::user_facing_error(&err));
                    }
                    stop_t.store(true, Ordering::Release);
                }
            })
            .context("Failed spawning inbuilt MPV control thread")?;

        Ok(Self {
            snapshot,
            latest_frame,
            frame_seq,
            target_w,
            target_h,
            stats_enabled,
            stop_flag,
            render_signal,
            mpv_cell,
            cmd_tx,
            ctrl_thread: Mutex::new(Some(ctrl_thread)),
        })
    }

    pub fn client_api_version_str(&self) -> String {
        let guard = self.mpv_cell.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some((_, api)) = guard.as_ref() else {
            return "unavailable".into();
        };
        let v = unsafe { (api.client_api_version)() };
        format!("{}.{}", v >> 16, v & 0xffff)
    }

    pub fn set_target_size(&self, raw_w: u32, raw_h: u32) {
        let (w, h) = clamp_render_dimensions(raw_w, raw_h, GPU_RENDER_MAX);
        let prev_w = self.target_w.swap(w, Ordering::Relaxed);
        let prev_h = self.target_h.swap(h, Ordering::Relaxed);
        if prev_w != w || prev_h != h {
            self.render_signal.signal();
        }
    }

    pub fn set_stats_enabled(&self, enabled: bool) {
        let prev = self.stats_enabled.swap(enabled, Ordering::Relaxed);
        if enabled && !prev {
            let _ = self.cmd_tx.send(PlayerCmd::RefreshStats);
        }
    }

    pub fn frame_seq(&self) -> u64 {
        self.frame_seq.seq.load(Ordering::Acquire)
    }

    /// A stream that yields after each newly rendered frame. Only the latest subscriber is
    /// woken: the main player and PiP hand the session back and forth.
    pub fn subscribe_frames(&self) -> futures::channel::mpsc::Receiver<()> {
        let (tx, rx) = futures::channel::mpsc::channel(1);
        if let Ok(mut waker) = self.frame_seq.waker.lock() {
            *waker = Some(tx);
        }
        rx
    }

    pub fn take_latest_frame(&self) -> Option<RawVideoFrame> {
        self.latest_frame.lock().ok().and_then(|mut g| g.take())
    }

    pub fn snapshot(&self) -> PlayerSnapshot {
        self.snapshot
            .lock()
            .map(|g| g.clone())
            .unwrap_or(PlayerSnapshot {
                item_id: String::new(),
                title: String::new(),
                paused: false,
                buffering: false,
                position_secs: 0.0,
                duration_secs: 0.0,
                cache_duration_secs: 0.0,
                cache_end_secs: 0.0,
                volume: 100.0,
                muted: false,
                speed: 1.0,
                aid: "auto".into(),
                sid: "no".into(),
                sub_visible: true,
                tracks: Vec::new(),
                stats: PlayerStreamStats::default(),
                file_loaded: false,
                eof_reached: false,
                error: None,
                video_aspect: None,
                video_rotate: 0,
            })
    }

    fn send_cmd(&self, cmd: PlayerCmd) {
        let _ = self.cmd_tx.send(cmd);
        if let Ok(guard) = self.mpv_cell.0.lock()
            && let Some((handle, api)) = guard.as_ref()
        {
            unsafe { (api.wakeup)(handle.0) };
        }
    }

    pub fn toggle_pause(&self) {
        self.send_cmd(PlayerCmd::TogglePause);
    }

    pub fn set_paused(&self, paused: bool) {
        self.send_cmd(PlayerCmd::SetPaused(paused));
    }

    pub fn seek_absolute(&self, secs: f64) {
        let target = secs.max(0.0);
        if let Ok(mut s) = self.snapshot.lock() {
            s.position_secs = target;
        }
        self.send_cmd(PlayerCmd::SeekAbsolute(target));
    }

    pub fn stop_playback(&self) {
        self.send_cmd(PlayerCmd::StopPlayback);
    }

    pub fn seek_relative(&self, delta_secs: f64) {
        self.send_cmd(PlayerCmd::SeekRelative(delta_secs));
    }

    pub fn set_volume(&self, volume: f64) {
        let clamped = volume.clamp(0.0, 150.0);
        if let Ok(mut s) = self.snapshot.lock() {
            s.volume = clamped;
        }
        self.send_cmd(PlayerCmd::SetVolume(clamped));
    }

    pub fn toggle_mute(&self) {
        if let Ok(mut s) = self.snapshot.lock() {
            s.muted = !s.muted;
        }
        self.send_cmd(PlayerCmd::ToggleMute);
    }

    pub fn set_muted(&self, muted: bool) {
        if let Ok(mut s) = self.snapshot.lock() {
            s.muted = muted;
        }
        self.send_cmd(PlayerCmd::SetMuted(muted));
    }

    pub fn set_speed(&self, speed: f64) {
        self.send_cmd(PlayerCmd::SetSpeed(speed.clamp(0.25, 4.0)));
    }

    /// Shows the next frame (`forward`) or the one before, and pauses there.
    pub fn frame_step(&self, forward: bool) {
        self.send_cmd(PlayerCmd::FrameStep(forward));
    }

    pub fn set_audio_track(&self, aid: &str) {
        self.send_cmd(PlayerCmd::SetPropertyStr("aid", aid.to_string()));
    }

    /// Shows or hides the selected subtitle track. Unlike switching the track off and on, this
    /// keeps mpv reading it, so it takes effect at once without the stream rebuffering.
    pub fn set_subtitles_visible(&self, visible: bool) {
        // Noted at once, so a second `V` straight after reads the new state rather than the old.
        if let Ok(mut s) = self.snapshot.lock() {
            s.sub_visible = visible;
        }
        self.send_cmd(PlayerCmd::SetPropertyStr(
            "sub-visibility",
            if visible { "yes" } else { "no" }.to_string(),
        ));
    }

    pub fn set_subtitle_track(&self, sid: &str) {
        self.send_cmd(PlayerCmd::SetPropertyStr("sid", sid.to_string()));
    }

    /// Raises subtitles: mpv's `sub-pos`, where 100 is the normal spot at the bottom and lower
    /// values lift them by that share of the screen height.
    pub fn set_subtitle_position(&self, sub_pos: i64) {
        self.send_cmd(PlayerCmd::SetPropertyDouble(
            "sub-pos",
            sub_pos.clamp(0, 100) as f64,
        ));
    }

    pub fn apply_subtitle_style(&self, style: SubtitleStyleSettings) {
        let (border_style, back_color, border_size, shadow_off) = style.background.mpv_params();
        self.send_cmd(PlayerCmd::SetPropertyDouble(
            "sub-scale",
            style.size.scale(),
        ));
        self.send_cmd(PlayerCmd::SetPropertyStr(
            "sub-color",
            style.color.mpv_hex().to_string(),
        ));
        self.send_cmd(PlayerCmd::SetPropertyStr(
            "sub-border-style",
            border_style.to_string(),
        ));
        self.send_cmd(PlayerCmd::SetPropertyStr(
            "sub-back-color",
            back_color.to_string(),
        ));
        self.send_cmd(PlayerCmd::SetPropertyStr(
            "sub-border-size",
            border_size.to_string(),
        ));
        self.send_cmd(PlayerCmd::SetPropertyStr(
            "sub-shadow-offset",
            shadow_off.to_string(),
        ));
    }

    pub fn is_stopped(&self) -> bool {
        self.stop_flag.load(Ordering::Acquire)
    }

    pub fn shutdown(&self) {
        let handle = self.ctrl_thread.lock().ok().and_then(|mut g| g.take());
        if let Some(handle) = handle {
            self.stop_flag.store(true, Ordering::SeqCst);
            self.send_cmd(PlayerCmd::Stop);
            self.render_signal.signal();
            let _ = handle.join();
        }
    }
}

impl Drop for InbuiltMpvPlayer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(target_os = "windows")]
mod d3d11_backend {
    use super::*;
    use windows::Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
            },
            Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
                ID3D11DeviceContext, ID3D11Texture2D,
            },
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        },
    };
    use windows::core::Interface;

    pub(super) struct D3d11Renderer {
        pub(super) device: ID3D11Device,
        context: ID3D11DeviceContext,
        rt_tex: Option<ID3D11Texture2D>,
        staging_tex: Option<ID3D11Texture2D>,
        tex_w: u32,
        tex_h: u32,
    }

    // All render_* methods execute exclusively on `crustyfin-inbuilt-mpv-render`.
    unsafe impl Send for D3d11Renderer {}

    impl D3d11Renderer {
        pub(super) fn create() -> Result<Self> {
            let levels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
            ];
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            let hw_res = unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            };
            if hw_res.is_err() {
                device = None;
                context = None;
                unsafe {
                    D3D11CreateDevice(
                        None,
                        D3D_DRIVER_TYPE_WARP,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        Some(&levels),
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )
                }
                .context("D3D11CreateDevice failed for both hardware and WARP adapters")?;
            }
            Ok(Self {
                device: device.context("D3D11CreateDevice did not return ID3D11Device")?,
                context: context.context("D3D11CreateDevice did not return ID3D11DeviceContext")?,
                rt_tex: None,
                staging_tex: None,
                tex_w: 0,
                tex_h: 0,
            })
        }

        pub(super) fn device_raw(&self) -> *mut c_void {
            self.device.as_raw()
        }

        fn ensure_textures(&mut self, w: u32, h: u32) -> Result<()> {
            if self.tex_w == w
                && self.tex_h == h
                && self.rt_tex.is_some()
                && self.staging_tex.is_some()
            {
                return Ok(());
            }
            let rt_desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut rt = None;
            unsafe { self.device.CreateTexture2D(&rt_desc, None, Some(&mut rt)) }
                .context("Failed creating D3D11 render target texture")?;

            let st_desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging = None;
            unsafe {
                self.device
                    .CreateTexture2D(&st_desc, None, Some(&mut staging))
            }
            .context("Failed creating D3D11 staging readback texture")?;

            self.rt_tex = rt;
            self.staging_tex = staging;
            self.tex_w = w;
            self.tex_h = h;
            Ok(())
        }

        pub(super) fn render_frame(
            &mut self,
            api: &LibMpvApi,
            render_ctx: *mut MpvRenderContext,
            w: u32,
            h: u32,
        ) -> Option<RawVideoFrame> {
            self.ensure_textures(w, h).ok()?;
            let rt_tex = self.rt_tex.as_ref()?;
            let staging_tex = self.staging_tex.as_ref()?;

            let mut fbo = MpvD3d11Fbo {
                tex: rt_tex.as_raw(),
            };
            // Never block inside libmpv: update_callback + GPUI VSync pace presentation.
            let mut block_flag: c_int = 0;
            let mut params = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_D3D11_FBO,
                    data: (&mut fbo as *mut MpvD3d11Fbo) as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                    data: (&mut block_flag as *mut c_int) as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];
            let rc = unsafe { (api.render_context_render)(render_ctx, params.as_mut_ptr()) };
            if rc < 0 {
                return None;
            }

            unsafe { self.context.CopyResource(staging_tex, rt_tex) };
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if unsafe {
                self.context
                    .Map(staging_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            }
            .is_err()
            {
                return None;
            }

            let row_bytes = (w as usize) * 4;
            let total_bytes = row_bytes * (h as usize);
            let mut bgra = Vec::with_capacity(total_bytes);
            let pitch = mapped.RowPitch as usize;
            if pitch >= row_bytes && !mapped.pData.is_null() {
                unsafe {
                    if pitch == row_bytes {
                        ptr::copy_nonoverlapping(
                            mapped.pData as *const u8,
                            bgra.as_mut_ptr(),
                            total_bytes,
                        );
                    } else {
                        for y in 0..(h as usize) {
                            ptr::copy_nonoverlapping(
                                (mapped.pData as *const u8).add(pitch * y),
                                bgra.as_mut_ptr().add(row_bytes * y),
                                row_bytes,
                            );
                        }
                    }
                    bgra.set_len(total_bytes);
                }
            } else {
                bgra.resize(total_bytes, 0);
            }
            unsafe { self.context.Unmap(staging_tex, 0) };

            Some(RawVideoFrame {
                width: w,
                height: h,
                bgra,
            })
        }
    }
}

enum RenderBackend {
    #[cfg(target_os = "windows")]
    D3d11(d3d11_backend::D3d11Renderer),
    Sw,
}

#[allow(clippy::too_many_arguments)]
fn run_mpv_session(
    req: InbuiltPlaybackRequest,
    api: Arc<LibMpvApi>,
    snapshot: Arc<Mutex<PlayerSnapshot>>,
    latest_frame: Arc<Mutex<Option<RawVideoFrame>>>,
    frame_seq: Arc<FrameSignal>,
    target_w: Arc<AtomicU32>,
    target_h: Arc<AtomicU32>,
    stats_enabled: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    render_signal: Arc<RenderSignal>,
    mpv_cell: Arc<MpvHandleCell>,
    cmd_rx: mpsc::Receiver<PlayerCmd>,
) -> Result<()> {
    let mpv = unsafe { (api.create)() };
    if mpv.is_null() {
        bail!("mpv_create returned null");
    }

    let setup_res = (|| -> Result<(*mut MpvRenderContext, RenderBackend)> {
        unsafe {
            #[cfg(target_os = "windows")]
            let d3d11_dev = if req.audio_only {
                None
            } else {
                d3d11_backend::D3d11Renderer::create().ok()
            };
            #[cfg(not(target_os = "windows"))]
            let d3d11_dev: Option<()> = None;

            if req.audio_only {
                api.set_opt(mpv, "vid", "no")?;
                api.set_opt(mpv, "vo", "null")?;
                api.set_opt(mpv, "keep-open", "no")?;
            } else {
                let resolved_hwdec =
                    crate::backend::models::HwdecCapabilities::detect().resolve_hwdec(&req.hwdec);
                api.set_opt(mpv, "vo", "libmpv")?;
                if d3d11_dev.is_some() {
                    #[cfg(target_os = "windows")]
                    api.set_opt(
                        mpv,
                        "hwdec",
                        &inbuilt_hwdec_option_for_d3d11(resolved_hwdec),
                    )?;
                    let _ = api.set_opt(mpv, "fbo-format", "rgba16f");
                } else {
                    api.set_opt(mpv, "hwdec", &inbuilt_hwdec_option(resolved_hwdec))?;
                    for (name, val) in SW_SCALER_OPTIONS {
                        let _ = api.set_opt(mpv, name, val);
                    }
                }
                for (name, val) in SCALER_OPTIONS {
                    let _ = api.set_opt(mpv, name, val);
                }
                // Accurate HDR10 / HLG / Dolby Vision tone-mapping & BT.2020 -> BT.709 gamut compression
                // matching External MPV's gpu-next / libplacebo color pipeline.
                let _ = api.set_opt(mpv, "tone-mapping", "auto");
                let _ = api.set_opt(mpv, "gamut-mapping-mode", "auto");
                let _ = api.set_opt(mpv, "hdr-compute-peak", "yes");
                let _ = api.set_opt(mpv, "target-prim", "bt.709");
                let _ = api.set_opt(mpv, "target-colorspace-hint", "no");
                let _ = api.set_opt(mpv, "background", "color");
                let _ = api.set_opt(mpv, "background-color", "#FF000000");
                api.set_opt(mpv, "keep-open", "yes")?;
            }

            if let Some(vol) = req.initial_volume {
                let clamped = vol.clamp(0.0, 100.0);
                let _ = api.set_opt(mpv, "volume", &format!("{:.1}", clamped));
                if let Ok(mut s) = snapshot.lock() {
                    s.volume = clamped;
                }
            }
            if req.initial_muted {
                let _ = api.set_opt(mpv, "mute", "yes");
                if let Ok(mut s) = snapshot.lock() {
                    s.muted = true;
                }
            }

            api.set_opt(mpv, "osc", "no")?;
            api.set_opt(mpv, "osd-level", "0")?;
            api.set_opt(mpv, "input-default-bindings", "no")?;
            api.set_opt(mpv, "input-vo-keyboard", "no")?;
            api.set_opt(mpv, "terminal", "no")?;
            api.set_opt(mpv, "msg-level", "all=warn")?;
            // Hardening: this embedded instance only ever plays Jellyfin streams. Never run the
            // ytdl hook (it would spawn yt-dlp/youtube-dl from PATH on a load failure), user
            // scripts, mpv.conf or auto-profiles from the user's mpv config dir.
            let _ = api.set_opt(mpv, "ytdl", "no");
            let _ = api.set_opt(mpv, "load-scripts", "no");
            let _ = api.set_opt(mpv, "config", "no");
            let _ = api.set_opt(mpv, "load-auto-profiles", "no");
            api.set_opt(mpv, "cache", "yes")?;
            let cache_mb = req.cache_size.trim();
            if !cache_mb.is_empty() {
                let _ = api.set_opt(mpv, "demuxer-max-bytes", &format!("{}M", cache_mb));
            }
            let _ = api.set_opt(mpv, "demuxer-readahead-secs", "40");
            if req.audio_passthrough {
                let _ = api.set_opt(mpv, "audio-spdif", "ac3,dts,eac3,truehd,dtshd");
            }
            if let Some(sec) = req.start_seconds
                && sec > 0
            {
                let _ = api.set_opt(mpv, "start", &sec.to_string());
            }
            if let Some(aid) = req.audio_id.as_deref()
                && !aid.trim().is_empty()
            {
                let _ = api.set_opt(mpv, "aid", aid.trim());
            }
            if let Some(sid) = req.subtitle_id.as_deref()
                && !sid.trim().is_empty()
            {
                let _ = api.set_opt(mpv, "sid", sid.trim());
            }
            if req.subtitle_hidden {
                let _ = api.set_opt(mpv, "sub-visibility", "no");
            }
            if let Some(alang) = req.audio_lang.as_deref()
                && !alang.trim().is_empty()
            {
                let _ = api.set_opt(mpv, "alang", alang.trim());
            }
            if let Some(slang) = req.subtitle_lang.as_deref()
                && !slang.trim().is_empty()
            {
                let _ = api.set_opt(mpv, "slang", slang.trim());
            }
            let (sub_bstyle, sub_back, sub_bsize, sub_shadow) =
                req.subtitle_style.background.mpv_params();
            let _ = api.set_opt(
                mpv,
                "sub-scale",
                &format!("{:.2}", req.subtitle_style.size.scale()),
            );
            let _ = api.set_opt(mpv, "sub-color", req.subtitle_style.color.mpv_hex());
            let _ = api.set_opt(mpv, "sub-border-style", sub_bstyle);
            let _ = api.set_opt(mpv, "sub-back-color", sub_back);
            let _ = api.set_opt(mpv, "sub-border-size", sub_bsize);
            let _ = api.set_opt(mpv, "sub-shadow-offset", sub_shadow);
            if let Some(tok) = req.token.as_deref()
                && let Some(headers) = build_mpv_http_header_fields(tok)
            {
                let _ = api.set_opt(mpv, "http-header-fields", &headers);
            }

            let rc = (api.initialize)(mpv);
            if rc < 0 {
                bail!("mpv_initialize failed: {}", api.err_msg(rc));
            }
            if req.audio_passthrough
                && let Ok(lvl) = CString::new("v")
            {
                (api.request_log_messages)(mpv, lvl.as_ptr());
            }

            api.observe(mpv, 1, "time-pos", MPV_FORMAT_DOUBLE);
            api.observe(mpv, 2, "duration", MPV_FORMAT_DOUBLE);
            api.observe(mpv, 3, "pause", MPV_FORMAT_FLAG);
            api.observe(mpv, 4, "volume", MPV_FORMAT_DOUBLE);
            api.observe(mpv, 5, "mute", MPV_FORMAT_FLAG);
            api.observe(mpv, 6, "paused-for-cache", MPV_FORMAT_FLAG);
            api.observe(mpv, 7, "speed", MPV_FORMAT_DOUBLE);
            api.observe(mpv, 8, "aid", MPV_FORMAT_STRING);
            api.observe(mpv, 9, "sid", MPV_FORMAT_STRING);
            api.observe(mpv, 10, "track-list/count", MPV_FORMAT_INT64);
            api.observe(mpv, 11, "demuxer-cache-duration", MPV_FORMAT_DOUBLE);
            api.observe(mpv, 12, "demuxer-cache-time", MPV_FORMAT_DOUBLE);
            api.observe(mpv, 13, "eof-reached", MPV_FORMAT_FLAG);
            api.observe(mpv, 14, "video-params/aspect", MPV_FORMAT_DOUBLE);
            api.observe(mpv, 15, "video-params/rotate", MPV_FORMAT_INT64);
            api.observe(mpv, 16, "sub-visibility", MPV_FORMAT_FLAG);

            if req.audio_only {
                return Ok((ptr::null_mut(), RenderBackend::Sw));
            }

            #[cfg(target_os = "windows")]
            if let Some(d3d11) = d3d11_dev {
                let api_d3d11 = CString::new("d3d11")?;
                let mut d3d11_init = MpvD3d11InitParams {
                    device: d3d11.device_raw(),
                };
                let mut params = [
                    MpvRenderParam {
                        param_type: MPV_RENDER_PARAM_API_TYPE,
                        data: api_d3d11.as_ptr() as *mut c_void,
                    },
                    MpvRenderParam {
                        param_type: MPV_RENDER_PARAM_D3D11_INIT_PARAMS,
                        data: (&mut d3d11_init as *mut MpvD3d11InitParams) as *mut c_void,
                    },
                    MpvRenderParam {
                        param_type: MPV_RENDER_PARAM_INVALID,
                        data: ptr::null_mut(),
                    },
                ];
                let mut render_ctx: *mut MpvRenderContext = ptr::null_mut();
                let rc_r = (api.render_context_create)(&mut render_ctx, mpv, params.as_mut_ptr());
                if rc_r >= 0 && !render_ctx.is_null() {
                    return Ok((render_ctx, RenderBackend::D3d11(d3d11)));
                }
            }

            let api_sw = CString::new("sw")?;
            let mut params = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_API_TYPE,
                    data: api_sw.as_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];
            let mut render_ctx: *mut MpvRenderContext = ptr::null_mut();
            let rc_r = (api.render_context_create)(&mut render_ctx, mpv, params.as_mut_ptr());
            if rc_r < 0 || render_ctx.is_null() {
                bail!("mpv_render_context_create failed: {}", api.err_msg(rc_r));
            }
            Ok((render_ctx, RenderBackend::Sw))
        }
    })();

    let (render_ctx, mut backend) = match setup_res {
        Ok(pair) => pair,
        Err(e) => {
            unsafe { (api.terminate_destroy)(mpv) };
            return Err(e);
        }
    };

    if let Ok(mut guard) = mpv_cell.0.lock() {
        *guard = Some((SendMpvHandle(mpv), api.clone()));
    }

    // Store callback pointer using Arc::into_raw when a video render context exists.
    let cb_ptr: Option<*mut c_void> = if !render_ctx.is_null() {
        let p = Arc::into_raw(render_signal.clone()) as *mut c_void;
        unsafe {
            (api.render_context_set_update_callback)(render_ctx, Some(on_mpv_render_update), p);
        }
        Some(p)
    } else {
        None
    };

    let cleanup_early = |api: &LibMpvApi| {
        if let Ok(mut guard) = mpv_cell.0.lock() {
            *guard = None;
        }
        unsafe {
            if let Some(cb) = cb_ptr {
                (api.render_context_set_update_callback)(render_ctx, None, ptr::null_mut());
                (api.render_context_free)(render_ctx);
                drop(Arc::from_raw(cb as *const RenderSignal));
            }
            (api.terminate_destroy)(mpv);
        }
    };

    // The user may have closed the player while the renderer was starting.
    if stop_flag.load(Ordering::Acquire) {
        cleanup_early(&api);
        return Ok(());
    }

    // Load media URL
    match (
        CString::new("loadfile"),
        CString::new(req.stream_url.as_str()),
    ) {
        (Ok(cmd), Ok(url)) => {
            let args = [cmd.as_ptr(), url.as_ptr(), ptr::null()];
            let rc = unsafe { (api.command)(mpv, args.as_ptr()) };
            if rc < 0 {
                cleanup_early(&api);
                bail!("Failed loading media stream: {}", api.err_msg(rc));
            }
        }
        _ => {
            cleanup_early(&api);
            bail!("Stream URL contains invalid NUL byte");
        }
    }

    // Spawn dedicated render worker thread only when rendering video frames.
    let render_thread = if !render_ctx.is_null() {
        let api_r = api.clone();
        let frame_r = latest_frame;
        let seq_r = frame_seq;
        let tw_r = target_w;
        let th_r = target_h;
        let stop_r = stop_flag.clone();
        let sig_r = render_signal.clone();
        let send_ctx = SendRenderCtx(render_ctx);

        Some(
            thread::Builder::new()
                .name("crustyfin-inbuilt-mpv-render".into())
                .spawn(move || {
                    let ctx = send_ctx;
                    let ctx = ctx.0;
                    let fmt_c = CString::new("bgra").unwrap();
                    let mut last_rendered_size: (u32, u32) = (0, 0);
                    let mut has_rendered_any_frame = false;
                    let mut sw_scratch: Vec<u8> = Vec::new();
                    loop {
                        {
                            let Ok(mut dirty) = sig_r.lock.lock() else {
                                break;
                            };
                            while !*dirty && !stop_r.load(Ordering::Acquire) {
                                match sig_r.cv.wait_timeout(dirty, Duration::from_millis(80)) {
                                    Ok((g, _)) => dirty = g,
                                    Err(_) => return,
                                }
                            }
                            *dirty = false;
                        }
                        if stop_r.load(Ordering::Acquire) {
                            break;
                        }

                        let flags = unsafe { (api_r.render_context_update)(ctx) };
                        let needs_frame = (flags & MPV_RENDER_UPDATE_FRAME) != 0;
                        let w = tw_r.load(Ordering::Acquire).max(320);
                        let h = th_r.load(Ordering::Acquire).max(180);
                        let (w, h) = if matches!(backend, RenderBackend::Sw) {
                            clamp_render_dimensions(w, h, SW_RENDER_MAX)
                        } else {
                            (w, h)
                        };
                        let size_changed = has_rendered_any_frame && (w, h) != last_rendered_size;
                        if !needs_frame && !size_changed {
                            continue;
                        }

                        let rendered = match &mut backend {
                            #[cfg(target_os = "windows")]
                            RenderBackend::D3d11(d3d11) => d3d11.render_frame(&api_r, ctx, w, h),
                            RenderBackend::Sw => {
                                let row_bytes = (w as usize) * 4;
                                let stride = sw_stride_for_width(w);
                                let needed = stride * (h as usize);
                                if sw_scratch.len() != needed {
                                    // `vec!` of zeros allocates already-zeroed pages, so this is cheap.
                                    sw_scratch = vec![0u8; needed];
                                }
                                let mut size = [w as c_int, h as c_int];
                                let mut stride_c = stride;
                                let mut block_flag: c_int = 0;
                                let mut params = [
                                    MpvRenderParam {
                                        param_type: MPV_RENDER_PARAM_SW_SIZE,
                                        data: size.as_mut_ptr() as *mut c_void,
                                    },
                                    MpvRenderParam {
                                        param_type: MPV_RENDER_PARAM_SW_FORMAT,
                                        data: fmt_c.as_ptr() as *mut c_void,
                                    },
                                    MpvRenderParam {
                                        param_type: MPV_RENDER_PARAM_SW_STRIDE,
                                        data: (&mut stride_c as *mut usize) as *mut c_void,
                                    },
                                    MpvRenderParam {
                                        param_type: MPV_RENDER_PARAM_SW_POINTER,
                                        data: sw_scratch.as_mut_ptr() as *mut c_void,
                                    },
                                    MpvRenderParam {
                                        param_type: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                                        data: (&mut block_flag as *mut c_int) as *mut c_void,
                                    },
                                    MpvRenderParam {
                                        param_type: MPV_RENDER_PARAM_INVALID,
                                        data: ptr::null_mut(),
                                    },
                                ];

                                let rc = unsafe {
                                    (api_r.render_context_render)(ctx, params.as_mut_ptr())
                                };
                                if rc >= 0 {
                                    let bgra = if stride == row_bytes {
                                        // Hand the buffer over instead of copying it; the next frame
                                        // allocates a fresh one.
                                        std::mem::take(&mut sw_scratch)
                                    } else {
                                        let mut packed =
                                            Vec::with_capacity(row_bytes * (h as usize));
                                        for y in 0..(h as usize) {
                                            let src_off = y * stride;
                                            packed.extend_from_slice(
                                                &sw_scratch[src_off..src_off + row_bytes],
                                            );
                                        }
                                        packed
                                    };
                                    Some(RawVideoFrame {
                                        width: w,
                                        height: h,
                                        bgra,
                                    })
                                } else {
                                    None
                                }
                            }
                        };

                        if let Some(frame) = rendered {
                            last_rendered_size = (w, h);
                            has_rendered_any_frame = true;
                            if let Ok(mut slot) = frame_r.lock() {
                                *slot = Some(frame);
                            }
                            seq_r.publish();
                        }
                    }
                }),
        )
    } else {
        None
    };

    // Control + event loop on mpv core handle
    let mut stats_poll_counter: u32 = 0;
    // Keeps the screen awake while this session plays; released when the loop ends.
    let mut wake_lock = WakeLockGuard::new();
    let mut external_subs_added = false;
    while !stop_flag.load(Ordering::Acquire) {
        if let Ok(s) = snapshot.lock() {
            wake_lock.set(wake_mode_for(
                s.file_loaded,
                s.paused,
                s.eof_reached,
                s.error.is_some(),
                req.audio_only,
            ));
        }
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                PlayerCmd::Stop => {
                    stop_flag.store(true, Ordering::SeqCst);
                    break;
                }
                PlayerCmd::StopPlayback => {
                    if let Ok(c) = CString::new("stop") {
                        let args = [c.as_ptr(), ptr::null()];
                        let rc = unsafe { (api.command)(mpv, args.as_ptr()) };
                        if rc < 0 {
                            log::warn!("Could not stop local playback: {}", api.err_msg(rc));
                        }
                    }
                    if let Ok(mut s) = snapshot.lock() {
                        s.file_loaded = false;
                        s.buffering = false;
                        s.paused = true;
                        s.position_secs = 0.0;
                        s.eof_reached = false;
                    }
                }
                PlayerCmd::TogglePause => {
                    let cur = unsafe { api.get_prop_flag(mpv, "pause") }.unwrap_or(false);
                    let mut next: c_int = if cur { 0 } else { 1 };
                    if let Ok(cname) = CString::new("pause") {
                        unsafe {
                            (api.set_property)(
                                mpv,
                                cname.as_ptr(),
                                MPV_FORMAT_FLAG,
                                (&mut next as *mut c_int) as *mut c_void,
                            )
                        };
                    }
                }
                PlayerCmd::SetPaused(p) => {
                    let mut v: c_int = if p { 1 } else { 0 };
                    if let Ok(cname) = CString::new("pause") {
                        unsafe {
                            (api.set_property)(
                                mpv,
                                cname.as_ptr(),
                                MPV_FORMAT_FLAG,
                                (&mut v as *mut c_int) as *mut c_void,
                            )
                        };
                    }
                }
                PlayerCmd::SeekAbsolute(secs) => {
                    if let (Ok(c), Ok(t), Ok(m)) = (
                        CString::new("seek"),
                        CString::new(format!("{:.3}", secs)),
                        CString::new("absolute"),
                    ) {
                        let args = [c.as_ptr(), t.as_ptr(), m.as_ptr(), ptr::null()];
                        unsafe { (api.command)(mpv, args.as_ptr()) };
                    }
                }
                PlayerCmd::FrameStep(forward) => {
                    let name = if forward {
                        "frame-step"
                    } else {
                        "frame-back-step"
                    };
                    if let Ok(c) = CString::new(name) {
                        let args = [c.as_ptr(), ptr::null()];
                        unsafe { (api.command)(mpv, args.as_ptr()) };
                    }
                }
                PlayerCmd::SeekRelative(delta) => {
                    // Exact: a plain relative seek lands on a keyframe, which in some files is
                    // 10 s or more from where "10 seconds on" should be.
                    if let (Ok(c), Ok(t), Ok(m)) = (
                        CString::new("seek"),
                        CString::new(format!("{:.3}", delta)),
                        CString::new("relative+exact"),
                    ) {
                        let args = [c.as_ptr(), t.as_ptr(), m.as_ptr(), ptr::null()];
                        unsafe { (api.command)(mpv, args.as_ptr()) };
                    }
                }
                PlayerCmd::SetVolume(vol) => {
                    let mut v: c_double = vol;
                    if let Ok(cname) = CString::new("volume") {
                        unsafe {
                            (api.set_property)(
                                mpv,
                                cname.as_ptr(),
                                MPV_FORMAT_DOUBLE,
                                (&mut v as *mut c_double) as *mut c_void,
                            )
                        };
                    }
                }
                PlayerCmd::ToggleMute => {
                    let cur = unsafe { api.get_prop_flag(mpv, "mute") }.unwrap_or(false);
                    let mut next: c_int = if cur { 0 } else { 1 };
                    if let Ok(cname) = CString::new("mute") {
                        unsafe {
                            (api.set_property)(
                                mpv,
                                cname.as_ptr(),
                                MPV_FORMAT_FLAG,
                                (&mut next as *mut c_int) as *mut c_void,
                            )
                        };
                    }
                }
                PlayerCmd::SetMuted(muted) => {
                    let mut next: c_int = if muted { 1 } else { 0 };
                    if let Ok(cname) = CString::new("mute") {
                        unsafe {
                            (api.set_property)(
                                mpv,
                                cname.as_ptr(),
                                MPV_FORMAT_FLAG,
                                (&mut next as *mut c_int) as *mut c_void,
                            )
                        };
                    }
                }
                PlayerCmd::SetSpeed(spd) => {
                    let mut v: c_double = spd;
                    if let Ok(cname) = CString::new("speed") {
                        unsafe {
                            (api.set_property)(
                                mpv,
                                cname.as_ptr(),
                                MPV_FORMAT_DOUBLE,
                                (&mut v as *mut c_double) as *mut c_void,
                            )
                        };
                    }
                }
                PlayerCmd::SetPropertyStr(prop, val) => {
                    if let (Ok(cp), Ok(cv)) = (CString::new(prop), CString::new(val)) {
                        unsafe { (api.set_property_string)(mpv, cp.as_ptr(), cv.as_ptr()) };
                    }
                    if prop == "aid" || prop == "sid" {
                        refresh_tracks(&api, mpv, &snapshot);
                        refresh_stream_stats(&api, mpv, &snapshot);
                    }
                }
                PlayerCmd::SetPropertyDouble(prop, val) => {
                    let mut v: c_double = val;
                    if let Ok(cp) = CString::new(prop) {
                        unsafe {
                            (api.set_property)(
                                mpv,
                                cp.as_ptr(),
                                MPV_FORMAT_DOUBLE,
                                (&mut v as *mut c_double) as *mut c_void,
                            )
                        };
                    }
                }
                PlayerCmd::RefreshStats => {
                    refresh_stream_stats(&api, mpv, &snapshot);
                }
            }
        }

        if stop_flag.load(Ordering::Acquire) {
            break;
        }

        let ev_ptr = unsafe { (api.wait_event)(mpv, 0.25) };
        if ev_ptr.is_null() {
            stats_poll_counter = stats_poll_counter.wrapping_add(1);
            if stats_enabled.load(Ordering::Acquire) && stats_poll_counter.is_multiple_of(3) {
                refresh_stream_stats(&api, mpv, &snapshot);
            }
            continue;
        }
        let ev = unsafe { &*ev_ptr };
        match ev.event_id {
            MPV_EVENT_LOG_MESSAGE => {
                if !ev.data.is_null() {
                    let lm = unsafe { &*(ev.data as *const MpvEventLogMessage) };
                    if !lm.text.is_null() {
                        let txt = unsafe { CStr::from_ptr(lm.text) }.to_string_lossy();
                        if is_spdif_pcm_fallback_log(&txt) {
                            recover_pcm_audio_after_spdif_fallback(&api, mpv);
                        }
                    }
                }
            }
            MPV_EVENT_NONE => {
                stats_poll_counter = stats_poll_counter.wrapping_add(1);
                if stats_enabled.load(Ordering::Acquire) && stats_poll_counter.is_multiple_of(3) {
                    refresh_stream_stats(&api, mpv, &snapshot);
                }
            }
            MPV_EVENT_SHUTDOWN => {
                stop_flag.store(true, Ordering::SeqCst);
                break;
            }
            MPV_EVENT_FILE_LOADED => {
                if let Ok(mut s) = snapshot.lock() {
                    s.file_loaded = true;
                    s.buffering = false;
                }
                if !external_subs_added {
                    external_subs_added = true;
                    add_external_subtitles(&api, mpv, &req.external_subtitles);
                }
                refresh_tracks(&api, mpv, &snapshot);
                refresh_stream_stats(&api, mpv, &snapshot);
            }
            MPV_EVENT_END_FILE => {
                if !ev.data.is_null() {
                    let end = unsafe { &*(ev.data as *const MpvEventEndFile) };
                    if let Ok(mut s) = snapshot.lock() {
                        s.buffering = false;
                        if end.reason == MPV_END_FILE_REASON_EOF {
                            s.eof_reached = true;
                        } else if end.reason == MPV_END_FILE_REASON_ERROR {
                            s.error = Some(format!("Playback error: {}", api.err_msg(end.error)));
                        }
                    }
                }
            }
            MPV_EVENT_PROPERTY_CHANGE => {
                if ev.data.is_null() {
                    continue;
                }
                let prop = unsafe { &*(ev.data as *const MpvEventProperty) };
                if prop.data.is_null() {
                    continue;
                }
                match ev.reply_userdata {
                    1 if prop.format == MPV_FORMAT_DOUBLE => {
                        let val = unsafe { *(prop.data as *const c_double) };
                        if val.is_finite()
                            && let Ok(mut s) = snapshot.lock()
                        {
                            s.position_secs = val.max(0.0);
                        }
                    }
                    2 if prop.format == MPV_FORMAT_DOUBLE => {
                        let val = unsafe { *(prop.data as *const c_double) };
                        if val.is_finite()
                            && let Ok(mut s) = snapshot.lock()
                        {
                            s.duration_secs = val.max(0.0);
                        }
                    }
                    3 if prop.format == MPV_FORMAT_FLAG => {
                        let val = unsafe { *(prop.data as *const c_int) } != 0;
                        if let Ok(mut s) = snapshot.lock() {
                            s.paused = val;
                        }
                    }
                    4 if prop.format == MPV_FORMAT_DOUBLE => {
                        let val = unsafe { *(prop.data as *const c_double) };
                        if val.is_finite()
                            && let Ok(mut s) = snapshot.lock()
                        {
                            s.volume = val;
                        }
                    }
                    5 if prop.format == MPV_FORMAT_FLAG => {
                        let val = unsafe { *(prop.data as *const c_int) } != 0;
                        if let Ok(mut s) = snapshot.lock() {
                            s.muted = val;
                        }
                    }
                    6 if prop.format == MPV_FORMAT_FLAG => {
                        let val = unsafe { *(prop.data as *const c_int) } != 0;
                        if let Ok(mut s) = snapshot.lock() {
                            s.buffering = val;
                        }
                    }
                    7 if prop.format == MPV_FORMAT_DOUBLE => {
                        let val = unsafe { *(prop.data as *const c_double) };
                        if val.is_finite()
                            && let Ok(mut s) = snapshot.lock()
                        {
                            s.speed = val;
                        }
                    }
                    8 if prop.format == MPV_FORMAT_STRING => {
                        let cptr = unsafe { *(prop.data as *const *const c_char) };
                        if !cptr.is_null() {
                            let val = unsafe { CStr::from_ptr(cptr) }
                                .to_string_lossy()
                                .into_owned();
                            if let Ok(mut s) = snapshot.lock() {
                                s.aid = val;
                            }
                        }
                    }
                    9 if prop.format == MPV_FORMAT_STRING => {
                        let cptr = unsafe { *(prop.data as *const *const c_char) };
                        if !cptr.is_null() {
                            let val = unsafe { CStr::from_ptr(cptr) }
                                .to_string_lossy()
                                .into_owned();
                            if let Ok(mut s) = snapshot.lock() {
                                s.sid = val;
                            }
                        }
                    }
                    10 if prop.format == MPV_FORMAT_INT64 => {
                        refresh_tracks(&api, mpv, &snapshot);
                    }
                    11 if prop.format == MPV_FORMAT_DOUBLE => {
                        let val = unsafe { *(prop.data as *const c_double) };
                        if val.is_finite()
                            && let Ok(mut s) = snapshot.lock()
                        {
                            s.cache_duration_secs = val.max(0.0);
                            let computed_end = s.position_secs + s.cache_duration_secs;
                            if s.cache_end_secs < computed_end {
                                s.cache_end_secs = computed_end;
                            }
                        }
                    }
                    12 if prop.format == MPV_FORMAT_DOUBLE => {
                        let val = unsafe { *(prop.data as *const c_double) };
                        if val.is_finite()
                            && let Ok(mut s) = snapshot.lock()
                        {
                            s.cache_end_secs = val.max(s.position_secs);
                        }
                    }
                    13 if prop.format == MPV_FORMAT_FLAG => {
                        let val = unsafe { *(prop.data as *const c_int) } != 0;
                        if val
                            && let Ok(mut s) = snapshot.lock()
                            && s.file_loaded
                        {
                            s.eof_reached = true;
                        }
                    }
                    14 if prop.format == MPV_FORMAT_DOUBLE => {
                        let val = unsafe { *(prop.data as *const c_double) };
                        if val.is_finite()
                            && val > 0.0
                            && let Ok(mut s) = snapshot.lock()
                        {
                            s.video_aspect = Some(val);
                        }
                    }
                    16 if prop.format == MPV_FORMAT_FLAG => {
                        let val = unsafe { *(prop.data as *const c_int) } != 0;
                        if let Ok(mut s) = snapshot.lock() {
                            s.sub_visible = val;
                        }
                    }
                    15 if prop.format == MPV_FORMAT_INT64 => {
                        let val = unsafe { *(prop.data as *const i64) };
                        if let Ok(mut s) = snapshot.lock() {
                            s.video_rotate = val;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    drop(wake_lock);

    // Strict shutdown sequence per libmpv render.h:
    // 1. Clear wakeup handle pointer so external threads stop calling mpv_wakeup
    if let Ok(mut guard) = mpv_cell.0.lock() {
        *guard = None;
    }
    // 2. Unset render update callback & signal + join render thread BEFORE freeing render_ctx
    if cb_ptr.is_some() {
        unsafe {
            (api.render_context_set_update_callback)(render_ctx, None, ptr::null_mut());
        }
    }
    stop_flag.store(true, Ordering::SeqCst);
    render_signal.signal();
    if let Some(Ok(jh)) = render_thread {
        let _ = jh.join();
    }
    // 3. Free render context BEFORE mpv core destroy, then reclaim callback Arc cleanly.
    unsafe {
        if !render_ctx.is_null() {
            (api.render_context_free)(render_ctx);
        }
        (api.terminate_destroy)(mpv);
        if let Some(cb) = cb_ptr {
            drop(Arc::from_raw(cb as *const RenderSignal));
        }
    }
    Ok(())
}

/// Loads the server's separate subtitle files as extra tracks. They are fetched like the video,
/// with the same `http-header-fields` authentication, so the token never goes in a URL.
fn add_external_subtitles(api: &LibMpvApi, mpv: *mut MpvHandle, subs: &[ExternalSubtitle]) {
    for sub in subs {
        let flag = if sub.select { "select" } else { "auto" };
        let lang = sub.lang.as_deref().unwrap_or("");
        let parts = ["sub-add", sub.url.as_str(), flag, sub.title.as_str(), lang];
        let Ok(cstrs) = parts
            .iter()
            .map(|p| CString::new(*p))
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        let mut args: Vec<*const c_char> = cstrs.iter().map(|c| c.as_ptr()).collect();
        args.push(ptr::null());
        let rc = unsafe { (api.command)(mpv, args.as_ptr()) };
        if rc < 0 {
            log::warn!(
                "Could not load external subtitle '{}': {}",
                sub.title,
                api.err_msg(rc)
            );
        }
    }
}

/// Value for mpv's `http-header-fields` option that authenticates stream requests.
///
/// Uses the modern `Authorization: MediaBrowser Token="…"` scheme: Jellyfin 10.11+/12 rejects the
/// legacy `X-Emby-Token` header (401) when legacy authorization is disabled. The token-only form
/// is required because mpv splits this option on commas, so the full
/// `Client=…, Device=…` string can't be passed.
pub fn build_mpv_http_header_fields(token: &str) -> Option<String> {
    let trimmed = token.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(|c| {
            c == '\r'
                || c == '\n'
                || c == '\0'
                || c == ','
                || c == '"'
                || c == '\\'
                || c.is_control()
        })
    {
        return None;
    }
    Some(format!("Authorization: MediaBrowser Token=\"{}\"", trimmed))
}

pub fn is_spdif_pcm_fallback_log(line: &str) -> bool {
    line.contains("Falling back to PCM output")
}

/// Clears `audio-spdif` and re-selects the active audio track so `libmpv` re-opens
/// the PCM audio output device immediately instead of stalling at `0.00s` on fallback.
fn recover_pcm_audio_after_spdif_fallback(api: &LibMpvApi, mpv: *mut MpvHandle) {
    if let (Ok(cp), Ok(cv)) = (CString::new("audio-spdif"), CString::new("")) {
        unsafe { (api.set_property_string)(mpv, cp.as_ptr(), cv.as_ptr()) };
    }
    let cur_aid = unsafe { api.get_prop_str(mpv, "aid") }
        .filter(|s| !s.is_empty() && s != "no")
        .unwrap_or_else(|| "auto".to_string());
    if let (Ok(cp), Ok(no_s), Ok(aid_s)) = (
        CString::new("aid"),
        CString::new("no"),
        CString::new(cur_aid),
    ) {
        unsafe {
            (api.set_property_string)(mpv, cp.as_ptr(), no_s.as_ptr());
            (api.set_property_string)(mpv, cp.as_ptr(), aid_s.as_ptr());
        }
    }
}

fn refresh_tracks(api: &LibMpvApi, mpv: *mut MpvHandle, snapshot: &Arc<Mutex<PlayerSnapshot>>) {
    let count = unsafe { api.get_prop_i64(mpv, "track-list/count") }.unwrap_or(0);
    let mut tracks = Vec::with_capacity(count.max(0) as usize);
    for i in 0..count.clamp(0, 64) {
        let Some(track_type) =
            (unsafe { api.get_prop_str(mpv, &format!("track-list/{}/type", i)) })
        else {
            continue;
        };
        let Some(id) = (unsafe { api.get_prop_i64(mpv, &format!("track-list/{}/id", i)) }) else {
            continue;
        };
        let title = unsafe { api.get_prop_str(mpv, &format!("track-list/{}/title", i)) }
            .filter(|s| !s.is_empty());
        let lang = unsafe { api.get_prop_str(mpv, &format!("track-list/{}/lang", i)) }
            .filter(|s| !s.is_empty());
        let selected = unsafe { api.get_prop_flag(mpv, &format!("track-list/{}/selected", i)) }
            .unwrap_or(false);
        tracks.push(PlayerTrack {
            id,
            track_type,
            title,
            lang,
            selected,
        });
    }
    if let Ok(mut s) = snapshot.lock() {
        s.tracks = tracks;
    }
}

fn refresh_stream_stats(
    api: &LibMpvApi,
    mpv: *mut MpvHandle,
    snapshot: &Arc<Mutex<PlayerSnapshot>>,
) {
    let cache_dur = unsafe { api.get_prop_f64(mpv, "demuxer-cache-duration") };
    let cache_time = unsafe { api.get_prop_f64(mpv, "demuxer-cache-time") };
    let stats = unsafe {
        PlayerStreamStats {
            file_format: api
                .get_prop_str(mpv, "file-format")
                .filter(|s| !s.is_empty()),
            file_size_bytes: api.get_prop_i64(mpv, "file-size"),
            video_codec: api
                .get_prop_str(mpv, "video-codec")
                .filter(|s| !s.is_empty()),
            video_format: api
                .get_prop_str(mpv, "video-format")
                .filter(|s| !s.is_empty()),
            video_width: api.get_prop_i64(mpv, "video-params/w"),
            video_height: api.get_prop_i64(mpv, "video-params/h"),
            video_fps: api
                .get_prop_f64(mpv, "container-fps")
                .or_else(|| api.get_prop_f64(mpv, "estimated-vf-fps")),
            video_bitrate: api.get_prop_i64(mpv, "video-bitrate"),
            video_primaries: api
                .get_prop_str(mpv, "video-params/primaries")
                .filter(|s| !s.is_empty()),
            video_gamma: api
                .get_prop_str(mpv, "video-params/gamma")
                .filter(|s| !s.is_empty()),
            video_pixel_fmt: api
                .get_prop_str(mpv, "video-params/pixelformat")
                .filter(|s| !s.is_empty()),
            hwdec_current: api
                .get_prop_str(mpv, "hwdec-current")
                .filter(|s| !s.is_empty()),
            audio_codec: api
                .get_prop_str(mpv, "audio-codec-name")
                .or_else(|| api.get_prop_str(mpv, "audio-codec"))
                .filter(|s| !s.is_empty()),
            audio_channels: api.get_prop_i64(mpv, "audio-params/channel-count"),
            audio_samplerate: api.get_prop_i64(mpv, "audio-params/samplerate"),
            audio_bitrate: api.get_prop_i64(mpv, "audio-bitrate"),
            cache_fw_bytes: api.get_prop_i64(mpv, "demuxer-cache-state/fw-bytes"),
            dropped_frames: api.get_prop_i64(mpv, "frame-drop-count"),
            decoder_dropped_frames: api.get_prop_i64(mpv, "decoder-frame-drop-count"),
        }
    };
    if let Ok(mut s) = snapshot.lock() {
        s.stats = stats;
        if let Some(cd) = cache_dur {
            s.cache_duration_secs = cd.max(0.0);
        }
        if let Some(ct) = cache_time {
            s.cache_end_secs = ct.max(s.position_secs);
        } else if s.cache_duration_secs > 0.0 {
            s.cache_end_secs = s.position_secs + s.cache_duration_secs;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_request(url: &str) -> InbuiltPlaybackRequest {
        InbuiltPlaybackRequest {
            item_id: "test".into(),
            stream_url: url.into(),
            title: "Test".into(),
            start_seconds: None,
            hwdec: "no".into(),
            cache_size: "16".into(),
            audio_passthrough: false,
            token: Some("test-token".into()),
            audio_id: None,
            subtitle_id: None,
            subtitle_hidden: false,
            audio_lang: None,
            subtitle_lang: None,
            subtitle_style: Default::default(),
            external_subtitles: vec![],
            audio_only: false,
            initial_volume: None,
            initial_muted: true,
        }
    }

    #[test]
    fn slow_engine_start_returns_a_buffering_player_and_surfaces_failure() {
        let (release, waiting) = mpsc::channel();
        let player = InbuiltMpvPlayer::start_with_loader(
            video_request("https://example.invalid/video"),
            move || {
                waiting.recv_timeout(Duration::from_secs(3)).unwrap();
                bail!("test engine failed")
            },
        )
        .unwrap();
        let snap = player.snapshot();
        assert!(snap.buffering && !snap.file_loaded && snap.error.is_none());
        player.set_paused(true);
        release.send(()).unwrap();
        player.shutdown();
        let snap = player.snapshot();
        assert_eq!(snap.error.as_deref(), Some("test engine failed"));
        assert!(!snap.buffering && !snap.file_loaded);
    }

    #[test]
    fn invalid_stream_never_loads_the_engine() {
        for url in ["file:///tmp/film", "https://example.invalid/\0bad", ""] {
            assert!(
                InbuiltMpvPlayer::start_with_loader(video_request(url), || {
                    panic!("must reject before dispatch")
                })
                .is_err()
            );
        }
    }

    #[test]
    fn loader_errors_keep_only_the_reason_on_one_line() {
        let mac = "dlopen(/Applications/IINA.app/Contents/Frameworks/libmpv.2.dylib, 0x0005): Library not loaded: @rpath/libass.9.dylib\n  Referenced from: <5A1B> /Applications/IINA.app/Contents/Frameworks/libmpv.2.dylib\n  Reason: tried: '/usr/lib/swift/libass.9.dylib' (no such file)";
        assert_eq!(
            loader_reason(mac),
            "Library not loaded: @rpath/libass.9.dylib"
        );
        let linux = "libmpv.so.2: cannot open shared object file: No such file or directory";
        assert_eq!(loader_reason(linux), linux);
        let long = format!(
            "dlopen(/x/libmpv.2.dylib, 0x0005): tried: {}",
            "'/a/libmpv.2.dylib' (no such file), ".repeat(10)
        );
        let reason = loader_reason(&long);
        assert!(reason.starts_with("tried: '/a/libmpv.2.dylib'"), "{reason}");
        assert!(
            reason.ends_with('…') && reason.chars().count() == 121,
            "{reason}"
        );
    }

    #[test]
    fn a_file_that_is_not_a_library_fails_naming_itself_and_why() {
        let dir =
            std::env::temp_dir().join(format!("crustyfin-libmpv-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join(if cfg!(windows) {
            "libmpv-2.dll"
        } else {
            "libmpv.2.dylib"
        });
        std::fs::write(&fake, b"not a library").unwrap();
        let err = LibMpvApi::load(&fake)
            .err()
            .expect("a text file isn't a library")
            .to_string();
        let _ = std::fs::remove_dir_all(&dir);
        let start = format!("Couldn't load libmpv from {} (", fake.display());
        assert!(err.starts_with(&start), "{err}");
        assert!(!err.contains("()") && !err.contains('\n'), "{err}");
        assert!(
            err.ends_with("). Reinstall it from Settings -> MPV Engine & Hardware."),
            "{err}"
        );
    }

    /// A 0.3 s mono 16-bit tone.
    fn write_test_wav(path: &Path) {
        const RATE: u32 = 22_050;
        let samples: Vec<i16> = (0..RATE * 3 / 10)
            .map(|i| {
                ((i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 8000.0) as i16
            })
            .collect();
        let data_len = (samples.len() * 2) as u32;
        let mut wav = Vec::with_capacity(44 + data_len as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&RATE.to_le_bytes());
        wav.extend_from_slice(&(RATE * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            wav.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, wav).unwrap();
    }

    /// Ten 64x36 frames of uncompressed video.
    fn test_y4m() -> Vec<u8> {
        let (w, h) = (64usize, 36usize);
        let mut y4m = b"YUV4MPEG2 W64 H36 F25:1 Ip A1:1 C420jpeg\n".to_vec();
        for frame in 0..10u8 {
            y4m.extend_from_slice(b"FRAME\n");
            y4m.extend(std::iter::repeat_n(40 + frame * 16, w * h));
            y4m.extend(std::iter::repeat_n(128u8, w * h / 2));
        }
        y4m
    }

    fn test_y4m_mid_gray() -> Vec<u8> {
        let (w, h) = (64usize, 36usize);
        let mut y4m = b"YUV4MPEG2 W64 H36 F25:1 Ip A1:1 C420jpeg\n".to_vec();
        for _ in 0..10 {
            y4m.extend_from_slice(b"FRAME\n");
            y4m.extend(std::iter::repeat_n(128u8, w * h));
            y4m.extend(std::iter::repeat_n(128u8, w * h / 2));
        }
        y4m
    }

    /// Exercise the real player thread, authenticated stream and first frame.
    /// The local server uses generated frames and no Jellyfin account.
    #[tokio::test]
    async fn video_starts_from_an_authenticated_http_stream() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let Some(lib) = std::env::var_os("CRUSTYFIN_TEST_LIBMPV") else {
            return;
        };
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/video.y4m", server.local_addr().unwrap());
        let start = std::time::Instant::now();
        let player = InbuiltMpvPlayer::start_with_loader(video_request(&url), move || {
            LibMpvApi::load(Path::new(&lib))
        })
        .unwrap();
        let returned = start.elapsed();
        let timeout = Duration::from_secs(12);
        tokio::time::timeout(timeout, async {
            let (mut stream, _) = server.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                assert!(request.len() < 8192 && stream.read_buf(&mut request).await.unwrap() > 0);
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.starts_with("GET /video.y4m HTTP/"));
            assert!(request.contains("Token=\"test-token\""));
            let data = test_y4m();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                data.len()
            );
            stream.write_all(header.as_bytes()).await.unwrap();
            stream.write_all(&data).await.unwrap();
            drop(stream);
            loop {
                let snap = player.snapshot();
                assert!(snap.error.is_none(), "{:?}", snap.error);
                if snap.file_loaded && player.frame_seq() > 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("No first frame: {:?}", player.snapshot().error));
        eprintln!(
            "Returned in {returned:?}, first local frame in {:?}",
            start.elapsed()
        );
        player.shutdown();
    }

    fn load_file(api: &LibMpvApi, mpv: *mut MpvHandle, file: &Path) {
        let cmd = CString::new("loadfile").unwrap();
        let url = CString::new(file.to_str().unwrap()).unwrap();
        let args = [cmd.as_ptr(), url.as_ptr(), ptr::null()];
        let rc = unsafe { (api.command)(mpv, args.as_ptr()) };
        assert!(rc >= 0, "loadfile failed: {}", api.err_msg(rc));
    }

    fn wait_for_event(api: &LibMpvApi, mpv: *mut MpvHandle, wanted: c_int) -> *mut MpvEvent {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while std::time::Instant::now() < deadline {
            let event = unsafe { (api.wait_event)(mpv, 0.5) };
            let id = unsafe { (*event).event_id };
            if id == wanted {
                return event;
            }
            assert_ne!(
                id, MPV_EVENT_SHUTDOWN,
                "mpv shut down waiting for event {wanted}"
            );
        }
        panic!("mpv sent no event {wanted} within 20 s");
    }

    /// Plays a tone and renders a video frame with the libmpv at `CRUSTYFIN_TEST_LIBMPV`, the way
    /// the music player and the software renderer do. The macOS release job points it at the
    /// libmpv shipped in the app; without it the test does nothing.
    #[test]
    fn a_named_libmpv_plays_audio_and_renders_video() {
        let Some(lib) = std::env::var_os("CRUSTYFIN_TEST_LIBMPV") else {
            return;
        };
        let api = LibMpvApi::load(Path::new(&lib)).unwrap_or_else(|e| panic!("{e:#}"));
        let dir =
            std::env::temp_dir().join(format!("crustyfin-libmpv-play-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (wav, y4m) = (dir.join("tone.wav"), dir.join("frames.y4m"));
        write_test_wav(&wav);
        std::fs::write(&y4m, test_y4m()).unwrap();

        unsafe {
            let mpv = (api.create)();
            assert!(!mpv.is_null());
            api.set_opt(mpv, "vo", "null").unwrap();
            api.set_opt(mpv, "ao", "null").unwrap();
            assert!((api.initialize)(mpv) >= 0, "mpv_initialize failed");
            load_file(&api, mpv, &wav);
            let event = wait_for_event(&api, mpv, MPV_EVENT_END_FILE);
            let end = &*((*event).data as *const MpvEventEndFile);
            assert_eq!(
                (end.reason, end.error),
                (0, 0),
                "the tone didn't play to the end: {}",
                api.err_msg(end.error)
            );
            (api.terminate_destroy)(mpv);

            let mpv = (api.create)();
            assert!(!mpv.is_null());
            api.set_opt(mpv, "vo", "libmpv").unwrap();
            api.set_opt(mpv, "ao", "null").unwrap();
            assert!((api.initialize)(mpv) >= 0, "mpv_initialize failed");
            let api_sw = CString::new("sw").unwrap();
            let mut create = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_API_TYPE,
                    data: api_sw.as_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];
            let mut ctx: *mut MpvRenderContext = ptr::null_mut();
            let rc = (api.render_context_create)(&mut ctx, mpv, create.as_mut_ptr());
            assert!(
                rc >= 0 && !ctx.is_null(),
                "software renderer: {}",
                api.err_msg(rc)
            );
            load_file(&api, mpv, &y4m);
            wait_for_event(&api, mpv, MPV_EVENT_FILE_LOADED);
            let (w, h) = (64u32, 36u32);
            let mut stride = sw_stride_for_width(w);
            let mut pixels = vec![0u8; stride * h as usize];
            let mut size = [w as c_int, h as c_int];
            let format = CString::new("bgra").unwrap();
            let mut render = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_SIZE,
                    data: size.as_mut_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_FORMAT,
                    data: format.as_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_STRIDE,
                    data: (&mut stride as *mut usize) as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_POINTER,
                    data: pixels.as_mut_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];
            let rc = (api.render_context_render)(ctx, render.as_mut_ptr());
            assert!(rc >= 0, "software render failed: {}", api.err_msg(rc));
            (api.render_context_free)(ctx);
            (api.terminate_destroy)(mpv);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_copy_that_loads_wins_and_otherwise_the_preferred_copys_error_shows() {
        let load = |p: &Path| -> Result<String> {
            if p.ends_with("good") {
                Ok(p.display().to_string())
            } else {
                bail!("{} is broken", p.display())
            }
        };
        let some_broken = [Path::new("first"), Path::new("good"), Path::new("last")];
        assert_eq!(first_that_loads(some_broken, load).unwrap(), "good");
        let all_broken = [Path::new("first"), Path::new("last")];
        assert_eq!(
            first_that_loads(all_broken, load).unwrap_err().to_string(),
            "first is broken"
        );
        assert_eq!(
            first_that_loads([], load).unwrap_err().to_string(),
            LIBMPV_NOT_INSTALLED
        );
    }

    #[test]
    fn maps_hwdec_modes_to_copyback_for_sw_render() {
        assert_eq!(inbuilt_hwdec_option("nvdec"), "nvdec-copy");
        assert_eq!(inbuilt_hwdec_option("d3d11va"), "d3d11va-copy");
        assert_eq!(inbuilt_hwdec_option("videotoolbox"), "videotoolbox-copy");
        assert_eq!(inbuilt_hwdec_option("auto-safe"), "auto-copy");
        assert_eq!(inbuilt_hwdec_option("no"), "no");
    }

    #[test]
    fn maps_hwdec_modes_for_d3d11_render_backend() {
        assert_eq!(inbuilt_hwdec_option_for_d3d11("d3d11va"), "d3d11va");
        assert_eq!(inbuilt_hwdec_option_for_d3d11("auto-safe"), "auto-safe");
        assert_eq!(inbuilt_hwdec_option_for_d3d11("nvdec"), "nvdec-copy");
        assert_eq!(inbuilt_hwdec_option_for_d3d11("vulkan"), "vulkan-copy");
        assert_eq!(inbuilt_hwdec_option_for_d3d11("no"), "no");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn d3d11_render_backend_renders_accurate_bgra_pixels_with_installed_libmpv() {
        let Some((lib_path, _)) = crate::backend::mpv_runner::find_libmpv_library() else {
            return;
        };
        let api = LibMpvApi::load(&lib_path).expect("libmpv should load");
        let mut d3d11 =
            d3d11_backend::D3d11Renderer::create().expect("D3D11 device should initialize");
        let mpv = unsafe { (api.create)() };
        assert!(!mpv.is_null());

        unsafe {
            api.set_opt(mpv, "vo", "libmpv").unwrap();
            let _ = api.set_opt(mpv, "tone-mapping", "auto");
            let _ = api.set_opt(mpv, "gamut-mapping-mode", "auto");
            let _ = api.set_opt(mpv, "hdr-compute-peak", "yes");
            let _ = api.set_opt(mpv, "target-prim", "bt.709");
            let _ = api.set_opt(mpv, "target-colorspace-hint", "no");
            let _ = api.set_opt(mpv, "background", "color");
            let _ = api.set_opt(mpv, "background-color", "#FF2266CC");
            assert!(
                (api.initialize)(mpv) >= 0,
                "mpv_initialize should succeed for d3d11 test"
            );

            let api_d3d11 = CString::new("d3d11").unwrap();
            let mut d3d11_init = MpvD3d11InitParams {
                device: d3d11.device_raw(),
            };
            let mut params = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_API_TYPE,
                    data: api_d3d11.as_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_D3D11_INIT_PARAMS,
                    data: (&mut d3d11_init as *mut MpvD3d11InitParams) as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];
            let mut render_ctx: *mut MpvRenderContext = ptr::null_mut();
            let rc_r = (api.render_context_create)(&mut render_ctx, mpv, params.as_mut_ptr());
            assert!(
                rc_r >= 0 && !render_ctx.is_null(),
                "mpv_render_context_create(d3d11) failed: {}",
                api.err_msg(rc_r)
            );

            let frame = d3d11
                .render_frame(&api, render_ctx, 320, 180)
                .expect("d3d11 render_frame should produce BGRA pixels");
            assert_eq!(frame.bgra.len(), 320 * 180 * 4);
            let center = ((90 * 320) + 160) * 4;
            let (b, g, r, a) = (
                frame.bgra[center],
                frame.bgra[center + 1],
                frame.bgra[center + 2],
                frame.bgra[center + 3],
            );
            // #FF2266CC in BGRA: B ≈ 0xCC (204), G ≈ 0x66 (102), R ≈ 0x22 (34), A = 0xFF (255)
            assert_eq!(a, 255, "alpha must be opaque");
            assert!(
                b > 170 && r < 60 && g > 70 && g < 130,
                "unexpected BGRA: {:?}",
                (b, g, r, a)
            );

            let y4m = std::env::temp_dir().join(format!(
                "crustyfin-sdr-mid-gray-{}.y4m",
                std::process::id()
            ));
            std::fs::write(&y4m, test_y4m_mid_gray()).unwrap();
            load_file(&api, mpv, &y4m);
            wait_for_event(&api, mpv, MPV_EVENT_FILE_LOADED);
            std::thread::sleep(Duration::from_millis(100));
            assert!(
                api.get_prop_str(mpv, "video-format").is_some(),
                "libmpv did not load a video stream from the SDR test clip"
            );
            assert_eq!(
                api.get_prop_str(mpv, "video-params/gamma").as_deref(),
                Some("bt.1886"),
                "the SDR test clip should use the BT.1886 transfer curve"
            );
            let frame = d3d11
                .render_frame(&api, render_ctx, 320, 180)
                .expect("d3d11 should render the SDR mid-gray frame");
            let center = ((90 * 320) + 160) * 4;
            let (b, g, r, a) = (
                frame.bgra[center],
                frame.bgra[center + 1],
                frame.bgra[center + 2],
                frame.bgra[center + 3],
            );
            assert_eq!(a, 255, "SDR frame must be opaque");
            for channel in [b, g, r] {
                assert!(
                    (125..=131).contains(&channel),
                    "SDR mid-gray was transformed unexpectedly: {:?}",
                    (b, g, r)
                );
            }
            assert!(
                (b as i16 - g as i16).abs() <= 2 && (g as i16 - r as i16).abs() <= 2,
                "SDR mid-gray should stay neutral: {:?}",
                (b, g, r)
            );

            (api.render_context_free)(render_ctx);
            (api.terminate_destroy)(mpv);
            let _ = std::fs::remove_file(y4m);
        }
    }

    #[test]
    fn aligns_render_dimensions_to_64_byte_stride() {
        let (w, h) = clamp_render_dimensions(3840, 2160, GPU_RENDER_MAX);
        assert_eq!((w, h), (3840, 2160));
        assert_eq!(sw_stride_for_width(w) % 64, 0);

        let (cw, ch) = clamp_render_dimensions(7680, 4320, GPU_RENDER_MAX);
        assert_eq!((cw, ch), (3840, 2160));
        assert_eq!(sw_stride_for_width(cw) % 64, 0);

        // The software path re-clamps the GPU-sized target down to 1080p.
        assert_eq!(clamp_render_dimensions(w, h, SW_RENDER_MAX), (1920, 1080));
        assert_eq!(
            clamp_render_dimensions(2880, 1800, SW_RENDER_MAX),
            (1728, 1080)
        );

        let (lw, lh) = clamp_render_dimensions(1366, 768, SW_RENDER_MAX);
        assert_eq!((lw, lh), (1366, 768));
        assert_eq!(sw_stride_for_width(lw) % 64, 0);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn high_quality_scaler_options_apply_in_installed_libmpv() {
        let Some((lib_path, _)) = crate::backend::mpv_runner::find_libmpv_library() else {
            return;
        };
        let api = LibMpvApi::load(&lib_path).expect("libmpv should load");
        let mpv = unsafe { (api.create)() };
        assert!(!mpv.is_null());

        unsafe {
            api.set_opt(mpv, "vo", "null").unwrap();
            api.set_opt(mpv, "ao", "null").unwrap();
            // Production ignores failures here, so check every option is accepted.
            let all_opts = SCALER_OPTIONS
                .iter()
                .chain(SW_SCALER_OPTIONS)
                .chain(&[("fbo-format", "rgba16f")]);
            for (name, val) in all_opts {
                if let Err(e) = api.set_opt(mpv, name, val) {
                    panic!("libmpv rejected {name}={val}: {e:#}");
                }
            }
            assert!(
                (api.initialize)(mpv) >= 0,
                "mpv_initialize failed with high-quality scaler options"
            );
            (api.terminate_destroy)(mpv);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn subtitle_style_and_cache_properties_apply_cleanly_in_installed_libmpv() {
        use crate::backend::models::{SubtitleBgStyle, SubtitleColorPreset, SubtitleSizePreset};

        let Some((lib_path, _)) = crate::backend::mpv_runner::find_libmpv_library() else {
            return;
        };
        let api = LibMpvApi::load(&lib_path).expect("libmpv should load");
        let mpv = unsafe { (api.create)() };
        assert!(!mpv.is_null());

        unsafe {
            api.set_opt(mpv, "vo", "null").unwrap();
            api.set_opt(mpv, "ao", "null").unwrap();
            assert!((api.initialize)(mpv) >= 0);

            api.observe(mpv, 11, "demuxer-cache-duration", MPV_FORMAT_DOUBLE);
            api.observe(mpv, 12, "demuxer-cache-time", MPV_FORMAT_DOUBLE);

            for size in SubtitleSizePreset::all() {
                let mut val = size.scale();
                let cp = CString::new("sub-scale").unwrap();
                let rc = (api.set_property)(
                    mpv,
                    cp.as_ptr(),
                    MPV_FORMAT_DOUBLE,
                    (&mut val as *mut f64) as *mut c_void,
                );
                assert!(
                    rc >= 0,
                    "sub-scale failed for {:?}: {}",
                    size,
                    api.err_msg(rc)
                );
                let got = api
                    .get_prop_f64(mpv, "sub-scale")
                    .expect("sub-scale readable");
                assert!((got - val).abs() < 0.01);
            }

            for bg in SubtitleBgStyle::all() {
                let (border_style, back_color, border_size, shadow_off) = bg.mpv_params();
                for (prop, v) in [
                    ("sub-border-style", border_style),
                    ("sub-back-color", back_color),
                    ("sub-border-size", border_size),
                    ("sub-shadow-offset", shadow_off),
                ] {
                    let cp = CString::new(prop).unwrap();
                    let cv = CString::new(v).unwrap();
                    let rc = (api.set_property_string)(mpv, cp.as_ptr(), cv.as_ptr());
                    assert!(
                        rc >= 0,
                        "{}={:?} failed for {:?}: {}",
                        prop,
                        v,
                        bg,
                        api.err_msg(rc)
                    );
                }
                let got_style = api.get_prop_str(mpv, "sub-border-style");
                assert_eq!(got_style.as_deref(), Some(border_style));
            }

            for col in SubtitleColorPreset::all() {
                let cp = CString::new("sub-color").unwrap();
                let cv = CString::new(col.mpv_hex()).unwrap();
                let rc = (api.set_property_string)(mpv, cp.as_ptr(), cv.as_ptr());
                assert!(
                    rc >= 0,
                    "sub-color={} failed for {:?}: {}",
                    col.mpv_hex(),
                    col,
                    api.err_msg(rc)
                );
            }

            (api.terminate_destroy)(mpv);
        }
    }

    #[test]
    fn builds_http_headers_without_comma_splitting() {
        assert_eq!(
            build_mpv_http_header_fields("secret123"),
            Some("Authorization: MediaBrowser Token=\"secret123\"".to_string())
        );
        assert_eq!(build_mpv_http_header_fields("   "), None);
        assert_eq!(build_mpv_http_header_fields("tok\r\nEvil: 1"), None);
        assert_eq!(build_mpv_http_header_fields("tok,Host: evil.com"), None);
        assert_eq!(build_mpv_http_header_fields("tok\"evil"), None);
    }

    #[test]
    fn detects_spdif_pcm_fallback_log_message() {
        assert!(is_spdif_pcm_fallback_log("Falling back to PCM output.\n"));
        assert!(!is_spdif_pcm_fallback_log("AO: [wasapi] 48000Hz"));
    }
}

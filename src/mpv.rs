//! Minimal dynamically-loaded libmpv bindings (client API 2.x + render API).
#![allow(unsafe_op_in_unsafe_fn)]
//!
//! libmpv is loaded at runtime (`libmpv-2.dll` on Windows) so the build does not
//! need an import library and the app can show a friendly error if it's missing.

#![allow(non_camel_case_types, dead_code)]

use anyhow::{anyhow, bail, Result};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::OnceLock;

pub type mpv_handle = c_void;
pub type mpv_render_context = c_void;

pub const FORMAT_STRING: c_int = 1;
pub const FORMAT_FLAG: c_int = 3;
pub const FORMAT_INT64: c_int = 4;
pub const FORMAT_DOUBLE: c_int = 5;

pub const EVENT_NONE: c_int = 0;
pub const EVENT_SHUTDOWN: c_int = 1;
pub const EVENT_LOG_MESSAGE: c_int = 2;
pub const EVENT_START_FILE: c_int = 6;
pub const EVENT_END_FILE: c_int = 7;
pub const EVENT_FILE_LOADED: c_int = 8;
pub const EVENT_VIDEO_RECONFIG: c_int = 17;
pub const EVENT_SEEK: c_int = 20;
pub const EVENT_PLAYBACK_RESTART: c_int = 21;

pub const END_FILE_EOF: c_int = 0;
pub const END_FILE_STOP: c_int = 2;
pub const END_FILE_QUIT: c_int = 3;
pub const END_FILE_ERROR: c_int = 4;
pub const END_FILE_REDIRECT: c_int = 5;

const RENDER_PARAM_INVALID: c_int = 0;
const RENDER_PARAM_API_TYPE: c_int = 1;
const RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
const RENDER_PARAM_OPENGL_FBO: c_int = 3;
const RENDER_PARAM_FLIP_Y: c_int = 4;
const RENDER_PARAM_ADVANCED_CONTROL: c_int = 10;
const RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;

#[repr(C)]
pub struct mpv_event {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_event_end_file {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
}

#[repr(C)]
pub struct mpv_event_log_message {
    pub prefix: *const c_char,
    pub level: *const c_char,
    pub text: *const c_char,
    pub log_level: c_int,
}

#[repr(C)]
struct mpv_render_param {
    kind: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct mpv_opengl_init_params {
    get_proc_address: unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char) -> *mut c_void,
    get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
struct mpv_opengl_fbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

macro_rules! api {
    ($( fn $name:ident ( $($arg:ident : $ty:ty),* ) -> $ret:ty; )*) => {
        #[allow(non_snake_case)]
        struct Api {
            _lib: libloading::Library,
            $( $name: unsafe extern "C" fn($($ty),*) -> $ret, )*
        }
        impl Api {
            unsafe fn load(lib: libloading::Library) -> Result<Self> {
                $(
                    let $name = *lib
                        .get::<unsafe extern "C" fn($($ty),*) -> $ret>(concat!(stringify!($name), "\0").as_bytes())
                        .map_err(|e| anyhow!("libmpv is missing {}: {e}", stringify!($name)))?;
                )*
                Ok(Api { _lib: lib, $($name,)* })
            }
        }
    };
}

api! {
    fn mpv_client_api_version() -> u64;
    fn mpv_create() -> *mut mpv_handle;
    fn mpv_initialize(h: *mut mpv_handle) -> c_int;
    fn mpv_terminate_destroy(h: *mut mpv_handle) -> ();
    fn mpv_error_string(e: c_int) -> *const c_char;
    fn mpv_free(p: *mut c_void) -> ();
    fn mpv_set_option_string(h: *mut mpv_handle, name: *const c_char, data: *const c_char) -> c_int;
    fn mpv_set_property_string(h: *mut mpv_handle, name: *const c_char, data: *const c_char) -> c_int;
    fn mpv_set_property(h: *mut mpv_handle, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    fn mpv_get_property(h: *mut mpv_handle, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    fn mpv_get_property_string(h: *mut mpv_handle, name: *const c_char) -> *mut c_char;
    fn mpv_command(h: *mut mpv_handle, args: *mut *const c_char) -> c_int;
    fn mpv_command_async(h: *mut mpv_handle, ud: u64, args: *mut *const c_char) -> c_int;
    fn mpv_wait_event(h: *mut mpv_handle, timeout: f64) -> *mut mpv_event;
    fn mpv_set_wakeup_callback(h: *mut mpv_handle, cb: Option<unsafe extern "C" fn(*mut c_void)>, d: *mut c_void) -> ();
    fn mpv_request_log_messages(h: *mut mpv_handle, level: *const c_char) -> c_int;
    fn mpv_render_context_create(res: *mut *mut mpv_render_context, h: *mut mpv_handle, params: *mut mpv_render_param) -> c_int;
    fn mpv_render_context_set_update_callback(ctx: *mut mpv_render_context, cb: Option<unsafe extern "C" fn(*mut c_void)>, d: *mut c_void) -> ();
    fn mpv_render_context_update(ctx: *mut mpv_render_context) -> u64;
    fn mpv_render_context_render(ctx: *mut mpv_render_context, params: *mut mpv_render_param) -> c_int;
    fn mpv_render_context_report_swap(ctx: *mut mpv_render_context) -> ();
    fn mpv_render_context_free(ctx: *mut mpv_render_context) -> ();
}

static API: OnceLock<std::result::Result<Api, String>> = OnceLock::new();

fn candidate_paths() -> Vec<std::path::PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"]
    } else if cfg!(target_os = "macos") {
        &["libmpv.2.dylib", "libmpv.dylib"]
    } else {
        &["libmpv.so.2", "libmpv.so"]
    };
    let mut out = Vec::new();
    if let Some(d) = crate::runtime::dir() {
        for n in names {
            out.push(d.join(n));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for n in names {
                out.push(dir.join(n));
                out.push(dir.join("runtime").join(n));
            }
        }
    }
    for n in names {
        out.push(n.into());
    }
    out
}

fn api() -> Result<&'static Api> {
    API.get_or_init(|| {
        let mut errs = Vec::new();
        for p in candidate_paths() {
            match unsafe { libloading::Library::new(&p) } {
                Ok(lib) => return unsafe { Api::load(lib) }.map_err(|e| e.to_string()),
                Err(e) => errs.push(format!("{}: {e}", p.display())),
            }
        }
        Err(format!("Could not load libmpv. Tried:\n{}", errs.join("\n")))
    })
    .as_ref()
    .map_err(|e| anyhow!("{e}"))
}

fn check(code: c_int, what: &str) -> Result<()> {
    if code >= 0 {
        return Ok(());
    }
    let msg = unsafe { CStr::from_ptr((api()?.mpv_error_string)(code)) }
        .to_string_lossy()
        .into_owned();
    bail!("{what}: {msg}")
}

fn cs(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}

/// Owned mpv core handle.
pub struct Mpv {
    h: *mut mpv_handle,
}
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

pub enum Event {
    StartFile,
    FileLoaded,
    EndFile { reason: c_int, error: Option<String> },
    VideoReconfig,
    PlaybackRestart,
    Seek,
    Log { prefix: String, level: String, text: String },
    Shutdown,
    Other,
}

impl Mpv {
    pub fn new() -> Result<Self> {
        let a = api()?;
        let h = unsafe { (a.mpv_create)() };
        if h.is_null() {
            bail!("mpv_create failed");
        }
        Ok(Mpv { h })
    }

    pub fn api_version() -> Result<u64> {
        Ok(unsafe { (api()?.mpv_client_api_version)() })
    }

    pub fn set_option(&self, name: &str, value: &str) -> Result<()> {
        let (n, v) = (cs(name), cs(value));
        check(unsafe { (api()?.mpv_set_option_string)(self.h, n.as_ptr(), v.as_ptr()) }, &format!("option {name}={value}"))
    }

    pub fn initialize(&self) -> Result<()> {
        check(unsafe { (api()?.mpv_initialize)(self.h) }, "mpv_initialize")
    }

    pub fn set_prop(&self, name: &str, value: &str) -> Result<()> {
        let (n, v) = (cs(name), cs(value));
        check(unsafe { (api()?.mpv_set_property_string)(self.h, n.as_ptr(), v.as_ptr()) }, &format!("set {name}"))
    }

    pub fn set_flag(&self, name: &str, v: bool) -> Result<()> {
        let n = cs(name);
        let mut f: c_int = v as c_int;
        check(
            unsafe { (api()?.mpv_set_property)(self.h, n.as_ptr(), FORMAT_FLAG, &mut f as *mut _ as *mut c_void) },
            &format!("set {name}"),
        )
    }

    pub fn set_double(&self, name: &str, v: f64) -> Result<()> {
        let n = cs(name);
        let mut f = v;
        check(
            unsafe { (api()?.mpv_set_property)(self.h, n.as_ptr(), FORMAT_DOUBLE, &mut f as *mut _ as *mut c_void) },
            &format!("set {name}"),
        )
    }

    pub fn get_f64(&self, name: &str) -> Option<f64> {
        let n = cs(name);
        let mut v = 0f64;
        let r = unsafe { (api().ok()?.mpv_get_property)(self.h, n.as_ptr(), FORMAT_DOUBLE, &mut v as *mut _ as *mut c_void) };
        (r >= 0).then_some(v)
    }

    pub fn get_i64(&self, name: &str) -> Option<i64> {
        let n = cs(name);
        let mut v = 0i64;
        let r = unsafe { (api().ok()?.mpv_get_property)(self.h, n.as_ptr(), FORMAT_INT64, &mut v as *mut _ as *mut c_void) };
        (r >= 0).then_some(v)
    }

    pub fn get_bool(&self, name: &str) -> Option<bool> {
        let n = cs(name);
        let mut v: c_int = 0;
        let r = unsafe { (api().ok()?.mpv_get_property)(self.h, n.as_ptr(), FORMAT_FLAG, &mut v as *mut _ as *mut c_void) };
        (r >= 0).then_some(v != 0)
    }

    pub fn get_str(&self, name: &str) -> Option<String> {
        let a = api().ok()?;
        let n = cs(name);
        unsafe {
            let p = (a.mpv_get_property_string)(self.h, n.as_ptr());
            if p.is_null() {
                return None;
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (a.mpv_free)(p as *mut c_void);
            Some(s)
        }
    }

    pub fn command(&self, args: &[&str]) -> Result<()> {
        let owned: Vec<CString> = args.iter().map(|s| cs(s)).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        check(unsafe { (api()?.mpv_command)(self.h, ptrs.as_mut_ptr()) }, &format!("command {}", args[0]))
    }

    pub fn command_async(&self, args: &[&str]) -> Result<()> {
        let owned: Vec<CString> = args.iter().map(|s| cs(s)).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        check(unsafe { (api()?.mpv_command_async)(self.h, 0, ptrs.as_mut_ptr()) }, &format!("command {}", args[0]))
    }

    pub fn request_log_messages(&self, level: &str) -> Result<()> {
        let l = cs(level);
        check(unsafe { (api()?.mpv_request_log_messages)(self.h, l.as_ptr()) }, "log")
    }

    /// `cb` must stay valid for the lifetime of this handle.
    pub unsafe fn set_wakeup_callback(&self, cb: unsafe extern "C" fn(*mut c_void), data: *mut c_void) {
        if let Ok(a) = api() {
            (a.mpv_set_wakeup_callback)(self.h, Some(cb), data);
        }
    }

    pub fn poll_event(&self) -> Option<Event> {
        let a = api().ok()?;
        unsafe {
            let ev = &*(a.mpv_wait_event)(self.h, 0.0);
            Some(match ev.event_id {
                EVENT_NONE => return None,
                EVENT_SHUTDOWN => Event::Shutdown,
                EVENT_START_FILE => Event::StartFile,
                EVENT_FILE_LOADED => Event::FileLoaded,
                EVENT_VIDEO_RECONFIG => Event::VideoReconfig,
                EVENT_PLAYBACK_RESTART => Event::PlaybackRestart,
                EVENT_SEEK => Event::Seek,
                EVENT_END_FILE => {
                    let d = &*(ev.data as *const mpv_event_end_file);
                    let error = (d.reason == END_FILE_ERROR).then(|| {
                        CStr::from_ptr((a.mpv_error_string)(d.error)).to_string_lossy().into_owned()
                    });
                    Event::EndFile { reason: d.reason, error }
                }
                EVENT_LOG_MESSAGE => {
                    let d = &*(ev.data as *const mpv_event_log_message);
                    let s = |p: *const c_char| CStr::from_ptr(p).to_string_lossy().trim_end().to_string();
                    Event::Log { prefix: s(d.prefix), level: s(d.level), text: s(d.text) }
                }
                _ => Event::Other,
            })
        }
    }

    pub fn raw(&self) -> *mut mpv_handle {
        self.h
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        if let Ok(a) = api() {
            unsafe { (a.mpv_terminate_destroy)(self.h) }
        }
    }
}

pub type GetProcAddress = dyn Fn(&CStr) -> *const c_void + Send + Sync;

unsafe extern "C" fn gpa_trampoline(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    let f = &*(ctx as *const Box<GetProcAddress>);
    f(CStr::from_ptr(name)) as *mut c_void
}

/// OpenGL render context. Must be created, used and dropped on the GL thread.
pub struct RenderContext {
    ctx: *mut mpv_render_context,
    _gpa: Box<Box<GetProcAddress>>,
    _update_data: Box<Box<dyn Fn() + Send + Sync>>,
}
unsafe impl Send for RenderContext {}
unsafe impl Sync for RenderContext {}

unsafe extern "C" fn update_trampoline(d: *mut c_void) {
    let f = &*(d as *const Box<dyn Fn() + Send + Sync>);
    f();
}

impl RenderContext {
    pub fn new(mpv: &Mpv, gpa: Box<GetProcAddress>, on_update: Box<dyn Fn() + Send + Sync>) -> Result<Self> {
        let a = api()?;
        let gpa = Box::new(gpa);
        let mut init = mpv_opengl_init_params {
            get_proc_address: gpa_trampoline,
            get_proc_address_ctx: &*gpa as *const Box<GetProcAddress> as *mut c_void,
        };
        let api_type = cs("opengl");
        let mut advanced: c_int = 0;
        let mut params = [
            mpv_render_param { kind: RENDER_PARAM_API_TYPE, data: api_type.as_ptr() as *mut c_void },
            mpv_render_param { kind: RENDER_PARAM_OPENGL_INIT_PARAMS, data: &mut init as *mut _ as *mut c_void },
            mpv_render_param { kind: RENDER_PARAM_ADVANCED_CONTROL, data: &mut advanced as *mut _ as *mut c_void },
            mpv_render_param { kind: RENDER_PARAM_INVALID, data: std::ptr::null_mut() },
        ];
        let mut ctx = std::ptr::null_mut();
        check(unsafe { (a.mpv_render_context_create)(&mut ctx, mpv.raw(), params.as_mut_ptr()) }, "render context")?;
        let update = Box::new(on_update);
        unsafe {
            (a.mpv_render_context_set_update_callback)(
                ctx,
                Some(update_trampoline),
                &*update as *const Box<dyn Fn() + Send + Sync> as *mut c_void,
            )
        };
        Ok(RenderContext { ctx, _gpa: gpa, _update_data: update })
    }

    /// Render the current video frame into `fbo` (w×h pixels).
    pub fn render(&self, fbo: i32, w: i32, h: i32, flip_y: bool) {
        let Ok(a) = api() else { return };
        let mut f = mpv_opengl_fbo { fbo, w, h, internal_format: 0 };
        let mut flip: c_int = flip_y as c_int;
        let mut block: c_int = 0;
        let mut params = [
            mpv_render_param { kind: RENDER_PARAM_OPENGL_FBO, data: &mut f as *mut _ as *mut c_void },
            mpv_render_param { kind: RENDER_PARAM_FLIP_Y, data: &mut flip as *mut _ as *mut c_void },
            mpv_render_param { kind: RENDER_PARAM_BLOCK_FOR_TARGET_TIME, data: &mut block as *mut _ as *mut c_void },
            mpv_render_param { kind: RENDER_PARAM_INVALID, data: std::ptr::null_mut() },
        ];
        unsafe {
            (a.mpv_render_context_update)(self.ctx);
            (a.mpv_render_context_render)(self.ctx, params.as_mut_ptr());
        }
    }

    pub fn report_swap(&self) {
        if let Ok(a) = api() {
            unsafe { (a.mpv_render_context_report_swap)(self.ctx) }
        }
    }
}

impl Drop for RenderContext {
    fn drop(&mut self) {
        if let Ok(a) = api() {
            unsafe { (a.mpv_render_context_free)(self.ctx) }
        }
    }
}

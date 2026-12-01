//! The C ABI over `showoff-api`. No logic lives here.
//!
//! Two kinds of front-end attach, and both get the same protocol:
//!
//! - **Dart** attaches a native port (`so_attach_dart_port`). Envelopes arrive
//!   on its `RawReceivePort` as `Uint8List`.
//! - **Swift** attaches a C callback (`so_attach_callback`). Envelopes arrive
//!   as a borrowed byte buffer on a core worker thread; the callback must copy
//!   what it needs and hop to the main thread itself.
//!
//! ```text
//!   front-end                 showoff-ffi                  showoff-api
//!   so_call(sink, id, op, bytes) -> copy, spawn, return 0
//!                                     tokio task  ------>  Session::call
//!   sink  <----- envelope bytes (response) <---------------------+
//!   every sink  <----- envelope bytes (event)  <----- event bus
//! ```
//!
//! # Guarantees
//!
//! - No entry point blocks on async work. A call enqueues and returns.
//! - Every entry point is wrapped in `catch_unwind`; a panic becomes
//!   [`status::INTERNAL`], never an unwind across the boundary. The release
//!   profile keeps `panic = "unwind"` for this.
//! - Every pointer is null-checked and every byte that crosses is copied.
//! - Failures return a negative status and leave a message for
//!   `so_last_error` on the calling thread.
//!
//! # Who creates the core
//!
//! There is one core per process. It is created, with its tokio runtime, by
//! whichever of these happens first:
//!
//! 1. `so_core_init(config)`. The app's Swift side calls this at launch,
//!    before anything else, and may pass `{"data_dir": "…"}`.
//! 2. The first `so_attach_callback` or `so_attach_dart_port`, when nobody
//!    called `so_core_init`: the core starts with the default configuration.
//!    This is what a plain `dart test` relies on.
//!
//! In both cases `SHOWOFF_DATA_DIR` in the environment wins over everything.
//! `so_init_dart` only records Dart's post function; it does not create the
//! core. Once the core exists, `so_core_init` succeeds if it asks for no
//! `data_dir` or for the one in use, and fails with
//! [`status::ALREADY_INITIALISED`] otherwise.
//!
//! # Front-end requirements
//!
//! - Check `so_abi_version()` first.
//! - Swift: call `so_core_init` before attaching.
//! - Dart: call `so_init_dart(NativeApi.postCObject)` once before attaching.
//! - Keep the port or the callback context alive until `so_detach` returns.
//! - Redeem a `surface_token` from a reply with `so_surface_take`, once,
//!   within 10 seconds, and release the surface when done with it.
//! - Swift: register the editor's frame presenter once with
//!   `so_set_surface_presenter`. It is called on the core's engine thread
//!   with a borrowed surface: retain it, hop to the right thread, and do not
//!   hold a surface beyond the next two presents.

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use parking_lot::RwLock;
use showoff_api::Session;
use showoff_core::{Core, CoreConfig, DataPaths, SurfacePresenter};
use showoff_types::{ABI_VERSION, Envelope};
use tokio::runtime::Runtime;
use tokio::sync::broadcast::error::RecvError;

/// Status codes returned by every fallible entry point.
pub mod status {
    /// Success.
    pub const OK: i32 = 0;
    /// A pointer was null or a length was out of range.
    pub const INVALID_ARGUMENT: i32 = -2;
    /// The sink id is not attached.
    pub const INVALID_SINK: i32 = -3;
    /// `so_init_dart` has not been called.
    pub const NOT_INITIALISED: i32 = -4;
    /// `so_core_init` asked for a `data_dir` other than the one the running
    /// core uses.
    pub const ALREADY_INITIALISED: i32 = -5;
    /// The core runtime could not start, or an entry point panicked.
    pub const INTERNAL: i32 = -90;
}

/// The largest request payload `so_call` accepts: a guard against a corrupt
/// length becoming a huge allocation.
pub const MAX_PAYLOAD_LEN: usize = 16 * 1024 * 1024;

/// A native listener: `ctx` as given at attach, then a borrowed JSON envelope.
/// Called on a core worker thread. The buffer is valid only during the call.
pub type SoSinkCallback = unsafe extern "C" fn(ctx: *mut c_void, bytes: *const u8, len: usize);

#[derive(Clone, Copy)]
struct CallbackSink {
    callback: SoSinkCallback,
    ctx: *mut c_void,
}

// SAFETY: the attach contract requires `ctx` to be usable from any thread and
// to stay valid until `so_detach` returns; the core only ever passes it back.
unsafe impl Send for CallbackSink {}
// SAFETY: as above; the core never dereferences `ctx`.
unsafe impl Sync for CallbackSink {}

/// Shows an editor frame: `ctx` as given at registration, the texture id the
/// session was attached to (`edit.attach_texture`), and a borrowed (+0)
/// `IOSurfaceRef` valid only during the call. Called on the core's engine
/// thread, after each frame.
pub type SoSurfacePresenter =
    unsafe extern "C" fn(ctx: *mut c_void, texture: i64, surface: *mut c_void);

#[derive(Clone, Copy)]
struct PresenterTarget {
    callback: SoSurfacePresenter,
    ctx: *mut c_void,
}

// SAFETY: the registration contract requires `ctx` to be usable from any
// thread for as long as the presenter is registered; the core only ever
// passes it back.
unsafe impl Send for PresenterTarget {}
// SAFETY: as above; the core never dereferences `ctx`.
unsafe impl Sync for PresenterTarget {}

impl PresenterTarget {
    fn present(&self, texture: i64, surface: *mut c_void) {
        // SAFETY: the registration contract makes `callback` callable from
        // any thread with this `ctx`; `surface` is alive for the call (the
        // engine holds it).
        unsafe { (self.callback)(self.ctx, texture, surface) };
    }
}

/// The presenter Swift registered, kept here so it can be set before the
/// core exists.
static PRESENTER: RwLock<Option<PresenterTarget>> = RwLock::new(None);

/// Give the core the registered presenter (or take it away).
fn sync_presenter(global: &Global) {
    let target = *PRESENTER.read();
    let presenter = target.map(|target| -> SurfacePresenter {
        Arc::new(move |texture, surface| target.present(texture, surface))
    });
    global.core.set_surface_presenter(presenter);
}

#[derive(Clone, Copy)]
enum Sink {
    DartPort(i64),
    Callback(CallbackSink),
}

impl Sink {
    /// Deliver bytes. `false` means the sink is gone and should be dropped.
    fn deliver(&self, bytes: &[u8]) -> bool {
        match self {
            Sink::DartPort(port) => allo_isolate::Isolate::new(*port).post(bytes.to_vec()),
            Sink::Callback(sink) => {
                // SAFETY: the attach contract makes `callback` callable from any
                // thread with this `ctx`; the buffer outlives the call.
                unsafe { (sink.callback)(sink.ctx, bytes.as_ptr(), bytes.len()) };
                true
            }
        }
    }
}

struct Global {
    runtime: Runtime,
    core: Arc<Core>,
    session: Session,
    sinks: RwLock<HashMap<u32, Sink>>,
    next_sink: AtomicU32,
}

impl Global {
    fn start(config: CoreConfig) -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("showoff-core")
            .enable_all()
            .build()
            .map_err(|e| format!("core runtime failed to start: {e}"))?;
        let core = Arc::new(Core::open(config).map_err(|e| format!("core failed to start: {e}"))?);
        let session = Session::with_backend(core.clone());
        let mut events = session.subscribe();
        // Launch work: retention and crash recovery (wave decision 9).
        let background = core.clone();
        runtime.spawn(async move { background.start_background().await });
        runtime.spawn(async move {
            loop {
                match events.recv().await {
                    Ok(event) => broadcast(&Envelope::Event { event }.to_bytes()),
                    Err(RecvError::Lagged(missed)) => {
                        log::warn!("event pump lagged, {missed} events dropped");
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        });
        Ok(Global {
            runtime,
            core,
            session,
            sinks: RwLock::new(HashMap::new()),
            next_sink: AtomicU32::new(1),
        })
    }
}

/// The one core. A failed start is remembered: the process does not retry.
static GLOBAL: OnceLock<Result<Global, String>> = OnceLock::new();
static DART_READY: OnceLock<()> = OnceLock::new();

/// The core, created with `config` if this is the first call.
fn global_or_start(config: CoreConfig) -> Result<&'static Global, String> {
    let mut created = false;
    let global = GLOBAL
        .get_or_init(|| {
            created = true;
            Global::start(config)
        })
        .as_ref()
        .map_err(Clone::clone)?;
    if created {
        // A presenter registered before the core existed. Done after the
        // core is visible to `running()`, so a registration racing with the
        // start is picked up by one side or the other.
        sync_presenter(global);
    }
    Ok(global)
}

/// The core, if it has been created. Never creates it.
fn running() -> Option<&'static Global> {
    GLOBAL.get()?.as_ref().ok()
}

/// Send bytes to every sink, dropping the ones that have gone away.
fn broadcast(bytes: &[u8]) {
    let Some(global) = running() else { return };
    let snapshot: Vec<(u32, Sink)> = global.sinks.read().iter().map(|(k, v)| (*k, *v)).collect();
    for (id, sink) in snapshot {
        if !sink.deliver(bytes) {
            global.sinks.write().remove(&id);
        }
    }
}

thread_local! {
    static LAST_ERROR: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn fail(code: i32, message: impl Into<String>) -> i32 {
    LAST_ERROR.with(|slot| *slot.borrow_mut() = Some(message.into()));
    code
}

fn guard(name: &str, body: impl FnOnce() -> i32) -> i32 {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(code) => code,
        Err(_) => fail(status::INTERNAL, format!("panic in {name}")),
    }
}

fn attach(sink: Sink, out_sink: *mut u32) -> i32 {
    if out_sink.is_null() {
        return fail(status::INVALID_ARGUMENT, "out_sink is null");
    }
    // See "Who creates the core" in the crate docs.
    let global = match global_or_start(CoreConfig::default()) {
        Ok(global) => global,
        Err(message) => return fail(status::INTERNAL, message),
    };
    let id = global.next_sink.fetch_add(1, Ordering::Relaxed);
    global.sinks.write().insert(id, sink);
    // SAFETY: `out_sink` is non-null and the caller guarantees it is writable.
    unsafe { *out_sink = id };
    status::OK
}

/// The ABI version this library was built with.
#[unsafe(no_mangle)]
pub extern "C" fn so_abi_version() -> u32 {
    ABI_VERSION
}

/// What `so_core_init` accepts.
#[derive(Debug, Default, serde::Deserialize)]
struct InitConfig {
    /// Put everything under this directory.
    #[serde(default)]
    data_dir: Option<String>,
    /// Play the editor's preview without sound (tests).
    #[serde(default)]
    silent: bool,
    /// Record a generated tone instead of the microphone (tests).
    #[serde(default)]
    tone_mic: bool,
}

/// Create the core. `config_json` is `{"data_dir"?: string, "silent"?: bool,
/// "tone_mic"?: bool}` as UTF-8 JSON (the last two for tests);
/// null with `len` 0 means `{}`. `SHOWOFF_DATA_DIR` overrides `data_dir`.
///
/// Idempotent. The first caller's configuration wins: a later call succeeds
/// if it gives no `data_dir` or the one in use, and returns
/// [`status::ALREADY_INITIALISED`] if it gives a different one. That includes
/// a call that comes after an attach already created the core with defaults.
///
/// # Safety
///
/// `config_json` must point to `len` readable bytes, or be null with `len` 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_core_init(config_json: *const u8, len: usize) -> i32 {
    guard("so_core_init", || {
        if len > MAX_PAYLOAD_LEN || (config_json.is_null() && len != 0) {
            return fail(status::INVALID_ARGUMENT, "config is null or too long");
        }
        let config = if len == 0 {
            InitConfig::default()
        } else {
            // SAFETY: non-null, and the caller guarantees `len` readable bytes.
            let bytes = unsafe { std::slice::from_raw_parts(config_json, len) };
            let parsed = match serde_json::from_slice::<serde_json::Value>(bytes) {
                Ok(serde_json::Value::Null) => Ok(InitConfig::default()),
                Ok(object @ serde_json::Value::Object(_)) => {
                    serde_json::from_value(object).map_err(|e| e.to_string())
                }
                Ok(_) => Err("expected an object".to_owned()),
                Err(e) => Err(e.to_string()),
            };
            match parsed {
                Ok(config) => config,
                Err(message) => {
                    return fail(status::INVALID_ARGUMENT, format!("config: {message}"));
                }
            }
        };
        let requested = config
            .data_dir
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from);
        let global = match global_or_start(CoreConfig {
            data_dir: requested.clone(),
            trash: None,
            silent: config.silent,
            tone_mic: config.tone_mic,
        }) {
            Ok(global) => global,
            Err(message) => return fail(status::INTERNAL, message),
        };
        if let Some(requested) = requested {
            // Resolved the way the core resolved its own, so the environment
            // override and relative paths compare equal when they are.
            let wanted = match DataPaths::resolve(Some(&requested)) {
                Ok(paths) => paths.data_dir,
                Err(e) => return fail(status::INVALID_ARGUMENT, e.to_string()),
            };
            if wanted != global.core.data_dir() {
                return fail(
                    status::ALREADY_INITIALISED,
                    format!(
                        "the core is already running with data dir {}, not {}",
                        global.core.data_dir().display(),
                        wanted.display()
                    ),
                );
            }
        }
        status::OK
    })
}

/// Redeem a `surface_token` from a reply. Returns an `IOSurfaceRef` with a +1
/// retain, which the caller must release (`CFRelease`, or
/// `Unmanaged.takeRetainedValue` in Swift), or null if the token is unknown,
/// already redeemed, or older than 10 seconds. This is the only way pixels
/// reach a front-end. Callable from any thread; never blocks.
#[unsafe(no_mangle)]
pub extern "C" fn so_surface_take(token: u64) -> *mut c_void {
    let taken = catch_unwind(AssertUnwindSafe(|| {
        running()
            .and_then(|global| global.session.take_surface(token))
            .map(|surface| surface.into_raw())
    }));
    match taken {
        Ok(Some(surface)) => surface,
        Ok(None) => std::ptr::null_mut(),
        Err(_) => {
            fail(status::INTERNAL, "panic in so_surface_take");
            std::ptr::null_mut()
        }
    }
}

/// Register the function that shows the editor's frames, or remove it with a
/// null `callback`. Swift calls this once, at launch; it may come before or
/// after `so_core_init`. A later call replaces the earlier registration.
///
/// After every frame of an edit session that has a texture attached
/// (`edit.attach_texture`), the core calls `callback(ctx, texture, surface)`
/// on its engine thread. `surface` is an `IOSurfaceRef` at +0, valid for the
/// duration of the call: the callee retains what it keeps. Three surfaces
/// rotate per session, so a surface must not be held beyond the next two
/// presents (a crop change starts a new set of another size). The callee
/// must return quickly and must not call back into the core synchronously.
/// Texture ids it does not know (a texture already disposed) are to be
/// ignored.
///
/// Never blocks. Returns [`status::OK`].
///
/// # Safety
///
/// `callback` must be callable from any thread with `ctx` for as long as it
/// is registered, and for one call that may already be in flight when it is
/// replaced or removed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_set_surface_presenter(
    callback: Option<SoSurfacePresenter>,
    ctx: *mut c_void,
) -> i32 {
    guard("so_set_surface_presenter", || {
        *PRESENTER.write() = callback.map(|callback| PresenterTarget { callback, ctx });
        if let Some(global) = running() {
            sync_presenter(global);
        }
        status::OK
    })
}

/// Give the core Dart's `Dart_PostCObject`. Pass `NativeApi.postCObject`.
/// Idempotent, so a hot restart may call it again. Does not create the core.
///
/// # Safety
///
/// `post_c_object` must be null or the pointer `NativeApi.postCObject` returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_init_dart(post_c_object: *mut c_void) -> i32 {
    guard("so_init_dart", || {
        if post_c_object.is_null() {
            return fail(status::INVALID_ARGUMENT, "post_c_object is null");
        }
        // SAFETY: the caller guarantees this is `Dart_PostCObject`, whose
        // signature is the one allo-isolate declares.
        unsafe {
            let function: allo_isolate::ffi::DartPostCObjectFnType =
                std::mem::transmute::<*mut c_void, _>(post_c_object);
            allo_isolate::store_dart_post_cobject(function);
        }
        let _ = DART_READY.set(());
        status::OK
    })
}

/// Attach a Dart native port as a sink. `*out_sink` receives its id. Creates
/// the core with defaults if `so_core_init` has not been called.
///
/// # Safety
///
/// `out_sink` must be a valid, writable `uint32_t*`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_attach_dart_port(port: i64, out_sink: *mut u32) -> i32 {
    guard("so_attach_dart_port", || {
        if DART_READY.get().is_none() {
            return fail(status::NOT_INITIALISED, "call so_init_dart first");
        }
        attach(Sink::DartPort(port), out_sink)
    })
}

/// Attach a native callback as a sink. `*out_sink` receives its id. Creates
/// the core with defaults if `so_core_init` has not been called.
///
/// # Safety
///
/// `callback` must be callable from any thread with `ctx` until `so_detach`
/// returns for this sink, and `out_sink` must be a valid, writable `uint32_t*`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_attach_callback(
    callback: Option<SoSinkCallback>,
    ctx: *mut c_void,
    out_sink: *mut u32,
) -> i32 {
    guard("so_attach_callback", || {
        let Some(callback) = callback else {
            return fail(status::INVALID_ARGUMENT, "callback is null");
        };
        attach(Sink::Callback(CallbackSink { callback, ctx }), out_sink)
    })
}

/// Detach a sink. Responses to its calls still in flight are dropped.
#[unsafe(no_mangle)]
pub extern "C" fn so_detach(sink: u32) -> i32 {
    guard("so_detach", || {
        let Some(global) = running() else {
            return fail(status::INVALID_SINK, format!("sink {sink} is not attached"));
        };
        match global.sinks.write().remove(&sink) {
            Some(_) => status::OK,
            None => fail(status::INVALID_SINK, format!("sink {sink} is not attached")),
        }
    })
}

/// Start an op. Returns at once; the response envelope, carrying
/// `request_id`, arrives on `sink`.
///
/// # Safety
///
/// `payload` must point to `len` readable bytes, or be null with `len` 0. It
/// is copied before the call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_call(
    sink: u32,
    request_id: u64,
    op: u32,
    payload: *const u8,
    len: usize,
) -> i32 {
    guard("so_call", || {
        if len > MAX_PAYLOAD_LEN || (payload.is_null() && len != 0) {
            return fail(status::INVALID_ARGUMENT, "payload is null or too long");
        }
        let Some(global) = running() else {
            return fail(status::INVALID_SINK, format!("sink {sink} is not attached"));
        };
        if !global.sinks.read().contains_key(&sink) {
            return fail(status::INVALID_SINK, format!("sink {sink} is not attached"));
        }
        let bytes = if len == 0 {
            b"null".to_vec()
        } else {
            // SAFETY: non-null, and the caller guarantees `len` readable bytes.
            unsafe { std::slice::from_raw_parts(payload, len) }.to_vec()
        };
        let session = global.session.clone();
        global.runtime.spawn(async move {
            // A panic inside the op becomes an error response, not a dead task.
            let task = tokio::spawn(async move { session.call(request_id, op, bytes).await });
            let envelope = task.await.unwrap_or_else(|_| Envelope::Response {
                id: request_id,
                ok: None,
                err: Some(showoff_types::CoreError::new(
                    showoff_types::ErrorCode::Internal,
                    "the op panicked",
                )),
            });
            let target = global.sinks.read().get(&sink).copied();
            if let Some(target) = target
                && !target.deliver(&envelope.to_bytes())
            {
                global.sinks.write().remove(&sink);
            }
        });
        status::OK
    })
}

/// The message for the last failure on this thread, or null. Free it with
/// `so_free_string`.
#[unsafe(no_mangle)]
pub extern "C" fn so_last_error() -> *mut c_char {
    LAST_ERROR
        .with(|slot| slot.borrow_mut().take())
        .and_then(|message| CString::new(message).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Free a string returned by `so_last_error`.
///
/// # Safety
///
/// `string` must be null or a pointer `so_last_error` returned, not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn so_free_string(string: *mut c_char) {
    if !string.is_null() {
        // SAFETY: the caller guarantees it came from `CString::into_raw` here.
        drop(unsafe { CString::from_raw(string) });
    }
}

#[cfg(test)]
mod tests;

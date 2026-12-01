//! The input track (spec 5.3): cursor position and image, clicks, scrolls
//! and (opt-in) keys, stamped on the host clock that video frames use, in
//! the append-only SOIT v1 format.
//!
//! ```no_run
//! use showoff_input::{InputOptions, InputRecorder, Mark, read};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let recorder = InputRecorder::start("/tmp/x/input.soit", InputOptions::default())?;
//! recorder.video_start(showoff_input::host_ns());
//! recorder.mark(Mark::Marker(None));
//! let summary = recorder.stop()?;
//! let track = read(&summary.path)?;
//! # Ok(()) }
//! ```
//!
//! Threads: the event tap runs on its own thread with its own run loop (only
//! when Input Monitoring is granted; it is never requested implicitly); the
//! cursor image is polled at 30 Hz on a second thread inside an autorelease
//! pool, which also polls the position when there is no tap and flushes the
//! file once a second.
//!
//! Keys are off unless asked for. With keys off the tap does not subscribe
//! to key events and no key or modifier record is written. This crate never
//! logs a keycode.

mod cursor;
mod error;
mod format;
mod permission;
mod recorder;
mod sys;

pub use error::InputError;
pub use format::{
    CaptureFrame, DumpOptions, Event, HEADER_LEN, Header, KEYCODE_REDACTED, MAGIC, MAX_BODY,
    MAX_MARK_LEN, Mark, Record, Track, VERSION, Writer, dump_jsonl, kind, parse, read, repair,
    valid_len,
};
pub use permission::{Permission, permission_status, request_permission};
pub use recorder::{
    CURSOR_POLL_HZ, FLUSH_INTERVAL, InputOptions, InputRecorder, InputSummary, MultiInputRecorder,
    POSITION_POLL_HZ,
};

/// Host time now (`mach_absolute_time` in ns): the clock of every record,
/// of `CGEventGetTimestamp` and of ScreenCaptureKit frame timestamps.
pub fn host_ns() -> u64 {
    sys::host_ns()
}

/// Posts a synthetic pointer move to `(x, y)` (global points). For tests
/// and the example's measurements: it moves the real pointer. There is
/// deliberately no key-posting counterpart.
pub fn post_mouse_move(x: f64, y: f64) {
    let point = sys::CGPoint { x, y };
    // SAFETY: the event is created here, posted, and released once.
    unsafe {
        let event = sys::CGEventCreateMouseEvent(std::ptr::null(), sys::EV_MOVED, point, 0);
        if !event.is_null() {
            sys::CGEventPost(sys::TAP_HID, event);
            sys::CFRelease(event);
        }
    }
}

/// The pointer position now, in global points; needs no permission.
pub fn cursor_position() -> Option<(f64, f64)> {
    sys::cursor_position().map(|p| (p.x, p.y))
}

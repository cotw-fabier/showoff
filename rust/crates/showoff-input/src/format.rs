//! The SOIT v1 on-disk format: encoding, the tolerant reader and repair.
//!
//! Little endian, append-only (M0 notes, spike 5.4):
//!
//! ```text
//! header (32 B): "SOIT" u16 version u16 header_len u64 t0_host_ns
//!                u32 mach_numer u32 mach_denom u64 unix_ms
//! record       : u32 body_len | u8 kind | u64 t_host_ns | payload
//!                (body_len counts kind + t + payload)
//!  1 move        f32 x, f32 y                     global points, top-left origin
//!  2 button      u8 button, u8 down, u8 clicks, f32 x, f32 y
//!  3 scroll      f32 dx, f32 dy, u8 continuous, f32 x, f32 y
//!  4 key         u16 keycode, u8 down, u8 repeat, u32 flags
//!  5 flags       u32 flags
//!  6 cursor      u64 cursor_id                    image now showing
//!  7 cursor_def  u64 cursor_id, f32 hot_x, f32 hot_y, f32 w_pt, f32 h_pt,
//!                u32 png_len, png
//!  8 video_start u64 first_video_pts_host_ns      video time 0
//!  9 mark        u8 len, utf8                     pause / resume / marker
//! 10 capture_frame f64 x, f64 y, f64 w, f64 h, f64 scale
//!                the global-point rect the whole video frame shows from
//!                this time on, and video pixels per point (M3)
//! ```
//!
//! A reader stops at the first record that is cut short or malformed, so a
//! crash costs only what was not yet flushed. A payload longer than its kind
//! needs is accepted (the tail is ignored) so later versions can append
//! fields; an unknown kind is kept as [`Event::Unknown`].

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use crate::error::InputError;

/// The file's first four bytes.
pub const MAGIC: [u8; 4] = *b"SOIT";
/// The format version this build writes and the newest it reads.
pub const VERSION: u16 = 1;
/// Length of the version 1 header.
pub const HEADER_LEN: u16 = 32;
/// The bytes in front of every record's body (its `u32` length).
pub const RECORD_PREFIX: usize = 4;
/// The smallest record body: kind and timestamp.
pub const MIN_BODY: usize = 9;
/// A body longer than this is taken for garbage (a cursor image is a few
/// kilobytes); the reader stops there.
pub const MAX_BODY: usize = 16 << 20;
/// Longest mark text, in bytes.
pub const MAX_MARK_LEN: usize = 255;
/// Keycode written in place of the real one when the dump hides keys.
pub const KEYCODE_REDACTED: u16 = 0xFFFF;

/// Record kinds.
pub mod kind {
    /// Pointer moved (or dragged).
    pub const MOVE: u8 = 1;
    /// Mouse button down or up.
    pub const BUTTON: u8 = 2;
    /// Scroll wheel or trackpad scroll.
    pub const SCROLL: u8 = 3;
    /// Key down or up. Only written when keys are enabled.
    pub const KEY: u8 = 4;
    /// Modifier flags changed. Only written when keys are enabled.
    pub const FLAGS: u8 = 5;
    /// The cursor image now showing.
    pub const CURSOR: u8 = 6;
    /// A cursor image, written once per image.
    pub const CURSOR_DEF: u8 = 7;
    /// Where video time zero is on the host clock.
    pub const VIDEO_START: u8 = 8;
    /// Pause, resume or a user marker.
    pub const MARK: u8 = 9;
    /// What part of the screen the video shows, from this time on (M3,
    /// wave 20261130221546 decision 7). Readers before M3 keep it as
    /// [`Event::Unknown`](super::Event::Unknown).
    pub const CAPTURE_FRAME: u8 = 10;
}

/// What part of the screen the video shows: the rectangle in global display
/// points (top-left origin, y down) that the **whole** video frame covers,
/// and the video's pixels per point.
///
/// A point `(px, py)` in global points is at video pixel
/// `((px - x) * width_px / w, (py - y) * height_px / h)`. For a display or
/// region recording `scale` is the display's backing scale and
/// `w * scale` is the video width (up to the pixel lost to even rounding).
/// For a window recording it follows the window: a new record is written
/// whenever the window moves or is resized, and `scale` then also carries
/// ScreenCaptureKit's scaling of the window into the fixed frame size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureFrame {
    /// Left edge in global points.
    pub x: f64,
    /// Top edge in global points.
    pub y: f64,
    /// Width in points.
    pub w: f64,
    /// Height in points.
    pub h: f64,
    /// Video pixels per point.
    pub scale: f64,
}

/// The file header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// Format version.
    pub version: u16,
    /// Bytes from the start of the file to the first record.
    pub header_len: u16,
    /// Host time (ns since boot) when the file was created.
    pub t0_host_ns: u64,
    /// `mach_timebase_info` numerator of the recording machine.
    pub timebase_numer: u32,
    /// `mach_timebase_info` denominator.
    pub timebase_denom: u32,
    /// Wall clock when the file was created, ms since the Unix epoch.
    pub unix_ms: u64,
}

impl Header {
    /// A version 1 header with the given clocks.
    pub fn new(t0_host_ns: u64, timebase: (u32, u32), unix_ms: u64) -> Self {
        Self {
            version: VERSION,
            header_len: HEADER_LEN,
            t0_host_ns,
            timebase_numer: timebase.0,
            timebase_denom: timebase.1,
            unix_ms,
        }
    }

    /// The 32 header bytes.
    pub fn encode(&self) -> [u8; HEADER_LEN as usize] {
        let mut out = [0u8; HEADER_LEN as usize];
        out[0..4].copy_from_slice(&MAGIC);
        out[4..6].copy_from_slice(&self.version.to_le_bytes());
        out[6..8].copy_from_slice(&HEADER_LEN.to_le_bytes());
        out[8..16].copy_from_slice(&self.t0_host_ns.to_le_bytes());
        out[16..20].copy_from_slice(&self.timebase_numer.to_le_bytes());
        out[20..24].copy_from_slice(&self.timebase_denom.to_le_bytes());
        out[24..32].copy_from_slice(&self.unix_ms.to_le_bytes());
        out
    }

    /// Parses the header at the start of `bytes`.
    pub fn decode(bytes: &[u8]) -> Result<Self, InputError> {
        if bytes.len() < 4 || bytes[0..4] != MAGIC {
            return Err(InputError::NotATrack("no SOIT signature".into()));
        }
        if bytes.len() < usize::from(HEADER_LEN) {
            return Err(InputError::NotATrack(format!(
                "header cut short at {} bytes",
                bytes.len()
            )));
        }
        let mut r = Cursor::new(&bytes[4..]);
        let version = r.u16().unwrap_or(0);
        let header_len = r.u16().unwrap_or(0);
        if version == 0 {
            return Err(InputError::NotATrack("version 0".into()));
        }
        if version > VERSION {
            return Err(InputError::UnsupportedVersion(version));
        }
        if header_len < HEADER_LEN || bytes.len() < usize::from(header_len) {
            return Err(InputError::NotATrack(format!(
                "header length {header_len} with {} bytes in the file",
                bytes.len()
            )));
        }
        Ok(Self {
            version,
            header_len,
            t0_host_ns: r.u64().unwrap_or(0),
            timebase_numer: r.u32().unwrap_or(0),
            timebase_denom: r.u32().unwrap_or(0),
            unix_ms: r.u64().unwrap_or(0),
        })
    }
}

/// A mark record's meaning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The recording paused here.
    Pause,
    /// The recording resumed here.
    Resume,
    /// The user dropped a marker, optionally named.
    Marker(Option<String>),
    /// A mark this build does not know, kept as its text.
    Other(String),
}

impl Mark {
    /// The text stored in the file: `pause`, `resume`, `marker` or
    /// `marker:<label>`, at most [`MAX_MARK_LEN`] bytes (a long label is cut
    /// at a character boundary).
    pub fn text(&self) -> String {
        let text = match self {
            Mark::Pause => "pause".to_owned(),
            Mark::Resume => "resume".to_owned(),
            Mark::Marker(None) => "marker".to_owned(),
            Mark::Marker(Some(label)) => format!("marker:{label}"),
            Mark::Other(text) => text.clone(),
        };
        truncate_utf8(&text, MAX_MARK_LEN).to_owned()
    }

    /// Parses the stored text.
    pub fn from_text(text: &str) -> Self {
        match text {
            "pause" => Mark::Pause,
            "resume" => Mark::Resume,
            "marker" => Mark::Marker(None),
            _ => match text.strip_prefix("marker:") {
                Some(label) => Mark::Marker(Some(label.to_owned())),
                None => Mark::Other(text.to_owned()),
            },
        }
    }
}

/// The longest prefix of `text` that fits `max` bytes and ends on a
/// character boundary.
fn truncate_utf8(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// What a record says happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The pointer is at `x`, `y` (global display points, top-left origin).
    Move {
        /// Horizontal position.
        x: f32,
        /// Vertical position.
        y: f32,
    },
    /// A mouse button went down or up.
    Button {
        /// 0 left, 1 right, 2 and up other buttons.
        button: u8,
        /// Down (true) or up.
        down: bool,
        /// Click count (2 for the second click of a double click).
        clicks: u8,
        /// Horizontal position.
        x: f32,
        /// Vertical position.
        y: f32,
    },
    /// A scroll.
    Scroll {
        /// Horizontal delta in points.
        dx: f32,
        /// Vertical delta in points.
        dy: f32,
        /// Trackpad (continuous) rather than a wheel's lines.
        continuous: bool,
        /// Horizontal position.
        x: f32,
        /// Vertical position.
        y: f32,
    },
    /// A key went down or up. Only present when keys were enabled.
    Key {
        /// The virtual keycode.
        keycode: u16,
        /// Down (true) or up.
        down: bool,
        /// An auto-repeat of a held key.
        repeat: bool,
        /// Modifier flags (`CGEventFlags`, low 32 bits).
        flags: u32,
    },
    /// Modifier flags changed. Only present when keys were enabled.
    Flags {
        /// `CGEventFlags`, low 32 bits.
        flags: u32,
    },
    /// The cursor image `id` is showing from now on.
    Cursor {
        /// The image's fingerprint; a [`Event::CursorDef`] with it comes
        /// first.
        id: u64,
    },
    /// A cursor image.
    CursorDef {
        /// The image's fingerprint.
        id: u64,
        /// Hot spot, in points from the top-left of the image.
        hot_x: f32,
        /// Hot spot, vertical.
        hot_y: f32,
        /// Size in points.
        width_pt: f32,
        /// Height in points.
        height_pt: f32,
        /// The image as PNG (it may hold more pixels than points).
        png: Vec<u8>,
    },
    /// The first video frame's timestamp on the host clock: video time 0.
    VideoStart {
        /// Host time in ns.
        first_pts_host_ns: u64,
    },
    /// Pause, resume or marker.
    Mark(Mark),
    /// What part of the screen the video shows from now on.
    CaptureFrame(CaptureFrame),
    /// A kind this build does not know.
    Unknown {
        /// The kind byte.
        kind: u8,
        /// The payload as stored.
        payload: Vec<u8>,
    },
}

impl Event {
    /// The record kind byte.
    pub fn kind(&self) -> u8 {
        match self {
            Event::Move { .. } => kind::MOVE,
            Event::Button { .. } => kind::BUTTON,
            Event::Scroll { .. } => kind::SCROLL,
            Event::Key { .. } => kind::KEY,
            Event::Flags { .. } => kind::FLAGS,
            Event::Cursor { .. } => kind::CURSOR,
            Event::CursorDef { .. } => kind::CURSOR_DEF,
            Event::VideoStart { .. } => kind::VIDEO_START,
            Event::Mark(_) => kind::MARK,
            Event::CaptureFrame(_) => kind::CAPTURE_FRAME,
            Event::Unknown { kind, .. } => *kind,
        }
    }

    /// True for key and modifier records: what keystroke display needs and
    /// what is never written when keys are off.
    pub fn is_keyboard(&self) -> bool {
        matches!(self, Event::Key { .. } | Event::Flags { .. })
    }

    /// Appends the payload's bytes to `out`.
    pub fn encode_payload(&self, out: &mut Vec<u8>) {
        let f = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
        match self {
            Event::Move { x, y } => {
                f(out, *x);
                f(out, *y);
            }
            Event::Button {
                button,
                down,
                clicks,
                x,
                y,
            } => {
                out.extend_from_slice(&[*button, u8::from(*down), *clicks]);
                f(out, *x);
                f(out, *y);
            }
            Event::Scroll {
                dx,
                dy,
                continuous,
                x,
                y,
            } => {
                f(out, *dx);
                f(out, *dy);
                out.push(u8::from(*continuous));
                f(out, *x);
                f(out, *y);
            }
            Event::Key {
                keycode,
                down,
                repeat,
                flags,
            } => {
                out.extend_from_slice(&keycode.to_le_bytes());
                out.extend_from_slice(&[u8::from(*down), u8::from(*repeat)]);
                out.extend_from_slice(&flags.to_le_bytes());
            }
            Event::Flags { flags } => out.extend_from_slice(&flags.to_le_bytes()),
            Event::Cursor { id } => out.extend_from_slice(&id.to_le_bytes()),
            Event::CursorDef {
                id,
                hot_x,
                hot_y,
                width_pt,
                height_pt,
                png,
            } => {
                out.extend_from_slice(&id.to_le_bytes());
                f(out, *hot_x);
                f(out, *hot_y);
                f(out, *width_pt);
                f(out, *height_pt);
                // A cursor image is kilobytes; MAX_BODY keeps this in range.
                let len = u32::try_from(png.len()).unwrap_or(u32::MAX);
                out.extend_from_slice(&len.to_le_bytes());
                out.extend_from_slice(png);
            }
            Event::VideoStart { first_pts_host_ns } => {
                out.extend_from_slice(&first_pts_host_ns.to_le_bytes());
            }
            Event::Mark(mark) => {
                let text = mark.text();
                // `text` is at most MAX_MARK_LEN (255) bytes.
                out.push(u8::try_from(text.len()).unwrap_or(u8::MAX));
                out.extend_from_slice(text.as_bytes());
            }
            Event::CaptureFrame(c) => {
                for v in [c.x, c.y, c.w, c.h, c.scale] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            Event::Unknown { payload, .. } => out.extend_from_slice(payload),
        }
    }

    /// Parses a payload of the given kind; `None` if it is too short or
    /// inconsistent.
    pub fn decode(kind: u8, payload: &[u8]) -> Option<Self> {
        let mut r = Cursor::new(payload);
        let event = match kind {
            kind::MOVE => Event::Move {
                x: r.f32()?,
                y: r.f32()?,
            },
            kind::BUTTON => Event::Button {
                button: r.u8()?,
                down: r.u8()? != 0,
                clicks: r.u8()?,
                x: r.f32()?,
                y: r.f32()?,
            },
            kind::SCROLL => Event::Scroll {
                dx: r.f32()?,
                dy: r.f32()?,
                continuous: r.u8()? != 0,
                x: r.f32()?,
                y: r.f32()?,
            },
            kind::KEY => Event::Key {
                keycode: r.u16()?,
                down: r.u8()? != 0,
                repeat: r.u8()? != 0,
                flags: r.u32()?,
            },
            kind::FLAGS => Event::Flags { flags: r.u32()? },
            kind::CURSOR => Event::Cursor { id: r.u64()? },
            kind::CURSOR_DEF => {
                let id = r.u64()?;
                let (hot_x, hot_y, width_pt, height_pt) = (r.f32()?, r.f32()?, r.f32()?, r.f32()?);
                let len = usize::try_from(r.u32()?).ok()?;
                Event::CursorDef {
                    id,
                    hot_x,
                    hot_y,
                    width_pt,
                    height_pt,
                    png: r.bytes(len)?.to_vec(),
                }
            }
            kind::VIDEO_START => Event::VideoStart {
                first_pts_host_ns: r.u64()?,
            },
            kind::MARK => {
                let len = usize::from(r.u8()?);
                let text = String::from_utf8_lossy(r.bytes(len)?);
                Event::Mark(Mark::from_text(&text))
            }
            kind::CAPTURE_FRAME => Event::CaptureFrame(CaptureFrame {
                x: r.f64()?,
                y: r.f64()?,
                w: r.f64()?,
                h: r.f64()?,
                scale: r.f64()?,
            }),
            other => Event::Unknown {
                kind: other,
                payload: payload.to_vec(),
            },
        };
        Some(event)
    }
}

/// One record: when and what.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// Host time (`mach_absolute_time` in ns, the clock of SCK frame PTS
    /// and `CGEventGetTimestamp`).
    pub t_host_ns: u64,
    /// What happened.
    pub event: Event,
}

impl Record {
    /// A record.
    pub fn new(t_host_ns: u64, event: Event) -> Self {
        Self { t_host_ns, event }
    }

    /// Appends the whole record (length prefix included) to `out`.
    pub fn encode(&self, out: &mut Vec<u8>) {
        let start = out.len();
        out.extend_from_slice(&[0; RECORD_PREFIX]);
        out.push(self.event.kind());
        out.extend_from_slice(&self.t_host_ns.to_le_bytes());
        self.event.encode_payload(out);
        let body = out.len() - start - RECORD_PREFIX;
        let len = u32::try_from(body).unwrap_or(u32::MAX);
        out[start..start + RECORD_PREFIX].copy_from_slice(&len.to_le_bytes());
    }
}

/// Little-endian reads from a byte slice; `None` past the end.
struct Cursor<'a> {
    bytes: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.bytes.len() < n {
            return None;
        }
        let (head, tail) = self.bytes.split_at(n);
        self.bytes = tail;
        Some(head)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.bytes(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.array()?))
    }

    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_le_bytes(self.array()?))
    }
}

/// A whole track as read back.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// The header.
    pub header: Header,
    /// Every whole, well-formed record, in file order.
    pub records: Vec<Record>,
    /// Bytes from the start of the file to the end of the last good record.
    pub valid_len: u64,
    /// Bytes after that: a record cut short by a crash, or damage. Zero for
    /// a file that was closed properly.
    pub trailing_bytes: u64,
}

/// One record found by [`scan`]: its kind, time, payload and end offset.
struct Raw<'a> {
    kind: u8,
    t_host_ns: u64,
    payload: &'a [u8],
}

/// Walks the records after the header, calling `each` for every whole one,
/// and returns the offset where the good data ends. Stops at the first
/// record that is cut short, has an impossible length, or (when `each`
/// returns false) does not parse.
fn scan<'a>(bytes: &'a [u8], start: usize, mut each: impl FnMut(Raw<'a>) -> bool) -> usize {
    let mut offset = start;
    loop {
        let Some(prefix) = bytes.get(offset..offset + RECORD_PREFIX) else {
            return offset;
        };
        let mut len = [0u8; RECORD_PREFIX];
        len.copy_from_slice(prefix);
        let Ok(len) = usize::try_from(u32::from_le_bytes(len)) else {
            return offset;
        };
        if !(MIN_BODY..=MAX_BODY).contains(&len) {
            return offset;
        }
        let body_start = offset + RECORD_PREFIX;
        let Some(body) = bytes.get(body_start..body_start + len) else {
            return offset;
        };
        let mut t = [0u8; 8];
        t.copy_from_slice(&body[1..9]);
        let raw = Raw {
            kind: body[0],
            t_host_ns: u64::from_le_bytes(t),
            payload: &body[9..],
        };
        if !each(raw) {
            return offset;
        }
        offset = body_start + len;
    }
}

/// Parses a track from its bytes, keeping everything up to the first
/// record that is cut short or malformed.
pub fn parse(bytes: &[u8]) -> Result<Track, InputError> {
    let header = Header::decode(bytes)?;
    let mut records = Vec::new();
    let end = scan(
        bytes,
        usize::from(header.header_len),
        |raw| match Event::decode(raw.kind, raw.payload) {
            Some(event) => {
                records.push(Record::new(raw.t_host_ns, event));
                true
            }
            None => false,
        },
    );
    Ok(Track {
        header,
        records,
        valid_len: end as u64,
        trailing_bytes: (bytes.len() - end) as u64,
    })
}

/// Reads the track at `path`. Tolerant of a cut-off tail: see [`parse`].
pub fn read(path: impl AsRef<Path>) -> Result<Track, InputError> {
    let path = path.as_ref();
    let bytes = fs::read(path).map_err(|e| InputError::io(path, e))?;
    parse(&bytes)
}

/// Where the good data in `bytes` ends: the length [`repair`] cuts to.
pub fn valid_len(bytes: &[u8]) -> Result<u64, InputError> {
    let header = Header::decode(bytes)?;
    let end = scan(bytes, usize::from(header.header_len), |raw| {
        Event::decode(raw.kind, raw.payload).is_some()
    });
    Ok(end as u64)
}

/// Truncates the track at `path` to its last whole record and returns how
/// many bytes were cut off (0 when the file was already whole). A file
/// whose header is missing or cut short is left alone and reported as
/// [`InputError::NotATrack`].
pub fn repair(path: impl AsRef<Path>) -> Result<u64, InputError> {
    let path = path.as_ref();
    let bytes = fs::read(path).map_err(|e| InputError::io(path, e))?;
    let keep = valid_len(&bytes)?;
    let cut = bytes.len() as u64 - keep;
    if cut > 0 {
        let file = fs::OpenOptions::new()
            .write(true)
            .open(path)
            .map_err(|e| InputError::io(path, e))?;
        file.set_len(keep)
            .and_then(|()| file.sync_all())
            .map_err(|e| InputError::io(path, e))?;
    }
    Ok(cut)
}

/// What [`dump_jsonl`] shows.
#[derive(Clone, Debug, Default)]
pub struct DumpOptions {
    /// Print key codes. Off by default: a dump shows that a key went down,
    /// not which.
    pub keycodes: bool,
    /// Write each cursor image as `cursor_<id>.png` into this directory.
    pub cursor_png_dir: Option<std::path::PathBuf>,
}

/// Rounds to two decimals for display.
fn r2(v: f32) -> f64 {
    (f64::from(v) * 100.0).round() / 100.0
}

/// Writes a track as JSON Lines: one header line, one line per record (with
/// `ms`, milliseconds since the header's `t0`), then an `end` line with the
/// record count and the trailing bytes that were ignored.
pub fn dump_jsonl(track: &Track, out: &mut dyn Write, options: &DumpOptions) -> io::Result<()> {
    use serde_json::{Value, json};
    let line = |out: &mut dyn Write, value: Value| writeln!(out, "{value}");
    let h = &track.header;
    line(
        out,
        json!({
            "soit": h.version,
            "t0_host_ns": h.t0_host_ns,
            "mach_timebase": [h.timebase_numer, h.timebase_denom],
            "unix_ms": h.unix_ms,
        }),
    )?;
    for record in &track.records {
        let ms = (record.t_host_ns as i128 - i128::from(h.t0_host_ns)) as f64 / 1e6;
        let ms = (ms * 1000.0).round() / 1000.0;
        let mut v = match &record.event {
            Event::Move { x, y } => json!({"k": "move", "x": r2(*x), "y": r2(*y)}),
            Event::Button {
                button,
                down,
                clicks,
                x,
                y,
            } => json!({"k": "button", "button": button, "down": down, "clicks": clicks,
                        "x": r2(*x), "y": r2(*y)}),
            Event::Scroll {
                dx,
                dy,
                continuous,
                x,
                y,
            } => json!({"k": "scroll", "dx": r2(*dx), "dy": r2(*dy), "continuous": continuous,
                        "x": r2(*x), "y": r2(*y)}),
            Event::Key {
                keycode,
                down,
                repeat,
                flags,
            } => {
                let code = (options.keycodes && *keycode != KEYCODE_REDACTED).then_some(*keycode);
                json!({"k": "key", "keycode": code, "down": down, "repeat": repeat,
                       "flags": flags})
            }
            Event::Flags { flags } => json!({"k": "flags", "flags": flags}),
            Event::Cursor { id } => json!({"k": "cursor", "id": format!("{id:016x}")}),
            Event::CursorDef {
                id,
                hot_x,
                hot_y,
                width_pt,
                height_pt,
                png,
            } => {
                if let Some(dir) = &options.cursor_png_dir {
                    fs::write(dir.join(format!("cursor_{id:016x}.png")), png)?;
                }
                json!({"k": "cursor_def", "id": format!("{id:016x}"),
                       "hot": [r2(*hot_x), r2(*hot_y)], "size_pt": [r2(*width_pt), r2(*height_pt)],
                       "png_bytes": png.len()})
            }
            Event::VideoStart { first_pts_host_ns } => {
                json!({"k": "video_start", "first_pts_host_ns": first_pts_host_ns})
            }
            Event::Mark(mark) => json!({"k": "mark", "text": mark.text()}),
            Event::CaptureFrame(c) => json!({"k": "capture_frame",
                "rect": [c.x, c.y, c.w, c.h], "scale": c.scale}),
            Event::Unknown { kind, payload } => {
                json!({"k": "unknown", "kind": kind, "len": payload.len()})
            }
        };
        if let Value::Object(map) = &mut v {
            map.insert("t_ns".into(), json!(record.t_host_ns));
            map.insert("ms".into(), json!(ms));
        }
        line(out, v)?;
    }
    line(
        out,
        json!({"k": "end", "records": track.records.len(), "trailing_bytes": track.trailing_bytes}),
    )
}

impl Track {
    /// The host time of video time zero, from the first `video_start`.
    pub fn video_start(&self) -> Option<u64> {
        self.records.iter().find_map(|r| match r.event {
            Event::VideoStart { first_pts_host_ns } => Some(first_pts_host_ns),
            _ => None,
        })
    }

    /// Paused spans on the host clock, from the pause and resume marks. The
    /// last one has no end when the track stopped while paused.
    pub fn pauses(&self) -> Vec<(u64, Option<u64>)> {
        let mut spans = Vec::new();
        let mut open: Option<u64> = None;
        for record in &self.records {
            match &record.event {
                Event::Mark(Mark::Pause) if open.is_none() => open = Some(record.t_host_ns),
                Event::Mark(Mark::Resume) => {
                    if let Some(start) = open.take() {
                        spans.push((start, Some(record.t_host_ns)));
                    }
                }
                _ => {}
            }
        }
        if let Some(start) = open {
            spans.push((start, None));
        }
        spans
    }

    /// Every `capture_frame` record, sorted by host time (stable): what
    /// part of the screen the video shows from each time on. Empty for
    /// tracks recorded before M3.
    pub fn capture_frames(&self) -> Vec<(u64, CaptureFrame)> {
        let mut out: Vec<(u64, CaptureFrame)> = self
            .records
            .iter()
            .filter_map(|r| match r.event {
                Event::CaptureFrame(c) => Some((r.t_host_ns, c)),
                _ => None,
            })
            .collect();
        out.sort_by_key(|(t, _)| *t);
        out
    }

    /// Video time in ns of a host time: since `video_start`, minus the time
    /// spent paused before it. A time inside a pause maps to the pause's
    /// start. `None` without a `video_start`; negative before it.
    pub fn video_time_ns(&self, t_host_ns: u64) -> Option<i64> {
        let start = self.video_start()?;
        let mut paused: i128 = 0;
        let mut t = i128::from(t_host_ns);
        for (from, to) in self.pauses() {
            let from = i128::from(from);
            if t <= from {
                break;
            }
            match to {
                Some(to) if t >= i128::from(to) => paused += i128::from(to) - from,
                _ => {
                    t = from;
                    break;
                }
            }
        }
        i64::try_from(t - i128::from(start) - paused).ok()
    }
}

/// Writes a track: the header first, then records, through a buffer the
/// caller flushes.
pub struct Writer<W: Write> {
    inner: io::BufWriter<W>,
    scratch: Vec<u8>,
    records: u64,
    bytes: u64,
}

impl<W: Write> Writer<W> {
    /// Writes `header` into `inner` and flushes it, so a file that exists
    /// always has a readable header.
    pub fn new(inner: W, header: &Header) -> io::Result<Self> {
        let mut inner = io::BufWriter::with_capacity(64 * 1024, inner);
        inner.write_all(&header.encode())?;
        inner.flush()?;
        Ok(Self {
            inner,
            scratch: Vec::with_capacity(64),
            records: 0,
            bytes: u64::from(HEADER_LEN),
        })
    }

    /// Appends a record to the buffer.
    pub fn write(&mut self, record: &Record) -> io::Result<()> {
        self.scratch.clear();
        record.encode(&mut self.scratch);
        self.inner.write_all(&self.scratch)?;
        self.records += 1;
        self.bytes += self.scratch.len() as u64;
        Ok(())
    }

    /// Hands the buffered records to the file.
    pub fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }

    /// Records written so far.
    pub fn records(&self) -> u64 {
        self.records
    }

    /// Bytes written so far, header included.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The underlying writer (after a flush).
    pub fn get_ref(&self) -> &W {
        self.inner.get_ref()
    }
}

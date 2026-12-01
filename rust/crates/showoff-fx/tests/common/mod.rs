//! Synthetic input tracks shaped like real ones (M2 notes F2): a start
//! position before `video_start`, moves at about 90 Hz with jitter, the
//! first `cursor_def` written after moves stamped later than it, pauses as
//! marks, and `capture_frame` records. Keys are synthetic keycodes only.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use showoff_input::{CaptureFrame, Event, Header, Mark, Record, Track, Writer, parse};

/// Host time of video time zero.
pub const T0: u64 = 2_786_841_624_719_000;

/// Host ns at `ms` of video time (no pauses before it).
pub fn at(ms: f64) -> u64 {
    (T0 as i128 + (ms * 1e6) as i128) as u64
}

/// A tiny but valid PNG of `w` x `h` (only the header matters here).
pub fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut wr = e.write_header().unwrap();
        wr.write_image_data(&vec![0u8; (w * h * 4) as usize])
            .unwrap();
        wr.finish().unwrap();
    }
    out
}

/// Records in write order, turned into a parsed track through the real
/// encoder.
pub struct Builder {
    pub records: Vec<Record>,
    rng: u64,
}

impl Builder {
    /// A track with the start position at (`x`, `y`) 10 ms before video
    /// start, `video_start`, and a display `capture_frame`.
    pub fn new(x: f32, y: f32, frame: CaptureFrame) -> Self {
        let mut b = Self {
            records: Vec::new(),
            rng: 0x9E37_79B9_7F4A_7C15,
        };
        b.push(at(-10.0), Event::Move { x, y });
        b.push(
            T0,
            Event::VideoStart {
                first_pts_host_ns: T0,
            },
        );
        b.push(T0, Event::CaptureFrame(frame));
        b
    }

    pub fn push(&mut self, t: u64, event: Event) -> &mut Self {
        self.records.push(Record::new(t, event));
        self
    }

    fn noise(&mut self) -> f64 {
        // xorshift; deterministic.
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % 10_000) as f64 / 10_000.0 - 0.5
    }

    /// A cursor image defined and shown, both stamped `ms` and appended
    /// now: as the poller does, which often lands them in the file after
    /// moves stamped later (push a glide first to get that).
    pub fn cursor(&mut self, ms: f64, id: u64, hot: (f32, f32), size_pt: (f32, f32), px: u32) {
        let png = png(
            (size_pt.0 * px as f32) as u32,
            (size_pt.1 * px as f32) as u32,
        );
        self.push(
            at(ms),
            Event::CursorDef {
                id,
                hot_x: hot.0,
                hot_y: hot.1,
                width_pt: size_pt.0,
                height_pt: size_pt.1,
                png,
            },
        );
        self.push(at(ms), Event::Cursor { id });
    }

    /// Switches to an image already defined.
    pub fn show(&mut self, ms: f64, id: u64) {
        self.push(at(ms), Event::Cursor { id });
    }

    /// Moves from `from` to `to` (points) between `t0` and `t1` ms at about
    /// 90 Hz, with `jitter` points of noise (none on the last move).
    pub fn glide(&mut self, t0: f64, t1: f64, from: (f32, f32), to: (f32, f32), jitter: f64) {
        let n = (((t1 - t0) / 11.1).ceil() as usize).max(1);
        for i in 1..=n {
            let u = i as f64 / n as f64;
            let (mut x, mut y) = (
                f64::from(from.0) + (f64::from(to.0) - f64::from(from.0)) * u,
                f64::from(from.1) + (f64::from(to.1) - f64::from(from.1)) * u,
            );
            if i < n {
                x += self.noise() * jitter;
                y += self.noise() * jitter;
            }
            let t = t0 + (t1 - t0) * u + self.noise() * 2.0;
            self.push(
                at(t.min(t1)),
                Event::Move {
                    x: x as f32,
                    y: y as f32,
                },
            );
        }
    }

    /// A click (down then up `hold_ms` later) at `p`.
    pub fn click(&mut self, ms: f64, p: (f32, f32), hold_ms: f64) {
        self.push(
            at(ms),
            Event::Button {
                button: 0,
                down: true,
                clicks: 1,
                x: p.0,
                y: p.1,
            },
        );
        self.push(
            at(ms + hold_ms),
            Event::Button {
                button: 0,
                down: false,
                clicks: 1,
                x: p.0,
                y: p.1,
            },
        );
    }

    /// A synthetic key press (down, up 60 ms later).
    pub fn key(&mut self, ms: f64, keycode: u16, flags: u32) {
        for (dt, down) in [(0.0, true), (60.0, false)] {
            self.push(
                at(ms + dt),
                Event::Key {
                    keycode,
                    down,
                    repeat: false,
                    flags,
                },
            );
        }
    }

    pub fn mark(&mut self, ms: f64, mark: Mark) {
        self.push(at(ms), Event::Mark(mark));
    }

    /// Encodes with the real writer and parses back.
    pub fn track(&self) -> Track {
        let mut w = Writer::new(Vec::new(), &Header::new(T0 - 20_000_000, (125, 3), 0)).unwrap();
        for r in &self.records {
            w.write(r).unwrap();
        }
        w.flush().unwrap();
        parse(w.get_ref()).unwrap()
    }
}

/// The main display of the machine M2 measured on: 3440x1440 at 1x, at the
/// global origin.
pub fn display_1x() -> CaptureFrame {
    CaptureFrame {
        x: 0.0,
        y: 0.0,
        w: 3440.0,
        h: 1440.0,
        scale: 1.0,
    }
}

/// The built-in display: 1512x982 pt at 2x, left of the main one.
pub fn builtin_2x() -> CaptureFrame {
    CaptureFrame {
        x: -1512.0,
        y: 458.0,
        w: 1512.0,
        h: 982.0,
        scale: 2.0,
    }
}

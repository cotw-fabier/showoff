//! One continuous 48 kHz mono f32 stream out of mic buffers whose format
//! changes on every device switch and which have holes where the switch
//! happened (Finding 1: 107 to 218 ms with no samples).
//!
//! The recorder feeds every ScreenCaptureKit microphone buffer to a
//! [`MicNormalizer`] and appends what comes out to its single mic AAC input.
//! Every chunk starts exactly where the previous one ended, so the writer
//! sees one gapless track: holes are filled with silence, overlaps trimmed.

use crate::pcm::PcmFormat;

/// Output sample rate of the mic track (spec: mono AAC 48 kHz).
pub const MIC_RATE: u32 = 48_000;

/// A run of normalised mic audio.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MicChunk {
    /// Host time (mach absolute time in ns, the clock video pts use) of the
    /// first sample of `samples`. Equal to the previous chunk's end unless
    /// `reanchored` is set.
    pub host_ns: u64,
    /// 48 kHz mono f32, including any silence inserted at the front.
    pub samples: Vec<f32>,
    /// Zeros inserted at the front for a gap in the input (a device switch,
    /// or a stall). Already included in `samples`.
    pub silence_frames: usize,
    /// Input frames (after resampling) dropped because they overlapped
    /// what was already written.
    pub dropped_frames: usize,
    /// The input format differs from the previous buffer's (a device
    /// switch).
    pub format_changed: bool,
    /// The gap was longer than the fill limit, so the timeline restarted at
    /// this chunk's input time instead of filling. `host_ns` jumps.
    pub reanchored: bool,
}

impl MicChunk {
    /// Duration of `samples` in ns.
    pub fn duration_ns(&self) -> u64 {
        frames_to_ns(self.samples.len() as u64)
    }
}

fn frames_to_ns(frames: u64) -> u64 {
    (frames as u128 * 1_000_000_000 / MIC_RATE as u128) as u64
}

fn ns_to_frames(ns: i128) -> i128 {
    // Rounded to the nearest frame.
    (ns * MIC_RATE as i128 + if ns >= 0 { 500_000_000 } else { -500_000_000 }) / 1_000_000_000
}

/// Linear-interpolating resampler with state across buffers, and a box
/// pre-filter when downsampling.
#[derive(Clone, Debug)]
struct Resampler {
    /// Input frames per output frame.
    ratio: f64,
    /// Position of the next output frame in input coordinates, where -1 is
    /// the last frame of the previous buffer.
    t: f64,
    last: f32,
    box_len: usize,
    box_hist: Vec<f32>,
}

impl Resampler {
    fn new(in_rate: f64) -> Self {
        let ratio = in_rate / MIC_RATE as f64;
        let box_len = if ratio >= 1.5 {
            ratio.round() as usize
        } else {
            1
        };
        Self {
            ratio,
            t: 0.0,
            last: 0.0,
            box_len,
            box_hist: Vec::new(),
        }
    }

    fn prefilter(&mut self, input: &[f32]) -> Vec<f32> {
        // Moving average of `box_len` frames: a crude anti-alias filter for
        // devices running above 48 kHz (e.g. 96 kHz interfaces).
        let n = self.box_len;
        let mut hist = std::mem::take(&mut self.box_hist);
        let mut out = Vec::with_capacity(input.len());
        let mut sum: f32 = hist.iter().sum();
        for &x in input {
            hist.push(x);
            sum += x;
            if hist.len() > n {
                sum -= hist.remove(0);
            }
            out.push(sum / hist.len() as f32);
        }
        self.box_hist = hist;
        out
    }

    fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if (self.ratio - 1.0).abs() < 1e-9 && self.t == 0.0 {
            out.extend_from_slice(input);
            self.last = input[input.len() - 1];
            return;
        }
        let filtered;
        let x: &[f32] = if self.box_len > 1 {
            filtered = self.prefilter(input);
            &filtered
        } else {
            input
        };
        let n = x.len() as f64;
        while self.t <= n - 1.0 {
            let i = self.t.floor();
            let f = (self.t - i) as f32;
            let ii = i as isize;
            let a = if ii < 0 { self.last } else { x[ii as usize] };
            let b = x.get((ii + 1) as usize).copied().unwrap_or(a);
            out.push(a + (b - a) * f);
            self.t += self.ratio;
        }
        self.t -= n;
        self.last = x[x.len() - 1];
    }
}

/// Turns mic buffers of any PCM format into gapless 48 kHz mono.
#[derive(Debug)]
pub struct MicNormalizer {
    anchor_ns: Option<u64>,
    out_pos: u64,
    format: Option<PcmFormat>,
    rs: Option<Resampler>,
    scratch: Vec<f32>,
    tolerance_frames: i128,
    max_fill_frames: i128,
}

impl Default for MicNormalizer {
    fn default() -> Self {
        Self::new()
    }
}

impl MicNormalizer {
    /// Jitter up to 10 ms is absorbed without inserting or dropping; gaps up
    /// to 10 s are filled with silence.
    pub fn new() -> Self {
        Self::with_limits(10_000_000, 10_000_000_000)
    }

    /// `tolerance_ns`: timing differences this small are treated as
    /// contiguous. `max_fill_ns`: a longer gap restarts the timeline
    /// (`reanchored`) instead of writing that much silence.
    pub fn with_limits(tolerance_ns: u64, max_fill_ns: u64) -> Self {
        Self {
            anchor_ns: None,
            out_pos: 0,
            format: None,
            rs: None,
            scratch: Vec::new(),
            tolerance_frames: ns_to_frames(tolerance_ns as i128),
            max_fill_frames: ns_to_frames(max_fill_ns as i128),
        }
    }

    /// Host time where the next chunk will start, once anything was pushed.
    pub fn next_host_ns(&self) -> Option<u64> {
        self.anchor_ns.map(|a| a + frames_to_ns(self.out_pos))
    }

    /// Forgets the timeline; the next push starts a new one at its own time.
    pub fn reset(&mut self) {
        *self = Self {
            tolerance_frames: self.tolerance_frames,
            max_fill_frames: self.max_fill_frames,
            ..Self::new()
        };
    }

    /// Adds one input buffer: `buffers` in `format` (one interleaved buffer
    /// or one per channel), whose first frame is at `host_ns`. Returns the
    /// normalised chunk, or `None` if nothing is left to write (empty input,
    /// or all of it overlapped).
    pub fn push(
        &mut self,
        format: &PcmFormat,
        buffers: &[&[u8]],
        host_ns: u64,
    ) -> Option<MicChunk> {
        let format_changed = self.format.is_some_and(|f| f != *format);
        if self.format != Some(*format) {
            self.format = Some(*format);
            self.rs = None;
        }
        self.scratch.clear();
        let mut mono = std::mem::take(&mut self.scratch);
        format.decode_mono(buffers, &mut mono);
        let r = self.push_mono(&mono, format.sample_rate, host_ns, format_changed);
        self.scratch = mono;
        r
    }

    fn push_mono(
        &mut self,
        mono: &[f32],
        rate: f64,
        host_ns: u64,
        format_changed: bool,
    ) -> Option<MicChunk> {
        if mono.is_empty() {
            return None;
        }
        let mut chunk = MicChunk {
            format_changed,
            ..MicChunk::default()
        };
        let mut lead: i128 = 0;
        match self.anchor_ns {
            None => {
                self.anchor_ns = Some(host_ns);
                self.out_pos = 0;
            }
            Some(anchor) => {
                let target = ns_to_frames(host_ns as i128 - anchor as i128);
                let diff = target - self.out_pos as i128;
                if diff > self.max_fill_frames {
                    self.anchor_ns = Some(host_ns);
                    self.out_pos = 0;
                    self.rs = None;
                    chunk.reanchored = true;
                } else if diff > self.tolerance_frames {
                    lead = diff;
                    // A hole: do not interpolate across it.
                    self.rs = None;
                } else if diff < -self.tolerance_frames {
                    lead = diff;
                }
            }
        }
        let rs = self.rs.get_or_insert_with(|| Resampler::new(rate));
        let mut res = Vec::with_capacity((mono.len() as f64 / rs.ratio) as usize + 2);
        rs.process(mono, &mut res);
        if lead > 0 {
            chunk.silence_frames = lead as usize;
            chunk.samples = vec![0.0; lead as usize];
            chunk.samples.extend_from_slice(&res);
        } else if lead < 0 {
            let drop = ((-lead) as usize).min(res.len());
            chunk.dropped_frames = drop;
            chunk.samples = res.split_off(drop);
        } else {
            chunk.samples = res;
        }
        if chunk.samples.is_empty() {
            return None;
        }
        chunk.host_ns = self.next_host_ns().unwrap_or(host_ns);
        self.out_pos += chunk.samples.len() as u64;
        Some(chunk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_bytes(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    const T0: u64 = 2_786_357_146_625_000;

    #[test]
    fn passthrough_48k_is_exact_and_contiguous() {
        let mut n = MicNormalizer::new();
        let f = PcmFormat::f32(48_000.0, 1);
        let a: Vec<f32> = (0..512).map(|i| i as f32 / 512.0).collect();
        let c1 = n.push(&f, &[&f32_bytes(&a)], T0);
        let c2 = n.push(&f, &[&f32_bytes(&a)], T0 + frames_to_ns(512));
        let (Some(c1), Some(c2)) = (c1, c2) else {
            panic!("no chunk");
        };
        assert_eq!(c1.samples, a);
        assert_eq!(c1.host_ns, T0);
        assert_eq!(c2.host_ns, T0 + c1.duration_ns());
        assert_eq!(c2.silence_frames, 0);
    }

    #[test]
    fn gap_is_filled_with_silence() {
        let mut n = MicNormalizer::new();
        let f = PcmFormat::f32(48_000.0, 1);
        let a = vec![0.25f32; 480];
        let _ = n.push(&f, &[&f32_bytes(&a)], T0);
        // Next buffer 200 ms late, as in a device switch.
        let late = T0 + frames_to_ns(480) + 200_000_000;
        let Some(c) = n.push(&f, &[&f32_bytes(&a)], late) else {
            panic!("no chunk");
        };
        assert_eq!(c.silence_frames, 9_600);
        assert_eq!(c.samples.len(), 9_600 + 480);
        assert!(c.samples[..9_600].iter().all(|s| *s == 0.0));
        assert_eq!(c.host_ns, T0 + frames_to_ns(480));
        assert_eq!(n.next_host_ns(), Some(late + frames_to_ns(480)));
    }

    #[test]
    fn small_jitter_is_absorbed_and_overlap_trimmed() {
        let mut n = MicNormalizer::new();
        let f = PcmFormat::f32(48_000.0, 1);
        let a = vec![0.1f32; 480];
        let b = vec![0.1f32; 1_440];
        let _ = n.push(&f, &[&f32_bytes(&a)], T0);
        // 2 ms early: inside the 10 ms tolerance.
        let Some(c) = n.push(&f, &[&f32_bytes(&a)], T0 + frames_to_ns(480) - 2_000_000) else {
            panic!("no chunk");
        };
        assert_eq!(
            (c.silence_frames, c.dropped_frames, c.samples.len()),
            (0, 0, 480)
        );
        // 20 ms overlap: trimmed.
        let at = n.next_host_ns().unwrap_or(0) - 20_000_000;
        let Some(c) = n.push(&f, &[&f32_bytes(&b)], at) else {
            panic!("no chunk");
        };
        assert_eq!((c.dropped_frames, c.samples.len()), (960, 480));
    }

    #[test]
    fn device_switch_16k_stereo_i16_resamples_to_48k_mono() {
        let mut n = MicNormalizer::new();
        let f48 = PcmFormat::f32(48_000.0, 1);
        let _ = n.push(&f48, &[&f32_bytes(&[0.0; 512])], T0);
        let f16 = PcmFormat::i16(16_000.0, 2);
        // 512 stereo frames at 16 kHz = 32 ms -> 1536 frames at 48 kHz.
        let bytes: Vec<u8> = (0..512)
            .flat_map(|_| [8_192i16, 8_192])
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let at = T0 + frames_to_ns(512) + 217_900_000;
        let Some(c) = n.push(&f16, &[&bytes], at) else {
            panic!("no chunk");
        };
        assert!(c.format_changed);
        assert_eq!(c.silence_frames, 10_459);
        let body = &c.samples[c.silence_frames..];
        assert!((1_534..=1_536).contains(&body.len()), "{}", body.len());
        assert!(body.iter().all(|s| (*s - 0.25).abs() < 1e-6));
        // Over many buffers the count is exact (no drift).
        let mut total = body.len();
        let mut t = at + frames_to_ns(1_536);
        for _ in 0..99 {
            if let Some(c) = n.push(&f16, &[&bytes], t) {
                assert_eq!(c.silence_frames, 0);
                total += c.samples.len();
            }
            t += 32_000_000;
        }
        assert!((total as i64 - 153_600).abs() <= 3, "{total}");
    }

    #[test]
    fn downsampling_96k_keeps_level_and_count() {
        let mut n = MicNormalizer::new();
        let f = PcmFormat::f32(96_000.0, 1);
        let mut total = 0;
        let mut t = T0;
        for _ in 0..100 {
            if let Some(c) = n.push(&f, &[&f32_bytes(&[0.5; 960])], t) {
                total += c.samples.len();
                assert!(c.samples.iter().skip(4).all(|s| (*s - 0.5).abs() < 1e-5));
            }
            t += 10_000_000;
        }
        assert!((total as i64 - 48_000).abs() <= 2, "{total}");
    }

    #[test]
    fn long_gap_reanchors() {
        let mut n = MicNormalizer::with_limits(10_000_000, 1_000_000_000);
        let f = PcmFormat::f32(48_000.0, 1);
        let _ = n.push(&f, &[&f32_bytes(&[0.1; 480])], T0);
        let later = T0 + 5_000_000_000;
        let Some(c) = n.push(&f, &[&f32_bytes(&[0.1; 480])], later) else {
            panic!("no chunk");
        };
        assert!(c.reanchored);
        assert_eq!(c.host_ns, later);
        assert_eq!(c.silence_frames, 0);
    }

    #[test]
    fn sine_survives_44k1_to_48k() {
        // A 1 kHz tone at 44.1 kHz: after resampling the level is kept and
        // the zero crossings land where a 1 kHz tone at 48 kHz has them.
        let mut n = MicNormalizer::new();
        let f = PcmFormat::f32(44_100.0, 1);
        let src: Vec<f32> = (0..44_100)
            .map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / 44_100.0).sin() * 0.5)
            .collect();
        let mut out = Vec::new();
        let mut t = T0;
        for c in src.chunks(441) {
            if let Some(ch) = n.push(&f, &[&f32_bytes(c)], t) {
                out.extend(ch.samples);
            }
            t += 10_000_000;
        }
        assert!((out.len() as i64 - 48_000).abs() <= 2);
        let peak = out.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.5).abs() < 0.01, "{peak}");
        let crossings = out.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((999..=1001).contains(&crossings), "{crossings}");
    }
}

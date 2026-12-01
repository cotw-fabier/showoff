//! Where a captured sample lands in the file: pure arithmetic, no OS.
//!
//! Every sample ScreenCaptureKit hands over is stamped with host time
//! (`mach_absolute_time` in nanoseconds). The file's time is that host time
//! minus the **origin** (host time of video time zero) minus the time spent
//! paused before it. Samples from before the origin (the countdown) and from
//! inside a pause are dropped.

/// Host-time bookkeeping of one recording.
#[derive(Debug, Clone, Default)]
pub(crate) struct Timeline {
    /// Samples stamped before this host time are not recorded (end of the
    /// countdown; the start call when there is none).
    pub start_after_ns: u64,
    /// Host time of video time zero, once the first frame is placed.
    pub origin_ns: Option<u64>,
    /// Closed pauses, host time `[from, to)`, in order.
    pauses: Vec<(u64, u64)>,
    /// Host time the current pause began.
    paused_since: Option<u64>,
    /// Samples stamped at or after this host time are not recorded (the
    /// stop time, set when stopping).
    pub end_ns: Option<u64>,
}

impl Timeline {
    pub(crate) fn new(start_after_ns: u64) -> Self {
        Self {
            start_after_ns,
            ..Self::default()
        }
    }

    pub(crate) const fn is_paused(&self) -> bool {
        self.paused_since.is_some()
    }

    /// Starts a pause at `at`. False if already paused.
    pub(crate) fn pause(&mut self, at: u64) -> bool {
        if self.paused_since.is_some() {
            return false;
        }
        self.paused_since = Some(at);
        true
    }

    /// Ends the current pause at `at`. False if not paused.
    pub(crate) fn resume(&mut self, at: u64) -> bool {
        let Some(from) = self.paused_since.take() else {
            return false;
        };
        self.pauses.push((from, at.max(from)));
        true
    }

    /// File time in nanoseconds of a sample stamped `pts` (host ns), or
    /// `None` if it is not recorded (before the origin, or paused).
    pub(crate) fn place(&self, pts: u64) -> Option<i64> {
        let origin = self.origin_ns?;
        if pts < origin {
            return None;
        }
        if self.end_ns.is_some_and(|end| pts >= end) {
            return None;
        }
        if self.paused_since.is_some_and(|from| pts >= from) {
            return None;
        }
        let mut paused = 0u64;
        for &(from, to) in &self.pauses {
            if pts < from {
                break;
            }
            if pts < to {
                return None;
            }
            // Only the part after the origin counts: a source of a show
            // can open during or after a pause of the show's clock.
            paused += to - from.max(origin).min(to);
        }
        i64::try_from(pts - origin - paused).ok()
    }

    /// Closed pauses, host time `[from, to)`.
    pub(crate) fn pauses(&self) -> &[(u64, u64)] {
        &self.pauses
    }

    /// Host time the current pause began, if paused.
    pub(crate) const fn paused_since(&self) -> Option<u64> {
        self.paused_since
    }

    /// File time at host time `now`: what has been recorded so far,
    /// excluding pauses. Zero before the origin; frozen while paused.
    pub(crate) fn elapsed_at(&self, now: u64) -> u64 {
        let Some(origin) = self.origin_ns else {
            return 0;
        };
        let now = self.paused_since.map_or(now, |from| now.min(from));
        if now <= origin {
            return 0;
        }
        let paused: u64 = self
            .pauses
            .iter()
            .filter(|(from, _)| *from < now)
            .map(|&(from, to)| {
                let to = to.min(now);
                to - from.max(origin).min(to)
            })
            .sum();
        now.saturating_sub(origin).saturating_sub(paused)
    }
}

/// How far audio time may wander from the samples counted so far before a
/// gap is filled with silence or a buffer dropped. Below the ~45 ms at which
/// people notice lip-sync errors, above a buffer's length (21 ms at 1024
/// frames, 48 kHz) and ScreenCaptureKit's timestamp jitter.
pub(crate) const AUDIO_SLACK_NS: i64 = 30_000_000;

/// What to do with one audio buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AudioStep {
    /// Write `silence_ns` of silence starting at `expected`, then the buffer
    /// at its own time.
    FillThenAppend { silence_ns: i64, at: i64 },
    /// Write the buffer at `at` (the end of what is written so far): it is
    /// within the slack, so the track stays sample-contiguous.
    Append { at: i64 },
    /// The buffer starts well before the end of what is written (a clock
    /// step backwards): drop it.
    Drop,
}

/// Keeps one audio track contiguous: a buffer that arrives after a gap
/// (device switch, a source that sends nothing while silent, the start of
/// the recording) is preceded by silence instead of jumping, and small
/// timestamp jitter is absorbed.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AudioClock {
    /// File time (ns) where the next buffer should start; starts at zero so
    /// the track begins with the video.
    pub expected_ns: i64,
}

impl AudioClock {
    /// Decides where a buffer placed at file time `at` (ns) and lasting
    /// `duration_ns` goes, and advances the clock if it is written.
    pub(crate) fn step(&mut self, at: i64, duration_ns: i64) -> AudioStep {
        let delta = at - self.expected_ns;
        // The first buffer after the start gets exact silence before it, so
        // it is not pulled forward to zero.
        let fill = if self.expected_ns == 0 {
            delta > 0
        } else {
            delta > AUDIO_SLACK_NS
        };
        if fill {
            let step = AudioStep::FillThenAppend {
                silence_ns: delta,
                at,
            };
            self.expected_ns = at + duration_ns;
            step
        } else if delta >= -AUDIO_SLACK_NS {
            let step = AudioStep::Append {
                at: self.expected_ns,
            };
            self.expected_ns += duration_ns;
            step
        } else {
            AudioStep::Drop
        }
    }
}

/// Frames in `ns` nanoseconds at `rate` Hz, rounded to the nearest frame.
pub(crate) fn frames_in(ns: i64, rate: f64) -> usize {
    if ns <= 0 || rate.is_nan() || rate <= 0.0 {
        return 0;
    }
    // A recording's gaps are far below 2^52 ns.
    #[allow(clippy::cast_precision_loss)]
    let f = (ns as f64 * rate / 1e9).round();
    // Non-negative and integral; clamped to usize's range by `as`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let f = f as usize;
    f
}

/// Nanoseconds that `frames` frames last at `rate` Hz.
pub(crate) fn frames_ns(frames: usize, rate: f64) -> i64 {
    if rate.is_nan() || rate <= 0.0 {
        return 0;
    }
    #[allow(clippy::cast_precision_loss)]
    let ns = (frames as f64 * 1e9 / rate).round();
    #[allow(clippy::cast_possible_truncation)]
    let ns = ns as i64;
    ns
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    #[test]
    fn nothing_is_placed_before_the_origin() {
        let mut t = Timeline::new(1000 * MS);
        assert_eq!(t.place(1500 * MS), None);
        t.origin_ns = Some(1000 * MS);
        assert_eq!(t.place(999 * MS), None);
        assert_eq!(t.place(1000 * MS), Some(0));
        assert_eq!(t.place(1016 * MS), Some(16 * MS as i64));
    }

    #[test]
    fn pauses_are_cut_out_and_later_samples_shift_back() {
        let mut t = Timeline::new(0);
        t.origin_ns = Some(100 * MS);
        assert!(t.pause(2100 * MS));
        assert!(!t.pause(2200 * MS));
        assert_eq!(t.place(2099 * MS), Some(1999 * MS as i64));
        assert_eq!(t.place(2100 * MS), None);
        assert_eq!(t.place(9000 * MS), None);
        assert!(t.resume(4100 * MS));
        assert!(!t.resume(4200 * MS));
        assert_eq!(t.place(3000 * MS), None);
        assert_eq!(t.place(4100 * MS), Some(2000 * MS as i64));
        assert_eq!(t.place(4116 * MS), Some(2016 * MS as i64));
        // A second pause adds up.
        t.pause(5100 * MS);
        t.resume(5600 * MS);
        assert_eq!(t.place(5600 * MS), Some(3000 * MS as i64));
        // A late-delivered sample stamped before a pause keeps its place.
        assert_eq!(t.place(5000 * MS), Some(2900 * MS as i64));
    }

    #[test]
    fn elapsed_excludes_pauses_and_freezes_while_paused() {
        let mut t = Timeline::new(0);
        assert_eq!(t.elapsed_at(5000 * MS), 0);
        t.origin_ns = Some(1000 * MS);
        assert_eq!(t.elapsed_at(500 * MS), 0);
        assert_eq!(t.elapsed_at(3000 * MS), 2000 * MS);
        t.pause(3000 * MS);
        assert_eq!(t.elapsed_at(9000 * MS), 2000 * MS);
        t.resume(5000 * MS);
        assert_eq!(t.elapsed_at(4000 * MS), 2000 * MS);
        assert_eq!(t.elapsed_at(6000 * MS), 3000 * MS);
    }

    #[test]
    fn an_origin_inside_or_after_a_pause_counts_only_the_rest() {
        // The show's clock paused 2..4 s; a source whose first frame came at
        // 3 s (inside the pause) starts its file at the resume.
        let mut t = Timeline::new(0);
        t.pause(2000 * MS);
        t.resume(4000 * MS);
        t.origin_ns = Some(3000 * MS);
        assert_eq!(t.place(3500 * MS), None);
        assert_eq!(t.place(4000 * MS), Some(0));
        assert_eq!(t.place(4500 * MS), Some(500 * MS as i64));
        assert_eq!(t.elapsed_at(5000 * MS), 1000 * MS);
        // A source that opened after the pause is not shifted by it.
        t.origin_ns = Some(4200 * MS);
        assert_eq!(t.place(4300 * MS), Some(100 * MS as i64));
        assert_eq!(t.elapsed_at(5200 * MS), 1000 * MS);
    }

    #[test]
    fn nothing_is_placed_after_the_end() {
        let mut t = Timeline::new(0);
        t.origin_ns = Some(0);
        t.end_ns = Some(1000 * MS);
        assert_eq!(t.place(999 * MS), Some(999 * MS as i64));
        assert_eq!(t.place(1000 * MS), None);
    }

    #[test]
    fn audio_starts_with_exact_silence_then_stays_contiguous() {
        let ms = |v: i64| v * 1_000_000;
        let mut c = AudioClock::default();
        assert_eq!(
            c.step(ms(15), ms(21)),
            AudioStep::FillThenAppend {
                silence_ns: ms(15),
                at: ms(15)
            }
        );
        // Jitter of a few ms either way is absorbed: written back to back.
        assert_eq!(c.step(ms(38), ms(21)), AudioStep::Append { at: ms(36) });
        assert_eq!(c.step(ms(55), ms(21)), AudioStep::Append { at: ms(57) });
        // A gap (device switch) becomes silence, not a jump.
        assert_eq!(
            c.step(ms(578), ms(21)),
            AudioStep::FillThenAppend {
                silence_ns: ms(500),
                at: ms(578)
            }
        );
        // A step backwards beyond the slack is dropped.
        assert_eq!(c.step(ms(500), ms(21)), AudioStep::Drop);
        assert_eq!(c.expected_ns, ms(599));
    }

    #[test]
    fn audio_at_exactly_zero_needs_no_silence() {
        let mut c = AudioClock::default();
        assert_eq!(c.step(0, 1000), AudioStep::Append { at: 0 });
    }

    #[test]
    fn frame_arithmetic() {
        assert_eq!(frames_in(10_000_000, 48_000.0), 480);
        assert_eq!(frames_in(-5, 48_000.0), 0);
        assert_eq!(frames_ns(480, 48_000.0), 10_000_000);
        assert_eq!(frames_ns(1, 0.0), 0);
    }
}

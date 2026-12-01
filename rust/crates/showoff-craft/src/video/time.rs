//! Times: the document counts microseconds, the engine counts ticks of
//! 1/254 016 000 000 s, so one microsecond is exactly 254 016 ticks.

use filmcraft_time::Tick;

/// Engine ticks in one microsecond.
pub(crate) const TICKS_PER_US: i64 = 254_016;

/// `us` microseconds as engine ticks.
pub(crate) fn tick(us: i64) -> Tick {
    Tick(us.saturating_mul(TICKS_PER_US))
}

/// Engine ticks as microseconds, rounded to the nearest.
#[cfg(test)]
pub(crate) fn us(t: Tick) -> i64 {
    let half = TICKS_PER_US / 2;
    if t.0 >= 0 {
        (t.0 + half) / TICKS_PER_US
    } else {
        (t.0 - half) / TICKS_PER_US
    }
}

/// A run of the primary recording on the timeline: where it starts, how
/// long it lasts on the timeline, which source time it starts at and how
/// fast it plays. Overlays (annotations, cursor, camera) are laid over these
/// runs so that their keys, which are in source time, follow every trim,
/// split and speed change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Segment {
    /// Timeline start, microseconds.
    pub start_us: i64,
    /// Timeline length, microseconds.
    pub len_us: i64,
    /// Source time shown at `start_us`.
    pub source_in_us: i64,
    /// Source microseconds per timeline microsecond.
    pub speed: f64,
}

impl Segment {
    /// The source time just past the segment.
    pub(crate) fn source_out_us(&self) -> i64 {
        self.source_in_us + (self.len_us as f64 * self.speed).round() as i64
    }

    /// Timeline time at which source time `s` plays (not clamped).
    pub(crate) fn timeline_at(&self, s: i64) -> i64 {
        self.start_us + ((s - self.source_in_us) as f64 / self.speed).round() as i64
    }

    /// The part of the segment where source time lies in `[from, to)`
    /// (`None` bounds are open), as a segment of its own; `None` when that
    /// part is shorter than `min_us`.
    pub(crate) fn clip_to(
        &self,
        from: Option<i64>,
        to: Option<i64>,
        min_us: i64,
    ) -> Option<Segment> {
        let s0 = from.map_or(self.source_in_us, |f| f.max(self.source_in_us));
        let s1 = to.map_or(self.source_out_us(), |t| t.min(self.source_out_us()));
        if s1 <= s0 {
            return None;
        }
        let t0 = self
            .timeline_at(s0)
            .clamp(self.start_us, self.start_us + self.len_us);
        let t1 = if s1 >= self.source_out_us() {
            self.start_us + self.len_us
        } else {
            self.timeline_at(s1).clamp(t0, self.start_us + self.len_us)
        };
        (t1 - t0 >= min_us.max(1)).then_some(Segment {
            start_us: t0,
            len_us: t1 - t0,
            source_in_us: s0,
            speed: self.speed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_round_trip() {
        for v in [0, 1, 999, 1_000_000, 12_500_000, -40] {
            assert_eq!(us(tick(v)), v);
        }
        assert_eq!(tick(1_000_000).0, 254_016_000_000);
    }

    #[test]
    fn clipping_a_segment_keeps_source_alignment() {
        let s = Segment {
            start_us: 5_000_000,
            len_us: 3_250_000,
            source_in_us: 6_000_000,
            speed: 2.0,
        };
        assert_eq!(s.source_out_us(), 12_500_000);
        let c = s.clip_to(Some(7_000_000), Some(9_000_000), 1).unwrap();
        assert_eq!(c.start_us, 5_500_000);
        assert_eq!(c.len_us, 1_000_000);
        assert_eq!(c.source_in_us, 7_000_000);
        assert!(s.clip_to(Some(13_000_000), None, 1).is_none());
        let whole = s.clip_to(None, None, 1).unwrap();
        assert_eq!(whole, s);
    }
}

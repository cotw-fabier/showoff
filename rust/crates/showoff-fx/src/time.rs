//! Host time to source time, and the track's events in time order.

use showoff_input::{Event, Mark, Track};

use crate::FRAME_LATENCY_US;

/// Host time (ns) to video time, with pauses taken out: the same mapping as
/// [`Track::video_time_ns`], precomputed so a long track is mapped in one
/// pass.
pub(crate) struct TimeMap {
    start: i128,
    /// Paused spans `[from, to)` on the host clock, in order; the last may
    /// be open.
    pauses: Vec<(i128, Option<i128>)>,
    /// Paused time before each span.
    before: Vec<i128>,
}

impl TimeMap {
    /// `None` without a `video_start` record: then nothing can be aligned.
    pub(crate) fn new(track: &Track) -> Option<Self> {
        let start = i128::from(track.video_start()?);
        let mut pauses = Vec::new();
        let mut open: Option<u64> = None;
        for record in &track.records {
            match &record.event {
                Event::Mark(Mark::Pause) if open.is_none() => open = Some(record.t_host_ns),
                Event::Mark(Mark::Resume) => {
                    if let Some(from) = open.take() {
                        pauses.push((i128::from(from), Some(i128::from(record.t_host_ns))));
                    }
                }
                _ => {}
            }
        }
        if let Some(from) = open {
            pauses.push((i128::from(from), None));
        }
        let mut before = Vec::with_capacity(pauses.len());
        let mut sum = 0i128;
        for (from, to) in &pauses {
            before.push(sum);
            if let Some(to) = to {
                sum += to - from;
            }
        }
        Some(Self {
            start,
            pauses,
            before,
        })
    }

    /// Video time in ns, as [`Track::video_time_ns`]: a time inside a pause
    /// maps to the pause's start.
    pub(crate) fn video_ns(&self, t_host_ns: u64) -> i64 {
        let t = i128::from(t_host_ns);
        // Spans are written in time order; find the last one starting before t.
        let i = self.pauses.partition_point(|(from, _)| *from < t);
        let (t, paused) = if i == 0 {
            (t, 0)
        } else {
            let (from, to) = self.pauses[i - 1];
            match to {
                Some(to) if t >= to => (t, self.before[i - 1] + (to - from)),
                _ => (from, self.before[i - 1]),
            }
        };
        let v = t - self.start - paused;
        i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX })
    }

    /// Source time in µs (floor).
    pub(crate) fn source_us(&self, t_host_ns: u64) -> i64 {
        self.video_ns(t_host_ns).div_euclid(1000)
    }

    /// Source time in µs at which a frame shows the event: latency added.
    pub(crate) fn shown_us(&self, t_host_ns: u64) -> i64 {
        self.source_us(t_host_ns).saturating_add(FRAME_LATENCY_US)
    }
}

/// The track's records in time order (stable: records with the same time
/// keep their file order). Records are written in write order, which is
/// not quite time order (M2 notes, F2).
pub(crate) fn sorted(track: &Track) -> Vec<&showoff_input::Record> {
    let mut records: Vec<&showoff_input::Record> = track.records.iter().collect();
    records.sort_by_key(|r| r.t_host_ns);
    records
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use showoff_input::{Header, Record};

    use super::*;

    fn track(records: Vec<Record>) -> Track {
        Track {
            header: Header::new(0, (1, 1), 0),
            records,
            valid_len: 0,
            trailing_bytes: 0,
        }
    }

    #[test]
    fn matches_the_input_crate_mapping() {
        let t = track(vec![
            Record::new(
                1_000,
                Event::VideoStart {
                    first_pts_host_ns: 1_000,
                },
            ),
            Record::new(5_000, Event::Mark(Mark::Pause)),
            Record::new(9_000, Event::Mark(Mark::Resume)),
            Record::new(12_000, Event::Mark(Mark::Pause)),
            Record::new(13_000, Event::Mark(Mark::Resume)),
            Record::new(20_000, Event::Mark(Mark::Pause)),
        ]);
        let map = TimeMap::new(&t).unwrap();
        for host in (0..25_000).step_by(250) {
            assert_eq!(
                Some(map.video_ns(host)),
                t.video_time_ns(host),
                "host time {host}"
            );
        }
    }

    #[test]
    fn no_video_start_no_map() {
        assert!(TimeMap::new(&track(vec![])).is_none());
    }
}

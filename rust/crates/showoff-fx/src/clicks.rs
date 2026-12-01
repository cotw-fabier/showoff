//! Button presses.

use showoff_input::{Event, Track};

use crate::Click;
use crate::geometry::Geometry;
use crate::time::{TimeMap, sorted};

/// Every button press at or after video time 0, in time order, at the
/// position the cursor path passes through at that moment (the same
/// mapping and latency as [`crate::cursor`]). `end_us` is the matching
/// release.
#[must_use]
pub fn clicks(track: &Track, geometry: &Geometry) -> Vec<Click> {
    let Some(map) = TimeMap::new(track) else {
        return Vec::new();
    };
    let mut out: Vec<Click> = Vec::new();
    for r in sorted(track) {
        let Event::Button {
            button,
            down,
            clicks,
            x,
            y,
        } = r.event
        else {
            continue;
        };
        let t = map.shown_us(r.t_host_ns);
        if down {
            if t < 0 {
                continue;
            }
            let (vx, vy) = geometry.to_video(t, f64::from(x), f64::from(y));
            out.push(Click {
                t_us: t,
                end_us: None,
                x: vx,
                y: vy,
                button,
                clicks,
            });
        } else if let Some(c) = out
            .iter_mut()
            .rev()
            .find(|c| c.button == button && c.end_us.is_none())
        {
            c.end_us = Some(t.max(c.t_us));
        }
    }
    out
}

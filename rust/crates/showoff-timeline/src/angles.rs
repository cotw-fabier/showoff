//! Angle edits on a show's program (decision 7 of wave 20261201054417):
//! `switch_angle`, `cut`, `roll`; and the show lookups.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::command::{Applied, TimelineError};
use crate::document::VideoDocument;
use crate::model::{Clip, ClipId, MIN_CLIP_US, Track, TrackKind, timeline_len};
use crate::show::{Angle, SceneInfo};
use crate::take::Placed;

type Result<T> = std::result::Result<T, TimelineError>;

/// What a program clip is switched to. JSON: `{"angle":"a2"}` or
/// `{"scene":"scene-1"}` (a live scene means its angle).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AngleRef {
    /// A recorded live source.
    Angle {
        /// The angle id.
        angle: String,
    },
    /// A plan scene.
    Scene {
        /// The scene id.
        scene: String,
    },
}

/// How far a roll's edge may move to land exactly at speeds other than 1.
const ROLL_SNAP_US: i64 = 16;

impl VideoDocument {
    /// The program: the first video track.
    pub fn program(&self) -> Option<&Track> {
        self.tracks.iter().find(|t| t.kind == TrackKind::Video)
    }

    /// The angle with this id.
    pub fn angle(&self, id: &str) -> Option<&Angle> {
        self.angles.iter().find(|a| a.id == id)
    }

    /// The scene record with this id.
    pub fn scene_info(&self, id: &str) -> Option<&SceneInfo> {
        self.scenes.iter().find(|s| s.id == id)
    }

    /// Show time at a timeline time of a clip:
    /// `source_at(t) + media.show_offset_us`.
    pub fn clip_show_time(&self, clip: &Clip, t_us: i64) -> i64 {
        clip.source_at(t_us) + self.media(&clip.media).map_or(0, |m| m.show_offset())
    }

    /// Show time at timeline time `t_us`, through the program clip under it.
    pub fn show_time_at(&self, t_us: i64) -> Option<i64> {
        let c = self.program()?.clip_at(t_us)?;
        Some(self.clip_show_time(c, t_us))
    }

    /// The angle the program shows at `t_us` (`None` on a slide or clip,
    /// or in a gap).
    pub fn angle_at(&self, t_us: i64) -> Option<&Angle> {
        let c = self.program()?.clip_at(t_us)?;
        let id = self.media(&c.media)?.angle.as_deref()?;
        self.angle(id)
    }

    /// The plan scene the program shows at `t_us`.
    pub fn scene_at(&self, t_us: i64) -> Option<&str> {
        self.program()?.clip_at(t_us)?.scene.as_deref()
    }

    /// Invariants of the show records: unique angle and scene ids, angles on
    /// video media that name them back, scene media and angles that exist.
    pub(crate) fn check_show(&self) -> std::result::Result<(), String> {
        let mut ids = HashSet::new();
        for a in &self.angles {
            if !ids.insert(a.id.as_str()) {
                return Err(format!("angle id {} is used twice", a.id));
            }
            match self.media(&a.media) {
                Some(m) if m.angle.as_deref() == Some(a.id.as_str()) => {}
                _ => {
                    return Err(format!(
                        "angle {} names media {} that does not name it back",
                        a.id, a.media
                    ));
                }
            }
        }
        for m in &self.media {
            if let Some(a) = &m.angle
                && self.angle(a).is_none_or(|x| x.media != m.id)
            {
                return Err(format!("media {} names unknown angle {a}", m.id));
            }
        }
        let mut ids = HashSet::new();
        for s in &self.scenes {
            if !ids.insert(s.id.as_str()) {
                return Err(format!("scene id {} is used twice", s.id));
            }
            if let Some(m) = &s.media
                && self.media(m).is_none()
            {
                return Err(format!("scene {} names unknown media {m}", s.id));
            }
            if let Some(a) = &s.angle
                && self.angle(a).is_none()
            {
                return Err(format!("scene {} names unknown angle {a}", s.id));
            }
        }
        Ok(())
    }

    /// Index of the program track, refusing other documents.
    fn program_index(&self) -> Result<usize> {
        if !self.is_show() {
            return Err(TimelineError::invalid("angle edits need a show"));
        }
        self.tracks
            .iter()
            .position(|t| t.kind == TrackKind::Video)
            .ok_or_else(|| TimelineError::invalid("the show has no program track"))
    }

    /// What an angle reference shows, and the scene it shows it as.
    fn resolve(&self, to: &AngleRef) -> Result<(Placed, String)> {
        match to {
            AngleRef::Angle { angle } => {
                let a = self
                    .angle(angle)
                    .ok_or_else(|| TimelineError::invalid(format!("no angle {angle}")))?;
                let scene = a.scenes.first().cloned().unwrap_or_default();
                Ok((
                    Placed::Live {
                        media: a.media.clone(),
                    },
                    scene,
                ))
            }
            AngleRef::Scene { scene } => Ok((self.target_for_scene(scene)?, scene.clone())),
        }
    }

    /// Whether `clip` already shows what `to` resolves to.
    fn already_shows(&self, clip: &Clip, to: &AngleRef, target: &Placed, scene: &str) -> bool {
        let root = self.media(&clip.media).map(|m| m.root().to_string());
        match (to, target) {
            (AngleRef::Angle { .. }, Placed::Live { media }) => &clip.media == media,
            (_, Placed::Live { media }) => {
                &clip.media == media && clip.scene.as_deref() == Some(scene)
            }
            (_, Placed::Slide { media } | Placed::Clip { media, .. }) => {
                root.as_deref() == Some(media.as_str()) && clip.scene.as_deref() == Some(scene)
            }
        }
    }

    pub(crate) fn switch_angle(
        &mut self,
        clip: ClipId,
        to: &AngleRef,
        out: &mut Applied,
    ) -> Result<()> {
        self.switch_clip(clip, to, None, out)
    }

    /// `switch_angle`, the span running to `end` when given (a cut's right
    /// part, which a split at a speed other than 1 can leave a microsecond
    /// short).
    fn switch_clip(
        &mut self,
        clip: ClipId,
        to: &AngleRef,
        end: Option<i64>,
        out: &mut Applied,
    ) -> Result<()> {
        let pi = self.program_index()?;
        let (ti, ci) = self.locate_clip(clip)?;
        if ti != pi {
            return Err(TimelineError::invalid(format!(
                "clip {clip} is not on the program track"
            )));
        }
        let c = self.tracks[ti].clips[ci].clone();
        let (target, scene) = self.resolve(to)?;
        if self.already_shows(&c, to, &target, &scene) {
            return Ok(());
        }
        let show = self.clip_show_time(&c, c.start_us);
        let span = (c.start_us, end.unwrap_or(c.end_us()).max(c.end_us()));
        let gone: HashSet<ClipId> = self.linked(clip).into_iter().collect();
        for t in &mut self.tracks {
            t.clips.retain(|x| !gone.contains(&x.id));
        }
        let first = self.place(&target, span.0, span.1 - span.0, show, &scene, Some(clip))?;
        self.sort_clips();
        out.touch(first);
        for x in &self.tracks[pi].clips {
            if x.start_us >= span.0 && x.start_us < span.1 {
                out.touch(x.id);
            }
        }
        Ok(())
    }

    pub(crate) fn cut(&mut self, at_us: i64, to: &AngleRef, out: &mut Applied) -> Result<()> {
        let pi = self.program_index()?;
        let c = self.tracks[pi]
            .clip_at(at_us)
            .cloned()
            .ok_or_else(|| TimelineError::invalid(format!("no program clip at {at_us} us")))?;
        if at_us == c.start_us {
            return self.switch_angle(c.id, to, out);
        }
        let (target, scene) = self.resolve(to)?;
        if self.already_shows(&c, to, &target, &scene) {
            return Ok(());
        }
        if at_us - c.start_us < MIN_CLIP_US || c.end_us() - at_us < MIN_CLIP_US {
            return Err(TimelineError::invalid(
                "a cut must leave at least 1 ms on each side",
            ));
        }
        self.split_clip(c.id, at_us, out)?;
        let ci = self.tracks[pi]
            .index_of(c.id)
            .ok_or(TimelineError::UnknownClip { id: c.id })?;
        let right = self.tracks[pi]
            .clips
            .get(ci + 1)
            .filter(|r| r.start_us > c.start_us && r.start_us < c.end_us())
            .map(|r| r.id)
            .ok_or_else(|| TimelineError::invalid("the clip could not be cut there"))?;
        // The right part runs to where the clip ended, unless something
        // else starts first.
        let next = self.tracks[pi]
            .clips
            .get(ci + 2)
            .map_or(i64::MAX, |n| n.start_us);
        self.switch_clip(right, to, Some(c.end_us().min(next)), out)
    }

    pub(crate) fn roll(&mut self, clip: ClipId, edge_us: i64, out: &mut Applied) -> Result<()> {
        let pi = self.program_index()?;
        let (ti, ci) = self.locate_clip(clip)?;
        if ti != pi {
            return Err(TimelineError::invalid(format!(
                "clip {clip} is not on the program track"
            )));
        }
        let l = self.tracks[ti].clips[ci].clone();
        let r = self.tracks[ti]
            .clips
            .get(ci + 1)
            .filter(|r| r.start_us == l.end_us())
            .cloned()
            .ok_or_else(|| TimelineError::invalid(format!("no cut after clip {clip}")))?;
        let cut = l.end_us();
        if edge_us == cut {
            return Ok(());
        }
        let left_group = self.linked(l.id);
        let right_group = self.linked(r.id);
        // The range both sides allow.
        let mut lo = l.start_us + MIN_CLIP_US;
        let mut hi = r.end_us() - MIN_CLIP_US;
        for &id in &left_group {
            let (ti, ci) = self.locate_clip(id)?;
            let t = &self.tracks[ti];
            let c = &t.clips[ci];
            let room = self.source_end(c).saturating_sub(c.source_in_us);
            hi = hi.min(c.start_us.saturating_add(timeline_len(room, c.speed)));
            if let Some(n) = t.clips.get(ci + 1)
                && !right_group.contains(&n.id)
            {
                hi = hi.min(cut + (n.start_us - c.end_us()));
            }
        }
        for &id in &right_group {
            let (ti, ci) = self.locate_clip(id)?;
            let t = &self.tracks[ti];
            let c = &t.clips[ci];
            lo = lo.max(
                c.end_us()
                    .saturating_sub(timeline_len(c.source_out_us, c.speed)),
            );
            if ci > 0 && !left_group.contains(&t.clips[ci - 1].id) {
                let prev_end = t.clips[ci - 1].end_us();
                lo = lo.max(cut - (c.start_us - prev_end));
            }
        }
        if lo > hi {
            return Err(TimelineError::invalid("this cut cannot move"));
        }
        let want = edge_us.clamp(lo, hi);
        // The nearest edge both sides meet exactly.
        let mut found = None;
        for d in 0..=ROLL_SNAP_US {
            for e in [want - d, want + d] {
                if e < lo || e > hi || found.is_some() {
                    continue;
                }
                if let (Some(lo_out), Some(ro_in)) =
                    (solve_out(&l, e, self.source_end(&l)), solve_in(&r, e))
                {
                    found = Some((e, lo_out, ro_in));
                }
            }
            if found.is_some() {
                break;
            }
        }
        let (e, l_out, r_in) = found
            .ok_or_else(|| TimelineError::invalid("the cut cannot land there at these speeds"))?;
        if e == cut {
            return Ok(());
        }
        let dl = l_out - l.source_out_us;
        let dr = r_in - r.source_in_us;
        let shift = e - cut;
        for t in &mut self.tracks {
            for c in &mut t.clips {
                if left_group.contains(&c.id) {
                    c.source_out_us += dl;
                    out.touch(c.id);
                } else if right_group.contains(&c.id) {
                    c.source_in_us += dr;
                    c.start_us += shift;
                    out.touch(c.id);
                }
            }
        }
        self.sort_clips();
        Ok(())
    }

    /// Split one clip (and its linked partners) at `at_us`.
    fn split_clip(&mut self, clip: ClipId, at_us: i64, out: &mut Applied) -> Result<()> {
        self.exec_split(at_us, &[clip], out)
    }
}

/// The source out point that makes `c` end exactly at `edge`, within its
/// source end.
fn solve_out(c: &Clip, edge: i64, source_end: i64) -> Option<i64> {
    let want = edge - c.start_us;
    let guess = c.source_in_us + ((want as f64) * c.speed).round() as i64;
    (guess - 4..=guess + 4).find(|&o| {
        o > c.source_in_us && o <= source_end && timeline_len(o - c.source_in_us, c.speed) == want
    })
}

/// The source in point that makes `c` start at `edge` and still end where
/// it ends.
fn solve_in(c: &Clip, edge: i64) -> Option<i64> {
    let want = c.end_us() - edge;
    let guess = c.source_out_us - ((want as f64) * c.speed).round() as i64;
    (guess - 4..=guess + 4).rev().find(|&i| {
        i >= 0 && i < c.source_out_us && timeline_len(c.source_out_us - i, c.speed) == want
    })
}

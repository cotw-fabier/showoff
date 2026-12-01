//! What each command does to the document.

use std::collections::{BTreeMap, HashMap, HashSet};

use showoff_annot::{
    ANIMATED_PROPS, Command as AnnotCommand, Ease, Key, ObjectId, Rect, normalize_keys,
};

use crate::command::{Applied, Edge, KeyList, KeysTarget, TimelineError, VideoCommand};
use crate::document::{VideoDocument, even};
use crate::model::{
    CameraKey, ClipId, MAX_GAIN_DB, MAX_OUTPUT_PX, MAX_SPEED, MIN_CLIP_US, MIN_GAIN_DB,
    MIN_OUTPUT_PX, MIN_SPEED, MediaKind, Output, Track, ZoomOptions,
};

type Result<T> = std::result::Result<T, TimelineError>;

/// What the document cannot compute itself. The core implements it with
/// `showoff-fx` (clicks and cursor from the input track).
pub trait Effects {
    /// Camera keys for auto zoom. Each returned key is fitted to the output
    /// aspect and the frame, and marked `auto`.
    fn auto_zoom(
        &self,
        doc: &VideoDocument,
        options: &ZoomOptions,
    ) -> std::result::Result<Vec<CameraKey>, String>;
}

/// No effects: `auto_zoom` is refused with `unavailable`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoEffects;

impl Effects for NoEffects {
    fn auto_zoom(
        &self,
        _doc: &VideoDocument,
        _options: &ZoomOptions,
    ) -> std::result::Result<Vec<CameraKey>, String> {
        Err("auto zoom needs the input track".into())
    }
}

/// A ripple event on one track: clips (other than `owner`) that started at
/// or after `old_end` move by `delta`.
struct Shift {
    owner: ClipId,
    old_end: i64,
    delta: i64,
}

fn ripple(track: &mut Track, old_starts: &HashMap<ClipId, i64>, shifts: &[Shift]) {
    if shifts.is_empty() {
        return;
    }
    for c in &mut track.clips {
        let start = old_starts.get(&c.id).copied().unwrap_or(c.start_us);
        let d: i64 = shifts
            .iter()
            .filter(|s| s.owner != c.id && start >= s.old_end)
            .map(|s| s.delta)
            .sum();
        c.start_us += d;
    }
}

fn round_i(v: f64) -> i64 {
    v.round() as i64
}

/// The largest rectangle of aspect `aspect` centred in `r`.
fn inscribe(r: Rect, aspect: f64) -> Rect {
    let (mut w, mut h) = (r.w, r.w / aspect);
    if h > r.h {
        h = r.h;
        w = h * aspect;
    }
    let c = r.center();
    Rect::new(c.x - w / 2.0, c.y - h / 2.0, w, h)
}

/// A view fitted to the output aspect and the frame: height from width
/// around the centre, shrunk to fit, moved inside.
pub(crate) fn fit_view(r: Rect, aspect: f64, frame: Rect) -> Option<Rect> {
    if !r.is_finite() || !aspect.is_finite() || aspect <= 0.0 {
        return None;
    }
    let r = r.normalized();
    if r.w <= 0.0 {
        return None;
    }
    let c = r.center();
    let (mut w, mut h) = (r.w, r.w / aspect);
    if w > frame.w {
        w = frame.w;
        h = w / aspect;
    }
    if h > frame.h {
        h = frame.h;
        w = h * aspect;
    }
    let x = (c.x - w / 2.0).clamp(frame.x, frame.right() - w);
    let y = (c.y - h / 2.0).clamp(frame.y, frame.bottom() - h);
    Some(Rect::new(x, y, w, h))
}

fn check_gain(g: f32) -> Result<()> {
    if g.is_finite() && (MIN_GAIN_DB..=MAX_GAIN_DB).contains(&g) {
        Ok(())
    } else {
        Err(TimelineError::invalid(format!(
            "gain {g} dB is outside {MIN_GAIN_DB}..{MAX_GAIN_DB}"
        )))
    }
}

fn check_keys(prop: &str, keys: &[Key]) -> Result<Vec<Key>> {
    if !ANIMATED_PROPS.contains(&prop) {
        return Err(TimelineError::invalid(format!(
            "unknown prop {prop:?}; expected one of {ANIMATED_PROPS:?}"
        )));
    }
    let mut out = Vec::with_capacity(keys.len());
    for k in keys {
        if !k.value.is_finite() {
            return Err(TimelineError::invalid("key values must be finite"));
        }
        let value = match prop {
            "scale" if k.value <= 0.0 => {
                return Err(TimelineError::invalid("scale keys must be above 0"));
            }
            "opacity" => k.value.clamp(0.0, 1.0),
            _ => k.value,
        };
        out.push(Key { value, ..*k });
    }
    Ok(normalize_keys(&out))
}

fn check_span(in_us: Option<i64>, out_us: Option<i64>) -> Result<()> {
    if let (Some(i), Some(o)) = (in_us, out_us)
        && i >= o
    {
        return Err(TimelineError::invalid("in_us must be before out_us"));
    }
    Ok(())
}

/// Output size for a crop of `w` x `h`: the same, scaled down to fit
/// [`MAX_OUTPUT_PX`], at least [`MIN_OUTPUT_PX`], even.
fn output_for(w: f64, h: f64) -> Output {
    let big = w.max(h);
    let k = if big > f64::from(MAX_OUTPUT_PX) {
        f64::from(MAX_OUTPUT_PX) / big
    } else {
        1.0
    };
    let side = |v: f64| even(v * k).clamp(MIN_OUTPUT_PX, MAX_OUTPUT_PX);
    Output {
        width_px: side(w),
        height_px: side(h),
    }
}

impl VideoDocument {
    /// Apply one command. On an error the document is unchanged. Refuses
    /// `auto_zoom` (`unavailable`); see [`apply_with`](Self::apply_with).
    pub fn apply(&mut self, cmd: &VideoCommand) -> Result<Applied> {
        self.apply_with(cmd, &NoEffects)
    }

    /// Apply one command, with `fx` supplying what the document cannot
    /// compute (auto zoom). On an error the document is unchanged.
    pub fn apply_with(&mut self, cmd: &VideoCommand, fx: &dyn Effects) -> Result<Applied> {
        let mut next = self.clone();
        let mut applied = Applied::default();
        next.exec(cmd, fx, &mut applied)?;
        next.check()
            .map_err(|e| TimelineError::invalid(format!("the result is inconsistent: {e}")))?;
        *self = next;
        Ok(applied)
    }

    pub(crate) fn alloc(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub(crate) fn locate_clip(&self, id: ClipId) -> Result<(usize, usize)> {
        self.tracks
            .iter()
            .enumerate()
            .find_map(|(ti, t)| t.index_of(id).map(|ci| (ti, ci)))
            .ok_or(TimelineError::UnknownClip { id })
    }

    /// The clips named, plus their partners when `linked`; checked,
    /// without repeats.
    fn expand(&self, ids: &[ClipId], linked: bool) -> Result<Vec<ClipId>> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for &id in ids {
            self.locate_clip(id)?;
            let group = if linked { self.linked(id) } else { vec![id] };
            for g in group {
                if seen.insert(g) {
                    out.push(g);
                }
            }
        }
        Ok(out)
    }

    /// Source time a clip may not go past: the file's end, unbounded for an
    /// image or a hold.
    pub(crate) fn source_end(&self, clip: &crate::model::Clip) -> i64 {
        match self.media(&clip.media) {
            _ if clip.hold => i64::MAX / 4,
            Some(m) if m.kind == MediaKind::Image || m.duration_us <= 0 => i64::MAX / 4,
            Some(m) => m.duration_us,
            None => i64::MAX / 4,
        }
    }

    fn old_starts(&self) -> HashMap<ClipId, i64> {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| (c.id, c.start_us)))
            .collect()
    }

    pub(crate) fn sort_clips(&mut self) {
        for t in &mut self.tracks {
            t.clips.sort_by_key(|c| c.start_us);
        }
    }

    fn exec(&mut self, cmd: &VideoCommand, fx: &dyn Effects, out: &mut Applied) -> Result<()> {
        if !self.ripples_program(cmd) {
            return self.exec_one(cmd, fx, out);
        }
        let before = self.clone();
        self.exec_one(cmd, fx, out)?;
        self.sync_lock(cmd, &before, out);
        Ok(())
    }

    fn exec_one(&mut self, cmd: &VideoCommand, fx: &dyn Effects, out: &mut Applied) -> Result<()> {
        match cmd {
            VideoCommand::Trim {
                clip,
                edge,
                to_us,
                ripple,
                linked,
            } => self.trim(*clip, *edge, *to_us, *ripple, *linked, out),
            VideoCommand::Split {
                at_us,
                clips,
                linked,
            } => self.split(*at_us, clips.as_deref(), *linked, out),
            VideoCommand::Delete {
                clips,
                ripple,
                linked,
            } => self.delete(clips, *ripple, *linked, out),
            VideoCommand::Move {
                clip,
                start_us,
                linked,
            } => self.move_clip(*clip, *start_us, *linked, out),
            VideoCommand::Speed {
                clips,
                speed,
                ripple,
                linked,
            } => self.speed(clips, *speed, *ripple, *linked, out),
            VideoCommand::Track {
                track,
                muted,
                gain_db,
            } => {
                if let Some(g) = gain_db {
                    check_gain(*g)?;
                }
                let t = self
                    .tracks
                    .iter_mut()
                    .find(|t| t.id == *track)
                    .ok_or(TimelineError::UnknownTrack { id: *track })?;
                if let Some(m) = muted {
                    t.muted = *m;
                }
                if let Some(g) = gain_db {
                    t.gain_db = *g;
                }
                Ok(())
            }
            VideoCommand::ClipGain { clips, gain_db } => {
                check_gain(*gain_db)?;
                for &id in clips {
                    let (ti, ci) = self.locate_clip(id)?;
                    self.tracks[ti].clips[ci].gain_db = *gain_db;
                    out.touch(id);
                }
                Ok(())
            }
            VideoCommand::Annot {
                command,
                media,
                in_us,
                out_us,
                keys,
            } => self.annot(
                command,
                media.as_deref(),
                *in_us,
                *out_us,
                keys.as_ref(),
                out,
            ),
            VideoCommand::AnnotTime { id, in_us, out_us } => {
                let o = self
                    .annotations
                    .objects
                    .iter_mut()
                    .find(|o| o.id == *id)
                    .ok_or(TimelineError::UnknownAnnotation { id: *id })?;
                let new_in = in_us.unwrap_or(o.in_us);
                let new_out = out_us.unwrap_or(o.out_us);
                check_span(new_in, new_out)?;
                // A laser's samples stay on the content (they are relative
                // to the in point).
                o.set_in_keeping_time(new_in);
                o.out_us = new_out;
                out.touch(id.0);
                Ok(())
            }
            VideoCommand::Keys { target, prop, keys } => {
                self.keys(*target, prop.as_deref(), keys, out)
            }
            VideoCommand::CameraBase { rect } => self.camera_base(*rect),
            VideoCommand::CameraKey {
                t_us,
                rect,
                ease,
                remove,
                move_to_us,
            } => self.camera_key(*t_us, *rect, *ease, *remove, *move_to_us),
            VideoCommand::AutoZoom { replace, options } => {
                let options = options.unwrap_or_default();
                if !(options.max_scale.is_finite() && options.max_scale >= 1.0) {
                    return Err(TimelineError::invalid("max_scale must be at least 1"));
                }
                let generated = fx
                    .auto_zoom(self, &options)
                    .map_err(|what| TimelineError::Unavailable { what })?;
                if *replace {
                    self.camera.keys.retain(|k| !k.auto);
                }
                let (aspect, frame) = (self.output.aspect(), self.frame_rect());
                let manual: HashSet<i64> = self
                    .camera
                    .keys
                    .iter()
                    .filter(|k| !k.auto)
                    .map(|k| k.t_us)
                    .collect();
                for k in generated {
                    if manual.contains(&k.t_us) {
                        continue;
                    }
                    let Some(rect) = fit_view(k.rect, aspect, frame) else {
                        continue;
                    };
                    let key = CameraKey {
                        rect,
                        auto: true,
                        ..k
                    };
                    match self.camera.keys.iter_mut().find(|e| e.t_us == k.t_us) {
                        Some(e) => *e = key,
                        None => self.camera.keys.push(key),
                    }
                }
                self.camera.keys.sort_by_key(|k| k.t_us);
                Ok(())
            }
            VideoCommand::ClearAutoZoom => {
                self.camera.keys.retain(|k| !k.auto);
                Ok(())
            }
            VideoCommand::Cursor {
                show,
                size,
                smoothing,
                hide_idle_ms,
                click_rings,
                click_sound,
                keystrokes,
            } => {
                let c = &mut self.cursor;
                if let Some(v) = size {
                    if !v.is_finite() {
                        return Err(TimelineError::invalid("cursor size must be finite"));
                    }
                    c.size = v.clamp(0.5, 3.0);
                }
                if let Some(v) = smoothing {
                    if !v.is_finite() {
                        return Err(TimelineError::invalid("smoothing must be finite"));
                    }
                    c.smoothing = v.clamp(0.0, 1.0);
                }
                if let Some(v) = show {
                    c.show = *v;
                }
                if let Some(v) = hide_idle_ms {
                    c.hide_idle_ms = *v;
                }
                if let Some(v) = click_rings {
                    c.click_rings = *v;
                }
                if let Some(v) = click_sound {
                    c.click_sound = *v;
                }
                if let Some(v) = keystrokes {
                    c.keystrokes = *v;
                }
                Ok(())
            }
            VideoCommand::SetOutput {
                width_px,
                height_px,
            } => self.set_output(*width_px, *height_px),
            VideoCommand::Marker {
                t_us,
                label,
                remove,
            } => {
                let at = self.markers.iter().position(|m| m.t_us == *t_us);
                match (at, *remove) {
                    (Some(i), true) => {
                        self.markers.remove(i);
                    }
                    (None, true) => {}
                    (Some(i), false) => self.markers[i].label = label.clone(),
                    (None, false) => {
                        self.markers.push(crate::model::Marker {
                            t_us: *t_us,
                            label: label.clone(),
                        });
                        self.markers.sort_by_key(|m| m.t_us);
                    }
                }
                Ok(())
            }
            VideoCommand::Reorder { clip, index } => self.reorder(*clip, *index, out),
            VideoCommand::AddMedia {
                media,
                at_index,
                image_us,
            } => self.add_media(media, *at_index, *image_us, out),
            VideoCommand::RemoveSlide { clip } => self.remove_slide(*clip, out),
            VideoCommand::SlideDuration { clip, duration_us } => {
                self.slide_duration(*clip, *duration_us, out)
            }
            VideoCommand::Notes { clip, notes } => {
                let (ti, ci) = self.locate_clip(*clip)?;
                self.tracks[ti].clips[ci].notes = notes.clone().filter(|n| !n.is_empty());
                out.touch(*clip);
                Ok(())
            }
            VideoCommand::Fill { clip, fill } => {
                let (ti, ci) = self.locate_clip(*clip)?;
                self.tracks[ti].clips[ci].fill = *fill;
                out.touch(*clip);
                Ok(())
            }
            VideoCommand::Background { color } => {
                self.background = *color;
                Ok(())
            }
            VideoCommand::PlaceVoice {
                media,
                at_us,
                overwrite,
                track,
            } => self.place_voice(media, *at_us, *overwrite, *track, out),
            VideoCommand::Narration { take } => {
                let before: HashSet<ObjectId> =
                    self.annotations.objects.iter().map(|o| o.id).collect();
                *self = self.build_narration(take)?;
                for c in self.tracks.iter().flat_map(|t| t.clips.iter()) {
                    out.touch(c.id);
                }
                for o in &self.annotations.objects {
                    if !before.contains(&o.id) {
                        out.touch(o.id.0);
                    }
                }
                Ok(())
            }
            VideoCommand::SwitchAngle { clip, to } => self.switch_angle(*clip, to, out),
            VideoCommand::Cut { at_us, to } => self.cut(*at_us, to, out),
            VideoCommand::Roll { clip, edge_us } => self.roll(*clip, *edge_us, out),
            VideoCommand::ShowTake { take } => {
                *self = self.build_show_take(take)?;
                for c in self.tracks.iter().flat_map(|t| t.clips.iter()) {
                    out.touch(c.id);
                }
                for o in &self.annotations.objects {
                    out.touch(o.id.0);
                }
                Ok(())
            }
            VideoCommand::LiveTake { objects } => {
                for o in objects {
                    let add = AnnotCommand::Add {
                        shape: o.shape.clone(),
                        index: None,
                    };
                    self.annot(
                        &add,
                        o.media.as_deref(),
                        o.in_us,
                        o.out_us,
                        Some(&o.keys),
                        out,
                    )?;
                    if let Some(new) = self.annotations.objects.last_mut() {
                        new.live = o.live.or(Some(showoff_annot::Live::default()));
                    }
                }
                Ok(())
            }
            VideoCommand::Batch { commands } => {
                for c in commands {
                    self.exec(c, fx, out)?;
                }
                Ok(())
            }
        }
    }

    fn trim(
        &mut self,
        clip: ClipId,
        edge: Edge,
        to_us: i64,
        ripple: bool,
        linked: bool,
        out: &mut Applied,
    ) -> Result<()> {
        let ids = self.expand(&[clip], linked)?;
        let (ti, ci) = self.locate_clip(clip)?;
        let c0 = &self.tracks[ti].clips[ci];
        let wanted = to_us
            - match edge {
                Edge::In => c0.start_us,
                Edge::Out => c0.end_us(),
            };
        // The delta every clip of the group can take.
        let (mut lo, mut hi) = (i64::MIN / 4, i64::MAX / 4);
        // Two microseconds of slack for rounding in the source.
        let min_len = MIN_CLIP_US + 2;
        for &id in &ids {
            let (ti, ci) = self.locate_clip(id)?;
            let t = &self.tracks[ti];
            let c = &t.clips[ci];
            let len = c.len_us();
            let speed = c.speed;
            match edge {
                Edge::In => {
                    // Source in may not go below 0.
                    lo = lo.max((-(c.source_in_us as f64) / speed).ceil() as i64);
                    hi = hi.min(len - min_len);
                    if !ripple {
                        let prev_end = if ci > 0 { t.clips[ci - 1].end_us() } else { 0 };
                        lo = lo.max(prev_end - c.start_us);
                    }
                }
                Edge::Out => {
                    let end = self.source_end(c);
                    hi = hi.min((((end - c.source_out_us) as f64) / speed).floor() as i64);
                    lo = lo.max(min_len - len);
                    if !ripple && let Some(n) = t.clips.get(ci + 1) {
                        hi = hi.min(n.start_us - c.end_us());
                    }
                }
            }
        }
        if lo > hi {
            return Ok(());
        }
        let d = wanted.clamp(lo, hi);
        if d == 0 {
            return Ok(());
        }
        // Rounding in the source can leave a clip a few microseconds over its
        // neighbour; each clip would need some extra source trimmed. The
        // whole group takes the largest, so linked clips stay aligned.
        let mut nudge = 0i64;
        if !ripple {
            for &id in &ids {
                let (ti, ci) = self.locate_clip(id)?;
                let t = &self.tracks[ti];
                let mut c = t.clips[ci].clone();
                let old_end = c.end_us();
                let mut k = 0;
                match edge {
                    Edge::In => {
                        let prev_end = if ci > 0 { t.clips[ci - 1].end_us() } else { 0 };
                        c.source_in_us = (c.source_in_us + round_i(d as f64 * c.speed)).max(0);
                        while old_end - c.len_us() < prev_end && c.len_us() > MIN_CLIP_US {
                            c.source_in_us += 1;
                            k += 1;
                        }
                    }
                    Edge::Out => {
                        let source_end = self.source_end(&c);
                        c.source_out_us =
                            (c.source_out_us + round_i(d as f64 * c.speed)).min(source_end);
                        if let Some(n) = t.clips.get(ci + 1).map(|n| n.start_us) {
                            while c.end_us() > n && c.len_us() > MIN_CLIP_US {
                                c.source_out_us -= 1;
                                k += 1;
                            }
                        }
                    }
                }
                nudge = nudge.max(k);
            }
        }
        let old_starts = self.old_starts();
        let mut shifts: HashMap<usize, Vec<Shift>> = HashMap::new();
        for &id in &ids {
            let (ti, ci) = self.locate_clip(id)?;
            let source_end = self.source_end(&self.tracks[ti].clips[ci]);
            let c = &mut self.tracks[ti].clips[ci];
            let (old_len, old_end) = (c.len_us(), c.end_us());
            match edge {
                Edge::In => {
                    c.source_in_us = (c.source_in_us + round_i(d as f64 * c.speed)).max(0);
                    if !ripple {
                        // The end stays where it was; the start follows
                        // the content. (With ripple the start stays and the
                        // clips after follow the length.)
                        c.source_in_us += nudge;
                        c.start_us = old_end - c.len_us();
                    }
                }
                Edge::Out => {
                    c.source_out_us =
                        (c.source_out_us + round_i(d as f64 * c.speed)).min(source_end);
                    if !ripple {
                        c.source_out_us -= nudge;
                    }
                }
            }
            if ripple {
                shifts.entry(ti).or_default().push(Shift {
                    owner: id,
                    old_end,
                    delta: c.len_us() - old_len,
                });
            }
            out.touch(id);
        }
        let mut moved = Vec::new();
        let rippled: HashSet<usize> = shifts.keys().copied().collect();
        for (ti, s) in shifts {
            moved.extend(ripple_touch(&mut self.tracks[ti], &old_starts, &s, out));
        }
        if linked {
            self.follow_links(&moved, &rippled, out)?;
        }
        self.sort_clips();
        Ok(())
    }

    /// Split `clips` (and their linked partners) at `at_us`.
    pub(crate) fn exec_split(
        &mut self,
        at_us: i64,
        clips: &[ClipId],
        out: &mut Applied,
    ) -> Result<()> {
        self.split(at_us, Some(clips), true, out)
    }

    fn split(
        &mut self,
        at_us: i64,
        clips: Option<&[ClipId]>,
        linked: bool,
        out: &mut Applied,
    ) -> Result<()> {
        let targets: Vec<ClipId> = match clips {
            Some(ids) => self.expand(ids, linked)?,
            None => self
                .tracks
                .iter()
                .flat_map(|t| t.clips.iter())
                .filter(|c| c.contains(at_us))
                .map(|c| c.id)
                .collect(),
        };
        let mut links: HashMap<u64, u64> = HashMap::new();
        for id in targets {
            let (ti, ci) = self.locate_clip(id)?;
            let c = self.tracks[ti].clips[ci].clone();
            if !(at_us > c.start_us && at_us < c.end_us()) {
                continue;
            }
            let s = c
                .source_at(at_us)
                .clamp(c.source_in_us + 1, c.source_out_us - 1);
            let mut left = c.clone();
            left.source_out_us = s;
            let mut right = c.clone();
            right.source_in_us = s;
            right.start_us = left.end_us();
            while right.end_us() > c.end_us() && right.source_out_us > right.source_in_us + 1 {
                right.source_out_us -= 1;
            }
            if left.len_us() < 1 || right.len_us() < 1 {
                continue;
            }
            right.id = self.alloc();
            if let Some(l) = c.link {
                let nl = match links.get(&l) {
                    Some(&nl) => nl,
                    None => {
                        let nl = self.alloc();
                        links.insert(l, nl);
                        nl
                    }
                };
                right.link = Some(nl);
            }
            out.touch(left.id);
            out.touch(right.id);
            let t = &mut self.tracks[ti];
            t.clips[ci] = left;
            t.clips.insert(ci + 1, right);
        }
        Ok(())
    }

    fn delete(
        &mut self,
        clips: &[ClipId],
        ripple: bool,
        linked: bool,
        out: &mut Applied,
    ) -> Result<()> {
        let ids = self.expand(clips, linked)?;
        let old_starts = self.old_starts();
        let gone: HashSet<ClipId> = ids.iter().copied().collect();
        let mut moved = Vec::new();
        let mut rippled: HashSet<usize> = HashSet::new();
        for (ti, t) in self.tracks.iter_mut().enumerate() {
            let shifts: Vec<Shift> = t
                .clips
                .iter()
                .filter(|c| gone.contains(&c.id))
                .map(|c| Shift {
                    owner: c.id,
                    old_end: c.end_us(),
                    delta: -c.len_us(),
                })
                .collect();
            if shifts.is_empty() {
                continue;
            }
            t.clips.retain(|c| !gone.contains(&c.id));
            if ripple {
                rippled.insert(ti);
                moved.extend(ripple_touch(t, &old_starts, &shifts, out));
            }
        }
        if linked {
            self.follow_links(&moved, &rippled, out)?;
        }
        for id in ids {
            out.touch(id);
        }
        Ok(())
    }

    fn move_clip(
        &mut self,
        clip: ClipId,
        start_us: i64,
        linked: bool,
        out: &mut Applied,
    ) -> Result<()> {
        let ids = self.expand(&[clip], linked)?;
        let (ti, ci) = self.locate_clip(clip)?;
        let d = start_us - self.tracks[ti].clips[ci].start_us;
        if d == 0 {
            return Ok(());
        }
        let moving: HashSet<ClipId> = ids.iter().copied().collect();
        for t in &mut self.tracks {
            for c in t.clips.iter_mut().filter(|c| moving.contains(&c.id)) {
                c.start_us += d;
            }
            t.clips.sort_by_key(|c| c.start_us);
            for (i, c) in t.clips.iter().enumerate() {
                let overlaps = i > 0 && t.clips[i - 1].end_us() > c.start_us;
                if c.start_us < 0 || overlaps {
                    let who = if moving.contains(&c.id) || i == 0 {
                        c.id
                    } else {
                        t.clips[i - 1].id
                    };
                    return Err(TimelineError::Overlap { clip: who });
                }
            }
        }
        for id in ids {
            out.touch(id);
        }
        Ok(())
    }

    fn speed(
        &mut self,
        clips: &[ClipId],
        speed: f64,
        ripple: bool,
        linked: bool,
        out: &mut Applied,
    ) -> Result<()> {
        if !(speed.is_finite() && (MIN_SPEED..=MAX_SPEED).contains(&speed)) {
            return Err(TimelineError::invalid(format!(
                "speed {speed} is outside {MIN_SPEED}..{MAX_SPEED}"
            )));
        }
        let ids = self.expand(clips, linked)?;
        let set: HashSet<ClipId> = ids.iter().copied().collect();
        let old_starts = self.old_starts();
        let mut moved = Vec::new();
        let mut rippled: HashSet<usize> = HashSet::new();
        for (ti, t) in self.tracks.iter_mut().enumerate() {
            let mut shifts = Vec::new();
            for c in t.clips.iter_mut().filter(|c| set.contains(&c.id)) {
                let (old_len, old_end) = (c.len_us(), c.end_us());
                c.speed = speed;
                if c.len_us() < 1 {
                    return Err(TimelineError::invalid(format!(
                        "clip {} would be empty at speed {speed}",
                        c.id
                    )));
                }
                shifts.push(Shift {
                    owner: c.id,
                    old_end,
                    delta: c.len_us() - old_len,
                });
            }
            if ripple {
                if !shifts.is_empty() {
                    rippled.insert(ti);
                }
                moved.extend(ripple_touch(t, &old_starts, &shifts, out));
            } else {
                for w in t.clips.windows(2) {
                    if w[0].end_us() > w[1].start_us {
                        return Err(TimelineError::Overlap { clip: w[0].id });
                    }
                }
            }
        }
        if linked && ripple {
            self.follow_links(&moved, &rippled, out)?;
        }
        for id in ids {
            out.touch(id);
        }
        Ok(())
    }

    /// After a linked ripple: partners of rippled clips on tracks the ripple
    /// did not reach (another media's sound, say) move by the same amount,
    /// so link groups stay together; unless that would collide, in which
    /// case they stay (M3's per-track ripple).
    fn follow_links(
        &mut self,
        moved: &[(ClipId, i64)],
        rippled: &HashSet<usize>,
        out: &mut Applied,
    ) -> Result<()> {
        // Clips on the rippled tracks are already where the ripple put them.
        let mut done: HashSet<ClipId> = rippled
            .iter()
            .flat_map(|&ti| self.tracks[ti].clips.iter().map(|c| c.id))
            .collect();
        let mut follow: Vec<(ClipId, i64)> = Vec::new();
        for &(id, d) in moved {
            for p in self.linked(id) {
                if done.insert(p) {
                    follow.push((p, d));
                }
            }
        }
        if follow.is_empty() {
            return Ok(());
        }
        let snapshot = self.tracks.clone();
        for &(id, d) in &follow {
            let (ti, ci) = self.locate_clip(id)?;
            self.tracks[ti].clips[ci].start_us += d;
        }
        self.sort_clips();
        let collides = self.tracks.iter().any(|t| {
            t.clips
                .iter()
                .enumerate()
                .any(|(i, c)| c.start_us < 0 || (i > 0 && t.clips[i - 1].end_us() > c.start_us))
        });
        if collides {
            // Groups an earlier unlinked edit pulled apart: ripple only the
            // edited tracks, as M3 did.
            self.tracks = snapshot;
        } else {
            for (id, _) in follow {
                out.touch(id);
            }
        }
        Ok(())
    }

    fn annot(
        &mut self,
        command: &AnnotCommand,
        media: Option<&str>,
        in_us: Option<i64>,
        out_us: Option<i64>,
        keys: Option<&BTreeMap<String, Vec<Key>>>,
        out: &mut Applied,
    ) -> Result<()> {
        if matches!(command, AnnotCommand::SetCrop { .. }) {
            return Err(TimelineError::invalid(
                "set_crop does not apply to video; use camera_base",
            ));
        }
        if let AnnotCommand::Add { .. } = command {
            match media {
                Some(m) if self.media(m).is_none() => {
                    return Err(TimelineError::invalid(format!("no media {m}")));
                }
                None if self.primary.is_none() => {
                    return Err(TimelineError::invalid(
                        "an annotation in a storyboard needs a media",
                    ));
                }
                _ => {}
            }
        }
        let before: Vec<ObjectId> = self.annotations.objects.iter().map(|o| o.id).collect();
        self.annotations.next_id = self.annotations.next_id.max(self.next_id);
        let touched = self.annotations.apply(command)?;
        self.next_id = self.next_id.max(self.annotations.next_id);
        if let AnnotCommand::Add { .. } = command
            && let Some(id) = touched
        {
            check_span(in_us, out_us)?;
            let mut checked = BTreeMap::new();
            for (prop, list) in keys.into_iter().flatten() {
                let list = check_keys(prop, list)?;
                if !list.is_empty() {
                    checked.insert(prop.clone(), list);
                }
            }
            let placed = media
                .filter(|m| Some(*m) != self.primary.as_deref())
                .map(String::from);
            if let Some(o) = self.annotations.objects.iter_mut().find(|o| o.id == id) {
                o.media = placed;
                o.in_us = in_us;
                o.out_us = out_us;
                o.keys = checked;
            }
        }
        if let AnnotCommand::Clear = command {
            for id in before {
                out.touch(id.0);
            }
        }
        if let Some(id) = touched {
            out.touch(id.0);
        }
        Ok(())
    }

    fn keys(
        &mut self,
        target: KeysTarget,
        prop: Option<&str>,
        keys: &KeyList,
        out: &mut Applied,
    ) -> Result<()> {
        match target {
            KeysTarget::Annot(id) => {
                let prop = prop
                    .ok_or_else(|| TimelineError::invalid("keys for an annotation need a prop"))?;
                let list = match keys {
                    KeyList::Values(v) => check_keys(prop, v)?,
                    KeyList::Camera(_) => {
                        return Err(TimelineError::invalid(
                            "annotation keys are {t_us, value, ease}",
                        ));
                    }
                };
                let o = self
                    .annotations
                    .objects
                    .iter_mut()
                    .find(|o| o.id == id)
                    .ok_or(TimelineError::UnknownAnnotation { id })?;
                if list.is_empty() {
                    o.keys.remove(prop);
                } else {
                    o.keys.insert(prop.to_string(), list);
                }
                out.touch(id.0);
                Ok(())
            }
            KeysTarget::Camera => {
                let list: Vec<CameraKey> = match keys {
                    KeyList::Values(v) if v.is_empty() => vec![],
                    KeyList::Values(_) => {
                        return Err(TimelineError::invalid(
                            "camera keys are {t_us, rect, ease, auto}",
                        ));
                    }
                    KeyList::Camera(v) => v.clone(),
                };
                let (aspect, frame) = (self.output.aspect(), self.frame_rect());
                let mut fitted: Vec<CameraKey> = Vec::with_capacity(list.len());
                for k in list {
                    let rect = fit_view(k.rect, aspect, frame).ok_or_else(|| {
                        TimelineError::invalid("a camera key has an empty rectangle")
                    })?;
                    fitted.push(CameraKey { rect, ..k });
                }
                fitted.sort_by_key(|k| k.t_us);
                let mut dedup: Vec<CameraKey> = Vec::with_capacity(fitted.len());
                for k in fitted {
                    match dedup.last_mut() {
                        Some(last) if last.t_us == k.t_us => *last = k,
                        _ => dedup.push(k),
                    }
                }
                self.camera.keys = dedup;
                Ok(())
            }
        }
    }

    /// Fit every camera key to the current output aspect.
    fn refit_keys(&mut self) {
        let (aspect, frame) = (self.output.aspect(), self.frame_rect());
        for k in &mut self.camera.keys {
            if let Some(r) = fit_view(k.rect, aspect, frame) {
                k.rect = r;
            }
        }
    }

    fn camera_base(&mut self, rect: Rect) -> Result<()> {
        if !rect.is_finite() {
            return Err(TimelineError::invalid("the crop must be finite"));
        }
        let r = rect.normalized();
        let whole = Rect::new(
            r.x.round(),
            r.y.round(),
            (r.right().round() - r.x.round()).max(0.0),
            (r.bottom().round() - r.y.round()).max(0.0),
        );
        let base = whole
            .intersect(self.frame_rect())
            .filter(|b| b.w >= 1.0 && b.h >= 1.0)
            .ok_or_else(|| TimelineError::invalid("the crop does not overlap the frame"))?;
        if !self.has_primary() {
            // The output stays; the crop takes its aspect.
            self.camera.base = fit_view(base, self.output.aspect(), self.frame_rect())
                .ok_or_else(|| TimelineError::invalid("the crop is empty"))?;
            self.refit_keys();
            return Ok(());
        }
        self.camera.base = base;
        self.output = output_for(base.w, base.h);
        self.refit_keys();
        Ok(())
    }

    /// A storyboard's output: any size; the frame is the output, so the
    /// crop and keys scale with it.
    fn set_storyboard_output(&mut self, width: Option<u32>, height: Option<u32>) -> Result<()> {
        let aspect = self.output.aspect();
        let side = |v: u32| -> Result<f64> {
            if v == 0 {
                return Err(TimelineError::invalid("output sides must be above 0"));
            }
            Ok(f64::from(v.clamp(MIN_OUTPUT_PX, MAX_OUTPUT_PX)))
        };
        let (w, h) = match (width, height) {
            (None, None) => return Ok(()),
            (Some(w), None) => {
                let w = side(w)?;
                (w, w / aspect)
            }
            (None, Some(h)) => {
                let h = side(h)?;
                (h * aspect, h)
            }
            (Some(w), Some(h)) => (side(w)?, side(h)?),
        };
        let old = self.frame_rect();
        let o = output_for(w, h);
        self.output = o;
        self.annotations.base.width_px = o.width_px;
        self.annotations.base.height_px = o.height_px;
        let new = self.frame_rect();
        let (kx, ky) = (new.w / old.w.max(1.0), new.h / old.h.max(1.0));
        let scale = |r: Rect| Rect::new(r.x * kx, r.y * ky, r.w * kx, r.h * ky);
        let base = scale(self.camera.base);
        self.camera.base = fit_view(base, o.aspect(), new).unwrap_or(new);
        for k in &mut self.camera.keys {
            k.rect = scale(k.rect);
        }
        self.refit_keys();
        Ok(())
    }

    fn set_output(&mut self, width: Option<u32>, height: Option<u32>) -> Result<()> {
        if !self.has_primary() {
            return self.set_storyboard_output(width, height);
        }
        let base = self.camera.base;
        let aspect = base.w / base.h;
        let side = |v: u32| -> Result<f64> {
            if v == 0 {
                return Err(TimelineError::invalid("output sides must be above 0"));
            }
            Ok(f64::from(v.clamp(MIN_OUTPUT_PX, MAX_OUTPUT_PX)))
        };
        let (w, h) = match (width, height) {
            (None, None) => return Ok(()),
            (Some(w), None) => {
                let w = side(w)?;
                (w, w / aspect)
            }
            (None, Some(h)) => {
                let h = side(h)?;
                (h * aspect, h)
            }
            (Some(w), Some(h)) => {
                let (w, h) = (side(w)?, side(h)?);
                let new_aspect = w / h;
                if (new_aspect / aspect - 1.0).abs() > 0.005 {
                    let r = inscribe(base, new_aspect);
                    let whole = Rect::new(
                        r.x.round(),
                        r.y.round(),
                        r.w.round().max(1.0),
                        r.h.round().max(1.0),
                    );
                    self.camera.base = whole.intersect(base).unwrap_or(base);
                }
                (w, h)
            }
        };
        let o = output_for(w, h);
        self.output = Output {
            width_px: o.width_px,
            height_px: o.height_px,
        };
        self.refit_keys();
        Ok(())
    }

    fn camera_key(
        &mut self,
        t_us: i64,
        rect: Option<Rect>,
        ease: Option<Ease>,
        remove: bool,
        move_to_us: Option<i64>,
    ) -> Result<()> {
        let at = self.camera.keys.iter().position(|k| k.t_us == t_us);
        if remove {
            let i = at.ok_or(TimelineError::NoKey { t_us })?;
            self.camera.keys.remove(i);
            return Ok(());
        }
        let (aspect, frame) = (self.output.aspect(), self.frame_rect());
        let mut key = match at {
            Some(i) => self.camera.keys.remove(i),
            None => {
                if move_to_us.is_some() {
                    return Err(TimelineError::NoKey { t_us });
                }
                CameraKey {
                    t_us,
                    rect: self.camera_at(t_us),
                    ease: Ease::default(),
                    auto: false,
                }
            }
        };
        if let Some(r) = rect {
            key.rect = r;
        }
        key.rect = fit_view(key.rect, aspect, frame)
            .ok_or_else(|| TimelineError::invalid("the camera key's rectangle is empty"))?;
        if let Some(e) = ease {
            key.ease = e;
        }
        if let Some(t) = move_to_us {
            key.t_us = t;
        }
        key.auto = false;
        self.camera.keys.retain(|k| k.t_us != key.t_us);
        self.camera.keys.push(key);
        self.camera.keys.sort_by_key(|k| k.t_us);
        Ok(())
    }
}

/// [`ripple`], touching every clip that moved. Returns each moved clip with
/// how far it moved.
fn ripple_touch(
    track: &mut Track,
    old_starts: &HashMap<ClipId, i64>,
    shifts: &[Shift],
    out: &mut Applied,
) -> Vec<(ClipId, i64)> {
    let before: Vec<(ClipId, i64)> = track.clips.iter().map(|c| (c.id, c.start_us)).collect();
    ripple(track, old_starts, shifts);
    let mut moved = Vec::new();
    for (c, (id, s)) in track.clips.iter().zip(before) {
        if c.start_us != s {
            out.touch(id);
            moved.push((id, c.start_us - s));
        }
    }
    moved
}

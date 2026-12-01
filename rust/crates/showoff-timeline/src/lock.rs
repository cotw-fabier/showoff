//! Sync lock (M5): in a show, the mic, system and voice tracks follow every
//! rippling edit of the program track over the same timeline range, so the
//! show's sound stays under the picture it was recorded with.

use std::collections::HashMap;

use crate::command::{Applied, Edge, VideoCommand};
use crate::document::VideoDocument;
use crate::model::{AudioRole, Clip, ClipId, TrackId, TrackKind};

/// What a rippling program edit did, in timeline time before the edit.
#[derive(Debug, Clone, Copy)]
enum LockOp {
    /// `[from, to)` was cut out; what followed moved left.
    Remove(i64, i64),
    /// `len` was opened at `at`; what followed moved right.
    Insert(i64, i64),
}

impl LockOp {
    fn at(self) -> i64 {
        match self {
            LockOp::Remove(a, _) | LockOp::Insert(a, _) => a,
        }
    }
}

type Spans = HashMap<ClipId, (i64, i64)>;

fn spans(doc: &VideoDocument) -> Option<(TrackId, Spans)> {
    let t = doc.program()?;
    Some((
        t.id,
        t.clips
            .iter()
            .map(|c| (c.id, (c.start_us, c.end_us())))
            .collect(),
    ))
}

impl VideoDocument {
    /// The tracks sync-locked to the program: in a show, audio tracks with
    /// role mic, system or voice.
    pub fn locked_tracks(&self) -> Vec<TrackId> {
        if !self.is_show() {
            return vec![];
        }
        self.tracks
            .iter()
            .filter(|t| {
                t.kind == TrackKind::Audio
                    && matches!(
                        t.role,
                        Some(AudioRole::Mic | AudioRole::System | AudioRole::Voice)
                    )
            })
            .map(|t| t.id)
            .collect()
    }

    /// Whether `cmd` is an edit that may ripple the program of a show.
    pub(crate) fn ripples_program(&self, cmd: &VideoCommand) -> bool {
        self.is_show()
            && match cmd {
                VideoCommand::Trim { ripple, .. }
                | VideoCommand::Delete { ripple, .. }
                | VideoCommand::Speed { ripple, .. } => *ripple,
                VideoCommand::SlideDuration { .. } | VideoCommand::RemoveSlide { .. } => true,
                VideoCommand::AddMedia { at_index, .. } => at_index.is_some(),
                _ => false,
            }
    }

    /// Apply to the locked tracks what `cmd` did to the program (comparing
    /// with `before`). A locked track the command edited itself is left as
    /// the command made it.
    pub(crate) fn sync_lock(
        &mut self,
        cmd: &VideoCommand,
        before: &VideoDocument,
        out: &mut Applied,
    ) {
        let (Some((bp, b)), Some((ap, a))) = (spans(before), spans(self)) else {
            return;
        };
        if bp != ap {
            return;
        }
        let len = |s: &(i64, i64)| s.1 - s.0;
        let mut ops: Vec<LockOp> = vec![];
        match cmd {
            VideoCommand::Delete { .. } | VideoCommand::RemoveSlide { .. } => {
                for (id, s) in &b {
                    if !a.contains_key(id) {
                        ops.push(LockOp::Remove(s.0, s.1));
                    }
                }
            }
            VideoCommand::Trim { edge, .. } => {
                for (id, s) in &b {
                    let Some(n) = a.get(id) else { continue };
                    let d = len(n) - len(s);
                    let at = if *edge == Edge::In { s.0 } else { s.1 };
                    match d {
                        0 => {}
                        d if d < 0 && *edge == Edge::In => ops.push(LockOp::Remove(at, at - d)),
                        d if d < 0 => ops.push(LockOp::Remove(at + d, at)),
                        d => ops.push(LockOp::Insert(at, d)),
                    }
                }
            }
            VideoCommand::Speed { .. } | VideoCommand::SlideDuration { .. } => {
                for (id, s) in &b {
                    let Some(n) = a.get(id) else { continue };
                    let d = len(n) - len(s);
                    if d < 0 {
                        ops.push(LockOp::Remove(s.1 + d, s.1));
                    } else if d > 0 {
                        ops.push(LockOp::Insert(s.1, d));
                    }
                }
            }
            VideoCommand::AddMedia { .. } => {
                let new: Vec<&(i64, i64)> = a
                    .iter()
                    .filter(|(id, _)| !b.contains_key(id))
                    .map(|(_, s)| s)
                    .collect();
                if let Some(at) = new.iter().map(|s| s.0).min() {
                    let total: i64 = new.iter().map(|s| len(s)).sum();
                    ops.push(LockOp::Insert(at, total));
                }
            }
            _ => {}
        }
        if ops.is_empty() {
            return;
        }
        // Later edits first, so earlier positions stay valid.
        ops.sort_by_key(|o| std::cmp::Reverse(o.at()));
        for track in self.locked_tracks() {
            let edited =
                before.track(track).map(|t| &t.clips) != self.track(track).map(|t| &t.clips);
            if edited {
                continue;
            }
            for &op in &ops {
                self.lock_op(track, op, out);
            }
        }
        self.sort_clips();
    }

    fn lock_op(&mut self, track: TrackId, op: LockOp, out: &mut Applied) {
        let Some(ti) = self.tracks.iter().position(|t| t.id == track) else {
            return;
        };
        let old = std::mem::take(&mut self.tracks[ti].clips);
        let mut new: Vec<Clip> = Vec::with_capacity(old.len() + 1);
        for c in old {
            let (s, e) = (c.start_us, c.end_us());
            match op {
                LockOp::Remove(a, b) => {
                    let gap = b - a;
                    if e <= a {
                        new.push(c);
                    } else if s >= b {
                        out.touch(c.id);
                        new.push(Clip {
                            start_us: s - gap,
                            ..c
                        });
                    } else {
                        let mut kept_id = false;
                        if s < a {
                            let cut = c.source_at(a).clamp(c.source_in_us + 1, c.source_out_us);
                            let left = Clip {
                                source_out_us: cut,
                                ..c.clone()
                            };
                            kept_id = true;
                            out.touch(left.id);
                            new.push(left);
                        }
                        if e > b {
                            let cut = c.source_at(b).clamp(c.source_in_us, c.source_out_us - 1);
                            let id = if kept_id { self.alloc() } else { c.id };
                            out.touch(id);
                            new.push(Clip {
                                id,
                                start_us: a,
                                source_in_us: cut,
                                ..c
                            });
                        }
                    }
                }
                LockOp::Insert(at, len) => {
                    if e <= at {
                        new.push(c);
                    } else if s >= at || c.source_out_us - c.source_in_us < 2 {
                        // (A clip too short to split moves whole.)
                        out.touch(c.id);
                        new.push(Clip {
                            start_us: s + len,
                            ..c
                        });
                    } else {
                        let cut = c
                            .source_at(at)
                            .clamp(c.source_in_us + 1, c.source_out_us - 1);
                        let left = Clip {
                            source_out_us: cut,
                            ..c.clone()
                        };
                        let id = self.alloc();
                        out.touch(left.id);
                        out.touch(id);
                        let right = Clip {
                            id,
                            start_us: left.end_us() + len,
                            source_in_us: cut,
                            ..c
                        };
                        new.push(left);
                        new.push(right);
                    }
                }
            }
        }
        // Pieces of clips at speeds other than 1 can round a microsecond
        // into their neighbour: shorten the earlier one (drop a sliver).
        new.sort_by_key(|c| c.start_us);
        for i in 1..new.len() {
            let next = new[i].start_us;
            let c = &mut new[i - 1];
            while c.end_us() > next && c.source_out_us > c.source_in_us + 1 {
                c.source_out_us -= 1;
            }
            if c.end_us() > next {
                // A sliver that cannot fit: dropped below.
                c.source_out_us = c.source_in_us;
            }
        }
        new.retain(|c| c.len_us() >= 1 && c.source_out_us > c.source_in_us);
        self.tracks[ti].clips = new;
    }
}

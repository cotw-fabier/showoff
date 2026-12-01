//! Voice takes: `place_voice` (overwrite, never ripple).

use crate::command::{Applied, TimelineError};
use crate::document::VideoDocument;
use crate::model::{AudioRole, Clip, MIN_CLIP_US, Media, MediaKind, Track, TrackId, TrackKind};

type Result<T> = std::result::Result<T, TimelineError>;

impl VideoDocument {
    /// The first voice track's index, made (after every other track) if
    /// there is none.
    pub(crate) fn voice_track_index(&mut self) -> usize {
        if let Some(i) = self
            .tracks
            .iter()
            .position(|t| t.kind == TrackKind::Audio && t.role == Some(AudioRole::Voice))
        {
            return i;
        }
        let id = self.alloc();
        self.tracks.push(Track {
            id,
            kind: TrackKind::Audio,
            role: Some(AudioRole::Voice),
            muted: false,
            gain_db: 0.0,
            clips: vec![],
        });
        self.tracks.len() - 1
    }

    /// Register a take's media: a new id is added; an id already used by
    /// the same media is reused; by another media, refused.
    pub(crate) fn register_take(&mut self, media: &Media) -> Result<()> {
        let has_audio = media.audio_streams().next().is_some();
        if !(media.kind == MediaKind::Audio || has_audio) {
            return Err(TimelineError::invalid(format!(
                "media {} has no sound",
                media.id
            )));
        }
        match self.media(&media.id) {
            Some(m) if m == media => Ok(()),
            Some(_) => Err(TimelineError::invalid(format!(
                "media id {} is already used by another file",
                media.id
            ))),
            None => {
                self.media.push(media.clone());
                Ok(())
            }
        }
    }

    pub(crate) fn place_voice(
        &mut self,
        media: &Media,
        at_us: i64,
        overwrite: bool,
        track: Option<TrackId>,
        out: &mut Applied,
    ) -> Result<()> {
        if at_us < 0 {
            return Err(TimelineError::invalid("a take cannot start before 0"));
        }
        if media.duration_us < MIN_CLIP_US {
            return Err(TimelineError::invalid(format!(
                "a take lasts at least {MIN_CLIP_US} us"
            )));
        }
        self.register_take(media)?;
        let ti = match track {
            Some(id) => {
                let i = self
                    .tracks
                    .iter()
                    .position(|t| t.id == id)
                    .ok_or(TimelineError::UnknownTrack { id })?;
                if self.tracks[i].kind != TrackKind::Audio {
                    return Err(TimelineError::invalid(format!(
                        "track {id} is not an audio track"
                    )));
                }
                i
            }
            None => self.voice_track_index(),
        };
        let stream = media.audio_streams().next().map(|s| s.index);
        let id = self.alloc();
        let clip = Clip::new(id, &media.id, stream, at_us, 0, media.duration_us);
        self.overwrite_range(ti, at_us, clip.end_us(), overwrite, out)?;
        self.tracks[ti].clips.push(clip);
        out.touch(id);
        self.sort_clips();
        Ok(())
    }

    /// Clear `[a, b)` on track `ti`: clips in it are shortened, split or
    /// removed (pieces under 1 ms are dropped). Nothing else moves. Without
    /// `overwrite`, any clip in the range refuses.
    pub(crate) fn overwrite_range(
        &mut self,
        ti: usize,
        a: i64,
        b: i64,
        overwrite: bool,
        out: &mut Applied,
    ) -> Result<()> {
        let hit: Vec<Clip> = self.tracks[ti]
            .clips
            .iter()
            .filter(|c| c.start_us < b && c.end_us() > a)
            .cloned()
            .collect();
        if hit.is_empty() {
            return Ok(());
        }
        if !overwrite {
            return Err(TimelineError::Overlap { clip: hit[0].id });
        }
        let mut pieces: Vec<Clip> = Vec::new();
        for c in &hit {
            let mut kept_left = false;
            if c.start_us < a {
                let mut left = c.clone();
                left.source_out_us = c.source_at(a).min(c.source_out_us);
                while left.end_us() > a && left.source_out_us > left.source_in_us + 1 {
                    left.source_out_us -= 1;
                }
                if left.len_us() >= MIN_CLIP_US && left.end_us() <= a {
                    pieces.push(left);
                    kept_left = true;
                }
            }
            if c.end_us() > b {
                let mut right = c.clone();
                right.source_in_us = c.source_at(b).max(c.source_in_us);
                right.start_us = b;
                while right.end_us() > c.end_us() && right.source_out_us > right.source_in_us + 1 {
                    right.source_out_us -= 1;
                }
                if right.len_us() >= MIN_CLIP_US {
                    if kept_left {
                        right.id = self.alloc();
                        right.link = None;
                    }
                    out.touch(right.id);
                    pieces.push(right);
                }
            }
            out.touch(c.id);
        }
        let gone: std::collections::HashSet<_> = hit.iter().map(|c| c.id).collect();
        let t = &mut self.tracks[ti];
        t.clips.retain(|c| !gone.contains(&c.id));
        t.clips.extend(pieces);
        t.clips.sort_by_key(|c| c.start_us);
        Ok(())
    }
}

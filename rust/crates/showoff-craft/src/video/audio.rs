//! The preview's sound: the engine's mixer, pulled by `showoff-audio`'s
//! output on its filler thread, from the newest project snapshot (edits
//! are heard while playing, at most the output's lead time late).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use filmcraft_engine::media_pool::PoolProvider;

use super::project::{Shared, Snapshot};

/// The sequence sample rate, and the rate the output pulls at.
pub(crate) const SAMPLE_RATE: u32 = 48_000;

/// Where the mixer reads, shared between the render loop (which moves it
/// on play and seek) and the output's filler thread (which advances it).
#[derive(Default)]
pub(crate) struct Feed {
    /// Next sample to mix, timeline samples at [`SAMPLE_RATE`].
    pub pos: AtomicI64,
    /// Silence instead of the mix (other rates than 1 in this wave).
    pub muted: AtomicBool,
}

impl Feed {
    /// Move the read position to timeline time `t_us`.
    pub(crate) fn seek_us(&self, t_us: i64) {
        self.pos.store(samples_at(t_us), Ordering::Release);
    }
}

/// Timeline samples at `t_us`.
pub(crate) fn samples_at(t_us: i64) -> i64 {
    (t_us as i128 * i128::from(SAMPLE_RATE) / 1_000_000) as i64
}

/// The source callback for `showoff_audio::Output`.
pub(crate) fn source(
    shared: Arc<Shared>,
    feed: Arc<Feed>,
) -> impl FnMut(&mut [f32], u16) + Send + 'static {
    let mut cached: Option<(Snapshot, PoolProvider)> = None;
    move |buf: &mut [f32], channels: u16| {
        let ch = usize::from(channels.max(1));
        let frames = buf.len() / ch;
        if feed.muted.load(Ordering::Acquire) || frames == 0 {
            buf.fill(0.0);
            return;
        }
        let start = feed.pos.fetch_add(frames as i64, Ordering::AcqRel);
        let rev = shared.revision();
        if cached.as_ref().is_none_or(|(s, _)| s.revision != rev) {
            let snap = shared.snapshot();
            let provider = shared.provider(&snap.project);
            cached = Some((snap, provider));
        }
        let Some((snap, provider)) = cached.as_ref() else {
            buf.fill(0.0);
            return;
        };
        let Some(seq) = snap.project.sequence(snap.seq) else {
            buf.fill(0.0);
            return;
        };
        if start < 0 {
            buf.fill(0.0);
            return;
        }
        let mix =
            filmcraft_render::mixer::mix_graph(&snap.project, seq, start, frames, provider, None);
        interleave(&mix.channels, buf, ch);
    }
}

/// Write planar `channels` into interleaved `out` of `ch` channels: one
/// channel goes to both sides, extra output channels are silent.
pub(crate) fn interleave(channels: &[Vec<f32>], out: &mut [f32], ch: usize) {
    out.fill(0.0);
    if channels.is_empty() {
        return;
    }
    for (i, frame) in out.chunks_mut(ch).enumerate() {
        for (c, x) in frame.iter_mut().enumerate().take(2) {
            let src = &channels[c.min(channels.len() - 1)];
            *x = src.get(i).copied().unwrap_or(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_plays_on_both_sides() {
        let mut out = vec![9.0; 6];
        interleave(&[vec![0.1, 0.2, 0.3]], &mut out, 2);
        assert_eq!(out, vec![0.1, 0.1, 0.2, 0.2, 0.3, 0.3]);
    }

    #[test]
    fn sample_positions() {
        assert_eq!(samples_at(1_000_000), 48_000);
        assert_eq!(samples_at(500), 24);
    }
}

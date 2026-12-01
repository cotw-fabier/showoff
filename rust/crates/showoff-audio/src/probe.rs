//! Test signals for timing checks: a windowed chirp and a cross-correlation
//! that finds it in a recording to a fraction of a sample. Used by the
//! alignment check (`examples/alignment.rs`, decision 8) and the tests.
//! Recordings are analysed here, never played.

/// A linear chirp from `f0` to `f1` Hz over `frames` at `rate`, peak
/// amplitude `amp`, under a Hann window (no clicks at the ends).
pub fn chirp(rate: f64, frames: usize, f0: f64, f1: f64, amp: f32) -> Vec<f32> {
    let dur = frames as f64 / rate;
    (0..frames)
        .map(|i| {
            let t = i as f64 / rate;
            let phase = std::f64::consts::TAU * (f0 * t + (f1 - f0) * t * t / (2.0 * dur));
            let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / frames as f64).cos();
            (phase.sin() * w) as f32 * amp
        })
        .collect()
}

/// Where `template` best matches `signal`, searching start positions
/// `from..to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    /// Start of the match in `signal`, frames, with a parabolic sub-sample
    /// refinement.
    pub index: f64,
    /// Normalised correlation at the peak, 0 to 1 (1 = identical shape).
    pub score: f32,
}

/// Searches `signal` for `template` (normalised cross-correlation).
/// `None` if the range is empty or the signal is silent there.
pub fn find(signal: &[f32], template: &[f32], from: usize, to: usize) -> Option<Found> {
    let m = template.len();
    let to = to.min(signal.len().saturating_sub(m) + 1);
    if m == 0 || from >= to {
        return None;
    }
    let te: f64 = template.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    let corr = |k: usize| -> f64 {
        let w = &signal[k..k + m];
        let dot: f64 = w
            .iter()
            .zip(template)
            .map(|(&a, &b)| f64::from(a) * f64::from(b))
            .sum();
        let se: f64 = w.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
        if se <= 0.0 || te <= 0.0 {
            0.0
        } else {
            dot / (se * te).sqrt()
        }
    };
    let scores: Vec<f64> = (from..to).map(corr).collect();
    let (best, &peak) = scores
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))?;
    if peak <= 0.0 {
        return None;
    }
    let mut index = (from + best) as f64;
    if best > 0 && best + 1 < scores.len() {
        let (a, b, c) = (scores[best - 1], peak, scores[best + 1]);
        let den = a - 2.0 * b + c;
        if den.abs() > 1e-12 {
            index += (0.5 * (a - c) / den).clamp(-0.5, 0.5);
        }
    }
    Some(Found {
        index,
        score: peak as f32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_chirp_in_noise() {
        let c = chirp(48_000.0, 2400, 500.0, 4000.0, 0.1);
        let mut sig = vec![0.0f32; 20_000];
        let mut x: u32 = 1;
        for v in sig.iter_mut() {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *v = ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.05;
        }
        for (i, v) in c.iter().enumerate() {
            sig[7_777 + i] += v;
        }
        let f = find(&sig, &c, 5_000, 12_000).expect("found");
        assert!((f.index - 7_777.0).abs() < 0.3, "{f:?}");
        assert!(f.score > 0.5, "{f:?}");
    }
}

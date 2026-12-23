//! The output stage after the mix: the normalization boost, then a peak limiter.
//!
//! The limiter has no lookahead, so it adds no latency. The gain drops at once to what the
//! loudest sample of a frame needs and comes back exponentially. It does not allocate.

use crate::loudness::{LONG_FORM_PEAK_CEILING_DBFS, PLAY_MAX_NORMALIZATION_GAIN};

/// Time constant of the gain recovery.
const RELEASE_SECONDS: f32 = 0.08;
/// Closer to unity than this counts as unity, so quiet audio passes through unchanged again.
const UNITY_SNAP: f32 = 1.0e-4;

#[derive(Debug, Clone, Copy)]
pub(crate) struct OutputStage {
    boost: f32,
    /// How far the limiter holds the gain under unity. Kept as this difference so that the
    /// recovery does not stall in f32 near a gain of 1.
    reduction: f32,
    limiter_enabled: bool,
}

impl Default for OutputStage {
    fn default() -> Self {
        Self { boost: 1.0, reduction: 0.0, limiter_enabled: true }
    }
}

impl OutputStage {
    pub(crate) fn set_boost(&mut self, boost: f32) {
        self.boost =
            if boost.is_finite() { boost.clamp(1.0, PLAY_MAX_NORMALIZATION_GAIN) } else { 1.0 };
    }

    pub(crate) fn disable_limiter(&mut self) {
        self.limiter_enabled = false;
    }

    /// Forget the gain reduction of audio that was thrown away. The boost stays.
    pub(crate) fn reset_limiter(&mut self) {
        self.reduction = 0.0;
    }

    pub(crate) fn process(&mut self, output: &mut [f32], sample_rate: u32) {
        if !self.limiter_enabled {
            return;
        }
        let ceiling = 10.0f32.powf(LONG_FORM_PEAK_CEILING_DBFS / 20.0);
        let keep = (-1.0 / (RELEASE_SECONDS * sample_rate.max(1) as f32)).exp();
        for frame in output.as_chunks_mut::<2>().0 {
            let left = frame[0] * self.boost;
            let right = frame[1] * self.boost;
            self.reduction *= keep;
            if self.reduction < UNITY_SNAP {
                self.reduction = 0.0;
            }
            let peak = left.abs().max(right.abs());
            if peak * (1.0 - self.reduction) > ceiling {
                self.reduction = 1.0 - ceiling / peak;
            }
            let gain = 1.0 - self.reduction;
            frame[0] = left * gain;
            frame[1] = right * gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ceiling() -> f32 {
        10.0f32.powf(-1.0 / 20.0)
    }

    #[test]
    fn a_full_scale_burst_never_exceeds_the_ceiling() {
        let mut stage = OutputStage::default();
        stage.set_boost(4.0);
        let mut pcm = (0..4_800)
            .flat_map(|n| {
                let v = if n % 97 < 3 { 5.0 } else { (n as f32 * 0.13).sin() };
                [v, -v * 0.5]
            })
            .collect::<Vec<_>>();
        stage.process(&mut pcm, 48_000);
        assert!(pcm.iter().all(|v| v.abs() <= ceiling() + 1.0e-6));
        // Both channels get the same gain
        for frame in pcm.as_chunks::<2>().0 {
            assert!((frame[1] + frame[0] * 0.5).abs() < 1.0e-6);
        }
    }

    #[test]
    fn the_gain_recovers_after_silence() {
        let mut stage = OutputStage::default();
        stage.process(&mut [4.0, 4.0], 48_000);
        assert!(stage.reduction > 0.7);
        stage.process(&mut vec![0.0; 48_000 * 2], 48_000);
        assert_eq!(stage.reduction, 0.0);
        let mut quiet = [0.25, -0.25];
        stage.process(&mut quiet, 48_000);
        assert_eq!(quiet, [0.25, -0.25]);
    }

    #[test]
    fn a_quiet_signal_is_untouched_and_boosted_only_by_the_boost() {
        let mut stage = OutputStage::default();
        let mut pcm = [0.1, -0.2, 0.3, -0.4];
        stage.process(&mut pcm, 48_000);
        assert_eq!(pcm, [0.1, -0.2, 0.3, -0.4]);
        stage.set_boost(2.0);
        stage.process(&mut pcm, 48_000);
        assert_eq!(pcm, [0.2, -0.4, 0.6, -0.8]);
    }
}

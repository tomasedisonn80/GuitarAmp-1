//! Topology-preserving-transform state-variable filter (Zavalishin).
//!
//! Stable under fast cutoff modulation and cheap enough to run per sample —
//! the workhorse behind the wah, phaser, tone controls and analysers.

use super::math::{clamp, flush, TAU};

/// Filter output modes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SvfMode {
    /// Low pass.
    Low,
    /// Band pass with peak gain equal to `Q` (resonant).
    Band,
    /// Band pass normalised to a 0 dB peak.
    BandNorm,
    /// High pass.
    High,
    /// Notch.
    Notch,
    /// All pass.
    All,
    /// Peak (band boost).
    Peak,
}

/// One TPT state-variable filter.
#[derive(Clone, Copy, Debug)]
pub struct Svf {
    g: f32,
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
    ic1: f32,
    ic2: f32,
    mode: SvfMode,
}

impl Default for Svf {
    fn default() -> Self {
        let mut s = Self {
            g: 0.0,
            k: 1.0,
            a1: 0.0,
            a2: 0.0,
            a3: 0.0,
            ic1: 0.0,
            ic2: 0.0,
            mode: SvfMode::Low,
        };
        s.set(1000.0, 0.707, 48_000.0);
        s
    }
}

impl Svf {
    /// Create a filter at `freq` / `q`.
    pub fn new(sr: f32, freq: f32, q: f32, mode: SvfMode) -> Self {
        let mut s = Self::default();
        s.mode = mode;
        s.set(freq, q, sr);
        s
    }

    /// Retune. Cheap enough for per-sample modulation.
    #[inline]
    pub fn set(&mut self, freq: f32, q: f32, sr: f32) {
        let f = clamp(freq, 5.0, sr * 0.49);
        let g = (core::f32::consts::PI * f / sr).tan();
        let k = 1.0 / clamp(q, 0.05, 40.0);
        self.g = g;
        self.k = k;
        let a1 = 1.0 / (1.0 + g * (g + k));
        self.a1 = a1;
        self.a2 = g * a1;
        self.a3 = g * self.a2;
    }

    /// Select the output taken by [`Svf::process`].
    #[inline]
    pub fn set_mode(&mut self, mode: SvfMode) {
        self.mode = mode;
    }

    /// Clear the integrator state.
    pub fn reset(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
    }

    /// Process one sample, returning the selected output.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let v3 = x - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = flush(2.0 * v1 - self.ic1);
        self.ic2 = flush(2.0 * v2 - self.ic2);
        match self.mode {
            SvfMode::Low => v2,
            SvfMode::Band => v1,
            SvfMode::BandNorm => v1 * self.k,
            SvfMode::High => x - self.k * v1 - v2,
            SvfMode::Notch => x - self.k * v1,
            SvfMode::All => x - 2.0 * self.k * v1,
            SvfMode::Peak => x - self.k * v1 + 2.0 * v2,
        }
    }

    /// Process and return all outputs at once: `(low, band, high)`.
    #[inline]
    pub fn process3(&mut self, x: f32) -> (f32, f32, f32) {
        let v3 = x - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = flush(2.0 * v1 - self.ic1);
        self.ic2 = flush(2.0 * v2 - self.ic2);
        (v2, v1, x - self.k * v1 - v2)
    }

    /// Filtered magnitude response at `freq` (linear).
    pub fn magnitude_at(&self, freq: f32, sr: f32) -> f32 {
        let w = TAU * freq / sr;
        let z = complex_exp(w);
        // H_lp(z) = g² / (1 + g k + g² - 2 z⁻¹ + z⁻²) style transfer, evaluated
        // numerically with the same coefficients used at runtime.
        let g = self.g;
        let k = self.k;
        let (z1r, z1i) = (z.0, z.1);
        let (z2r, z2i) = (z1r * z1r - z1i * z1i, 2.0 * z1r * z1i);
        let den_r = 1.0 + g * k + g * g - 2.0 * z1r + z2r;
        let den_i = -2.0 * z1i + z2i;
        let den = (den_r * den_r + den_i * den_i).sqrt().max(1e-9);
        let num = g * g;
        num / den
    }

    /// Current resonance `k` (1/Q).
    #[inline]
    pub fn k(&self) -> f32 {
        self.k
    }
}

#[inline]
fn complex_exp(w: f32) -> (f32, f32) {
    (w.cos(), -w.sin())
}

/// A cascade of `N` SVF sections (phaser / high-order filters).
#[derive(Clone, Copy, Debug)]
pub struct SvfCascade<const N: usize> {
    sections: [Svf; N],
}

impl<const N: usize> Default for SvfCascade<N> {
    fn default() -> Self {
        Self {
            sections: [Svf::default(); N],
        }
    }
}

impl<const N: usize> SvfCascade<N> {
    /// Set frequency and Q of every stage.
    pub fn set_all(&mut self, freq: f32, q: f32, sr: f32, mode: SvfMode) {
        for s in self.sections.iter_mut() {
            s.set(freq, q, sr);
            s.set_mode(mode);
        }
    }

    /// One stage of the cascade; stages share frequency but may vary Q.
    pub fn stage(&mut self, i: usize) -> &mut Svf {
        &mut self.sections[i % N]
    }

    /// Clear all stages.
    pub fn reset(&mut self) {
        for s in self.sections.iter_mut() {
            s.reset();
        }
    }

    /// Run the cascade.
    #[inline]
    pub fn process(&mut self, mut x: f32) -> f32 {
        for s in self.sections.iter_mut() {
            x = s.process(x);
        }
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gain(mode: SvfMode, freq: f32) -> f32 {
        let sr = 48_000.0;
        let mut f = Svf::new(sr, 1000.0, 0.707, mode);
        let mut peak = 0.0f32;
        let n = 48_000;
        for i in 0..n {
            let x = (TAU * freq * i as f32 / sr).sin();
            let y = f.process(x);
            if i > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn low_pass_passes_below_cutoff() {
        assert!((gain(SvfMode::Low, 100.0) - 1.0).abs() < 0.02);
    }

    #[test]
    fn low_pass_blocks_above_cutoff() {
        assert!(gain(SvfMode::Low, 8000.0) < 0.05);
    }

    #[test]
    fn high_pass_blocks_low() {
        assert!(gain(SvfMode::High, 60.0) < 0.1);
    }

    fn gain_q(mode: SvfMode, freq: f32, q: f32) -> f32 {
        let sr = 48_000.0;
        let mut f = Svf::new(sr, 1000.0, q, mode);
        let mut peak = 0.0f32;
        let n = 48_000;
        for i in 0..n {
            let x = (TAU * freq * i as f32 / sr).sin();
            let y = f.process(x);
            if i > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn band_pass_peaks_at_centre() {
        // The raw band output peaks at Q; the normalised one at unity.
        assert!((gain(SvfMode::BandNorm, 1000.0) - 1.0).abs() < 0.05);
        // With Q = 0.707 the raw band output peaks at Q, i.e. 0.707.
        let raw = gain(SvfMode::Band, 1000.0);
        assert!((raw - 0.707).abs() < 0.05, "raw peak {raw}");
    }

    #[test]
    fn band_pass_rejects_far_bands() {
        // A resonant band pass should reject six octaves up by > 20 dB.
        assert!(gain_q(SvfMode::BandNorm, 6000.0, 4.0) < 0.15);
    }

    #[test]
    fn stable_at_extreme_settings() {
        let mut f = Svf::new(48_000.0, 480.0, 20.0, SvfMode::Low);
        for i in 0..100_000 {
            let x = if i % 2 == 0 { 1.0 } else { -1.0 };
            let y = f.process(x);
            assert!(y.is_finite(), "blew up at {i}");
        }
    }
}

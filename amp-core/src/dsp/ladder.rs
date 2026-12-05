//! Four-pole transistor-ladder low pass (Moog topology).
//!
//! Used for the amp's "tight" input filter, the synth-ish filter effects and
//! the resonance colouration of the power stage. TPT one-poles with a
//! saturated global feedback path; self-oscillates above `res = 4`.

use super::math::{clamp, flush, tanh_fast, PI32};

/// A four-pole ladder filter.
#[derive(Clone, Copy, Debug)]
pub struct Ladder {
    sr: f32,
    g: f32,
    k: f32,
    drive: f32,
    s: [f32; 4],
    y4: f32,
}

impl Default for Ladder {
    fn default() -> Self {
        let mut l = Self {
            sr: 48_000.0,
            g: 0.0,
            k: 0.0,
            drive: 1.0,
            s: [0.0; 4],
            y4: 0.0,
        };
        l.prepare(48_000.0);
        l.set(1000.0, 0.0);
        l
    }
}

impl Ladder {
    /// Create a filter.
    pub fn new(sr: f32, cutoff: f32, resonance: f32) -> Self {
        let mut l = Self::default();
        l.prepare(sr);
        l.set(cutoff, resonance);
        l
    }

    /// Set the sample rate.
    pub fn prepare(&mut self, sr: f32) {
        self.sr = sr.max(1000.0);
        self.reset();
    }

    /// Set cutoff in Hz and resonance in `0..=4` (self-oscillates near 4).
    #[inline]
    pub fn set(&mut self, cutoff_hz: f32, resonance: f32) {
        let f = clamp(cutoff_hz, 8.0, self.sr * 0.45);
        self.g = (PI32 * f / self.sr).tan();
        self.k = clamp(resonance, 0.0, 4.2);
    }

    /// Input drive into the saturating feedback path.
    #[inline]
    pub fn set_drive(&mut self, drive: f32) {
        self.drive = clamp(drive, 0.1, 40.0);
    }

    /// Cutoff in Hz (for modulation).
    #[inline]
    pub fn cutoff(&self) -> f32 {
        (self.g.atan() * self.sr / PI32).abs()
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.s = [0.0; 4];
        self.y4 = 0.0;
    }

    /// Process one sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let gg = self.g / (1.0 + self.g);
        let inv_drive = 1.0 / self.drive;
        // Saturating feedback around the four cascaded one-poles.
        let fb = self.k * self.y4;
        let u = tanh_fast((x * self.drive - fb) * inv_drive) * self.drive;

        let mut v = u;
        for i in 0..4 {
            let t = (v - self.s[i]) * gg;
            let y = t + self.s[i];
            self.s[i] = flush(y + t);
            v = y;
        }
        self.y4 = flush(v);
        // Resonance eats low end; compensate so the level stays musical.
        v * (1.0 + 0.25 * self.k)
    }

    /// Process with a resonance-dependent gain compensation already applied.
    #[inline]
    pub fn process_comp(&mut self, x: f32, comp: f32) -> f32 {
        self.process(x) * comp
    }
}

/// One-pole TPT low pass — the building block of the ladder.
#[derive(Clone, Copy, Debug)]
pub struct OnePoleLp {
    g: f32,
    s: f32,
}

impl OnePoleLp {
    /// Create with a cutoff in Hz.
    pub fn new(sr: f32, cutoff: f32) -> Self {
        let mut p = Self { g: 0.0, s: 0.0 };
        p.set(sr, cutoff);
        p
    }

    /// Retune.
    #[inline]
    pub fn set(&mut self, sr: f32, cutoff: f32) {
        let f = clamp(cutoff, 2.0, sr * 0.45);
        self.g = (PI32 * f / sr).tan() / (1.0 + (PI32 * f / sr).tan());
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.s = 0.0;
    }

    /// Process one sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let v = (x - self.s) * self.g;
        let y = v + self.s;
        self.s = flush(y + v);
        y
    }
}

/// One-pole TPT high pass.
#[derive(Clone, Copy, Debug)]
pub struct OnePoleHp {
    inner: OnePoleLp,
}

impl OnePoleHp {
    /// Create with a cutoff in Hz.
    pub fn new(sr: f32, cutoff: f32) -> Self {
        Self {
            inner: OnePoleLp::new(sr, cutoff),
        }
    }

    /// Retune.
    pub fn set(&mut self, sr: f32, cutoff: f32) {
        self.inner.set(sr, cutoff);
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.inner.reset();
    }

    /// Process one sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        x - self.inner.process(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::math::TAU;

    #[test]
    fn ladder_is_stable_at_max_resonance() {
        let mut l = Ladder::new(48_000.0, 800.0, 4.0);
        for i in 0..200_000 {
            let x = (TAU * 200.0 * i as f32 / 48_000.0).sin();
            let y = l.process(x);
            assert!(y.is_finite() && y.abs() < 50.0, "sample {i}: {y}");
        }
    }

    #[test]
    fn ladder_low_passes() {
        let mut l = Ladder::new(48_000.0, 300.0, 0.0);
        let mut peak = 0.0f32;
        for i in 0..48_000 {
            let x = (TAU * 5000.0 * i as f32 / 48_000.0).sin();
            let y = l.process(x);
            if i > 24_000 {
                peak = peak.max(y.abs());
            }
        }
        assert!(peak < 0.05, "peak {peak}");
    }

    #[test]
    fn onepole_highpass_kills_dc() {
        let mut h = OnePoleHp::new(48_000.0, 30.0);
        let mut last = 0.0;
        for _ in 0..200_000 {
            last = h.process(1.0);
        }
        assert!(last.abs() < 1e-3, "{last}");
    }
}

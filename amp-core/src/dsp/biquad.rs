//! RBJ-cookbook biquads, transposed direct form II.
//!
//! Coefficients are designed in `f64` and run in `f32`. Every setter is
//! real-time safe; states are flushed to kill denormals.

use super::math::{flush, TAU};

/// Normalised biquad coefficients.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiquadCoefs {
    /// Feed-forward 0.
    pub b0: f32,
    /// Feed-forward 1.
    pub b1: f32,
    /// Feed-forward 2.
    pub b2: f32,
    /// Feedback 1 (already negated, transposed form).
    pub a1: f32,
    /// Feedback 2 (already negated, transposed form).
    pub a2: f32,
}

impl Default for BiquadCoefs {
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }
}

impl BiquadCoefs {
    /// Identity (pass-through).
    pub fn bypass() -> Self {
        Self::default()
    }

    fn from_f64(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        let inv = 1.0 / a0;
        Self {
            b0: (b0 * inv) as f32,
            b1: (b1 * inv) as f32,
            b2: (b2 * inv) as f32,
            a1: (a1 * inv) as f32,
            a2: (a2 * inv) as f32,
        }
    }

    /// `true` when the filter passes the signal untouched.
    pub fn is_bypass(&self) -> bool {
        self.b0 == 1.0 && self.b1 == 0.0 && self.b2 == 0.0 && self.a1 == 0.0 && self.a2 == 0.0
    }
}

/// A single biquad section.
#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    c: BiquadCoefs,
    z1: f32,
    z2: f32,
}

impl Biquad {
    /// Pass-through section.
    pub fn new() -> Self {
        Self::default()
    }

    /// Install new coefficients.
    #[inline]
    pub fn set(&mut self, c: BiquadCoefs) {
        self.c = c;
    }

    /// Current coefficients.
    #[inline]
    pub fn coefs(&self) -> BiquadCoefs {
        self.c
    }

    /// Clear the state.
    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    /// Process one sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.c.b0 * x + self.z1;
        self.z1 = flush(self.c.b1 * x - self.c.a1 * y + self.z2);
        self.z2 = flush(self.c.b2 * x - self.c.a2 * y);
        y
    }
}

/// Two independent biquad sections driven by one coefficient set.
#[derive(Clone, Copy, Debug, Default)]
pub struct StereoBiquad {
    l: Biquad,
    r: Biquad,
}

impl StereoBiquad {
    /// Create a pass-through stereo section.
    pub fn new() -> Self {
        Self::default()
    }

    /// Install coefficients on both channels.
    pub fn set(&mut self, c: BiquadCoefs) {
        self.l.set(c);
        self.r.set(c);
    }

    /// Clear both channels.
    pub fn reset(&mut self) {
        self.l.reset();
        self.r.reset();
    }

    /// Process a stereo frame.
    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        (self.l.process(l), self.r.process(r))
    }
}

// ---------------------------------------------------------------------------
// Designs (RBJ audio EQ cookbook)
// ---------------------------------------------------------------------------

fn omega(freq: f32, sr: f32) -> f64 {
    let f = freq.clamp(1.0, sr * 0.499_999) as f64;
    TAU as f64 * f / sr as f64
}

/// 2nd-order low pass.
pub fn lowpass(sr: f32, freq: f32, q: f32) -> BiquadCoefs {
    let w = omega(freq, sr);
    let (sn, cs) = w.sin_cos();
    let alpha = sn / (2.0 * q.max(0.01) as f64);
    let b1 = 1.0 - cs;
    BiquadCoefs::from_f64(b1 * 0.5, b1, b1 * 0.5, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
}

/// 2nd-order high pass.
pub fn highpass(sr: f32, freq: f32, q: f32) -> BiquadCoefs {
    let w = omega(freq, sr);
    let (sn, cs) = w.sin_cos();
    let alpha = sn / (2.0 * q.max(0.01) as f64);
    let b0 = (1.0 + cs) * 0.5;
    BiquadCoefs::from_f64(b0, -(1.0 + cs), b0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
}

/// Constant 0 dB peak band pass.
pub fn bandpass(sr: f32, freq: f32, q: f32) -> BiquadCoefs {
    let w = omega(freq, sr);
    let (sn, cs) = w.sin_cos();
    let alpha = sn / (2.0 * q.max(0.01) as f64);
    BiquadCoefs::from_f64(alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
}

/// Notch filter.
pub fn notch(sr: f32, freq: f32, q: f32) -> BiquadCoefs {
    let w = omega(freq, sr);
    let (sn, cs) = w.sin_cos();
    let alpha = sn / (2.0 * q.max(0.01) as f64);
    BiquadCoefs::from_f64(1.0, -2.0 * cs, 1.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
}

/// All-pass filter (flat magnitude, phase rotation).
pub fn allpass(sr: f32, freq: f32, q: f32) -> BiquadCoefs {
    let w = omega(freq, sr);
    let (sn, cs) = w.sin_cos();
    let alpha = sn / (2.0 * q.max(0.01) as f64);
    BiquadCoefs::from_f64(
        1.0 - alpha,
        -2.0 * cs,
        1.0 + alpha,
        1.0 + alpha,
        -2.0 * cs,
        1.0 - alpha,
    )
}

/// Peaking EQ with `gain_db` at `freq`.
pub fn peaking(sr: f32, freq: f32, q: f32, gain_db: f32) -> BiquadCoefs {
    let w = omega(freq, sr);
    let (sn, cs) = w.sin_cos();
    let a = 10f64.powf(gain_db as f64 / 40.0);
    let alpha = sn / (2.0 * q.max(0.01) as f64);
    BiquadCoefs::from_f64(
        1.0 + alpha * a,
        -2.0 * cs,
        1.0 - alpha * a,
        1.0 + alpha / a,
        -2.0 * cs,
        1.0 - alpha / a,
    )
}

/// Low shelf.
pub fn lowshelf(sr: f32, freq: f32, q: f32, gain_db: f32) -> BiquadCoefs {
    let w = omega(freq, sr);
    let (sn, cs) = w.sin_cos();
    let a = 10f64.powf(gain_db as f64 / 40.0);
    let alpha = sn / (2.0 * q.max(0.01) as f64);
    let s2a = 2.0 * a.sqrt() * alpha;
    let a_plus_1 = a + 1.0;
    let a_minus_1 = a - 1.0;
    BiquadCoefs::from_f64(
        a * (a_plus_1 - a_minus_1 * cs + s2a),
        2.0 * a * (a_minus_1 - a_plus_1 * cs),
        a * (a_plus_1 - a_minus_1 * cs - s2a),
        a_plus_1 + a_minus_1 * cs + s2a,
        -2.0 * (a_minus_1 + a_plus_1 * cs),
        a_plus_1 + a_minus_1 * cs - s2a,
    )
}

/// High shelf.
pub fn highshelf(sr: f32, freq: f32, q: f32, gain_db: f32) -> BiquadCoefs {
    let w = omega(freq, sr);
    let (sn, cs) = w.sin_cos();
    let a = 10f64.powf(gain_db as f64 / 40.0);
    let alpha = sn / (2.0 * q.max(0.01) as f64);
    let s2a = 2.0 * a.sqrt() * alpha;
    let a_plus_1 = a + 1.0;
    let a_minus_1 = a - 1.0;
    BiquadCoefs::from_f64(
        a * (a_plus_1 + a_minus_1 * cs + s2a),
        -2.0 * a * (a_minus_1 + a_plus_1 * cs),
        a * (a_plus_1 + a_minus_1 * cs - s2a),
        a_plus_1 - a_minus_1 * cs + s2a,
        2.0 * (a_minus_1 - a_plus_1 * cs),
        a_plus_1 - a_minus_1 * cs - s2a,
    )
}

/// Magnitude response (linear) of a coefficient set at `freq`.
pub fn magnitude(c: &BiquadCoefs, sr: f32, freq: f32) -> f32 {
    let w = omega(freq, sr);
    let (s1, c1) = w.sin_cos();
    let (s2, c2) = (2.0 * w).sin_cos();
    let num_re = c.b0 as f64 + c.b1 as f64 * c1 + c.b2 as f64 * c2;
    let num_im = -(c.b1 as f64 * s1 + c.b2 as f64 * s2);
    let den_re = 1.0 + c.a1 as f64 * c1 + c.a2 as f64 * c2;
    let den_im = -(c.a1 as f64 * s1 + c.a2 as f64 * s2);
    let num = (num_re * num_re + num_im * num_im).sqrt();
    let den = (den_re * den_re + den_im * den_im).sqrt().max(1e-12);
    (num / den) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms_after(c: BiquadCoefs, sr: f32, freq: f32) -> f32 {
        let mut b = Biquad::new();
        b.set(c);
        let mut peak = 0.0f32;
        let n = (sr / freq * 8.0) as usize;
        for i in 0..n {
            let x = (TAU * freq * i as f32 / sr).sin();
            let y = b.process(x);
            if i > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn lowpass_passes_dc() {
        assert!((magnitude(&lowpass(48_000.0, 1000.0, 0.707), 48_000.0, 10.0) - 1.0).abs() < 0.01);
    }

    #[test]
    fn lowpass_rejects_highs() {
        let m = magnitude(&lowpass(48_000.0, 1000.0, 0.707), 48_000.0, 10_000.0);
        assert!(m < 0.02, "gain {m}");
    }

    #[test]
    fn peaking_hits_target_gain() {
        let c = peaking(48_000.0, 1000.0, 1.0, 6.0);
        let m = magnitude(&c, 48_000.0, 1000.0);
        assert!((m - 1.9953).abs() < 0.02, "gain {m}");
    }

    #[test]
    fn shelf_gains_are_stable() {
        for g in [-12.0, -3.0, 0.0, 3.0, 12.0] {
            let c = lowshelf(48_000.0, 120.0, 0.707, g);
            let lf = magnitude(&c, 48_000.0, 30.0);
            let want = 10f32.powf(g / 20.0);
            assert!((lf - want).abs() < want * 0.1, "g={g} got {lf}");
        }
    }

    #[test]
    fn highpass_rejects_dc() {
        let p = rms_after(highpass(48_000.0, 300.0, 0.707), 48_000.0, 30.0);
        assert!(p < 0.05, "peak {p}");
    }
}

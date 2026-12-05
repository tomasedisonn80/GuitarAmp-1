//! Valve, diode and tape saturation.
//!
//! These are the colour generators of the engine. The design goals are:
//! asymmetric-ish transfer curves (even harmonics), memory effects where they
//! matter (cathode bias, transformer core), and anti-aliasing via first-order
//! ADAA on the harsher curves.

use super::math::{clamp, flush, tanh_fast};

/// `tanh` and its antiderivative `ln(cosh x)` for ADAA.
#[inline]
pub fn tanh_ad(x: f32) -> f32 {
    tanh_fast(x)
}

/// Antiderivative of [`tanh_ad`] — `ln(cosh x)`.
///
/// The log form loses precision for small `|x|` (catastrophic cancellation when
/// divided by a tiny step), so the series expansion is used there.
#[inline]
pub fn tanh_ad_f(x: f32) -> f32 {
    let a = x.abs();
    if a < 0.35 {
        // ln(cosh x) = x²/2 - x⁴/12 + x⁶/45 - ...
        let a2 = a * a;
        a2 * 0.5 - a2 * a2 * (1.0 / 12.0) + a2 * a2 * a2 * (1.0 / 45.0)
    } else {
        a + (1.0 + (-2.0 * a).exp()).ln() - core::f32::consts::LN_2
    }
}

/// First-order antiderivative anti-aliasing for `tanh`.
#[derive(Clone, Copy, Debug, Default)]
pub struct AdaaTanh {
    x1: f32,
    f1: f32,
    primed: bool,
}

impl AdaaTanh {
    /// Process one sample with ADAA.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let f = tanh_ad_f(x);
        if !self.primed {
            self.primed = true;
            self.x1 = x;
            self.f1 = f;
            return tanh_ad(x);
        }
        let dx = x - self.x1;
        let y = if dx.abs() < 1e-4 {
            tanh_ad(0.5 * (x + self.x1))
        } else {
            (f - self.f1) / dx
        };
        self.x1 = x;
        self.f1 = f;
        y
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.primed = false;
        self.x1 = 0.0;
        self.f1 = 0.0;
    }
}

/// A single triode gain stage with cathode-bias memory.
///
/// The bias shifts with the signal envelope, which is what gives valve amps
/// their characteristic "bloom" and compression on transients.
#[derive(Clone, Copy, Debug)]
pub struct TriodeStage {
    sr: f32,
    drive: f32,
    bias: f32,
    asym: f32,
    cath: f32,
    cath_coef: f32,
    hp: f32,
    hp_state: f32,
    aa: AdaaTanh,
    dc: crate::dsp::math::DcBlocker,
}

impl Default for TriodeStage {
    fn default() -> Self {
        Self {
            sr: 48_000.0,
            drive: 1.0,
            bias: 0.0,
            asym: 0.15,
            cath: 0.0,
            cath_coef: 0.999,
            hp: 10.0,
            hp_state: 0.0,
            aa: AdaaTanh::default(),
            dc: crate::dsp::math::DcBlocker::new(12.0, 48_000.0),
        }
    }
}

impl TriodeStage {
    /// Create a stage for `sr`.
    pub fn new(sr: f32, drive: f32, bias: f32) -> Self {
        let mut s = Self::default();
        s.prepare(sr);
        s.set(drive, bias, 0.15);
        s
    }

    /// Set the sample rate and reset.
    pub fn prepare(&mut self, sr: f32) {
        self.sr = sr.max(1000.0);
        // 12AX7 cathode bypass corner is around 10-30 Hz.
        self.hp = 20.0;
        self.cath_coef = super::math::ms_coef(12.0, self.sr);
        self.dc.prepare(12.0, self.sr);
        self.reset();
    }

    /// Drive (linear gain into the grid), bias offset and asymmetry.
    pub fn set(&mut self, drive: f32, bias: f32, asym: f32) {
        self.drive = clamp(drive, 0.1, 200.0);
        self.bias = clamp(bias, -1.0, 1.0);
        self.asym = clamp(asym, 0.0, 1.0);
    }

    /// Clear memory.
    pub fn reset(&mut self) {
        self.cath = 0.0;
        self.hp_state = 0.0;
        self.aa.reset();
        self.dc.reset();
    }

    /// Process one sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        // Cathode-bypass high pass: keeps DC and sub-sonic out of the curve.
        let r = 1.0 - (super::math::TAU * self.hp / self.sr);
        let hp = x - self.hp_state + r * self.hp_state;
        self.hp_state = flush(hp);

        // Envelope-driven bias shift (cathode capacitor charging).
        let env = hp.abs();
        self.cath = flush(self.cath + (env - self.cath) * (1.0 - self.cath_coef));

        let bias = self.bias + self.cath * 0.35 * self.asym;
        let u = hp * self.drive - bias;
        let pos = self.asym * 0.5;
        // Asymmetric curve: positive grid conducts softer than negative cutoff.
        let shaped = if u > 0.0 {
            self.aa.process(u)
        } else {
            -tanh_fast(-u / (1.0 + pos)) * (1.0 + pos)
        };
        // Subtract the quiescent operating point: silence in, silence out, with
        // no start-up DC step. The blocker then only removes drift.
        let quiet = -tanh_fast(bias / (1.0 + pos)) * (1.0 + pos);
        self.dc.process(shaped - quiet)
    }
}

/// Simple memoryless triode-ish curve (for pre-EQ / cold clippers).
#[inline]
pub fn triode_curve(x: f32, drive: f32, asym: f32) -> f32 {
    let u = x * drive;
    let pos = 1.0 + asym;
    let neg = 1.0 - asym * 0.5;
    if u >= 0.0 {
        tanh_fast(u * pos) / pos
    } else {
        tanh_fast(u * neg) / neg
    }
}

/// Symmetric diode clipper with a soft knee (overdrive pedals).
#[inline]
pub fn diode_clip(x: f32, knee: f32) -> f32 {
    let k = clamp(knee, 0.05, 2.0);
    if x.abs() <= k {
        x
    } else {
        let over = x.abs() - k;
        x.signum() * (k + tanh_fast(over / (1.0 - k).max(0.05)) * (1.0 - k))
    }
}

/// Asymmetric diode pair (germanium fuzz / octavia).
#[inline]
pub fn diode_asym(x: f32, knee: f32, mismatch: f32) -> f32 {
    let kp = clamp(knee * (1.0 + mismatch), 0.02, 1.5);
    let kn = clamp(knee * (1.0 - mismatch), 0.02, 1.5);
    if x >= 0.0 {
        kp + tanh_fast((x - kp) / (1.0 - kp).max(0.05)) * (1.0 - kp)
    } else {
        -(kn + tanh_fast((-x - kn) / (1.0 - kn).max(0.05)) * (1.0 - kn))
    }
}

/// Tape-style compression: asymmetric, soft, with a touch of HF loss.
#[inline]
pub fn tape_sat(x: f32, drive: f32) -> f32 {
    let u = x * drive;
    let biased = u + 0.08;
    let y = tanh_fast(biased) - tanh_fast(0.08);
    y * (1.0 / drive.max(0.2))
}

/// Output-transformer core saturation with a little hysteresis.
#[derive(Clone, Copy, Debug)]
pub struct TransformerSat {
    flux: f32,
    sr: f32,
}

impl Default for TransformerSat {
    fn default() -> Self {
        Self {
            flux: 0.0,
            sr: 48_000.0,
        }
    }
}

impl TransformerSat {
    /// Create for a sample rate.
    pub fn new(sr: f32) -> Self {
        let mut t = Self::default();
        t.sr = sr;
        t
    }

    /// Reset the core.
    pub fn reset(&mut self) {
        self.flux = 0.0;
    }

    /// Process one sample. `drive` is the core push in `0..10`.
    #[inline]
    pub fn process(&mut self, x: f32, drive: f32) -> f32 {
        let push = 1.0 + drive * 1.4;
        let target = (x * push).clamp(-2.0, 2.0);
        // The core remembers its magnetisation: a one-pole lag with a dead band.
        self.flux = flush(self.flux + (target - self.flux) * 0.35);
        let hyst = self.flux - self.flux.clamp(-0.08, 0.08) * 0.4;
        tanh_fast(hyst) / tanh_fast(1.0)
    }
}

/// Polarity-inverting, level-preserving hard clip used by the limiter.
#[inline]
pub fn limiter_curve(x: f32, ceiling: f32) -> f32 {
    let c = clamp(ceiling, 0.01, 1.0);
    if x.abs() <= c * 0.8 {
        x
    } else {
        let over = (x.abs() - c * 0.8) / c.max(1e-3);
        x.signum() * (c * 0.8 + tanh_fast(over) * c * 0.1999)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaa_matches_tanh_for_slow_signals() {
        let mut aa = AdaaTanh::default();
        let mut max_err = 0.0f32;
        for i in 0..10_000 {
            let x = (i as f32 * 0.0005).sin() * 0.4;
            let y = aa.process(x);
            max_err = max_err.max((y - tanh_fast(x)).abs());
        }
        assert!(max_err < 0.01, "err {max_err}");
    }

    #[test]
    fn triode_stage_is_stable_and_bounded() {
        let mut s = TriodeStage::new(48_000.0, 8.0, 0.2);
        for i in 0..200_000 {
            let x = (i as f32 * 0.03).sin() * 0.9;
            let y = s.process(x);
            assert!(y.is_finite() && y.abs() < 3.0, "{i}: {y}");
        }
    }

    #[test]
    fn diode_clip_bounded() {
        for i in -1000..1000 {
            let y = diode_clip(i as f32 / 100.0, 0.6);
            assert!(y.abs() <= 1.01, "{y}");
        }
    }

    #[test]
    fn limiter_never_exceeds_ceiling() {
        for i in -10_000..10_000 {
            let x = (i as f32 / 100.0).sin() * 4.0;
            let y = limiter_curve(x, 0.5);
            assert!(y.abs() <= 0.5001, "{y}");
        }
    }
}

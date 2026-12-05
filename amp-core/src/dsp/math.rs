//! Small, dependency-free DSP helpers shared by every module.

use core::f32::consts::PI;

/// π as `f32`.
pub const PI32: f32 = PI;
/// 2π as `f32`.
pub const TAU: f32 = PI * 2.0;

/// Convert decibels to a linear gain.
#[inline]
pub fn db_to_gain(db: f32) -> f32 {
    if db <= -120.0 {
        0.0
    } else {
        exp2(db * 0.166_096_42)
    }
}

/// Convert a linear gain to decibels.
#[inline]
pub fn gain_to_db(g: f32) -> f32 {
    20.0 * (g.abs().max(1e-9)).log10()
}

/// `2^x` via the hardware exponential (base-e) — accurate to ~1 ulp.
#[inline]
pub fn exp2(x: f32) -> f32 {
    (x * core::f32::consts::LN_2).exp()
}

/// MIDI note number to frequency in Hz (A4 = 69 = 440 Hz).
#[inline]
pub fn midi_to_hz(note: f32) -> f32 {
    440.0 * exp2((note - 69.0) / 12.0)
}

/// Clamp helper (avoids the `f32::clamp` panic on NaN).
#[inline]
pub fn clamp(x: f32, lo: f32, hi: f32) -> f32 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else if x.is_nan() {
        lo
    } else {
        x
    }
}

/// Linear interpolation.
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Remap `x` from one range to another, clamped.
#[inline]
pub fn map_range(x: f32, in_lo: f32, in_hi: f32, out_lo: f32, out_hi: f32) -> f32 {
    let t = if (in_hi - in_lo).abs() < 1e-12 {
        0.0
    } else {
        (x - in_lo) / (in_hi - in_lo)
    };
    lerp(out_lo, out_hi, clamp(t, 0.0, 1.0))
}

/// Unclamped linear remap.
#[inline]
pub fn map_range_raw(x: f32, in_lo: f32, in_hi: f32, out_lo: f32, out_hi: f32) -> f32 {
    let t = (x - in_lo) / (in_hi - in_lo);
    lerp(out_lo, out_hi, t)
}

/// Flush denormals and NaNs to zero. Used in every recursive state update.
#[inline]
pub fn flush(x: f32) -> f32 {
    if x.abs() < 1.0e-20 || !x.is_finite() {
        0.0
    } else {
        x
    }
}

/// Fast `tanh` approximation (Padé 3/2), clamped to ±1.
///
/// The rational form grows past 1 for large inputs, so the result is clamped:
/// saturation curves must never exceed unity.
#[inline]
pub fn tanh_fast(x: f32) -> f32 {
    if x >= 4.5 {
        return 1.0;
    }
    if x <= -4.5 {
        return -1.0;
    }
    let x2 = x * x;
    let y = x * (27.0 + x2) / (27.0 + 9.0 * x2);
    clamp(y, -1.0, 1.0)
}

/// Smooth, monotonic soft clip with unity slope at 0 (`tanh` substitute).
#[inline]
pub fn soft_clip(x: f32) -> f32 {
    tanh_fast(x)
}

/// Hard clip.
#[inline]
pub fn clip(x: f32) -> f32 {
    clamp(x, -1.0, 1.0)
}

/// Cubic soft clip (unity slope at 0, hard at ±1.5) — the classic `x - x³/3` curve.
#[inline]
pub fn cubic_clip(x: f32) -> f32 {
    let x = clamp(x, -1.5, 1.5);
    x - x * x * x * (1.0 / 6.75)
}

/// Asymmetric soft clip used for valve-like even harmonics.
#[inline]
pub fn asym_clip(x: f32, pos: f32, neg: f32) -> f32 {
    if x >= 0.0 {
        soft_clip(x * pos) / pos.max(1e-3)
    } else {
        soft_clip(x * neg) / neg.max(1e-3)
    }
}

/// Time constant (seconds) to a one-pole coefficient.
#[inline]
pub fn one_pole_coef(seconds: f32, sr: f32) -> f32 {
    if seconds <= 0.0 {
        0.0
    } else {
        (-1.0 / (seconds.max(1e-6) * sr)).exp()
    }
}

/// Milliseconds to a one-pole coefficient.
#[inline]
pub fn ms_coef(ms: f32, sr: f32) -> f32 {
    one_pole_coef(ms * 0.001, sr)
}

/// Normalised sinc, `sin(πx)/(πx)`.
#[inline]
pub fn sinc(x: f32) -> f32 {
    if x.abs() < 1e-8 {
        1.0
    } else {
        let p = PI * x;
        p.sin() / p
    }
}

/// Blackman window of `n` points at index `i`.
#[inline]
pub fn blackman(i: usize, n: usize) -> f32 {
    if n <= 1 {
        return 1.0;
    }
    let t = i as f32 / (n - 1) as f32;
    0.42 - 0.5 * (TAU * t).cos() + 0.08 * (2.0 * TAU * t).cos()
}

/// Equal-power pan for a position in `-1..=1`. Returns `(left, right)`.
#[inline]
pub fn pan_gains(pos: f32) -> (f32, f32) {
    let p = clamp(pos, -1.0, 1.0) * 0.5 + 0.5; // 0..1
    let a = p * core::f32::consts::FRAC_PI_2;
    (a.cos(), a.sin())
}

/// One-pole DC blocker / rumble filter.
#[derive(Clone, Copy, Debug, Default)]
pub struct DcBlocker {
    x1: f32,
    y1: f32,
    r: f32,
}

impl DcBlocker {
    /// Create a blocker tuned to `hz` at `sr`.
    pub fn new(hz: f32, sr: f32) -> Self {
        let mut b = Self::default();
        b.prepare(hz, sr);
        b
    }

    /// Retune the corner frequency.
    pub fn prepare(&mut self, hz: f32, sr: f32) {
        self.r = 1.0 - (TAU * clamp(hz, 1.0, sr * 0.4) / sr);
        self.r = clamp(self.r, 0.0, 0.999_99);
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }

    /// Process one sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let y = x - self.x1 + self.r * self.y1;
        self.x1 = x;
        self.y1 = flush(y);
        self.y1
    }
}

/// Tiny xorshift PRNG — deterministic, fast, allocation free.
#[derive(Clone, Copy, Debug)]
pub struct Rng {
    state: u32,
}

impl Rng {
    /// Seed the generator.
    pub fn new(seed: u32) -> Self {
        Self {
            state: if seed == 0 { 0x9E37_79B9 } else { seed },
        }
    }

    /// Next raw 32-bit value.
    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        x
    }

    /// Uniform in `0..1`.
    #[inline]
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    /// Uniform in `-1..1`.
    #[inline]
    pub fn next_bipolar(&mut self) -> f32 {
        self.next_f32() * 2.0 - 1.0
    }
}

impl Default for Rng {
    fn default() -> Self {
        Self::new(0x1234_5678)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_round_trip() {
        for db in [-60.0, -12.0, -0.5, 0.0, 6.0, 24.0] {
            let g = db_to_gain(db);
            assert!((gain_to_db(g) - db).abs() < 0.01, "{db} -> {g}");
        }
    }

    #[test]
    fn soft_clip_is_bounded_and_monotonic() {
        let mut prev = -2.0;
        for i in -2000..=2000 {
            let x = i as f32 / 500.0;
            let y = soft_clip(x);
            assert!(y.abs() <= 1.0);
            assert!(y >= prev - 1e-6);
            prev = y;
        }
    }

    #[test]
    fn dc_blocker_removes_offset() {
        let mut dc = DcBlocker::new(20.0, 48_000.0);
        let mut last = 0.0;
        for _ in 0..100_000 {
            last = dc.process(1.0);
        }
        assert!(last.abs() < 1e-4, "residual offset {last}");
    }

    #[test]
    fn pan_is_equal_power() {
        let (l, r) = pan_gains(0.0);
        assert!((l * l + r * r - 1.0).abs() < 1e-6);
    }
}

//! Fractional delay lines.
//!
//! Power-of-two ring buffers with linear, cubic (Catmull-Rom) and first-order
//! all-pass reads. `read(d)` returns the sample `d` samples in the past, where
//! `d = 0` is the sample most recently pushed.

use super::math::flush;

/// A mono delay line.
#[derive(Clone, Debug)]
pub struct DelayLine {
    buf: Vec<f32>,
    mask: usize,
    write: usize,
}

impl DelayLine {
    /// Allocate for at least `max_delay` samples of delay.
    pub fn new(max_delay: usize) -> Self {
        Self::with_capacity(max_delay + 4)
    }

    fn with_capacity(cap: usize) -> Self {
        let len = (cap + 4).next_power_of_two().max(8);
        Self {
            buf: vec![0.0; len],
            mask: len - 1,
            write: 0,
        }
    }

    /// Grow (never allocate on the audio thread) and clear.
    pub fn prepare(&mut self, max_delay: usize) {
        let need = (max_delay + 6).next_power_of_two().max(8);
        if self.buf.len() < need {
            self.buf = vec![0.0; need];
            self.mask = need - 1;
        } else {
            self.buf.iter_mut().for_each(|v| *v = 0.0);
        }
        self.write = 0;
    }

    /// Allocate from a sample rate and a maximum delay in milliseconds.
    pub fn from_ms(sr: f32, max_ms: f32) -> Self {
        Self::new((sr * max_ms * 0.001) as usize + 8)
    }

    /// Clear the line.
    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|v| *v = 0.0);
        self.write = 0;
    }

    /// Maximum delay available, in samples.
    pub fn max_delay(&self) -> usize {
        self.buf.len() - 4
    }

    /// Push one sample.
    #[inline]
    pub fn push(&mut self, x: f32) {
        self.buf[self.write] = x;
        self.write = (self.write + 1) & self.mask;
    }

    /// Integer read.
    #[inline]
    pub fn read_int(&self, delay: usize) -> f32 {
        let d = delay.min(self.max_delay());
        self.buf[(self.write.wrapping_sub(1 + d)) & self.mask]
    }

    /// Linear-interpolated read.
    #[inline]
    pub fn read(&self, delay: f32) -> f32 {
        let d = delay.max(0.0);
        let i = d as usize;
        let frac = d - i as f32;
        let a = self.read_int(i);
        let b = self.read_int(i + 1);
        a + (b - a) * frac
    }

    /// Catmull-Rom (4-point) read — smooth enough for modulated delays.
    #[inline]
    pub fn read_cubic(&self, delay: f32) -> f32 {
        let d = delay.max(1.0);
        let i = d as usize;
        let frac = d - i as f32;
        let y0 = self.read_int(i - 1);
        let y1 = self.read_int(i);
        let y2 = self.read_int(i + 1);
        let y3 = self.read_int(i + 2);
        let c0 = y1;
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        ((c3 * frac + c2) * frac + c1) * frac + c0
    }

    /// Write and read in one call (for delays that loop back).
    #[inline]
    pub fn tick(&mut self, x: f32, delay: f32) -> f32 {
        let y = self.read(delay);
        self.push(x);
        y
    }
}

/// First-order all-pass interpolator for sub-sample delays.
#[derive(Clone, Copy, Debug, Default)]
pub struct AllpassDelay {
    z: f32,
}

impl AllpassDelay {
    /// Process with coefficient `a` (from [`allpass_coef`]).
    #[inline]
    pub fn process(&mut self, x: f32, a: f32) -> f32 {
        let y = a * x + self.z;
        self.z = flush(x - a * y);
        y
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.z = 0.0;
    }
}

/// Coefficient for a fractional delay of `frac` samples in `0.1..0.9`.
#[inline]
pub fn allpass_coef(frac: f32) -> f32 {
    let f = frac.clamp(0.05, 0.95);
    (1.0 - f) / (1.0 + f)
}

/// A modulated stereo delay pair with a shared time base.
#[derive(Clone, Debug)]
pub struct StereoDelay {
    /// Left channel line.
    pub l: DelayLine,
    /// Right channel line.
    pub r: DelayLine,
}

impl StereoDelay {
    /// Allocate both channels.
    pub fn new(max_delay: usize) -> Self {
        Self {
            l: DelayLine::new(max_delay),
            r: DelayLine::new(max_delay),
        }
    }

    /// Clear both channels.
    pub fn reset(&mut self) {
        self.l.reset();
        self.r.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_delay_works() {
        let mut d = DelayLine::new(64);
        for i in 0..10 {
            d.push(i as f32);
        }
        assert_eq!(d.read_int(0), 9.0);
        assert_eq!(d.read_int(4), 5.0);
    }

    #[test]
    fn fractional_read_interpolates() {
        let mut d = DelayLine::new(64);
        for i in 0..10 {
            d.push(i as f32);
        }
        let v = d.read(0.5);
        assert!((v - 8.5).abs() < 1e-5, "got {v}");
    }

    #[test]
    fn cubic_read_is_smooth_for_sines() {
        let sr = 48_000.0f32;
        let mut d = DelayLine::new(256);
        let mut out = [0.0f32; 64];
        for i in 0..(1024 + 64) {
            let x = (core::f32::consts::TAU * 440.0 * i as f32 / sr).sin();
            d.push(x);
            if i >= 1024 {
                out[i - 1024] = d.read_cubic(1000.5);
            }
        }
        let rms = (out.iter().map(|v| v * v).sum::<f32>() / out.len() as f32).sqrt();
        assert!(
            (rms - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.05,
            "rms {rms}"
        );
    }

    #[test]
    fn wrapping_does_not_alias() {
        let mut d = DelayLine::new(8);
        for _ in 0..10_000 {
            d.push(1.0);
        }
        assert_eq!(d.read(4.0), 1.0);
    }
}

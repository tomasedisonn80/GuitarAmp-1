//! Parameter smoothing.
//!
//! Every knob that reaches the audio thread is smoothed, otherwise a host's
//! block-rate automation would click. Two flavours: exponential (natural for
//! pots) and linear (used where the *rate* matters, e.g. delay time sweeps).

use super::math::{flush, ms_coef};

/// Exponential one-pole smoother.
#[derive(Clone, Copy, Debug)]
pub struct Smoother {
    cur: f32,
    target: f32,
    coef: f32,
}

impl Smoother {
    /// Start at `value` with a 10 ms default time constant.
    pub fn new(value: f32) -> Self {
        Self {
            cur: value,
            target: value,
            coef: 0.0,
        }
    }

    /// Configure the time constant in milliseconds at the given sample rate.
    pub fn set_time(&mut self, ms: f32, sr: f32) {
        self.coef = ms_coef(ms, sr);
    }

    /// Jump immediately (used on reset / prepare).
    pub fn set_immediate(&mut self, value: f32) {
        self.cur = value;
        self.target = value;
    }

    /// New destination.
    #[inline]
    pub fn set_target(&mut self, value: f32) {
        self.target = value;
    }

    /// Current value (the one last produced by [`Smoother::next`]).
    #[inline]
    pub fn value(&self) -> f32 {
        self.cur
    }

    /// Destination.
    #[inline]
    pub fn target(&self) -> f32 {
        self.target
    }

    /// Advance one sample.
    #[inline]
    pub fn next(&mut self) -> f32 {
        self.cur = flush(self.target + (self.cur - self.target) * self.coef);
        self.cur
    }

    /// `true` once the smoother has settled (within a millionth of its range).
    #[inline]
    pub fn settled(&self) -> bool {
        (self.cur - self.target).abs() <= 1.0e-5 * self.target.abs().max(1.0)
    }
}

/// Linear ramp with a per-sample increment.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ramp {
    cur: f32,
    target: f32,
    step: f32,
}

impl Ramp {
    /// Start at `value`.
    pub fn new(value: f32) -> Self {
        Self {
            cur: value,
            target: value,
            step: 0.0,
        }
    }

    /// Glide to `target` over `samples` samples.
    pub fn glide_to(&mut self, target: f32, samples: u32) {
        self.target = target;
        let n = samples.max(1) as f32;
        self.step = (target - self.cur) / n;
    }

    /// Jump immediately.
    pub fn set_immediate(&mut self, value: f32) {
        self.cur = value;
        self.target = value;
        self.step = 0.0;
    }

    /// Current value.
    #[inline]
    pub fn value(&self) -> f32 {
        self.cur
    }

    /// Advance one sample.
    #[inline]
    pub fn next(&mut self) -> f32 {
        if self.step != 0.0 {
            self.cur += self.step;
            if (self.step > 0.0 && self.cur >= self.target)
                || (self.step < 0.0 && self.cur <= self.target)
            {
                self.cur = self.target;
                self.step = 0.0;
            }
        }
        self.cur
    }
}

/// A block-rate smoothed gain in decibels, with a `f32` fast path.
#[derive(Clone, Copy, Debug)]
pub struct DbSmoother {
    inner: Smoother,
}

impl DbSmoother {
    /// Start at `db`.
    pub fn new(db: f32) -> Self {
        Self {
            inner: Smoother::new(db),
        }
    }

    /// Configure the time constant.
    pub fn set_time(&mut self, ms: f32, sr: f32) {
        self.inner.set_time(ms, sr);
    }

    /// Set target in dB.
    pub fn set_db(&mut self, db: f32) {
        self.inner.set_target(db);
    }

    /// Jump to a value.
    pub fn set_immediate(&mut self, db: f32) {
        self.inner.set_immediate(db);
    }

    /// Advance and return a linear gain.
    #[inline]
    pub fn next_gain(&mut self) -> f32 {
        super::math::db_to_gain(self.inner.next())
    }
}

/// Bang-bang detector with hold, used by the noise gate.
#[derive(Clone, Copy, Debug)]
pub struct Hysteresis {
    open: bool,
    hold: u32,
    hold_max: u32,
}

impl Hysteresis {
    /// `hold_samples` keeps the gate open after the signal falls.
    pub fn new(hold_samples: u32) -> Self {
        Self {
            open: false,
            hold: 0,
            hold_max: hold_samples,
        }
    }

    /// Update hold time.
    pub fn set_hold(&mut self, samples: u32) {
        self.hold_max = samples;
    }

    /// Feed the detector level; returns whether the gate is open.
    #[inline]
    pub fn update(&mut self, level: f32, open_thr: f32, close_thr: f32) -> bool {
        if level > open_thr {
            self.open = true;
            self.hold = self.hold_max;
        } else if level < close_thr {
            if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.open = false;
            }
        }
        self.open
    }

    /// Force closed.
    pub fn reset(&mut self) {
        self.open = false;
        self.hold = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoother_converges() {
        let mut s = Smoother::new(0.0);
        s.set_time(2.0, 48_000.0);
        s.set_target(1.0);
        for _ in 0..20_000 {
            s.next();
        }
        assert!((s.value() - 1.0).abs() < 1e-3);
        assert!(s.settled());
    }

    #[test]
    fn ramp_reaches_target() {
        let mut r = Ramp::new(0.0);
        r.glide_to(10.0, 100);
        for _ in 0..100 {
            r.next();
        }
        assert_eq!(r.value(), 10.0);
    }

    #[test]
    fn hysteresis_holds() {
        let mut h = Hysteresis::new(100);
        assert!(h.update(1.0, 0.5, 0.2));
        assert!(h.update(0.0, 0.5, 0.2));
        for _ in 0..101 {
            h.update(0.0, 0.5, 0.2);
        }
        assert!(!h.update(0.0, 0.5, 0.2));
    }
}

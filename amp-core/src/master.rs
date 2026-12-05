//! Output stage — level, limiter, stereo width and mono bass.
//!
//! The limiter is a smooth peak limiter with program-dependent release. It is
//! deliberately gentle: a guitar amp should not sound squashed, it should just
//! never clip the host.

use crate::dsp::biquad::{self, Biquad};
use crate::dsp::math::{clamp, db_to_gain, flush, one_pole_coef};
use crate::params::{self, Params};

/// The master bus.
#[derive(Clone, Debug)]
pub struct Master {
    sr: f32,
    gain: f32,
    limiter_on: bool,
    ceiling: f32,
    width: f32,
    mix: f32,
    mono_bass: f32,
    side_lp: Biquad,
    env: f32,
    gr: f32,
    att: f32,
    rel: f32,
    dc_x1: [f32; 2],
    dc_y1: [f32; 2],
    dc_coef: f32,
}

impl Master {
    /// Create the master bus.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            gain: 1.0,
            limiter_on: true,
            ceiling: 0.89,
            width: 1.0,
            mix: 1.0,
            mono_bass: 120.0,
            side_lp: Biquad::new(),
            env: 0.0,
            gr: 1.0,
            att: 0.0,
            rel: 0.0,
            dc_x1: [0.0; 2],
            dc_y1: [0.0; 2],
            dc_coef: 0.9995,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.att = one_pole_coef(0.0015, self.sr);
        self.rel = one_pole_coef(0.15, self.sr);
        self.dc_coef = 1.0 - (core::f32::consts::TAU * 8.0 / self.sr);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.side_lp.reset();
        self.env = 0.0;
        self.gr = 1.0;
        self.dc_x1 = [0.0; 2];
        self.dc_y1 = [0.0; 2];
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        0
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.gain = db_to_gain(p.get(params::OUT_GAIN));
        self.limiter_on = p.on(params::OUT_LIMITER);
        self.ceiling = db_to_gain(p.get(params::OUT_LIMIT_THR)).clamp(0.05, 0.999);
        self.width = p.get(params::OUT_WIDTH) / 100.0;
        self.mix = p.get(params::OUT_DRY_WET) / 100.0;
        self.mono_bass = p.get(params::ENG_MONO_BASS);
        self.side_lp
            .set(biquad::lowpass(self.sr, self.mono_bass, 0.707));
    }

    /// Process the final stereo block in place.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        // Keep headroom so the limiter only catches peaks.
        let gain = if self.limiter_on {
            self.gain * 0.78
        } else {
            self.gain
        };
        let ceiling = self.ceiling;
        let width = self.width;
        let mono = self.mono_bass;

        for i in 0..n {
            let dry_l = l[i];
            let dry_r = r[i];
            let gl = dry_l * gain;
            let gr_in = dry_r * gain;

            // ---- mid/side ----
            let mid = (gl + gr_in) * 0.5;
            let mut side = (gl - gr_in) * 0.5 * width;
            if mono > 20.0 && mono < self.sr * 0.45 {
                // Remove the low band of the side signal: the bass becomes mono.
                let low = self.side_lp.process(side);
                side -= low;
            }
            let mut a = mid + side;
            let mut b = mid - side;

            // ---- limiter ----
            if self.limiter_on {
                let peak = a.abs().max(b.abs());
                let coef = if peak > self.env { self.att } else { self.rel };
                self.env = flush(peak + (self.env - peak) * coef);
                let want = if self.env > ceiling {
                    ceiling / self.env.max(1e-6)
                } else {
                    1.0
                };
                let gcoef = if want < self.gr { self.att } else { self.rel };
                self.gr = flush(want + (self.gr - want) * gcoef);
                a *= self.gr;
                b *= self.gr;
                a = soft_ceiling(a);
                b = soft_ceiling(b);
            }

            // ---- DC blocker (one-pole high pass at ~8 Hz) ----
            let mut out_l = a - self.dc_x1[0] + self.dc_coef * self.dc_y1[0];
            self.dc_x1[0] = a;
            self.dc_y1[0] = flush(out_l);
            out_l = self.dc_y1[0];
            let mut out_r = b - self.dc_x1[1] + self.dc_coef * self.dc_y1[1];
            self.dc_x1[1] = b;
            self.dc_y1[1] = flush(out_r);
            out_r = self.dc_y1[1];

            let m = self.mix;
            l[i] = dry_l + (clamp(out_l, -1.2, 1.2) - dry_l) * m;
            r[i] = dry_r + (clamp(out_r, -1.2, 1.2) - dry_r) * m;
        }
    }

    /// Current limiter gain reduction in dB (<= 0).
    pub fn limiter_reduction_db(&self) -> f32 {
        20.0 * self.gr.max(1e-6).log10()
    }
}

/// Soft ceiling: transparent below -0.5 dBFS, gently curved above.
#[inline]
fn soft_ceiling(x: f32) -> f32 {
    let t = 0.944;
    let a = x.abs();
    if a <= t {
        x
    } else {
        x.signum() * (t + (a - t).min(1.0) * (1.0 - t))
    }
}

impl Default for Master {
    fn default() -> Self {
        Self::new()
    }
}

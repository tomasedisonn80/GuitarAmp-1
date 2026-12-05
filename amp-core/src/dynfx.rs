//! Dynamics — noise gate, studio compressor and tape machine.
//!
//! Split into three independent blocks so the chain can place them where they
//! belong: gate at the input, compressor before the amp, tape at the very end.
//!
//! ## Owner
//! Owned by the **Dynamics** work stream.

use crate::dsp::biquad::{self, StereoBiquad};
use crate::dsp::math::{db_to_gain, flush, map_range, one_pole_coef, tanh_fast, Rng};
use crate::dsp::smooth::Hysteresis;
use crate::params::{self, Params};

/// Input noise gate with side-chain high pass, hold and hysteresis.
#[derive(Clone, Debug)]
pub struct Gate {
    sr: f32,
    on: bool,
    thr: f32,
    range: f32,
    att: f32,
    rel: f32,
    hold: Hysteresis,
    sc: StereoBiquad,
    env: f32,
    gain: f32,
}

impl Gate {
    /// Create the gate.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            thr: -62.0,
            range: 48.0,
            att: 0.001,
            rel: 0.02,
            hold: Hysteresis::new(0),
            sc: StereoBiquad::new(),
            env: 0.0,
            gain: 0.0,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.env = 0.0;
        self.gain = 0.0;
        self.hold.reset();
        self.sc.reset();
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        0
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::GATE_ON);
        self.thr = p.get(params::GATE_THR);
        self.range = p.get(params::GATE_RANGE);
        self.att = one_pole_coef(p.get(params::GATE_ATTACK) * 0.001, self.sr);
        self.rel = one_pole_coef(p.get(params::GATE_RELEASE) * 0.001, self.sr);
        self.hold
            .set_hold((p.get(params::GATE_HOLD) * 0.001 * self.sr) as u32);
        self.sc
            .set(biquad::highpass(self.sr, p.get(params::GATE_SC_HP), 0.7));
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            if self.gain < 0.999 {
                let n = l.len().min(r.len());
                for i in 0..n {
                    self.gain = flush(1.0 + (self.gain - 1.0) * 0.99);
                    l[i] *= self.gain;
                    r[i] *= self.gain;
                }
            }
            return;
        }
        let open = db_to_gain(self.thr);
        let close = db_to_gain(self.thr - 6.0);
        let floor = db_to_gain(-self.range);
        let n = l.len().min(r.len());
        for i in 0..n {
            let (a, b) = self.sc.process(l[i], r[i]);
            let level = (a.abs() + b.abs()) * 0.5;
            let coef = if level > self.env { 0.02 } else { 0.0015 };
            self.env = flush(self.env + (level - self.env) * coef);
            let want = self.hold.update(self.env, open, close);
            let target = if want { 1.0 } else { floor };
            let c = if target > self.gain { self.att } else { self.rel };
            self.gain = flush(target + (self.gain - target) * c);
            l[i] *= self.gain;
            r[i] *= self.gain;
        }
    }

    /// Current reduction in dB (for metering).
    pub fn reduction_db(&self) -> f32 {
        20.0 * self.gain.max(1e-5).log10()
    }
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

/// Feed-forward compressor with four voicings.
#[derive(Clone, Debug)]
pub struct Comp {
    sr: f32,
    on: bool,
    model: usize,
    thr: f32,
    ratio: f32,
    mk: f32,
    mix: f32,
    att: f32,
    rel: f32,
    knee: f32,
    det: StereoBiquad,
    env: f32,
    gr: f32,
    model_hp: f32,
}

impl Comp {
    /// Create the compressor.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            model: 1,
            thr: -18.0,
            ratio: 3.0,
            mk: 1.0,
            mix: 1.0,
            att: 0.0002,
            rel: 0.004,
            knee: 2.5,
            det: StereoBiquad::new(),
            env: 0.0,
            gr: 1.0,
            model_hp: 90.0,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.env = 0.0;
        self.gr = 1.0;
        self.det.reset();
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        0
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::COMP_ON);
        self.model = p.choice(params::COMP_MODEL);
        self.thr = p.get(params::COMP_THR);
        self.ratio = p.get(params::COMP_RATIO).max(1.0);
        self.mk = db_to_gain(p.get(params::COMP_MAKEUP));
        self.mix = p.get(params::COMP_MIX) / 100.0;
        let attack_ms = p.get(params::COMP_ATTACK);
        let release_ms = p.get(params::COMP_RELEASE);
        // Each topology bends the time constants a little differently.
        let (a_scale, r_scale, knee) = match self.model {
            0 => (1.0, 1.0, 4.0),
            1 => (0.6, 1.25, 2.0),
            2 => (2.2, 1.8, 8.0),
            _ => (1.4, 1.1, 6.0),
        };
        self.att = one_pole_coef(attack_ms * 0.001 * a_scale, self.sr);
        self.rel = one_pole_coef(release_ms * 0.001 * r_scale, self.sr);
        self.knee = knee;
        self.model_hp = p.get(params::COMP_HP);
        self.det
            .set(biquad::highpass(self.sr, self.model_hp, 0.7));
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let thr = self.thr;
        let ratio = self.ratio;
        let knee = self.knee;
        let mk = self.mk;
        let mix = self.mix;
        let n = l.len().min(r.len());
        for i in 0..n {
            let (a, b) = self.det.process(l[i], r[i]);
            let level = (a.abs() + b.abs()) * 0.5;
            let coef = if level > self.env { self.att } else { self.rel };
            self.env = flush(level + (self.env - level) * coef);
            let db = 20.0 * self.env.max(1e-7).log10();
            let over = db - thr;
            let reduction = if over <= -knee * 0.5 {
                0.0
            } else if over >= knee * 0.5 {
                over * (1.0 - 1.0 / ratio)
            } else {
                let x = over + knee * 0.5;
                x * x / (2.0 * knee) * (1.0 - 1.0 / ratio)
            };
            let gr = db_to_gain(-reduction);
            self.gr = gr;
            let g = gr * mk;
            l[i] = l[i] * (1.0 - mix) + l[i] * g * mix;
            r[i] = r[i] * (1.0 - mix) + r[i] * g * mix;
        }
    }

    /// Current gain reduction in dB (<= 0).
    pub fn reduction_db(&self) -> f32 {
        20.0 * self.gr.max(1e-6).log10()
    }
}

impl Default for Comp {
    fn default() -> Self {
        Self::new()
    }
}

/// Tape machine: record-head saturation, hiss and playback EQ.
#[derive(Clone, Debug)]
pub struct Tape {
    sr: f32,
    on: bool,
    drive: f32,
    mix: f32,
    lp: StereoBiquad,
    hp: StereoBiquad,
    bias: f32,
    hiss: f32,
    rng: Rng,
    wow_phase: f32,
    wow: f32,
}

impl Tape {
    /// Create the tape stage.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            drive: 4.0,
            mix: 1.0,
            lp: StereoBiquad::new(),
            hp: StereoBiquad::new(),
            bias: 0.06,
            hiss: 0.0,
            rng: Rng::new(0x7A9E),
            wow_phase: 0.0,
            wow: 0.0,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.lp.reset();
        self.hp.reset();
        self.wow_phase = 0.0;
        self.wow = 0.0;
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        0
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::TAPE_ON);
        self.drive = p.get(params::TAPE_DRIVE);
        self.mix = p.get(params::TAPE_MIX) / 100.0;
        let tone = p.get(params::TAPE_TONE) / 10.0;
        self.lp.set(biquad::lowpass(
            self.sr,
            map_range(tone, 0.0, 1.0, 6000.0, 19000.0),
            0.7,
        ));
        self.hp.set(biquad::highpass(
            self.sr,
            map_range(tone, 0.0, 1.0, 80.0, 25.0),
            0.7,
        ));
        self.hiss = if self.on {
            self.drive * self.drive * 0.0000008
        } else {
            0.0
        };
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let drive = 1.0 + self.drive * 0.7;
        let mix = self.mix;
        let bias = self.bias;
        let hiss = self.hiss;
        let n = l.len().min(r.len());
        for i in 0..n {
            let mut a = l[i] * drive + bias;
            let mut b = r[i] * drive + bias;
            a = tanh_fast(a) - tanh_fast(bias);
            b = tanh_fast(b) - tanh_fast(bias);
            a *= 1.0 / drive;
            b *= 1.0 / drive;
            a += self.rng.next_bipolar() * hiss;
            b += self.rng.next_bipolar() * hiss;
            let (fa, fb) = self.lp.process(a, b);
            let (fa, fb) = self.hp.process(fa, fb);
            l[i] = l[i] * (1.0 - mix) + fa * mix;
            r[i] = r[i] * (1.0 - mix) + fb * mix;
        }
    }
}

impl Default for Tape {
    fn default() -> Self {
        Self::new()
    }
}

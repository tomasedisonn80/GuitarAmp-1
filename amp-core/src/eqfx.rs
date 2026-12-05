//! Filter section — wah and the post-amp equaliser.
//!
//! ## Owner
//! Owned by the **Filters** work stream (wah + EQ).

use crate::dsp::biquad::{self, StereoBiquad};
use crate::dsp::math::{db_to_gain, map_range, TAU};
use crate::dsp::svf::{Svf, SvfMode};
use crate::params::{self, Params};

/// Wah models, in parameter order.
pub const CRY_BABY: usize = 0;
/// Vox V847.
pub const VOX: usize = 1;
/// Fuzz wah (wider sweep, more resonance).
pub const FUZZ_WAH: usize = 2;
/// Bass wah (lower range).
pub const BASS_WAH: usize = 3;

/// Wah pedal modes.
pub const PEDAL: usize = 0;
/// Auto (LFO) sweep.
pub const AUTO: usize = 1;
/// Envelope follower.
pub const ENVELOPE: usize = 2;

/// The wah block.
#[derive(Clone, Debug)]
pub struct Wah {
    sr: f32,
    on: bool,
    model: usize,
    mode: usize,
    pos: f32,
    res: f32,
    rate: f32,
    depth: f32,
    sens: f32,
    phase: f32,
    env: f32,
    l: Svf,
    r: Svf,
}

impl Wah {
    /// Create the wah.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            model: CRY_BABY,
            mode: PEDAL,
            pos: 5.0,
            res: 5.0,
            rate: 0.8,
            depth: 5.0,
            sens: -18.0,
            phase: 0.0,
            env: 0.0,
            l: Svf::new(48_000.0, 800.0, 3.0, SvfMode::Band),
            r: Svf::new(48_000.0, 800.0, 3.0, SvfMode::Band),
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.l.reset();
        self.r.reset();
        self.phase = 0.0;
        self.env = 0.0;
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        0
    }

    /// `true` when the wah is enabled.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::WAH_ON);
        self.model = p.choice(params::WAH_MODEL);
        self.mode = p.choice(params::WAH_MODE);
        self.pos = p.get(params::WAH_POS);
        self.res = p.get(params::WAH_RES);
        self.rate = p.get(params::WAH_RATE);
        self.depth = p.get(params::WAH_DEPTH);
        self.sens = p.get(params::WAH_SENS);
        self.l.set_mode(SvfMode::Band);
        self.r.set_mode(SvfMode::Band);
    }

    fn range(&self) -> (f32, f32) {
        match self.model {
            VOX => (380.0, 2600.0),
            FUZZ_WAH => (260.0, 3000.0),
            BASS_WAH => (90.0, 1100.0),
            _ => (320.0, 2400.0),
        }
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let n = l.len().min(r.len());
        let (lo, hi) = self.range();
        let q = map_range(self.res, 0.0, 10.0, 0.9, 8.0);
        let sens = db_to_gain(self.sens);
        let inc = self.rate / self.sr;
        for i in 0..n {
            let pos = match self.mode {
                AUTO => {
                    self.phase += inc;
                    if self.phase >= 1.0 {
                        self.phase -= 1.0;
                    }
                    let lfo = (TAU * self.phase).sin() * 0.5 + 0.5;
                    5.0 + (lfo - 0.5) * self.depth
                }
                ENVELOPE => {
                    let level = (l[i].abs() + r[i].abs()) * 0.5 * sens;
                    self.env += (level - self.env) * 0.002;
                    map_range(
                        (20.0 * self.env.max(1e-6).log10()).clamp(-48.0, 0.0),
                        -48.0,
                        0.0,
                        0.0,
                        10.0,
                    )
                }
                _ => self.pos,
            };
            let f = lo * (hi / lo).powf((pos / 10.0).clamp(0.0, 1.0));
            self.l.set(f, q, self.sr);
            self.r.set(f * 1.005, q, self.sr);
            l[i] = self.l.process(l[i]) * 1.6;
            r[i] = self.r.process(r[i]) * 1.6;
        }
    }
}

impl Default for Wah {
    fn default() -> Self {
        Self::new()
    }
}

/// The four-band post-amp equaliser.
#[derive(Clone, Debug)]
pub struct Eq {
    sr: f32,
    on: bool,
    low: StereoBiquad,
    mid: StereoBiquad,
    high: StereoBiquad,
    hp: StereoBiquad,
    lp: StereoBiquad,
}

impl Eq {
    /// Create the EQ.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            low: StereoBiquad::new(),
            mid: StereoBiquad::new(),
            high: StereoBiquad::new(),
            hp: StereoBiquad::new(),
            lp: StereoBiquad::new(),
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.low.reset();
        self.mid.reset();
        self.high.reset();
        self.hp.reset();
        self.lp.reset();
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        0
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::EQ_ON);
        self.low.set(biquad::lowshelf(
            self.sr,
            p.get(params::EQ_LO_FREQ),
            0.7,
            p.get(params::EQ_LO_GAIN),
        ));
        self.mid.set(biquad::peaking(
            self.sr,
            p.get(params::EQ_MID_FREQ),
            p.get(params::EQ_MID_Q),
            p.get(params::EQ_MID_GAIN),
        ));
        self.high.set(biquad::highshelf(
            self.sr,
            p.get(params::EQ_HI_FREQ),
            0.7,
            p.get(params::EQ_HI_GAIN),
        ));
        self.hp
            .set(biquad::highpass(self.sr, p.get(params::EQ_HP), 0.707));
        self.lp
            .set(biquad::lowpass(self.sr, p.get(params::EQ_LP), 0.707));
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let n = l.len().min(r.len());
        for i in 0..n {
            let (mut a, mut b) = self.hp.process(l[i], r[i]);
            (a, b) = self.low.process(a, b);
            (a, b) = self.mid.process(a, b);
            (a, b) = self.high.process(a, b);
            (a, b) = self.lp.process(a, b);
            l[i] = a;
            r[i] = b;
        }
    }
}

impl Default for Eq {
    fn default() -> Self {
        Self::new()
    }
}

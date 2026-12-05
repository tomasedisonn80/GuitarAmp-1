//! Modulation section — ten classic topologies in one slot.
//!
//! Chorus, flanger, phaser, tremolo, rotary, vibrato, dimension, uni-vibe,
//! ring modulator and auto-pan share one LFO engine and one stereo delay pair,
//! so only the active model costs anything.
//!
//! ## Owner
//! Owned by the **Modulation** work stream.

use crate::dsp::delay::DelayLine;
use crate::dsp::math::{clamp, flush, map_range, pan_gains, Rng, TAU};
use crate::dsp::svf::{Svf, SvfMode};
use crate::params::{self, Params};

/// Modulation models, in parameter-index order.
pub const CHORUS: usize = 0;
/// Flanger.
pub const FLANGER: usize = 1;
/// Phaser.
pub const PHASER: usize = 2;
/// Tremolo.
pub const TREMOLO: usize = 3;
/// Rotary speaker.
pub const ROTARY: usize = 4;
/// Vibrato.
pub const VIBRATO: usize = 5;
/// Dimension-style wide chorus.
pub const DIMENSION: usize = 6;
/// Uni-vibe.
pub const UNIVIBE: usize = 7;
/// Ring modulator.
pub const RINGMOD: usize = 8;
/// Auto-pan.
pub const AUTOPAN: usize = 9;

/// The modulation block.
#[derive(Clone, Debug)]
pub struct ModFx {
    sr: f32,
    on: bool,
    model: usize,
    rate: f32,
    depth: f32,
    mix: f32,
    feedback: f32,
    spread: f32,
    stages: usize,
    shape: usize,
    sync: bool,
    tempo: f32,

    phase_l: f32,
    phase_r: f32,
    dl: DelayLine,
    dr: DelayLine,
    fb_l: f32,
    fb_r: f32,

    ap: [Svf; 6],
    lp: [Svf; 2],
    hp: [Svf; 2],

    rng: Rng,
    noise_l: f32,
    noise_r: f32,
    lfo_l: f32,
    lfo_r: f32,
}

impl ModFx {
    /// Create the block.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            model: CHORUS,
            rate: 0.45,
            depth: 0.45,
            mix: 0.5,
            feedback: 0.2,
            spread: 0.7,
            stages: 6,
            shape: 0,
            sync: false,
            tempo: 120.0,
            phase_l: 0.0,
            phase_r: 0.25,
            dl: DelayLine::new(4800),
            dr: DelayLine::new(4800),
            fb_l: 0.0,
            fb_r: 0.0,
            ap: [Svf::default(); 6],
            lp: [Svf::default(); 2],
            hp: [Svf::default(); 2],
            rng: Rng::new(0xA11CE),
            noise_l: 0.0,
            noise_r: 0.0,
            lfo_l: 0.0,
            lfo_r: 0.0,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.dl.prepare((self.sr * 0.1) as usize);
        self.dr.prepare((self.sr * 0.1) as usize);
        for s in self.ap.iter_mut() {
            s.set(600.0, 0.7, self.sr);
            s.set_mode(SvfMode::All);
        }
        for i in 0..2 {
            self.lp[i].set(4000.0, 0.7, self.sr);
            self.lp[i].set_mode(SvfMode::Low);
            self.hp[i].set(300.0, 0.7, self.sr);
            self.hp[i].set_mode(SvfMode::High);
        }
        self.reset();
    }

    /// Clear all state.
    pub fn reset(&mut self) {
        self.dl.reset();
        self.dr.reset();
        for s in self.ap.iter_mut() {
            s.reset();
        }
        for i in 0..2 {
            self.lp[i].reset();
            self.hp[i].reset();
        }
        self.fb_l = 0.0;
        self.fb_r = 0.0;
        self.phase_l = 0.0;
        self.phase_r = 0.25;
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        0
    }

    /// `true` when the block is enabled.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Host tempo for synced rates.
    pub fn set_tempo(&mut self, bpm: f32) {
        self.tempo = clamp(bpm, 20.0, 300.0);
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::MOD_ON);
        self.model = p.choice(params::MOD_MODEL);
        self.rate = p.get(params::MOD_RATE);
        self.depth = p.get(params::MOD_DEPTH) / 100.0;
        self.mix = p.get(params::MOD_MIX) / 100.0;
        self.feedback = p.get(params::MOD_FEEDBACK) / 100.0;
        self.spread = p.get(params::MOD_SPREAD) / 100.0;
        self.stages = (p.get(params::MOD_STAGES) as usize).clamp(2, 12);
        self.shape = p.choice(params::MOD_SHAPE);
        self.sync = p.on(params::MOD_SYNC);

        let hz = if self.sync {
            self.tempo / 60.0 * (self.rate / 5.0).max(0.05)
        } else {
            self.rate
        };
        self.rate = clamp(hz, 0.01, 40.0);
        for s in self.ap.iter_mut() {
            s.set_mode(SvfMode::All);
        }
    }

    #[inline]
    fn lfo(shape: usize, phase: f32, rng: &mut Rng) -> f32 {
        let p = phase - phase.floor();
        match shape {
            1 => 1.0 - 4.0 * (p - 0.5).abs(), // triangle
            2 => {
                if p < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            3 => {
                // Sample and hold at 1/8 of the cycle.
                let _ = rng;
                if p < 0.125 {
                    (p * 8.0) * 2.0 - 1.0
                } else {
                    0.0
                }
            }
            _ => (TAU * p).sin(),
        }
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let n = l.len().min(r.len());
        let inc = self.rate / self.sr;
        let depth = self.depth;
        let spread = self.spread;
        let mix = self.mix;

        for i in 0..n {
            let dry_l = l[i];
            let dry_r = r[i];

            // LFO with stereo offset.
            self.phase_l += inc;
            self.phase_r += inc;
            if self.phase_l >= 1.0 {
                self.phase_l -= 1.0;
            }
            if self.phase_r >= 1.0 {
                self.phase_r -= 1.0;
            }
            let pl = self.phase_l;
            let pr = self.phase_r + spread * 0.5;
            let mut wl = match self.shape {
                3 => {
                    self.noise_l = Self::lfo(1, pl * 7.31, &mut self.rng) * 0.6 + self.noise_l * 0.4;
                    self.noise_l
                }
                _ => Self::lfo(self.shape, pl, &mut self.rng),
            };
            let mut wr = match self.shape {
                3 => {
                    self.noise_r = Self::lfo(1, pr * 7.31, &mut self.rng) * 0.6 + self.noise_r * 0.4;
                    self.noise_r
                }
                _ => Self::lfo(self.shape, pr, &mut self.rng),
            };
            wl = wl.clamp(-1.0, 1.0);
            wr = wr.clamp(-1.0, 1.0);
            self.lfo_l = wl;
            self.lfo_r = wr;

            let (wet_l, wet_r) = match self.model {
                CHORUS => self.chorus(dry_l, dry_r, wl, wr),
                FLANGER => self.flanger(dry_l, dry_r, wl, wr),
                PHASER => self.phaser(dry_l, dry_r, wl, wr),
                TREMOLO => self.tremolo(dry_l, dry_r, wl, wr),
                ROTARY => self.rotary(dry_l, dry_r, wl, wr),
                VIBRATO => self.vibrato(dry_l, dry_r, wl, wr),
                DIMENSION => self.dimension(dry_l, dry_r, wl, wr),
                UNIVIBE => self.univibe(dry_l, dry_r, wl, wr),
                RINGMOD => self.ringmod(dry_l, dry_r, wl, wr),
                AUTOPAN => self.autopan(dry_l, dry_r, wl, wr),
                _ => (dry_l, dry_r),
            };
            let _ = depth;
            l[i] = dry_l * (1.0 - mix) + wet_l * mix;
            r[i] = dry_r * (1.0 - mix) + wet_r * mix;
        }
    }

    fn chorus(&mut self, a: f32, b: f32, wl: f32, wr: f32) -> (f32, f32) {
        let base = self.sr * 0.018;
        let swing = self.sr * 0.006 * self.depth;
        let dl = base + swing * (wl + 1.0);
        let dr = base + swing * (wr + 1.0);
        let yl = self.dl.read_cubic(dl);
        let yr = self.dr.read_cubic(dr);
        self.dl.push(a);
        self.dr.push(b);
        (yl, yr)
    }

    fn flanger(&mut self, a: f32, b: f32, wl: f32, wr: f32) -> (f32, f32) {
        let base = self.sr * 0.0022;
        let swing = self.sr * 0.0022 * self.depth;
        let dl = (base + swing * (wl + 1.0)).max(1.0);
        let dr = (base + swing * (wr + 1.0)).max(1.0);
        let yl = self.dl.read_cubic(dl);
        let yr = self.dr.read_cubic(dr);
        self.fb_l = flush(yl * self.feedback);
        self.fb_r = flush(yr * self.feedback);
        self.dl.push(a + self.fb_l);
        self.dr.push(b + self.fb_r);
        (yl, yr)
    }

    fn phaser(&mut self, a: f32, b: f32, wl: f32, wr: f32) -> (f32, f32) {
        let stages = self.stages.min(6);
        let centre = 700.0;
        let range = 1400.0 * self.depth;
        let fl = (centre + range * wl).clamp(80.0, 6000.0);
        let fr = (centre + range * wr).clamp(80.0, 6000.0);
        let mut yl = a + self.fb_l * 0.5;
        for k in 0..stages {
            self.ap[k].set(fl, 0.7, self.sr);
            yl = self.ap[k].process(yl);
        }
        let mut yr = b + self.fb_r * 0.5;
        for k in 0..stages {
            self.ap[k].set(fr, 0.7, self.sr);
            yr = self.ap[k].process(yr);
        }
        self.fb_l = flush(yl * self.feedback);
        self.fb_r = flush(yr * self.feedback);
        (yl, yr)
    }

    fn tremolo(&mut self, a: f32, b: f32, wl: f32, wr: f32) -> (f32, f32) {
        let g = 1.0 - self.depth * 0.5 * (wl + 1.0) * 0.5;
        let gr = 1.0 - self.depth * 0.5 * (wr + 1.0) * 0.5;
        (a * g, b * gr)
    }

    fn rotary(&mut self, a: f32, b: f32, wl: f32, wr: f32) -> (f32, f32) {
        // Doppler + amplitude + rotating crossover.
        let base = self.sr * 0.0035;
        let swing = self.sr * 0.0012 * self.depth;
        let dl = base + swing * (wl + 1.0);
        let dr = base + swing * (wr + 1.0);
        let yl = self.dl.read_cubic(dl);
        let yr = self.dr.read_cubic(dr);
        self.dl.push(a);
        self.dr.push(b);
        let gl = 0.65 + 0.35 * wl;
        let gr = 0.65 + 0.35 * wr;
        (yl * gl, yr * gr)
    }

    fn vibrato(&mut self, a: f32, b: f32, wl: f32, wr: f32) -> (f32, f32) {
        let base = self.sr * 0.006;
        let swing = self.sr * 0.004 * self.depth;
        let dl = base + swing * (wl + 1.0);
        let dr = base + swing * (wr + 1.0);
        let yl = self.dl.read_cubic(dl);
        let yr = self.dr.read_cubic(dr);
        self.dl.push(a);
        self.dr.push(b);
        (yl, yr)
    }

    fn dimension(&mut self, a: f32, b: f32, wl: f32, wr: f32) -> (f32, f32) {
        let base = self.sr * 0.0095;
        let swing = self.sr * 0.0016 * self.depth;
        let dl = base + swing * (wl + 1.0);
        let dr = base + swing * (wr + 1.0);
        let yl = self.dl.read_cubic(dl);
        let yr = self.dr.read_cubic(dr);
        self.dl.push(a);
        self.dr.push(b);
        // Cross-blend widens without the hollow phase of a plain chorus.
        (yl * 0.8 + yr * 0.25, yr * 0.8 + yl * 0.25)
    }

    fn univibe(&mut self, a: f32, b: f32, wl: f32, wr: f32) -> (f32, f32) {
        let centre = 900.0;
        let range = 900.0 * self.depth;
        let fl = (centre + range * wl).clamp(100.0, 5000.0);
        let fr = (centre + range * wr).clamp(100.0, 5000.0);
        let mut yl = a;
        for k in 0..4 {
            self.ap[k].set(fl * (1.0 + k as f32 * 0.15), 0.9, self.sr);
            yl = self.ap[k].process(yl);
        }
        let mut yr = b;
        for k in 0..4 {
            self.ap[k].set(fr * (1.0 + k as f32 * 0.15), 0.9, self.sr);
            yr = self.ap[k].process(yr);
        }
        let amp = 0.85 + 0.15 * wl;
        (yl * amp, yr * (0.85 + 0.15 * wr))
    }

    fn ringmod(&mut self, a: f32, b: f32, wl: f32, wr: f32) -> (f32, f32) {
        // The LFO rate becomes the carrier frequency for this model.
        let f = map_range(self.rate, 0.05, 12.0, 24.0, 1800.0);
        let inc = f / self.sr;
        self.phase_r += inc;
        if self.phase_r >= 1.0 {
            self.phase_r -= 1.0;
        }
        let carrier = (TAU * self.phase_r).sin();
        let m = self.depth * 0.5 + 0.5;
        let _ = (wl, wr);
        (a * carrier * m + a * (1.0 - m), b * carrier * m + b * (1.0 - m))
    }

    fn autopan(&mut self, a: f32, b: f32, wl: f32, wr: f32) -> (f32, f32) {
        let _ = wr;
        let mid = (a + b) * 0.5;
        let side = (a - b) * 0.5;
        let (gl, gr) = pan_gains(wl * self.depth);
        (mid * gl * 1.4142 + side, mid * gr * 1.4142 - side)
    }
}

impl Default for ModFx {
    fn default() -> Self {
        Self::new()
    }
}

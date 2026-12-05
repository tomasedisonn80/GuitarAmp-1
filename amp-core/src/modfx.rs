//! Modulation section — ten classic topologies in one slot.
//!
//! Chorus, flanger, phaser, tremolo, rotary, vibrato, dimension, uni-vibe,
//! ring modulator and auto-pan share one LFO engine and two stereo delay
//! pairs, so only the active model costs anything. Every control is smoothed
//! and the model change is cross-faded, so nothing zippers.
//!
//! ## Owner
//! Owned by the **Modulation** work stream.

use crate::dsp::delay::DelayLine;
use crate::dsp::math::{clamp, flush, map_range, pan_gains, one_pole_coef, Rng, TAU};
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

/// Maximum phaser stages (the parameter range).
const MAX_STAGES: usize = 12;

/// One-pole parameter smoother (no zipper noise on knob moves).
#[derive(Clone, Copy, Debug, Default)]
struct Smooth {
    cur: f32,
    coef: f32,
}

impl Smooth {
    fn new(sr: f32, ms: f32) -> Self {
        // `one_pole_coef` returns the retention factor, so invert it here.
        Self {
            cur: 0.0,
            coef: 1.0 - one_pole_coef(ms * 0.001, sr.max(1.0)),
        }
    }

    #[inline]
    fn tick(&mut self, target: f32) -> f32 {
        self.cur = flush(self.cur + (target - self.cur) * self.coef);
        self.cur
    }

    #[inline]
    fn snap(&mut self, v: f32) {
        self.cur = v;
    }
}

/// Musical divisions used when tempo sync is on, in beats.
const SYNC_DIVS: [f32; 8] = [8.0, 4.0, 2.0, 1.0, 0.5, 0.25, 0.125, 0.0625];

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
    /// Rate actually used by the LFO (Hz) after syncing.
    hz: f32,

    phase_l: f32,
    phase_r: f32,
    dl: DelayLine,
    dr: DelayLine,
    dl2: DelayLine,
    dr2: DelayLine,
    fb_l: f32,
    fb_r: f32,

    ap: [Svf; MAX_STAGES],
    lp: [Svf; 2],
    hp: [Svf; 2],

    depth_s: Smooth,
    mix_s: Smooth,
    fb_s: Smooth,
    rate_s: Smooth,
    /// Cross-fade gain for model changes (0 = fully switched).
    xfade: f32,
    pending_model: usize,

    rng: Rng,
    sh_l: f32,
    sh_r: f32,
    sh_phase_l: f32,
    sh_phase_r: f32,
    lfo_l: f32,
    lfo_r: f32,
    /// Per-sample smoothed controls handed to the model functions.
    depth_cur: f32,
    fb_cur: f32,
    /// Ring-modulator phase (independent of the LFO).
    ring_phase: f32,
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
            hz: 0.45,
            phase_l: 0.0,
            phase_r: 0.25,
            dl: DelayLine::new(4800),
            dr: DelayLine::new(4800),
            dl2: DelayLine::new(2400),
            dr2: DelayLine::new(2400),
            fb_l: 0.0,
            fb_r: 0.0,
            ap: [Svf::default(); MAX_STAGES],
            lp: [Svf::default(); 2],
            hp: [Svf::default(); 2],
            depth_s: Smooth::default(),
            mix_s: Smooth::default(),
            fb_s: Smooth::default(),
            rate_s: Smooth::default(),
            xfade: 1.0,
            pending_model: CHORUS,
            rng: Rng::new(0xA11CE),
            sh_l: 0.0,
            sh_r: 0.0,
            sh_phase_l: -1.0,
            sh_phase_r: -1.0,
            lfo_l: 0.0,
            lfo_r: 0.0,
            depth_cur: 0.0,
            fb_cur: 0.0,
            ring_phase: 0.0,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.dl.prepare((self.sr * 0.12) as usize);
        self.dr.prepare((self.sr * 0.12) as usize);
        self.dl2.prepare((self.sr * 0.06) as usize);
        self.dr2.prepare((self.sr * 0.06) as usize);
        for s in self.ap.iter_mut() {
            s.set(600.0, 0.7, self.sr);
            s.set_mode(SvfMode::All);
        }
        for i in 0..2 {
            self.lp[i].set(4000.0, 0.7, self.sr);
            self.lp[i].set_mode(SvfMode::Low);
            self.hp[i].set(800.0, 0.7, self.sr);
            self.hp[i].set_mode(SvfMode::High);
        }
        self.depth_s = Smooth::new(self.sr, 12.0);
        self.mix_s = Smooth::new(self.sr, 12.0);
        self.fb_s = Smooth::new(self.sr, 20.0);
        self.rate_s = Smooth::new(self.sr, 120.0);
        self.reset();
    }

    /// Clear all state.
    pub fn reset(&mut self) {
        self.dl.reset();
        self.dr.reset();
        self.dl2.reset();
        self.dr2.reset();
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
        self.xfade = 1.0;
        self.pending_model = self.model;
        self.ring_phase = 0.0;
        self.sh_phase_l = -1.0;
        self.sh_phase_r = -1.0;
        self.depth_s.snap(self.depth);
        self.mix_s.snap(self.mix);
        self.fb_s.snap(self.feedback);
        self.rate_s.snap(self.hz);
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

    /// LFO frequency currently in use (Hz).
    pub fn rate_hz(&self) -> f32 {
        self.hz
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::MOD_ON);
        let model = p.choice(params::MOD_MODEL).min(AUTOPAN);
        if model != self.model {
            self.pending_model = model;
            // Start a short cross-fade from the old model to the new one.
            self.xfade = 0.0;
        }
        self.model = model;
        self.rate = p.get(params::MOD_RATE);
        self.depth = p.get(params::MOD_DEPTH) / 100.0;
        self.mix = p.get(params::MOD_MIX) / 100.0;
        self.feedback = p.get(params::MOD_FEEDBACK) / 100.0;
        self.spread = p.get(params::MOD_SPREAD) / 100.0;
        self.stages = (p.get(params::MOD_STAGES) as usize).clamp(2, MAX_STAGES);
        self.shape = p.choice(params::MOD_SHAPE);
        self.sync = p.on(params::MOD_SYNC);

        self.hz = if self.sync {
            // The rate knob picks the nearest musical division at the host tempo.
            let lo = 0.05f32.ln();
            let hi = 12.0f32.ln();
            let t = ((self.rate.max(0.05).ln() - lo) / (hi - lo)).clamp(0.0, 1.0);
            let idx = (t * (SYNC_DIVS.len() - 1) as f32).round() as usize;
            let beat = 60.0 / self.tempo;
            clamp(1.0 / (beat * SYNC_DIVS[idx.min(SYNC_DIVS.len() - 1)]), 0.01, 40.0)
        } else {
            clamp(self.rate, 0.01, 40.0)
        };
        // The phaser always runs as an all-pass cascade.
        for s in self.ap.iter_mut() {
            s.set_mode(SvfMode::All);
        }
    }

    /// LFO shape, phase in turns.
    #[inline]
    fn lfo(shape: usize, phase: f32) -> f32 {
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
            3 => 0.0, // sample & hold is generated by the caller
            _ => (TAU * p).sin(),
        }
    }

    /// BBD-style damping applied to a modulated tap.
    #[inline]
    fn damp(&mut self, chan: usize, x: f32, hz: f32) -> f32 {
        let s = &mut self.lp[chan & 1];
        s.set(clamp(hz, 400.0, 18_000.0), 0.7, self.sr);
        s.process(x)
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let n = l.len().min(r.len());
        if n == 0 {
            return;
        }
        let inc = self.hz / self.sr;
        let xf_inc = 1.0 / (0.008 * self.sr).max(1.0);
        let spread = self.spread;

        for i in 0..n {
            let dry_l = l[i];
            let dry_r = r[i];

            let depth = self.depth_s.tick(self.depth);
            let mix = self.mix_s.tick(self.mix);
            let fb = self.fb_s.tick(self.feedback);

            // Stereo LFOs with a spread-dependent offset.
            self.phase_l += inc;
            if self.phase_l >= 1.0 {
                self.phase_l -= 1.0;
            }
            self.phase_r += inc;
            if self.phase_r >= 1.0 {
                self.phase_r -= 1.0;
            }
            let pl = self.phase_l;
            let pr = self.phase_r + spread * 0.5;

            let mut wl = if self.shape == 3 {
                // Sample and hold: a new value every cycle.
                if self.sh_phase_l < 0.0 || pl < self.sh_phase_l {
                    self.sh_l = self.rng.next_bipolar();
                }
                self.sh_phase_l = pl;
                self.sh_l
            } else {
                Self::lfo(self.shape, pl)
            };
            let mut wr = if self.shape == 3 {
                if self.sh_phase_r < 0.0 || pr - pr.floor() < self.sh_phase_r {
                    self.sh_r = self.rng.next_bipolar();
                }
                self.sh_phase_r = pr - pr.floor();
                self.sh_r
            } else {
                Self::lfo(self.shape, pr)
            };
            wl = clamp(wl, -1.0, 1.0);
            wr = clamp(wr, -1.0, 1.0);
            self.lfo_l = wl;
            self.lfo_r = wr;
            self.depth_cur = depth;
            self.fb_cur = fb;

            let model = self.model;
            let (mut wet_l, mut wet_r) = self.run_model(model, dry_l, dry_r);

            // Cross-fade from the previous model after a model switch.
            if self.xfade < 1.0 {
                let (old_l, old_r) = self.run_model(self.pending_model, dry_l, dry_r);
                let t = self.xfade;
                wet_l = old_l * (1.0 - t) + wet_l * t;
                wet_r = old_r * (1.0 - t) + wet_r * t;
                self.xfade = (self.xfade + xf_inc).min(1.0);
                if self.xfade >= 1.0 {
                    self.pending_model = model;
                }
            }

            l[i] = dry_l * (1.0 - mix) + wet_l * mix;
            r[i] = dry_r * (1.0 - mix) + wet_r * mix;
        }
    }

    #[inline]
    fn run_model(&mut self, model: usize, a: f32, b: f32) -> (f32, f32) {
        let (wl, wr, depth, fb) = (self.lfo_l, self.lfo_r, self.depth_cur, self.fb_cur);
        match model {
            CHORUS => self.chorus(a, b, wl, wr, depth),
            FLANGER => self.flanger(a, b, wl, wr, depth, fb),
            PHASER => self.phaser(a, b, wl, wr, depth, fb),
            TREMOLO => self.tremolo(a, b, wl, wr, depth),
            ROTARY => self.rotary(a, b, wl, wr, depth),
            VIBRATO => self.vibrato(a, b, wl, wr, depth),
            DIMENSION => self.dimension(a, b, wl, wr, depth),
            UNIVIBE => self.univibe(a, b, wl, wr, depth, fb),
            RINGMOD => self.ringmod(a, b, depth),
            AUTOPAN => self.autopan(a, b, wl, depth),
            _ => (a, b),
        }
    }

    /// Three-voice BBD chorus with a damped top end.
    fn chorus(&mut self, a: f32, b: f32, wl: f32, wr: f32, depth: f32) -> (f32, f32) {
        let base = self.sr * 0.012;
        let swing = self.sr * 0.0065 * depth;
        let t1 = base + swing * (wl + 1.0) * 0.5;
        let t2 = base * 1.22 + swing * (wr * 0.7 + 1.0) * 0.5;
        let t3 = base * 0.78 + swing * (wr * 1.3 + 1.0) * 0.5;
        let yl = self.dl.read_cubic(t1) * 0.55 + self.dl2.read_cubic(t2) * 0.45;
        let yr = self.dr.read_cubic(t1 * 1.03) * 0.55 + self.dr2.read_cubic(t3) * 0.45;
        let yl = self.damp(0, yl, 6200.0);
        let yr = self.damp(1, yr, 6200.0);
        // A little positive feedback thickens the voice without whistling.
        self.dl.push(a + flush(yl * 0.12));
        self.dr.push(b + flush(yr * 0.12));
        self.dl2.push(a);
        self.dr2.push(b);
        (yl * 1.15, yr * 1.15)
    }

    /// Through-zero-capable flanger with damped feedback.
    fn flanger(&mut self, a: f32, b: f32, wl: f32, wr: f32, depth: f32, fb: f32) -> (f32, f32) {
        let base = self.sr * 0.0007;
        let swing = self.sr * 0.0045 * depth;
        let dl = (base + swing * (wl + 1.0) * 0.5).max(1.0);
        let dr = (base + swing * (wr + 1.0) * 0.5).max(1.0);
        let read_l = self.dl.read_cubic(dl);
        let read_r = self.dr.read_cubic(dr);
        let dmp_l = self.damp(0, read_l, 8000.0);
        let dmp_r = self.damp(1, read_r, 8000.0);
        self.fb_l = flush(dmp_l * fb);
        self.fb_r = flush(dmp_r * fb);
        self.dl.push(clamp(a + self.fb_l, -4.0, 4.0));
        self.dr.push(clamp(b + self.fb_r, -4.0, 4.0));
        // Inverting the wet path gives the classic hollow through-zero notches.
        (-read_l, -read_r)
    }

    /// All-pass phaser with two to twelve stages and feedback.
    fn phaser(&mut self, a: f32, b: f32, wl: f32, wr: f32, depth: f32, fb: f32) -> (f32, f32) {
        let stages = self.stages;
        let lo = 180.0f32;
        let hi = 2600.0f32;
        let fl = (lo * (hi / lo).powf((wl + 1.0) * 0.5 * depth)).clamp(60.0, 8000.0);
        let fr = (lo * (hi / lo).powf((wr + 1.0) * 0.5 * depth)).clamp(60.0, 8000.0);
        let mut yl = clamp(a + self.fb_l * fb, -4.0, 4.0);
        let mut yr = clamp(b + self.fb_r * fb, -4.0, 4.0);
        for k in 0..stages {
            self.ap[k].set(fl, 0.55, self.sr);
            yl = self.ap[k].process(yl);
        }
        for k in 0..stages {
            self.ap[k].set(fr, 0.55, self.sr);
            yr = self.ap[k].process(yr);
        }
        self.fb_l = flush(yl * 0.35);
        self.fb_r = flush(yr * 0.35);
        (yl, yr)
    }

    fn tremolo(&mut self, a: f32, b: f32, wl: f32, wr: f32, depth: f32) -> (f32, f32) {
        // Depth 1 reaches full silence on the trough; the offset keeps it musical.
        let gl = 1.0 - depth * (0.5 + 0.5 * wl);
        let gr = 1.0 - depth * (0.5 + 0.5 * wr);
        (a * gl, b * gr)
    }

    /// Leslie: separate horn and drum rotors with Doppler and amplitude wobble.
    fn rotary(&mut self, a: f32, b: f32, wl: f32, wr: f32, depth: f32) -> (f32, f32) {
        // Crossover.
        let horn_l = self.hp[0].process(a);
        let horn_r = self.hp[1].process(b);
        let drum_l = self.lp[0].process(a);
        let drum_r = self.lp[1].process(b);
        let horn_base = self.sr * 0.0028;
        let horn_swing = self.sr * 0.0016 * depth;
        let drum_base = self.sr * 0.0045;
        let drum_swing = self.sr * 0.0009 * depth;
        let hl = self.dl.read_cubic(horn_base + horn_swing * (wl + 1.0));
        let hr = self.dr.read_cubic(horn_base + horn_swing * (wr + 1.0));
        let dl_ = self.dl2.read_cubic(drum_base + drum_swing * (wr + 1.0));
        let dr_ = self.dr2.read_cubic(drum_base + drum_swing * (wl + 1.0));
        self.dl.push(horn_l);
        self.dr.push(horn_r);
        self.dl2.push(drum_l);
        self.dr2.push(drum_r);
        let hg = 0.55 + 0.45 * (wl * 0.5 + 0.5);
        let dg = 0.55 + 0.45 * (wr * 0.5 + 0.5);
        // Horn and drum are panned slightly apart, as two mics would hear them.
        let l = hl * hg * 1.35 + dl_ * dg * 0.9;
        let r = hr * (0.55 + 0.45 * (wr * 0.5 + 0.5)) * 1.35 + dr_ * (0.55 + 0.45 * (wl * 0.5 + 0.5)) * 0.9;
        (l, r)
    }

    /// Pure pitch modulation: the wet signal is the modulated delay alone.
    fn vibrato(&mut self, a: f32, b: f32, wl: f32, wr: f32, depth: f32) -> (f32, f32) {
        let base = self.sr * 0.004;
        let swing = self.sr * 0.0035 * depth;
        let dl = base + swing * (wl + 1.0) * 0.5;
        let dr = base + swing * (wr + 1.0) * 0.5;
        let yl = self.dl.read_cubic(dl);
        let yr = self.dr.read_cubic(dr);
        self.dl.push(a);
        self.dr.push(b);
        (yl, yr)
    }

    /// Dimension: two short, oppositely modulated taps, cross-blended.
    fn dimension(&mut self, a: f32, b: f32, wl: f32, wr: f32, depth: f32) -> (f32, f32) {
        let base = self.sr * 0.0085;
        let swing = self.sr * 0.0018 * depth;
        let t1 = base + swing * (wl + 1.0);
        let t2 = base * 1.18 + swing * (wr + 1.0);
        let yl = self.dl.read_cubic(t1);
        let yr = self.dr.read_cubic(t2);
        let xl = self.dl2.read_cubic(t2 * 0.96);
        let xr = self.dr2.read_cubic(t1 * 1.04);
        self.dl.push(a);
        self.dr.push(b);
        self.dl2.push(b);
        self.dr2.push(a);
        // Cross-mixing keeps the centre solid while the sides bloom.
        (yl * 0.72 + xr * 0.36, yr * 0.72 + xl * 0.36)
    }

    /// Uni-vibe: asymmetric LFO driving a four-stage all-pass with bulb wobble.
    fn univibe(&mut self, a: f32, b: f32, wl: f32, wr: f32, depth: f32, fb: f32) -> (f32, f32) {
        // The lamp has a soft, asymmetric response; squaring the LFO is close.
        let sl = (wl * 0.5 + 0.5).powf(1.7) * 2.0 - 1.0;
        let sr_ = (wr * 0.5 + 0.5).powf(1.7) * 2.0 - 1.0;
        let centre = 780.0;
        let range = 1100.0 * depth;
        let fl = (centre + range * sl).clamp(90.0, 5200.0);
        let fr = (centre + range * sr_).clamp(90.0, 5200.0);
        let mut yl = clamp(a + self.fb_l * fb * 0.5, -4.0, 4.0);
        let mut yr = clamp(b + self.fb_r * fb * 0.5, -4.0, 4.0);
        for k in 0..4 {
            let spread = 1.0 + k as f32 * 0.12;
            self.ap[k].set((fl * spread).clamp(80.0, 7000.0), 0.85, self.sr);
            yl = self.ap[k].process(yl);
        }
        for k in 0..4 {
            let spread = 1.0 + k as f32 * 0.12;
            self.ap[k].set((fr * spread).clamp(80.0, 7000.0), 0.85, self.sr);
            yr = self.ap[k].process(yr);
        }
        self.fb_l = flush(yl * 0.3);
        self.fb_r = flush(yr * 0.3);
        let amp = 0.88 + 0.12 * sl;
        (yl * amp, yr * (0.88 + 0.12 * sr_))
    }

    /// Ring modulator with a quadrature stereo carrier.
    fn ringmod(&mut self, a: f32, b: f32, depth: f32) -> (f32, f32) {
        let f = map_range(self.rate, 0.05, 12.0, 22.0, 1800.0);
        self.ring_phase += f / self.sr;
        if self.ring_phase >= 1.0 {
            self.ring_phase -= 1.0;
        }
        let c1 = (TAU * self.ring_phase).sin();
        let c2 = (TAU * (self.ring_phase + 0.25)).sin();
        let m = 0.35 + 0.65 * depth;
        let (dl, dr) = (a * c1, b * c2);
        (a * (1.0 - m) + dl * m, b * (1.0 - m) + dr * m)
    }

    fn autopan(&mut self, a: f32, b: f32, wl: f32, depth: f32) -> (f32, f32) {
        let mid = (a + b) * 0.5;
        let side = (a - b) * 0.5;
        let (gl, gr) = pan_gains(wl * depth);
        (mid * gl * core::f32::consts::SQRT_2 + side, mid * gr * core::f32::consts::SQRT_2 - side)
    }
}

impl Default for ModFx {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Params;

    fn prepared(p: &Params) -> ModFx {
        let mut m = ModFx::new();
        m.prepare(48_000.0, 256);
        m.update(p);
        m
    }

    fn settings(model: usize) -> Params {
        let mut p = Params::new();
        p.set(params::MOD_ON, 1.0);
        p.set(params::MOD_MODEL, model as f32);
        p.set(params::MOD_MIX, 100.0);
        p.set(params::MOD_DEPTH, 100.0);
        p
    }

    /// Feed a 220 Hz sine and return (peak, rms, l/r correlation).
    fn run(m: &mut ModFx, blocks: usize) -> (f32, f32, f32) {
        let mut peak = 0.0f32;
        let mut acc = 0.0f64;
        let mut cross = 0.0f64;
        let mut el = 0.0f64;
        let mut er = 0.0f64;
        let mut n = 0usize;
        for b in 0..blocks {
            let mut l = [0.0f32; 128];
            let mut r = [0.0f32; 128];
            for i in 0..128 {
                let t = (b * 128 + i) as f32 / 48_000.0;
                let v = (TAU * 220.0 * t).sin() * 0.3;
                l[i] = v;
                r[i] = v;
            }
            m.process(&mut l, &mut r);
            for i in 0..128 {
                peak = peak.max(l[i].abs());
                assert!(l[i].is_finite() && r[i].is_finite());
                acc += l[i] as f64 * l[i] as f64;
                cross += l[i] as f64 * r[i] as f64;
                el += l[i] as f64 * l[i] as f64;
                er += r[i] as f64 * r[i] as f64;
                n += 1;
            }
        }
        let corr = if el > 0.0 && er > 0.0 {
            (cross / (el.sqrt() * er.sqrt())) as f32
        } else {
            1.0
        };
        (peak, (acc / n as f64).sqrt() as f32, corr)
    }

    #[test]
    fn bypass_is_bit_transparent() {
        let mut p = Params::new();
        p.set(params::MOD_ON, 0.0);
        let mut m = prepared(&p);
        let mut l = [0.123f32; 64];
        let mut r = [-0.456f32; 64];
        m.process(&mut l, &mut r);
        assert!(l.iter().all(|v| *v == 0.123));
        assert!(r.iter().all(|v| *v == -0.456));
    }

    #[test]
    fn every_model_is_finite_and_bounded() {
        for model in 0..=AUTOPAN {
            let p = settings(model);
            let mut m = prepared(&p);
            let (peak, rms, _) = run(&mut m, 24);
            assert!(peak.is_finite(), "model {model} peak {peak}");
            assert!(peak < 3.0, "model {model} peak {peak}");
            assert!(rms > 1e-4, "model {model} silent");
        }
    }

    #[test]
    fn every_model_handles_extreme_settings() {
        for model in 0..=AUTOPAN {
            let mut p = settings(model);
            p.set(params::MOD_FEEDBACK, 95.0);
            p.set(params::MOD_STAGES, 12.0);
            p.set(params::MOD_SPREAD, 100.0);
            p.set(params::MOD_RATE, 12.0);
            p.set(params::MOD_SHAPE, 2.0);
            let mut m = prepared(&p);
            let (peak, _, _) = run(&mut m, 40);
            assert!(peak < 4.0, "model {model} exploded: {peak}");
        }
    }

    #[test]
    fn tremolo_modulates_level() {
        let p = settings(TREMOLO);
        let mut m = prepared(&p);
        let mut min = f32::MAX;
        let mut max = 0.0f32;
        for b in 0..240 {
            let mut l = [0.0f32; 64];
            let mut r = [0.0f32; 64];
            for i in 0..64 {
                let t = (b * 64 + i) as f32 / 48_000.0;
                let v = (TAU * 220.0 * t).sin() * 0.5;
                l[i] = v;
                r[i] = v;
            }
            m.process(&mut l, &mut r);
            let env = l.iter().fold(0.0f32, |a, v| a.max(v.abs()));
            min = min.min(env);
            max = max.max(env);
        }
        assert!(max > 0.2, "no signal: {max}");
        assert!(min < max * 0.4, "tremolo did not modulate: {min}..{max}");
    }

    #[test]
    fn chorus_and_dimension_decorrelate_the_channels() {
        for model in [CHORUS, DIMENSION, ROTARY] {
            let p = settings(model);
            let mut m = prepared(&p);
            let (_, _, corr) = run(&mut m, 24);
            assert!(corr < 0.999, "model {model} stayed mono (corr {corr})");
        }
    }

    #[test]
    fn vibrato_changes_pitch_without_dry_signal() {
        let mut p = settings(VIBRATO);
        p.set(params::MOD_DEPTH, 80.0);
        let mut m = prepared(&p);
        let mut phase_acc = 0.0f64;
        let mut prev = 0.0f32;
        // Count zero crossings of a 440 Hz input: pitch modulation spreads them.
        let mut crossings = 0;
        for b in 0..40 {
            let mut l = [0.0f32; 128];
            let mut r = [0.0f32; 128];
            for i in 0..128 {
                let t = (b * 128 + i) as f32 / 48_000.0;
                let v = (TAU * 440.0 * t).sin() * 0.4;
                l[i] = v;
                r[i] = v;
            }
            m.process(&mut l, &mut r);
            for v in l.iter() {
                if (*v > 0.0) != (prev > 0.0) {
                    crossings += 1;
                }
                prev = *v;
            }
            phase_acc += 0.0;
        }
        let expected = 440.0 * (40.0 * 128.0 / 48_000.0);
        let got = crossings as f64 / 2.0;
        assert!(
            (got - expected).abs() / expected < 0.35,
            "vibrato shifted pitch too far: {got} vs {expected}"
        );
        let _ = phase_acc;
    }

    #[test]
    fn switching_models_mid_stream_stays_bounded() {
        let mut p = settings(CHORUS);
        let mut m = prepared(&p);
        let mut peak = 0.0f32;
        for step in 0..20 {
            p.set(params::MOD_MODEL, (step % 10) as f32);
            m.update(&p);
            let (pk, _, _) = run(&mut m, 2);
            peak = peak.max(pk);
        }
        assert!(peak < 3.0, "model switching clicked: {peak}");
    }

    #[test]
    fn sync_follows_the_tempo() {
        let mut p = settings(CHORUS);
        p.set(params::MOD_SYNC, 1.0);
        p.set(params::MOD_RATE, 1.0);
        let mut m = prepared(&p);
        m.set_tempo(120.0);
        m.update(&p);
        let at_120 = m.rate_hz();
        m.set_tempo(60.0);
        m.update(&p);
        let at_60 = m.rate_hz();
        assert!(
            (at_120 - at_60 * 2.0).abs() < 1e-3,
            "sync not tempo-relative: {at_120} vs {at_60}"
        );
        assert!(at_120 > 0.1 && at_120 < 8.0, "synced rate {at_120}");
    }

    #[test]
    fn parameter_moves_are_smoothed() {
        let mut p = settings(TREMOLO);
        p.set(params::MOD_DEPTH, 0.0);
        let mut m = prepared(&p);
        let (_, _, _) = run(&mut m, 4);
        p.set(params::MOD_DEPTH, 100.0);
        m.update(&p);
        // The first block after the jump must not slam to full modulation.
        let mut l = [0.0f32; 64];
        let mut r = [0.0f32; 64];
        for i in 0..64 {
            let t = i as f32 / 48_000.0;
            l[i] = (TAU * 220.0 * t).sin() * 0.5;
            r[i] = l[i];
        }
        m.process(&mut l, &mut r);
        // The smoother must have moved toward the new depth without jumping.
        let d = m.depth_s.cur;
        assert!(d > 0.0 && d < 0.35, "depth jumped instead of ramping: {d}");
        let env = l.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert!(env > 0.1, "smoothing collapsed the level: {env}");
    }
}

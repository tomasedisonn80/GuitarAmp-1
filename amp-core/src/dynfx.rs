//! Dynamics — noise gate, studio compressor and tape machine.
//!
//! Split into three independent blocks so the chain can place them where they
//! belong: gate at the input, compressor before the amp, tape at the very end.
//!
//! ## Owner
//! Owned by the **Dynamics** work stream.

use crate::dsp::biquad::{self, StereoBiquad};
use crate::dsp::math::{
    db_to_gain, flush, gain_to_db, map_range, ms_coef, one_pole_coef, tanh_fast, Rng,
};
use crate::dsp::smooth::Hysteresis;
use crate::params::{self, Params};

/// Input noise gate with side-chain high pass, hold and hysteresis.
///
/// The detector is stereo-linked (the louder channel opens the gate) and runs
/// off a high-passed copy of the input, so a low note does not modulate the
/// gate. Opening uses the attack time; closing uses the release time and a
/// hold counter, which is what makes a fast gate sound musical instead of
/// choppy.
#[derive(Clone, Debug)]
pub struct Gate {
    sr: f32,
    on: bool,
    thr: f32,
    floor: f32,
    att: f32,
    rel: f32,
    det_att: f32,
    det_rel: f32,
    hold: Hysteresis,
    sc: StereoBiquad,
    env: f32,
    gain: f32,
    was_on: bool,
}

impl Gate {
    /// Create the gate.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            thr: -62.0,
            floor: db_to_gain(-48.0),
            att: 0.0,
            rel: 0.0,
            det_att: 0.0,
            det_rel: 0.0,
            hold: Hysteresis::new(0),
            sc: StereoBiquad::new(),
            env: 0.0,
            gain: 1.0,
            was_on: false,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.reset();
    }

    /// Clear state. An enabled gate starts closed; a bypassed one transparent.
    pub fn reset(&mut self) {
        self.env = 0.0;
        self.gain = if self.on { 0.0 } else { 1.0 };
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
        if self.on && !self.was_on {
            // Enabling the gate starts it closed so it cannot pass a burst.
            self.gain = 0.0;
        }
        self.was_on = self.on;
        self.thr = p.get(params::GATE_THR);
        let range = p.get(params::GATE_RANGE);
        self.floor = db_to_gain(-range.max(0.0));
        self.att = one_pole_coef(p.get(params::GATE_ATTACK) * 0.001, self.sr);
        self.rel = one_pole_coef(p.get(params::GATE_RELEASE) * 0.001, self.sr);
        // A fixed, quick detector: 0.25 ms up, 25 ms down. The knob times shape
        // the audio gain, not the detector.
        self.det_att = ms_coef(0.25, self.sr);
        self.det_rel = ms_coef(25.0, self.sr);
        self.hold
            .set_hold((p.get(params::GATE_HOLD) * 0.001 * self.sr) as u32);
        self.sc
            .set(biquad::highpass(self.sr, p.get(params::GATE_SC_HP), 0.7));
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        if !self.on {
            // Fade back to unity so bypassing the gate never clicks.
            for i in 0..n {
                self.gain = flush(self.gain + (1.0 - self.gain) * 0.0005);
                l[i] *= self.gain;
                r[i] *= self.gain;
            }
            return;
        }
        // 3 dB of hysteresis: opening needs a little more level than closing.
        let open = db_to_gain(self.thr);
        let close = db_to_gain(self.thr - 3.0).min(open * 0.999);
        for i in 0..n {
            let (a, b) = self.sc.process(l[i], r[i]);
            let level = a.abs().max(b.abs());
            let c = if level > self.env {
                self.det_att
            } else {
                self.det_rel
            };
            self.env = flush(level + (self.env - level) * c);
            let want = self.hold.update(self.env, open, close);
            let target = if want { 1.0 } else { self.floor };
            let c = if target > self.gain { self.att } else { self.rel };
            self.gain = flush(target + (self.gain - target) * c);
            l[i] *= self.gain;
            r[i] *= self.gain;
        }
    }

    /// Current reduction in dB (for metering).
    pub fn reduction_db(&self) -> f32 {
        gain_to_db(self.gain)
    }
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

/// Feed-forward compressor with four voicings.
///
/// Each model bends the detector and the release curve differently: VCA is a
/// clean feed-forward compressor, FET adds a fast program-dependent release,
/// Opto is slow in both directions, and Tube rides a soft variable-mu curve
/// with a little valve colour.
#[derive(Clone, Debug)]
pub struct Comp {
    sr: f32,
    on: bool,
    model: usize,
    thr: f32,
    ratio: f32,
    mk_db: f32,
    mix: f32,
    knee: f32,
    det: StereoBiquad,
    env: f32,
    gr: f32,
    gr_coef: f32,
    att: f32,
    rel_fast: f32,
    rel_slow: f32,
    model_hp: f32,
    red_db: f32,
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
            mk_db: 0.0,
            mix: 1.0,
            knee: 2.5,
            det: StereoBiquad::new(),
            env: 0.0,
            gr: 1.0,
            gr_coef: 0.0,
            att: 0.0,
            rel_fast: 0.0,
            rel_slow: 0.0,
            model_hp: 90.0,
            red_db: 0.0,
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
        self.red_db = 0.0;
        self.det.reset();
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        0
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::COMP_ON);
        self.model = p.choice(params::COMP_MODEL).min(3);
        self.thr = p.get(params::COMP_THR);
        self.ratio = p.get(params::COMP_RATIO).max(1.0);
        self.mk_db = p.get(params::COMP_MAKEUP);
        self.mix = p.get(params::COMP_MIX) / 100.0;
        let attack_ms = p.get(params::COMP_ATTACK);
        let release_ms = p.get(params::COMP_RELEASE);
        // (attack scale, fast release scale, slow release scale, knee dB)
        let (a_scale, rf, rs, knee) = match self.model {
            0 => (1.0, 1.0, 1.0, 4.0),
            1 => (0.55, 0.8, 1.5, 2.0),
            2 => (2.5, 2.2, 3.4, 8.0),
            _ => (1.3, 1.3, 2.0, 6.0),
        };
        self.att = ms_coef((attack_ms * a_scale).max(0.01), self.sr);
        self.rel_fast = ms_coef((release_ms * rf).max(1.0), self.sr);
        self.rel_slow = ms_coef((release_ms * rs).max(1.0), self.sr);
        self.knee = knee;
        // The applied gain is smoothed over ~1 ms so the curve never steps.
        self.gr_coef = ms_coef(1.0, self.sr);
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
        let mix = self.mix;
        let mk_db = self.mk_db;
        let tube = self.model == 3;
        let n = l.len().min(r.len());
        for i in 0..n {
            let (a, b) = self.det.process(l[i], r[i]);
            // Stereo-linked: the louder channel drives the detector so the
            // stereo image never wanders.
            let level = a.abs().max(b.abs());
            let c = if level > self.env {
                self.att
            } else {
                // Program-dependent release: a big drop releases on the fast
                // time constant, the last few dB on the slow one.
                let drop = gain_to_db(self.env) - gain_to_db(level);
                if drop > 6.0 {
                    self.rel_fast
                } else {
                    self.rel_slow
                }
            };
            self.env = flush(level + (self.env - level) * c);
            let db = gain_to_db(self.env);
            let over = db - thr;
            let reduction = if over <= -knee * 0.5 {
                0.0
            } else if over >= knee * 0.5 {
                over * (1.0 - 1.0 / ratio)
            } else {
                let x = over + knee * 0.5;
                x * x / (2.0 * knee) * (1.0 - 1.0 / ratio)
            };
            let target = db_to_gain(-reduction);
            self.gr = flush(target + (self.gr - target) * self.gr_coef);
            // Auto make-up returns half of the reduction; the knob adds more.
            let g = self.gr * db_to_gain(mk_db + reduction * 0.5);
            let mut sl = l[i] * (1.0 - mix) + l[i] * g * mix;
            let mut sr_ = r[i] * (1.0 - mix) + r[i] * g * mix;
            if tube {
                // Variable-mu colour: a gentle curve that deepens with reduction.
                let d = 1.0 + reduction * 0.04;
                let inv = 1.0 / d;
                sl = tanh_fast(sl * d) * inv;
                sr_ = tanh_fast(sr_ * d) * inv;
            }
            l[i] = sl;
            r[i] = sr_;
        }
        self.red_db += (-self.reduction_db_instant() - self.red_db) * 0.01;
    }

    #[inline]
    fn reduction_db_instant(&self) -> f32 {
        gain_to_db(self.gr)
    }

    /// Current gain reduction in dB (<= 0).
    pub fn reduction_db(&self) -> f32 {
        self.reduction_db_instant()
    }
}

impl Default for Comp {
    fn default() -> Self {
        Self::new()
    }
}

/// First-order all-pass used for tape wow and flutter.
#[derive(Clone, Copy, Debug, Default)]
struct PhaseMod {
    x1: f32,
    y1: f32,
}

impl PhaseMod {
    #[inline]
    fn process(&mut self, x: f32, a: f32) -> f32 {
        let y = a * x + self.x1 - a * self.y1;
        self.x1 = x;
        self.y1 = flush(y);
        self.y1
    }

    fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }
}

/// Tape machine: record-head saturation, head bump, wow/flutter and hiss.
///
/// The transport is modelled with modulated all-passes rather than a delay
/// line, so the block adds no latency and needs no compensation in the host.
#[derive(Clone, Debug)]
pub struct Tape {
    sr: f32,
    on: bool,
    drive: f32,
    makeup: f32,
    tone: f32,
    mix: f32,
    hp_in: StereoBiquad,
    head: StereoBiquad,
    pre: StereoBiquad,
    de: StereoBiquad,
    lp: StereoBiquad,
    hp_out: StereoBiquad,
    wow_l: [PhaseMod; 2],
    wow_r: [PhaseMod; 2],
    wow_phase: f32,
    flut_phase: f32,
    env: f32,
    rng_l: Rng,
    rng_r: Rng,
    hiss: f32,
}

impl Tape {
    /// Create the tape stage.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            drive: 4.0,
            makeup: 1.0,
            tone: 5.5,
            mix: 1.0,
            hp_in: StereoBiquad::new(),
            head: StereoBiquad::new(),
            pre: StereoBiquad::new(),
            de: StereoBiquad::new(),
            lp: StereoBiquad::new(),
            hp_out: StereoBiquad::new(),
            wow_l: [PhaseMod::default(); 2],
            wow_r: [PhaseMod::default(); 2],
            wow_phase: 0.0,
            flut_phase: 0.0,
            env: 0.0,
            rng_l: Rng::new(0x7A9E_1111),
            rng_r: Rng::new(0x7A9E_2222),
            hiss: 0.0,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.hp_in.reset();
        self.head.reset();
        self.pre.reset();
        self.de.reset();
        self.lp.reset();
        self.hp_out.reset();
        for p in self.wow_l.iter_mut().chain(self.wow_r.iter_mut()) {
            p.reset();
        }
        self.wow_phase = 0.0;
        self.flut_phase = 0.0;
        self.env = 0.0;
    }

    /// Latency in samples (the transport is all-pass based, so none).
    pub fn latency(&self) -> usize {
        0
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::TAPE_ON);
        self.drive = p.get(params::TAPE_DRIVE);
        self.tone = p.get(params::TAPE_TONE);
        self.mix = p.get(params::TAPE_MIX) / 100.0;
        // Record-head gain, with a partial make-up so drive adds grit, not just level.
        let d = 1.0 + self.drive * 0.55;
        self.makeup = 1.0 / d.powf(0.65);
        let tone = (self.tone / 10.0).clamp(0.0, 1.0);
        self.hp_in.set(biquad::highpass(self.sr, 30.0, 0.7));
        // Playback head bump around 90 Hz.
        self.head
            .set(biquad::lowshelf(self.sr, 95.0, 0.8, 2.5));
        // Pre/de-emphasis around the record head.
        self.pre.set(biquad::highshelf(self.sr, 3200.0, 0.7, 3.0));
        self.de.set(biquad::highshelf(self.sr, 3200.0, 0.7, -3.0));
        self.lp.set(biquad::lowpass(
            self.sr,
            map_range(tone, 0.0, 1.0, 5500.0, 19000.0),
            0.7,
        ));
        self.hp_out.set(biquad::highpass(
            self.sr,
            map_range(tone, 0.0, 1.0, 85.0, 25.0),
            0.7,
        ));
        // Hiss: roughly -92 dBFS at low drive, rising gently with it.
        self.hiss = 2.0e-5 * (1.0 + self.drive * 0.5);
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let drive = 1.0 + self.drive * 0.55;
        let makeup = self.makeup;
        let mix = self.mix;
        let hiss = self.hiss;
        // 0.55 Hz wow and 5.9 Hz flutter, converted to per-sample phase steps.
        let wow_step = core::f32::consts::TAU * 0.55 / self.sr;
        let flut_step = core::f32::consts::TAU * 5.9 / self.sr;
        let n = l.len().min(r.len());
        for i in 0..n {
            let xl = self.hp_in.process(l[i], r[i]);
            let (xl, xr) = (xl.0, xl.1);
            let (hl, hr) = self.head.process(xl, xr);
            let (pl, pr) = self.pre.process(hl, hr);
            // Transport instability.
            self.wow_phase += wow_step;
            if self.wow_phase > core::f32::consts::TAU {
                self.wow_phase -= core::f32::consts::TAU;
            }
            self.flut_phase += flut_step;
            if self.flut_phase > core::f32::consts::TAU {
                self.flut_phase -= core::f32::consts::TAU;
            }
            let wow_a = 0.62 + 0.10 * self.wow_phase.sin();
            let flut_a = 0.35 + 0.045 * self.flut_phase.sin();
            let mut wl = self.wow_l[0].process(pl, wow_a);
            wl = self.wow_l[1].process(wl, flut_a);
            let mut wr = self.wow_r[0].process(pr, wow_a * 0.96);
            wr = self.wow_r[1].process(wr, flut_a * 0.93);

            // Record head: bias + saturation, offset removed so silence is silent.
            let bias = 0.05;
            let qb = tanh_fast(bias);
            let mut sl = (tanh_fast(wl * drive + bias) - qb) * makeup;
            let mut sr_ = (tanh_fast(wr * drive + bias) - qb) * makeup;

            let (dl, dr) = self.de.process(sl, sr_);
            let (ll, lr) = self.lp.process(dl, dr);
            let (ol, or) = self.hp_out.process(ll, lr);

            // Hiss rides the signal, so silence stays quiet.
            let level = wl.abs().max(wr.abs());
            let c = if level > self.env {
                ms_coef(1.0, self.sr)
            } else {
                ms_coef(120.0, self.sr)
            };
            self.env = flush(level + (self.env - level) * c);
            let gate = 0.12 + 0.88 * (self.env * 20.0).min(1.0);
            sl = ol + self.rng_l.next_bipolar() * hiss * gate;
            sr_ = or + self.rng_r.next_bipolar() * hiss * gate;

            l[i] = l[i] * (1.0 - mix) + sl * mix;
            r[i] = r[i] * (1.0 - mix) + sr_ * mix;
        }
    }
}

impl Default for Tape {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params_with(f: impl Fn(&mut Params)) -> Params {
        let mut p = Params::new();
        f(&mut p);
        p
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn sine(n: usize, hz: f32, amp: f32, sr: f32) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (core::f32::consts::TAU * hz * i as f32 / sr).sin())
            .collect()
    }

    #[test]
    fn gate_opens_on_signal_and_closes_on_silence() {
        let sr = 48_000.0;
        let mut g = Gate::new();
        g.prepare(sr, 256);
        g.update(&params_with(|p| {
            p.set(params::GATE_ON, 1.0);
            p.set(params::GATE_THR, -40.0);
            p.set(params::GATE_ATTACK, 1.0);
            p.set(params::GATE_HOLD, 20.0);
            p.set(params::GATE_RELEASE, 50.0);
            p.set(params::GATE_RANGE, 60.0);
        }));
        // Open: a healthy signal passes with little loss.
        let mut l = sine(4800, 220.0, 0.3, sr);
        let mut r = l.clone();
        g.process(&mut l, &mut r);
        assert!(rms(&l) > 0.15, "gate ate the signal: {}", rms(&l));
        // Silence in the tail closes it down to the floor.
        let mut l2 = vec![0.0f32; 24_000];
        let mut r2 = vec![0.0f32; 24_000];
        g.process(&mut l2, &mut r2);
        assert!(g.reduction_db() < -40.0, "meter: {}", g.reduction_db());
        let mut l3 = sine(512, 220.0, 0.003, sr);
        let mut r3 = l3.clone();
        g.process(&mut l3, &mut r3);
        assert!(rms(&l3) < 0.002, "gate stayed open: {}", rms(&l3));
    }

    #[test]
    fn gate_off_is_transparent() {
        let mut g = Gate::new();
        g.prepare(48_000.0, 256);
        g.update(&params_with(|p| p.set(params::GATE_ON, 0.0)));
        let mut l = sine(1024, 110.0, 0.2, 48_000.0);
        let orig = l.clone();
        let mut r = l.clone();
        g.process(&mut l, &mut r);
        // It fades from closed to open, so compare the tail.
        let tail = &l[900..];
        let want = &orig[900..];
        let err: f32 = tail
            .iter()
            .zip(want)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(err < 0.01, "bypass error {err}");
    }

    #[test]
    fn gate_ignores_rumble_below_the_sidechain_filter() {
        let sr = 48_000.0;
        let mut g = Gate::new();
        g.prepare(sr, 256);
        g.update(&params_with(|p| {
            p.set(params::GATE_ON, 1.0);
            p.set(params::GATE_THR, -30.0);
            p.set(params::GATE_SC_HP, 200.0);
            p.set(params::GATE_RANGE, 60.0);
            p.set(params::GATE_RELEASE, 20.0);
        }));
        // 40 Hz at -14 dBFS is above the threshold in level but below the
        // sidechain corner, so the gate must stay shut.
        let mut l = sine(9600, 40.0, 0.2, sr);
        let mut r = l.clone();
        g.process(&mut l, &mut r);
        assert!(
            rms(&l) < 0.02,
            "rumble opened the gate: {}",
            rms(&l)
        );
    }

    #[test]
    fn compressor_pulls_level_down_by_the_ratio() {
        let sr = 48_000.0;
        let mut c = Comp::new();
        c.prepare(sr, 256);
        c.update(&params_with(|p| {
            p.set(params::COMP_ON, 1.0);
            p.set(params::COMP_MODEL, 0.0);
            p.set(params::COMP_THR, -20.0);
            p.set(params::COMP_RATIO, 4.0);
            p.set(params::COMP_ATTACK, 5.0);
            p.set(params::COMP_RELEASE, 100.0);
            p.set(params::COMP_MIX, 100.0);
            p.set(params::COMP_HP, 20.0);
            p.set(params::COMP_MAKEUP, 0.0);
        }));
        // -8 dBFS input, 12 dB over the threshold: 4:1 gives ~9 dB reduction,
        // and auto make-up returns half, so expect ~4.5 dB net.
        let mut l = sine(48_000, 220.0, 0.4, sr);
        let mut r = l.clone();
        c.process(&mut l, &mut r);
        let tail = &l[24_000..];
        let db = gain_to_db(rms(tail) / 0.4 * core::f32::consts::SQRT_2);
        assert!(
            db < -2.5 && db > -9.0,
            "net level change {db} dB"
        );
        assert!(c.reduction_db() < -6.0, "meter {}", c.reduction_db());
    }

    #[test]
    fn compressor_mix_zero_is_a_wire() {
        let mut c = Comp::new();
        c.prepare(48_000.0, 64);
        c.update(&params_with(|p| {
            p.set(params::COMP_ON, 1.0);
            p.set(params::COMP_MIX, 0.0);
        }));
        let mut l = sine(512, 300.0, 0.3, 48_000.0);
        let orig = l.clone();
        let mut r = l.clone();
        c.process(&mut l, &mut r);
        assert_eq!(l, orig);
    }

    #[test]
    fn fet_attacks_faster_than_opto() {
        let sr = 48_000.0;
        let mut fet = Comp::new();
        let mut opto = Comp::new();
        fet.prepare(sr, 64);
        opto.prepare(sr, 64);
        let base = |p: &mut Params| {
            p.set(params::COMP_ON, 1.0);
            p.set(params::COMP_THR, -30.0);
            p.set(params::COMP_RATIO, 8.0);
            p.set(params::COMP_ATTACK, 20.0);
            p.set(params::COMP_RELEASE, 200.0);
            p.set(params::COMP_MAKEUP, 6.0);
        };
        fet.update(&params_with(|p| {
            base(p);
            p.set(params::COMP_MODEL, 1.0);
        }));
        opto.update(&params_with(|p| {
            base(p);
            p.set(params::COMP_MODEL, 2.0);
        }));
        let mut fl = sine(2400, 500.0, 0.5, sr);
        let mut fr = fl.clone();
        let mut ol = fl.clone();
        let mut or = fl.clone();
        fet.process(&mut fl, &mut fr);
        opto.process(&mut ol, &mut or);
        // Look at the first 10 ms: the FET has already clamped down, the opto
        // is still on its way.
        assert!(
            rms(&fl[..480]) < rms(&ol[..480]) * 0.95,
            "fet {} vs opto {}",
            rms(&fl[..480]),
            rms(&ol[..480])
        );
    }

    #[test]
    fn tape_drive_adds_harmonics_without_blowing_up() {
        let sr = 48_000.0;
        let mut t = Tape::new();
        t.prepare(sr, 256);
        t.update(&params_with(|p| {
            p.set(params::TAPE_ON, 1.0);
            p.set(params::TAPE_DRIVE, 8.0);
            p.set(params::TAPE_TONE, 7.0);
            p.set(params::TAPE_MIX, 100.0);
        }));
        let clean = sine(9600, 200.0, 0.25, sr);
        let mut l = clean.clone();
        let mut r = clean.clone();
        t.process(&mut l, &mut r);
        assert!(l.iter().all(|v| v.is_finite()));
        assert!(l.iter().fold(0.0f32, |a, b| a.max(b.abs())) < 2.0);
        // Third harmonic must rise above what a clean path would leave there.
        let thd = harmonic_level(&l[4800..], 200.0, sr, 3);
        let thd_in = harmonic_level(&clean[4800..], 200.0, sr, 3);
        assert!(thd > thd_in + 0.002, "no saturation: {thd} vs {thd_in}");
    }

    #[test]
    fn tape_mix_zero_is_transparent() {
        let mut t = Tape::new();
        t.prepare(48_000.0, 64);
        t.update(&params_with(|p| {
            p.set(params::TAPE_ON, 1.0);
            p.set(params::TAPE_MIX, 0.0);
        }));
        let mut l = sine(256, 150.0, 0.2, 48_000.0);
        let orig = l.clone();
        let mut r = l.clone();
        t.process(&mut l, &mut r);
        assert_eq!(l, orig);
    }

    #[test]
    fn tape_hiss_stays_below_the_noise_floor() {
        let mut t = Tape::new();
        t.prepare(48_000.0, 512);
        t.update(&params_with(|p| {
            p.set(params::TAPE_ON, 1.0);
            p.set(params::TAPE_DRIVE, 6.0);
            p.set(params::TAPE_MIX, 100.0);
        }));
        let mut l = vec![0.0f32; 48_000];
        let mut r = vec![0.0f32; 48_000];
        t.process(&mut l, &mut r);
        let peak = l.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        assert!(peak < 1e-3, "hiss too loud: {peak}");
        assert!(l.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn blocks_stay_finite_on_hot_input() {
        let sr = 48_000.0;
        let mut g = Gate::new();
        let mut c = Comp::new();
        let mut t = Tape::new();
        g.prepare(sr, 256);
        c.prepare(sr, 256);
        t.prepare(sr, 256);
        let p = params_with(|p| {
            p.set(params::GATE_ON, 1.0);
            p.set(params::GATE_THR, -6.0);
            p.set(params::COMP_ON, 1.0);
            p.set(params::COMP_MODEL, 3.0);
            p.set(params::COMP_RATIO, 20.0);
            p.set(params::COMP_MAKEUP, 24.0);
            p.set(params::TAPE_ON, 1.0);
            p.set(params::TAPE_DRIVE, 10.0);
        });
        g.update(&p);
        c.update(&p);
        t.update(&p);
        for _ in 0..20 {
            let mut l = sine(256, 82.0, 4.0, sr);
            let mut r = sine(256, 82.0, -4.0, sr);
            g.process(&mut l, &mut r);
            c.process(&mut l, &mut r);
            t.process(&mut l, &mut r);
            assert!(l.iter().chain(r.iter()).all(|v| v.is_finite()));
        }
    }

    /// Amplitude of harmonic `h` of `f0`, by a direct Goertzel-style correlate.
    fn harmonic_level(x: &[f32], f0: f32, sr: f32, h: u32) -> f32 {
        let w = core::f32::consts::TAU * f0 * h as f32 / sr;
        let (mut re, mut im) = (0.0f32, 0.0f32);
        for (i, v) in x.iter().enumerate() {
            let p = w * i as f32;
            re += v * p.cos();
            im += v * p.sin();
        }
        2.0 * (re * re + im * im).sqrt() / x.len() as f32
    }
}

//! Filter section — wah and the post-amp equaliser.
//!
//! ## Owner
//! Owned by the **Filters** work stream (wah + EQ).
//!
//! The wah is a resonant sweep filter with model-specific voicing, a bleed
//! path that keeps the guitar's body, and three sweep sources (pedal, LFO,
//! envelope). The EQ is a smoothed biquad chain: every coefficient change is
//! cross-faded, so turning a knob never clicks.

use crate::dsp::biquad::{self, BiquadCoefs, StereoBiquad};
use crate::dsp::math::{db_to_gain, gain_to_db, map_range, ms_coef, tanh_fast};
use crate::dsp::svf::Svf;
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

/// Per-model voicing of the wah filter.
#[derive(Clone, Copy, Debug)]
struct WahModel {
    /// Sweep bottom and top, Hz.
    lo: f32,
    hi: f32,
    /// Resonance range across the resonance knob.
    q_min: f32,
    q_max: f32,
    /// Output make-up for the resonant band.
    makeup: f32,
    /// How much unfiltered low end is blended back in.
    bleed: f32,
    /// Pre-filter grit (fuzz wah).
    grit: f32,
}

static MODELS: [WahModel; 4] = [
    // Cry Baby: vocal midrange peak, tight bottom, aggressive Q.
    WahModel {
        lo: 360.0,
        hi: 2250.0,
        q_min: 1.7,
        q_max: 7.0,
        makeup: 1.05,
        bleed: 0.16,
        grit: 0.0,
    },
    // Vox V847: brighter and a little wider, slightly softer resonance.
    WahModel {
        lo: 400.0,
        hi: 2650.0,
        q_min: 1.3,
        q_max: 5.4,
        makeup: 1.0,
        bleed: 0.11,
        grit: 0.0,
    },
    // Fuzz wah: dirtier front end, widest sweep, most resonance.
    WahModel {
        lo: 280.0,
        hi: 3000.0,
        q_min: 2.0,
        q_max: 8.5,
        makeup: 0.95,
        bleed: 0.20,
        grit: 1.0,
    },
    // Bass wah: low range, low Q and a lot of body kept in the mix.
    WahModel {
        lo: 85.0,
        hi: 1050.0,
        q_min: 1.1,
        q_max: 3.4,
        makeup: 1.1,
        bleed: 0.45,
        grit: 0.0,
    },
];

impl WahModel {
    #[inline]
    fn at(model: usize) -> Self {
        MODELS[model.min(MODELS.len() - 1)]
    }
}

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
    /// Smoothed sweep position (0..10).
    pos_s: f32,
    /// Smoothed cutoff and the last value the filters were tuned to.
    f_s: f32,
    f_last: f32,
    q_s: f32,
    makeup: f32,
    bleed: f32,
    grit: f32,
    /// Wet/dry cross-fade for click-free bypass and model changes.
    mix: f32,
    mix_target: f32,
    mix_k: f32,
    pos_k: f32,
    q_k: f32,
    f_k: f32,
    env_a: f32,
    env_r: f32,
    l: Svf,
    r: Svf,
}

impl Wah {
    /// Create the wah.
    pub fn new() -> Self {
        let m = WahModel::at(CRY_BABY);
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
            pos_s: 5.0,
            f_s: 800.0,
            f_last: 0.0,
            q_s: 4.0,
            makeup: m.makeup,
            bleed: m.bleed,
            grit: m.grit,
            mix: 0.0,
            mix_target: 0.0,
            mix_k: ms_coef(6.0, 48_000.0),
            pos_k: ms_coef(1.0, 48_000.0),
            q_k: ms_coef(8.0, 48_000.0),
            f_k: ms_coef(1.5, 48_000.0),
            env_a: ms_coef(3.0, 48_000.0),
            env_r: ms_coef(120.0, 48_000.0),
            l: Svf::new(48_000.0, 800.0, 4.0, crate::dsp::svf::SvfMode::Band),
            r: Svf::new(48_000.0, 800.0, 4.0, crate::dsp::svf::SvfMode::Band),
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.mix_k = ms_coef(6.0, self.sr);
        self.pos_k = ms_coef(1.0, self.sr);
        self.q_k = ms_coef(8.0, self.sr);
        self.f_k = ms_coef(1.5, self.sr);
        self.env_a = ms_coef(3.0, self.sr);
        self.env_r = ms_coef(120.0, self.sr);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.l.reset();
        self.r.reset();
        self.phase = 0.0;
        self.env = 0.0;
        self.pos_s = self.pos;
        self.f_last = 0.0;
        self.mix = 0.0;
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
        self.pos = p.get(params::WAH_POS).clamp(0.0, 10.0);
        self.res = p.get(params::WAH_RES).clamp(0.0, 10.0);
        self.rate = p.get(params::WAH_RATE).clamp(0.01, 40.0);
        self.depth = p.get(params::WAH_DEPTH).clamp(0.0, 10.0);
        self.sens = p.get(params::WAH_SENS);
        let m = WahModel::at(self.model);
        self.makeup = m.makeup;
        self.bleed = m.bleed;
        self.grit = m.grit;
    }

    #[inline]
    fn sweep_range(&self) -> (f32, f32) {
        let m = WahModel::at(self.model);
        (m.lo, m.hi)
    }

    /// Envelope-follower position (0..10) from the current input level.
    #[inline]
    fn envelope_pos(&mut self, x: f32) -> f32 {
        let sens = db_to_gain(self.sens);
        let target = x.abs() * sens;
        let k = if target > self.env {
            self.env_a
        } else {
            self.env_r
        };
        self.env = target + (self.env - target) * k;
        let db = gain_to_db(self.env.max(1.0e-6));
        // -48 dB .. 0 dB maps onto the whole sweep.
        ((db + 48.0) * (10.0 / 48.0)).clamp(0.0, 10.0)
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        self.mix_target = if self.on { 1.0 } else { 0.0 };
        if self.mix_target == 0.0 && self.mix < 1.0e-4 {
            if self.mix != 0.0 {
                self.mix = 0.0;
                self.l.reset();
                self.r.reset();
            }
            return;
        }
        let n = l.len().min(r.len());
        let (lo, hi) = self.sweep_range();
        let m = WahModel::at(self.model);
        let q_target = map_range(self.res, 0.0, 10.0, m.q_min, m.q_max);
        let depth = self.depth;
        let rate = self.rate;
        let mode = self.mode;
        let pedal = self.pos;
        let inc = rate / self.sr;
        for i in 0..n {
            // Fade in/out for bypass and model changes.
            self.mix = self.mix_target + (self.mix - self.mix_target) * self.mix_k;

            let target = match mode {
                AUTO => {
                    self.phase += inc;
                    if self.phase >= 1.0 {
                        self.phase -= 1.0;
                    }
                    // Smooth sine sweep, offset so depth 10 covers the range.
                    let lfo = (core::f32::consts::TAU * self.phase).sin() * 0.5 + 0.5;
                    5.0 + (lfo - 0.5) * depth
                }
                ENVELOPE => {
                    let level = 0.5 * (l[i].abs() + r[i].abs());
                    self.envelope_pos(level)
                }
                _ => pedal,
            };
            self.pos_s += (target - self.pos_s) * self.pos_k;
            self.q_s += (q_target - self.q_s) * self.q_k;

            let f = lo * (hi / lo).powf((self.pos_s / 10.0).clamp(0.0, 1.0));
            self.f_s += (f - self.f_s) * self.f_k;
            // Retune only when it matters: the TPT filter is stable, but this
            // keeps two `tan` calls per sample out of the hot loop.
            if self.f_last == 0.0 || (self.f_s - self.f_last).abs() > self.f_last * 0.002 {
                self.f_last = self.f_s;
                self.l.set(self.f_s, self.q_s, self.sr);
                // A hair of detune between channels widens the peak.
                self.r.set(self.f_s * 1.004, self.q_s, self.sr);
            }

            let xl = l[i];
            let xr = r[i];
            let (il, ir) = if self.grit > 0.0 {
                (tanh_fast(xl * 2.4) * 0.55, tanh_fast(xr * 2.4) * 0.55)
            } else {
                (xl, xr)
            };
            let (lowl, bandl, _) = self.l.process3(il);
            let (lowr, bandr, _) = self.r.process3(ir);
            let qn = 1.0 / self.q_s;
            let wl = bandl * qn * self.makeup + lowl * self.bleed;
            let wr = bandr * qn * self.makeup + lowr * self.bleed;
            let mix = self.mix;
            l[i] = xl + (wl - xl) * mix;
            r[i] = xr + (wr - xr) * mix;
        }
        if self.mix_target == 0.0 && self.mix < 1.0e-4 {
            self.mix = 0.0;
            self.l.reset();
            self.r.reset();
        }
    }
}

impl Default for Wah {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// EQ
// ---------------------------------------------------------------------------

/// Biquad section that cross-fades to new coefficients instead of stepping.
#[derive(Clone, Debug)]
struct SmoothBiquad {
    /// Currently sounding filter.
    a: StereoBiquad,
    /// Incoming filter while fading.
    b: StereoBiquad,
    last: BiquadCoefs,
    /// Samples left in the cross-fade.
    fade: u32,
    len: u32,
}

impl SmoothBiquad {
    fn new() -> Self {
        Self {
            a: StereoBiquad::new(),
            b: StereoBiquad::new(),
            last: BiquadCoefs::bypass(),
            fade: 0,
            len: 64,
        }
    }

    fn reset(&mut self) {
        self.a.reset();
        self.b.reset();
        self.fade = 0;
    }

    fn set(&mut self, c: BiquadCoefs) {
        if c == self.last {
            return;
        }
        self.last = c;
        self.b.reset();
        self.b.set(c);
        self.fade = self.len;
    }

    #[inline]
    fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        if self.fade == 0 {
            return self.a.process(l, r);
        }
        let (al, ar) = self.a.process(l, r);
        let (bl, br) = self.b.process(l, r);
        self.fade -= 1;
        let t = 1.0 - self.fade as f32 / self.len as f32;
        if self.fade == 0 {
            // The incoming filter has state now: promote it, no jump.
            core::mem::swap(&mut self.a, &mut self.b);
        }
        (al + (bl - al) * t, ar + (br - ar) * t)
    }
}

/// The post-amp equaliser: low shelf, mid peak, high shelf, high pass and low
/// pass.
#[derive(Clone, Debug)]
pub struct Eq {
    sr: f32,
    on: bool,
    low: SmoothBiquad,
    mid: SmoothBiquad,
    high: SmoothBiquad,
    hp: SmoothBiquad,
    lp: SmoothBiquad,
}

impl Eq {
    /// Create the EQ.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            low: SmoothBiquad::new(),
            mid: SmoothBiquad::new(),
            high: SmoothBiquad::new(),
            hp: SmoothBiquad::new(),
            lp: SmoothBiquad::new(),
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

    /// `true` when the EQ is enabled.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::EQ_ON);
        let nyq = self.sr * 0.45;
        let lo_f = p.get(params::EQ_LO_FREQ).clamp(30.0, nyq);
        let mid_f = p.get(params::EQ_MID_FREQ).clamp(60.0, nyq);
        let hi_f = p.get(params::EQ_HI_FREQ).clamp(400.0, nyq);
        let mid_q = p.get(params::EQ_MID_Q).clamp(0.2, 6.0);
        self.low.set(biquad::lowshelf(
            self.sr,
            lo_f,
            0.7,
            p.get(params::EQ_LO_GAIN),
        ));
        self.mid.set(biquad::peaking(
            self.sr,
            mid_f,
            mid_q,
            p.get(params::EQ_MID_GAIN),
        ));
        self.high.set(biquad::highshelf(
            self.sr,
            hi_f,
            0.7,
            p.get(params::EQ_HI_GAIN),
        ));
        self.hp.set(biquad::highpass(
            self.sr,
            p.get(params::EQ_HP).clamp(10.0, nyq),
            0.707,
        ));
        self.lp.set(biquad::lowpass(
            self.sr,
            p.get(params::EQ_LP).clamp(200.0, nyq),
            0.707,
        ));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> Params {
        Params::new()
    }

    impl Wah {
        /// Mono helper for measurements.
        fn process_one_left(&mut self, x: f32) -> f32 {
            let mut l = [x];
            let mut r = [x];
            self.process(&mut l, &mut r);
            l[0]
        }
    }

    /// Gain of a processor at `freq`, measured on a steady sine.
    fn sine_gain(f: impl FnMut(f32) -> f32, freq: f32, sr: f32) -> f32 {
        let mut f = f;
        let n = (sr * 0.35) as usize;
        let settle = n / 2;
        let mut acc = 0.0f64;
        let mut ref_acc = 0.0f64;
        for i in 0..n {
            let x = (core::f32::consts::TAU * freq * i as f32 / sr).sin() * 0.5;
            let y = f(x);
            if i >= settle {
                acc += (y * y) as f64;
                ref_acc += (x * x) as f64;
            }
        }
        if ref_acc < 1e-12 {
            return 0.0;
        }
        (acc / ref_acc).sqrt() as f32
    }

    fn wah_with(p: &Params) -> Wah {
        let mut w = Wah::new();
        w.prepare(48_000.0, 512);
        w.update(p);
        w
    }

    #[test]
    fn wah_bypass_is_transparent() {
        let p = params();
        let mut w = wah_with(&p);
        let input: Vec<f32> = (0..512).map(|i| (i as f32 * 0.13).sin() * 0.4).collect();
        let (mut l, mut r) = (input.clone(), input.clone());
        w.process(&mut l, &mut r);
        assert_eq!(l, input);
        assert_eq!(r, input);
    }

    #[test]
    fn sweep_moves_the_peak() {
        let sr = 48_000.0;
        let mut p = params();
        p.set(params::WAH_ON, 1.0);
        p.set(params::WAH_MODE, PEDAL as f32);
        p.set(params::WAH_RES, 6.0);

        p.set(params::WAH_POS, 0.0);
        let mut w = wah_with(&p);
        let low_pos_low = sine_gain(|x| w.process_one_left(x), 420.0, sr);
        let mut w = wah_with(&p);
        let low_pos_high = sine_gain(|x| w.process_one_left(x), 1600.0, sr);
        assert!(
            low_pos_low > low_pos_high * 1.8,
            "heel down: 420 Hz {low_pos_low} vs 1600 Hz {low_pos_high}"
        );

        p.set(params::WAH_POS, 10.0);
        let mut w = wah_with(&p);
        let high_pos_low = sine_gain(|x| w.process_one_left(x), 420.0, sr);
        let mut w = wah_with(&p);
        let high_pos_high = sine_gain(|x| w.process_one_left(x), 1600.0, sr);
        assert!(
            high_pos_high > high_pos_low * 1.8,
            "toe down: 1600 Hz {high_pos_high} vs 420 Hz {high_pos_low}"
        );
    }

    #[test]
    fn envelope_opens_on_loud_input() {
        let sr = 48_000.0;
        let mut p = params();
        p.set(params::WAH_ON, 1.0);
        p.set(params::WAH_MODE, ENVELOPE as f32);
        p.set(params::WAH_SENS, -6.0);
        p.set(params::WAH_RES, 5.0);

        let mut quiet = wah_with(&p);
        let q = sine_gain(|x| quiet.process_one_left(x * 0.01), 2200.0, sr);
        let mut loud = wah_with(&p);
        let l = sine_gain(|x| loud.process_one_left(x * 0.8), 2200.0, sr);
        assert!(
            l > q * 1.5,
            "loud note should open the filter: quiet {q}, loud {l}"
        );
    }

    #[test]
    fn auto_mode_sweeps() {
        let sr = 48_000.0;
        let mut p = params();
        p.set(params::WAH_ON, 1.0);
        p.set(params::WAH_MODE, AUTO as f32);
        p.set(params::WAH_RATE, 3.0);
        p.set(params::WAH_DEPTH, 10.0);
        let mut w = wah_with(&p);
        // The gain at a fixed 1.5 kHz must rise and fall with the sweep.
        let mut min = f32::MAX;
        let mut max = 0.0f32;
        let block = 1024;
        for _ in 0..24 {
            let mut l = vec![0.0f32; block];
            let mut r = vec![0.0f32; block];
            for (i, v) in l.iter_mut().enumerate() {
                *v = (core::f32::consts::TAU * 1500.0 * (i as f32) / sr).sin() * 0.4;
            }
            r.copy_from_slice(&l);
            w.process(&mut l, &mut r);
            let rms = (l.iter().map(|v| v * v).sum::<f32>() / block as f32).sqrt();
            min = min.min(rms);
            max = max.max(rms);
        }
        assert!(max > min * 1.5, "sweep barely moved: {min}..{max}");
    }

    #[test]
    fn silence_stays_silent() {
        for model in 0..4 {
            for mode in 0..3 {
                let mut p = params();
                p.set(params::WAH_ON, 1.0);
                p.set(params::WAH_MODEL, model as f32);
                p.set(params::WAH_MODE, mode as f32);
                p.set(params::WAH_RES, 10.0);
                p.set(params::WAH_DEPTH, 10.0);
                let mut w = wah_with(&p);
                let mut l = vec![0.0f32; 4096];
                let mut r = vec![0.0f32; 4096];
                w.process(&mut l, &mut r);
                let peak = l.iter().chain(r.iter()).fold(0.0f32, |a, b| a.max(b.abs()));
                assert!(peak < 1e-12, "model {model} mode {mode} leaked {peak}");
            }
        }
    }

    #[test]
    fn every_model_stays_finite() {
        for model in 0..4 {
            let mut p = params();
            p.set(params::WAH_ON, 1.0);
            p.set(params::WAH_MODEL, model as f32);
            p.set(params::WAH_RES, 10.0);
            p.set(params::WAH_POS, 10.0);
            p.set(params::WAH_SENS, 12.0);
            let mut w = wah_with(&p);
            let mut seed = 0x9e3779b9u32;
            let mut l = vec![0.0f32; 8192];
            let mut r = vec![0.0f32; 8192];
            for i in 0..8192 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let n = (seed >> 9) as f32 / (1 << 23) as f32 - 1.0;
                l[i] = n;
                r[i] = -n;
            }
            w.process(&mut l, &mut r);
            for v in l.iter().chain(r.iter()) {
                assert!(v.is_finite(), "model {model} produced {v}");
                assert!(v.abs() < 8.0, "model {model} blew up: {v}");
            }
        }
    }

    #[test]
    fn bass_wah_keeps_more_low_end() {
        let sr = 48_000.0;
        let mut p = params();
        p.set(params::WAH_ON, 1.0);
        p.set(params::WAH_POS, 0.0);
        p.set(params::WAH_MODEL, CRY_BABY as f32);
        let mut cry = wah_with(&p);
        let cry_low = sine_gain(|x| cry.process_one_left(x), 120.0, sr);
        p.set(params::WAH_MODEL, BASS_WAH as f32);
        let mut bass = wah_with(&p);
        let bass_low = sine_gain(|x| bass.process_one_left(x), 120.0, sr);
        assert!(
            bass_low > cry_low * 1.3,
            "bass wah low end {bass_low} vs cry baby {cry_low}"
        );
    }

    #[test]
    fn wah_output_level_is_in_the_right_ballpark() {
        let sr = 48_000.0;
        let mut p = params();
        p.set(params::WAH_ON, 1.0);
        p.set(params::WAH_POS, 5.0);
        p.set(params::WAH_RES, 5.0);
        let mut w = wah_with(&p);
        let g = sine_gain(|x| w.process_one_left(x), 900.0, sr);
        assert!(g > 0.35 && g < 3.0, "unity-ish expected, got {g}");
    }

    fn eq_with(p: &Params) -> Eq {
        let mut e = Eq::new();
        e.prepare(48_000.0, 512);
        e.update(p);
        e
    }

    fn eq_gain(e: &mut Eq, freq: f32) -> f32 {
        let sr = 48_000.0;
        sine_gain(
            |x| {
                let mut l = [x];
                let mut r = [x];
                e.process(&mut l, &mut r);
                l[0]
            },
            freq,
            sr,
        )
    }

    #[test]
    fn eq_bypass_is_bit_transparent() {
        let p = params();
        let mut e = eq_with(&p);
        let input: Vec<f32> = (0..512).map(|i| (i as f32 * 0.31).cos() * 0.3).collect();
        let (mut l, mut r) = (input.clone(), input.clone());
        e.process(&mut l, &mut r);
        assert_eq!(l, input);
        assert_eq!(r, input);
    }

    #[test]
    fn eq_bands_do_what_they_say() {
        let mut p = params();
        p.set(params::EQ_ON, 1.0);
        p.set(params::EQ_HP, 20.0);
        p.set(params::EQ_LP, 20_000.0);
        p.set(params::EQ_LO_GAIN, 12.0);
        p.set(params::EQ_LO_FREQ, 100.0);
        let mut e = eq_with(&p);
        assert!(eq_gain(&mut e, 80.0) > 1.6, "low shelf should boost 80 Hz");
        assert!(
            (eq_gain(&mut e, 4000.0) - 1.0).abs() < 0.2,
            "low shelf should leave 4 kHz alone"
        );

        let mut p = params();
        p.set(params::EQ_ON, 1.0);
        p.set(params::EQ_HP, 20.0);
        p.set(params::EQ_LP, 20_000.0);
        p.set(params::EQ_MID_GAIN, 12.0);
        p.set(params::EQ_MID_FREQ, 1000.0);
        p.set(params::EQ_MID_Q, 1.5);
        let mut e = eq_with(&p);
        assert!(eq_gain(&mut e, 1000.0) > 2.5, "mid peak at 1 kHz");
        assert!(
            (eq_gain(&mut e, 120.0) - 1.0).abs() < 0.3,
            "mid peak leaves 120 Hz alone"
        );

        let mut p = params();
        p.set(params::EQ_ON, 1.0);
        p.set(params::EQ_HP, 20.0);
        p.set(params::EQ_LP, 20_000.0);
        p.set(params::EQ_HI_GAIN, 12.0);
        p.set(params::EQ_HI_FREQ, 6000.0);
        let mut e = eq_with(&p);
        assert!(eq_gain(&mut e, 10_000.0) > 1.8, "high shelf at 10 kHz");
    }

    #[test]
    fn eq_is_flat_at_neutral_settings() {
        let mut p = params();
        p.set(params::EQ_ON, 1.0);
        p.set(params::EQ_HP, 20.0);
        p.set(params::EQ_LP, 20_000.0);
        let mut e = eq_with(&p);
        let g = eq_gain(&mut e, 1000.0);
        assert!((g - 1.0).abs() < 0.05, "neutral EQ gain {g}");
        let g = eq_gain(&mut e, 300.0);
        assert!((g - 1.0).abs() < 0.05, "neutral EQ low gain {g}");
    }

    #[test]
    fn eq_survives_extremes() {
        let mut p = params();
        p.set(params::EQ_ON, 1.0);
        p.set(params::EQ_LO_GAIN, 15.0);
        p.set(params::EQ_MID_GAIN, -15.0);
        p.set(params::EQ_MID_Q, 6.0);
        p.set(params::EQ_HI_GAIN, 15.0);
        p.set(params::EQ_HP, 300.0);
        p.set(params::EQ_LP, 3000.0);
        let mut e = eq_with(&p);
        let mut l = vec![0.0f32; 8192];
        let mut r = vec![0.0f32; 8192];
        for i in 0..8192 {
            l[i] = ((i as f32) * 0.7).sin() * 0.9;
            r[i] = ((i as f32) * 0.31).cos() * 0.9;
        }
        e.process(&mut l, &mut r);
        for v in l.iter().chain(r.iter()) {
            assert!(v.is_finite(), "EQ produced {v}");
            assert!(v.abs() < 20.0, "EQ ran away: {v}");
        }
    }

    #[test]
    fn eq_change_is_click_free() {
        // Move the mid band by 12 dB while a quiet DC-ish signal runs; the
        // cross-fade must keep every step far below a full-scale click.
        let mut p = params();
        p.set(params::EQ_ON, 1.0);
        p.set(params::EQ_HP, 20.0);
        p.set(params::EQ_LP, 20_000.0);
        let mut e = eq_with(&p);
        let n = 4096;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            if i == 1024 {
                p.set(params::EQ_MID_GAIN, 12.0);
                p.set(params::EQ_MID_FREQ, 800.0);
                e.update(&p);
            }
            let x = 0.1 * (i as f32 * 0.05).sin();
            let mut l = [x];
            let mut r = [x];
            e.process(&mut l, &mut r);
            out.push(l[0]);
        }
        let mut max_step = 0.0f32;
        for w in out.windows(2) {
            max_step = max_step.max((w[1] - w[0]).abs());
        }
        assert!(max_step < 0.05, "EQ change clicked: step {max_step}");
    }
}


//! Delay section — six engines from clean digital to tape echo and ping-pong.
//!
//! All six share one time base and one feedback/latency structure, but each has
//! its own feedback path: the digital model limits and damps, the analog model
//! darkens progressively and adds BBD noise, the tape model adds wow/flutter,
//! head bump and saturation, the ping-pong model cross-feeds, the dual model
//! runs two times and the filtered model sweeps a resonant filter inside the
//! loop.
//!
//! Time changes glide (tape-style pitch slide) instead of jumping, and a fixed
//! gentle ducking keeps the repeats out of the way of what is being played.
//!
//! ## Owner
//! Owned by the **Time FX** work stream.

use crate::dsp::biquad::{self, StereoBiquad};
use crate::dsp::delay::DelayLine;
use crate::dsp::math::{clamp, flush, map_range, ms_coef, soft_clip, tanh_fast, TAU};
use crate::dsp::noise::Noise;
use crate::dsp::smooth::Smoother;
use crate::dsp::svf::{Svf, SvfMode};
use crate::params::{self, lists, Params};

/// Digital delay.
pub const DIGITAL: usize = 0;
/// Analog (BBD-flavoured) delay.
pub const ANALOG: usize = 1;
/// Tape echo.
pub const TAPE: usize = 2;
/// Ping-pong.
pub const PINGPONG: usize = 3;
/// Dual-tap.
pub const DUAL: usize = 4;
/// Filtered delay.
pub const FILTERED: usize = 5;

/// Beats per note division, for tempo sync.
fn note_beats(index: usize) -> f32 {
    match index {
        0 => 0.125,     // 1/32
        1 => 1.0 / 6.0, // 1/16T
        2 => 0.25,      // 1/16
        3 => 1.0 / 3.0, // 1/8T
        4 => 0.375,     // 1/16D
        5 => 0.5,       // 1/8
        6 => 2.0 / 3.0, // 1/4T
        7 => 0.75,      // 1/8D
        8 => 1.0,       // 1/4
        9 => 2.0,       // 1/2
        _ => 4.0,       // 1/1
    }
}

/// Gentle soft limit used inside the digital feedback loop: transparent below
/// unity, progressively compressed above it so self-oscillation cannot run
/// away.
#[inline]
fn limit(x: f32) -> f32 {
    if x.abs() > 0.9 {
        soft_clip(x * 1.05) * 0.98
    } else {
        x
    }
}

/// The delay block.
#[derive(Clone, Debug)]
pub struct Delay {
    sr: f32,
    on: bool,
    model: usize,
    time_ms: f32,
    sync: bool,
    note: usize,
    feedback: f32,
    tone: f32,
    modulation: f32,
    mix: f32,
    widen: f32,
    tempo: f32,

    dl: DelayLine,
    dr: DelayLine,
    /// Feedback damping (low pass) and DC blocking (high pass).
    tone_l: StereoBiquad,
    tone_hp: StereoBiquad,
    /// Tape head bump / analog body resonance.
    bump: StereoBiquad,
    /// Resonant sweep inside the filtered model's loop.
    sweep_l: Svf,
    sweep_r: Svf,

    /// One-pole states for the model-specific damping.
    damp_l: f32,
    damp_r: f32,
    hp_l: f32,
    hp_r: f32,

    fb_l: f32,
    fb_r: f32,
    mod_phase: f32,
    mod_phase2: f32,
    drift_phase: f32,
    wow: f32,
    flutter: f32,
    duck_env: f32,
    duck_gain: f32,
    delay_samples: f32,
    delay_samples_r: f32,

    /// Gliding delay times.
    time_l: Smoother,
    time_r: Smoother,
    /// Smoothed feedback and mix so automation cannot zipper.
    fb_s: Smoother,
    mix_s: Smoother,
    /// `false` until the first `update`, so the first time value snaps.
    primed: bool,
    /// Noise sources for BBD/tape character (decorrelated per channel).
    noise_l: Noise,
    noise_r: Noise,
    /// Sample counter for the slow filter sweep.
    tick: u32,
}

impl Delay {
    /// Create the block.
    pub fn new() -> Self {
        let mut d = Self {
            sr: 48_000.0,
            on: false,
            model: ANALOG,
            time_ms: 380.0,
            sync: false,
            note: 5,
            feedback: 0.35,
            tone: 0.6,
            modulation: 0.18,
            mix: 0.25,
            widen: 0.6,
            tempo: 120.0,
            dl: DelayLine::new(96_000),
            dr: DelayLine::new(96_000),
            tone_l: StereoBiquad::new(),
            tone_hp: StereoBiquad::new(),
            bump: StereoBiquad::new(),
            sweep_l: Svf::new(48_000.0, 1200.0, 1.6, SvfMode::Low),
            sweep_r: Svf::new(48_000.0, 1200.0, 1.6, SvfMode::Low),
            damp_l: 0.0,
            damp_r: 0.0,
            hp_l: 0.0,
            hp_r: 0.0,
            fb_l: 0.0,
            fb_r: 0.0,
            mod_phase: 0.0,
            mod_phase2: 0.33,
            drift_phase: 0.0,
            wow: 0.0,
            flutter: 0.0,
            duck_env: 0.0,
            duck_gain: 1.0,
            delay_samples: 0.0,
            delay_samples_r: 0.0,
            time_l: Smoother::new(1.0),
            time_r: Smoother::new(1.0),
            fb_s: Smoother::new(0.35),
            mix_s: Smoother::new(0.25),
            primed: false,
            noise_l: Noise::new(0x51ed_2701),
            noise_r: Noise::new(0x1b3f_7ac9),
            tick: 0,
        };
        d.set_rates(48_000.0);
        d
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.dl.prepare((self.sr * 2.2) as usize);
        self.dr.prepare((self.sr * 2.2) as usize);
        self.set_rates(self.sr);
        self.primed = false;
        self.reset();
    }

    fn set_rates(&mut self, sr: f32) {
        self.time_l.set_time(self.glide_ms(), sr);
        self.time_r.set_time(self.glide_ms(), sr);
        self.fb_s.set_time(15.0, sr);
        self.mix_s.set_time(15.0, sr);
        self.sweep_l.set(1200.0, 1.6, sr);
        self.sweep_r.set(1200.0, 1.6, sr);
    }

    /// Time-change glide in milliseconds, by model.
    fn glide_ms(&self) -> f32 {
        match self.model {
            TAPE => 220.0,
            ANALOG => 130.0,
            DUAL => 80.0,
            FILTERED => 90.0,
            _ => 40.0,
        }
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.dl.reset();
        self.dr.reset();
        self.tone_l.reset();
        self.tone_hp.reset();
        self.bump.reset();
        self.sweep_l.reset();
        self.sweep_r.reset();
        self.fb_l = 0.0;
        self.fb_r = 0.0;
        self.damp_l = 0.0;
        self.damp_r = 0.0;
        self.hp_l = 0.0;
        self.hp_r = 0.0;
        self.mod_phase = 0.0;
        self.mod_phase2 = 0.33;
        self.drift_phase = 0.0;
        self.duck_env = 0.0;
        self.duck_gain = 1.0;
        self.tick = 0;
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        0
    }

    /// `true` when the block is enabled.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Host tempo for synced times.
    pub fn set_tempo(&mut self, bpm: f32) {
        self.tempo = clamp(bpm, 20.0, 300.0);
        if self.sync {
            let seconds = note_beats(self.note) * 60.0 / self.tempo;
            let samples = (seconds * self.sr).clamp(1.0, self.sr * 2.0);
            self.delay_samples = samples;
            self.time_l.set_target(samples);
            self.time_r.set_target(self.dual_time(samples));
        }
    }

    /// Second tap time for the dual model.
    fn dual_time(&self, samples: f32) -> f32 {
        (samples * 1.5).min(self.sr * 2.0)
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::DLY_ON);
        self.model = p.choice(params::DLY_MODEL).min(lists::DLY_MODELS.len() - 1);
        self.time_ms = p.get(params::DLY_TIME);
        self.sync = p.on(params::DLY_SYNC);
        self.note = p.choice(params::DLY_NOTE);
        self.feedback = p.get(params::DLY_FB) / 100.0;
        self.tone = p.get(params::DLY_TONE) / 10.0;
        self.modulation = p.get(params::DLY_MOD) / 100.0;
        self.mix = p.get(params::DLY_MIX) / 100.0;
        self.widen = p.get(params::DLY_WIDEN) / 100.0;

        let seconds = if self.sync {
            note_beats(self.note) * 60.0 / self.tempo
        } else {
            self.time_ms * 0.001
        };
        let samples = (seconds * self.sr).clamp(1.0, self.sr * 2.0);
        self.delay_samples = samples;
        self.delay_samples_r = if self.model == DUAL {
            self.dual_time(samples)
        } else {
            samples
        };
        if self.primed {
            self.time_l.set_target(self.delay_samples);
            self.time_r.set_target(self.delay_samples_r);
        } else {
            self.time_l.set_immediate(self.delay_samples);
            self.time_r.set_immediate(self.delay_samples_r);
            self.fb_s.set_immediate(self.feedback);
            self.mix_s.set_immediate(self.mix);
            self.primed = true;
        }
        self.time_l.set_time(self.glide_ms(), self.sr);
        self.time_r.set_time(self.glide_ms(), self.sr);
        self.fb_s.set_target(self.feedback);
        self.mix_s.set_target(self.mix);

        // Feedback damping: dark at 0, open at 10.
        let lp_hz = map_range(self.tone, 0.0, 1.0, 700.0, 14_000.0);
        let model_lp = match self.model {
            ANALOG => lp_hz * 0.42,
            TAPE => lp_hz * 0.55,
            FILTERED => 18_000.0,
            _ => lp_hz,
        };
        self.tone_l.set(biquad::lowpass(self.sr, model_lp.max(400.0), 0.7));

        let hp_hz = match self.model {
            ANALOG => 45.0,
            TAPE => 30.0,
            FILTERED => 60.0,
            _ => 22.0,
        };
        self.tone_hp.set(biquad::highpass(self.sr, hp_hz, 0.7));

        // Tape head bump and analog body.
        match self.model {
            TAPE => self
                .bump
                .set(biquad::peaking(self.sr, 95.0, 0.9, 3.5 + self.tone * 1.5)),
            ANALOG => self
                .bump
                .set(biquad::lowshelf(self.sr, 130.0, 0.7, 1.5)),
            _ => self.bump.set(biquad::BiquadCoefs::bypass()),
        }
    }

    /// Push one sample into a delay line with a soft ceiling.
    #[inline]
    fn push(line: &mut DelayLine, x: f32) {
        line.push(clamp(flush(x), -4.0, 4.0));
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let n = l.len().min(r.len());
        let model = self.model;
        let mod_amt = self.modulation;
        let tone = self.tone;
        let widen = self.widen;
        let out_trim = match model {
            ANALOG => 0.92,
            TAPE => 0.88,
            DUAL => 0.9,
            PINGPONG => 1.0,
            FILTERED => 0.9,
            _ => 1.0,
        };
        let wow_rate = 0.62;
        let flutter_rate = 5.9;
        let drift_rate = 0.071;

        // One-pole coefficients.
        let damp_coef = (TAU * 9_000.0 / self.sr).min(1.0);
        let analog_coef = (TAU * map_range(tone, 0.0, 1.0, 1_600.0, 4_200.0) / self.sr).min(1.0);
        let tape_coef = (TAU * map_range(tone, 0.0, 1.0, 3_200.0, 7_500.0) / self.sr).min(1.0);
        let hp_coef = (TAU * 24.0 / self.sr).min(1.0);
        let duck_atk = ms_coef(8.0, self.sr);
        let duck_rel = ms_coef(260.0, self.sr);

        for i in 0..n {
            let dry_l = l[i];
            let dry_r = r[i];

            self.mod_phase += wow_rate / self.sr;
            if self.mod_phase >= 1.0 {
                self.mod_phase -= 1.0;
            }
            self.mod_phase2 += flutter_rate / self.sr;
            if self.mod_phase2 >= 1.0 {
                self.mod_phase2 -= 1.0;
            }
            self.drift_phase += drift_rate / self.sr;
            if self.drift_phase >= 1.0 {
                self.drift_phase -= 1.0;
            }
            self.wow = (TAU * self.mod_phase).sin();
            self.flutter = (TAU * self.mod_phase2).sin();
            let drift = (TAU * self.drift_phase).sin();

            // Time base, including the model's own instability.
            let tl = self.time_l.next().max(1.0);
            let tr = self.time_r.next().max(1.0);
            let (wob_l, wob_r) = match model {
                TAPE => (
                    1.0 + (self.wow * 0.0035 + self.flutter * 0.0012) * (0.35 + mod_amt * 0.65) * 12.0,
                    1.0 + (self.wow * 0.0031 - self.flutter * 0.0010) * (0.35 + mod_amt * 0.65) * 12.0,
                ),
                ANALOG => (
                    1.0 + (self.wow * 0.0009 + drift * 0.0004) * (0.3 + mod_amt) * 8.0,
                    1.0 + (self.wow * 0.0008 - drift * 0.0004) * (0.3 + mod_amt) * 8.0,
                ),
                DUAL => (
                    1.0 + self.wow * 0.0005 * mod_amt * 6.0,
                    1.0 - self.wow * 0.0005 * mod_amt * 6.0,
                ),
                _ => (
                    1.0 + self.wow * 0.0004 * mod_amt * 6.0,
                    1.0 + self.wow * 0.0004 * mod_amt * 6.0,
                ),
            };
            let d_l = (tl * wob_l).max(1.0);
            let d_r = (tr * wob_r).max(1.0);

            let mut wl = self.dl.read_cubic(d_l);
            let mut wr = self.dr.read_cubic(d_r);

            // Noise injected once per repeat, not per sample (it is scaled by
            // the feedback amount below).
            let nl = self.noise_l.white();
            let nr = self.noise_r.white();

            match model {
                DIGITAL | PINGPONG | DUAL => {
                    // Gentle HF damping and a soft limiter in the loop.
                    self.damp_l = flush(self.damp_l + damp_coef * (wl - self.damp_l));
                    self.damp_r = flush(self.damp_r + damp_coef * (wr - self.damp_r));
                    wl = self.damp_l;
                    wr = self.damp_r;
                    wl = limit(wl);
                    wr = limit(wr);
                }
                ANALOG => {
                    // BBD: progressive darkening, companding, hiss.
                    self.damp_l = flush(self.damp_l + analog_coef * (wl - self.damp_l));
                    self.damp_r = flush(self.damp_r + analog_coef * (wr - self.damp_r));
                    let (bl, br) = self.bump.process(self.damp_l, self.damp_r);
                    wl = tanh_fast(bl * 1.35) * 0.82;
                    wr = tanh_fast(br * 1.35) * 0.82;
                    wl += nl * 0.00045;
                    wr += nr * 0.00045;
                }
                TAPE => {
                    // WoW/flutter lives in the read offset; here the head bump,
                    // saturation and hiss.
                    let (bl, br) = self.bump.process(wl, wr);
                    self.damp_l = flush(self.damp_l + tape_coef * (bl - self.damp_l));
                    self.damp_r = flush(self.damp_r + tape_coef * (br - self.damp_r));
                    wl = tanh_fast(self.damp_l * 1.15) * 0.9;
                    wr = tanh_fast(self.damp_r * 1.15) * 0.9;
                    wl += nl * 0.00028;
                    wr += nr * 0.00028;
                }
                FILTERED => {
                    // Resonant sweep inside the loop.
                    self.tick = self.tick.wrapping_add(1);
                    if self.tick % 16 == 0 {
                        let lfo = (TAU * self.tick as f32 / self.sr * 0.09).sin();
                        let base = map_range(tone, 0.0, 1.0, 220.0, 1_800.0);
                        let fc = (base * (1.0 + 0.55 * lfo * (0.3 + mod_amt))).clamp(90.0, 6_000.0);
                        let q = 1.0 + tone * 1.6;
                        self.sweep_l.set(fc, q, self.sr);
                        self.sweep_r.set(fc * 1.06, q, self.sr);
                    }
                    wl = limit(self.sweep_l.process(wl) * 0.9);
                    wr = limit(self.sweep_r.process(wr) * 0.9);
                }
                _ => {}
            }

            // DC blocking in the loop (keeps long feedback free of rumble).
            self.hp_l = flush(self.hp_l + hp_coef * (wl - self.hp_l));
            self.hp_r = flush(self.hp_r + hp_coef * (wr - self.hp_r));
            wl -= self.hp_l;
            wr -= self.hp_r;
            let (fl, fr) = self.tone_hp.process(wl, wr);
            wl = fl;
            wr = fr;

            // Stereo width: 0 = mono return, 1 = as recorded.
            let mid = (wl + wr) * 0.5;
            wl = wl * widen + mid * (1.0 - widen);
            wr = wr * widen + mid * (1.0 - widen);

            // Feedback into the lines.
            let fb = self.fb_s.next().clamp(0.0, 1.12);
            let fbl = wl * fb;
            let fbr = wr * fb;
            match model {
                PINGPONG => {
                    // Classical ping-pong: one summed input, cross-fed lines.
                    let mono = (dry_l + dry_r) * 0.5;
                    Self::push(&mut self.dl, mono + fbr);
                    Self::push(&mut self.dr, fbl);
                }
                _ => {
                    Self::push(&mut self.dl, dry_l + fbl);
                    Self::push(&mut self.dr, dry_r + fbr);
                }
            }
            self.fb_l = flush(fbl);
            self.fb_r = flush(fbr);

            // Ducking: Repeats step back while the dry signal is loud.
            let peak = dry_l.abs().max(dry_r.abs());
            let coef = if peak > self.duck_env { duck_atk } else { duck_rel };
            self.duck_env = flush(self.duck_env + coef * (peak - self.duck_env));
            let target = 1.0 - 0.32 * clamp(self.duck_env * 1.4, 0.0, 1.0);
            self.duck_gain = flush(self.duck_gain + 0.002 * (target - self.duck_gain));

            let m = self.mix_s.next().clamp(0.0, 1.0);
            let w = m * out_trim * self.duck_gain;
            l[i] = dry_l * (1.0 - m) + wl * w;
            r[i] = dry_r * (1.0 - m) + wr * w;
        }
    }
}

impl Default for Delay {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(model: usize, time_ms: f32, fb: f32, mix: f32) -> Params {
        let mut p = Params::new();
        p.set(params::DLY_ON, 1.0);
        p.set(params::DLY_MODEL, model as f32);
        p.set(params::DLY_TIME, time_ms);
        p.set(params::DLY_FB, fb);
        p.set(params::DLY_MIX, mix);
        p.set(params::DLY_TONE, 10.0);
        p.set(params::DLY_MOD, 0.0);
        p.set(params::DLY_SYNC, 0.0);
        p.set(params::DLY_WIDEN, 100.0);
        p
    }

    fn make(model: usize, time_ms: f32, fb: f32, mix: f32) -> (Delay, Params) {
        let mut d = Delay::new();
        d.prepare(48_000.0, 512);
        let p = params(model, time_ms, fb, mix);
        d.update(&p);
        (d, p)
    }

    fn run(d: &mut Delay, l: &mut [f32], r: &mut [f32]) {
        for (cl, cr) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
            d.process(cl, cr);
        }
    }

    fn impulse_response(model: usize, time_ms: f32, fb: f32, len: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut d, _) = make(model, time_ms, fb, 100.0);
        let mut l = vec![0.0f32; len];
        let r = vec![0.0f32; len];
        l[0] = 1.0;
        let mut r2 = r;
        r2[0] = 1.0;
        run(&mut d, &mut l, &mut r2);
        (l, r2)
    }

    fn argmax(v: &[f32], from: usize, to: usize) -> usize {
        let mut best = from;
        for i in from..to.min(v.len()) {
            if v[i].abs() > v[best].abs() {
                best = i;
            }
        }
        best
    }

    #[test]
    fn bypass_is_bit_transparent() {
        let (mut d, mut p) = make(DIGITAL, 100.0, 40.0, 50.0);
        p.set(params::DLY_ON, 0.0);
        d.update(&p);
        let mut l: Vec<f32> = (0..512).map(|i| (i as f32 * 0.1).sin()).collect();
        let orig = l.clone();
        let mut r = l.clone();
        run(&mut d, &mut l, &mut r);
        assert_eq!(l, orig);
    }

    #[test]
    fn digital_echo_lands_on_the_beat() {
        let (l, _) = impulse_response(DIGITAL, 100.0, 0.0, 12_000);
        let peak = argmax(&l, 0, l.len());
        assert!(
            (peak as i32 - 4800).abs() <= 3,
            "echo at {peak}, expected 4800"
        );
        assert!(l[peak] > 0.5, "echo too quiet: {}", l[peak]);
    }

    #[test]
    fn feedback_produces_decaying_repeats() {
        let (l, _) = impulse_response(DIGITAL, 100.0, 55.0, 30_000);
        let e1 = l[argmax(&l, 4700, 4900)].abs();
        let e2 = l[argmax(&l, 9500, 9700)].abs();
        let e3 = l[argmax(&l, 14_300, 14_500)].abs();
        assert!(e1 > e2 && e2 > e3, "repeats {e1} {e2} {e3}");
        assert!(e3 > 1e-3, "third repeat vanished: {e3}");
    }

    #[test]
    fn pingpong_alternates_channels() {
        let (l, r) = impulse_response(PINGPONG, 100.0, 60.0, 30_000);
        // First repeat hard left, second hard right, third left again.
        let a = l[argmax(&l, 4700, 4900)].abs().max(r[argmax(&r, 4700, 4900)].abs());
        let b = l[argmax(&l, 9500, 9700)].abs().max(r[argmax(&r, 9500, 9700)].abs());
        assert!(a > 0.5 && b > 0.2, "repeats {a} {b}");
        assert!(
            l[argmax(&l, 4700, 4900)].abs() > r[argmax(&r, 4700, 4900)].abs() * 4.0,
            "first repeat should be left"
        );
        assert!(
            r[argmax(&r, 9500, 9700)].abs() > l[argmax(&l, 9500, 9700)].abs() * 4.0,
            "second repeat should be right"
        );
    }

    #[test]
    fn dual_model_has_two_times() {
        let (l, r) = impulse_response(DUAL, 100.0, 0.0, 12_000);
        let pl = argmax(&l, 0, l.len());
        let pr = argmax(&r, 0, r.len());
        assert!((pl as i32 - 4800).abs() <= 3, "left at {pl}");
        assert!((pr as i32 - 7200).abs() <= 3, "right at {pr}");
    }

    #[test]
    fn tape_wobbles_the_repeat_time() {
        // Two impulses, one second apart: their echoes must not land at the
        // same offset because the tape speed is modulated.
        let (mut d, _) = make(TAPE, 100.0, 0.0, 100.0);
        let mut l = vec![0.0f32; 96_000];
        let mut r = vec![0.0f32; 96_000];
        l[0] = 1.0;
        r[0] = 1.0;
        l[48_000] = 1.0;
        r[48_000] = 1.0;
        run(&mut d, &mut l, &mut r);
        let e1 = argmax(&l, 4700, 5000);
        let e2 = argmax(&l, 52_500, 53_500);
        let off1 = e1 as i32 - 4800;
        let off2 = (e2 as i32 - 48_000) - 4800;
        assert!(
            (off1 - off2).abs() > 3,
            "tape echo offsets identical ({off1} vs {off2})"
        );
    }

    #[test]
    fn filtered_model_is_darker_than_digital() {
        fn zcr(x: &[f32]) -> usize {
            x.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
        }
        let mut seed = 12345u32;
        let noise: Vec<f32> = (0..48_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((seed >> 9) as f32 / (1 << 23) as f32) - 1.0
            })
            .collect();
        let mut out = Vec::new();
        for model in [DIGITAL, FILTERED] {
            let (mut d, mut p) = make(model, 60.0, 0.0, 100.0);
            p.set(params::DLY_TONE, 6.0);
            d.update(&p);
            let mut l = noise.clone();
            let mut r = noise.clone();
            run(&mut d, &mut l, &mut r);
            out.push(zcr(&l[20_000..]));
        }
        assert!(
            out[1] < out[0] * 2 / 3,
            "filtered zcr {} vs digital {}",
            out[1],
            out[0]
        );
    }

    #[test]
    fn maximum_feedback_stays_bounded() {
        let (l, r) = impulse_response(ANALOG, 60.0, 110.0, 48_000 * 4);
        let peak = l
            .iter()
            .chain(r.iter())
            .fold(0.0f32, |a, b| a.max(b.abs()));
        assert!(peak.is_finite(), "feedback went non-finite");
        assert!(peak < 12.0, "feedback ran away: {peak}");
    }

    #[test]
    fn time_changes_glide_without_a_click() {
        let (mut d, mut p) = make(TAPE, 400.0, 40.0, 60.0);
        let n = 96_000;
        let mut l: Vec<f32> = (0..n)
            .map(|i| (TAU * 220.0 * i as f32 / 48_000.0).sin() * 0.4)
            .collect();
        let mut r = l.clone();
        for i in 0..n {
            if i == 24_000 {
                p.set(params::DLY_TIME, 90.0);
                d.update(&p);
            }
            d.process(&mut l[i..i + 1], &mut r[i..i + 1]);
        }
        let max_jump = l
            .windows(2)
            .skip(23_900)
            .take(1_000)
            .fold(0.0f32, |a, w| a.max((w[1] - w[0]).abs()));
        assert!(max_jump < 0.35, "time change clicked: jump {max_jump}");
    }

    #[test]
    fn ducking_lets_the_echo_return_after_playing_stops() {
        let (mut d, _) = make(DIGITAL, 200.0, 0.0, 100.0);
        let n = 96_000;
        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        // A loud burst from 0 to 400 ms, then silence.
        for i in 0..(48_000 * 4 / 10) {
            let v = (TAU * 220.0 * i as f32 / 48_000.0).sin() * 0.9;
            l[i] = v;
            r[i] = v;
        }
        run(&mut d, &mut l, &mut r);
        // The 200 ms echo of the burst's start arrives at ~9600 and is ducked;
        // the echo of its end arrives at ~28 000 sfter the input stopped, when
        // the ducking envelope has released.
        let during = l[9_700..10_200].iter().fold(0.0f32, |a, b| a.max(b.abs()));
        let after = l[27_500..28_500].iter().fold(0.0f32, |a, b| a.max(b.abs()));
        assert!(during > 0.01, "echo missing during burst: {during}");
        assert!(
            after > during * 1.12,
            "ducking did not release: during {during}, after {after}"
        );
    }

    #[test]
    fn tail_decays_after_the_input_stops() {
        let (l, r) = impulse_response(DIGITAL, 100.0, 45.0, 48_000 * 4);
        let early = l[10_000..30_000].iter().fold(0.0f32, |a, b| a.max(b.abs()));
        let late = l[150_000..].iter().fold(0.0f32, |a, b| a.max(b.abs()));
        assert!(early > 1e-3, "no tail: {early}");
        assert!(late < 1e-4, "tail never dies: {late}");
        assert!(r[150_000..].iter().all(|v| v.is_finite()));
    }

    #[test]
    fn synced_time_follows_tempo() {
        let (mut d, mut p) = make(ANALOG, 100.0, 30.0, 100.0);
        p.set(params::DLY_SYNC, 1.0);
        p.set(params::DLY_NOTE, 5.0); // 1/8
        d.update(&p);
        d.set_tempo(120.0);
        let at120 = d.delay_samples;
        d.set_tempo(90.0);
        let at90 = d.delay_samples;
        // One beat is 0.5 s at 120 BPM, an eighth note is half a beat: 12 000
        // samples at 48 kHz.
        assert!((at120 - 12_000.0).abs() < 10.0, "1/8 at 120 = {at120}");
        assert!(at90 > at120 * 1.3, "slower tempo should lengthen: {at90}");
    }

    #[test]
    fn every_model_stays_finite_on_noise() {
        let mut seed = 999u32;
        for model in 0..lists::DLY_MODELS.len() {
            let (mut d, _) = make(model, 90.0, 75.0, 40.0);
            let mut l: Vec<f32> = (0..24_000)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    ((seed >> 8) as f32 / (1 << 24) as f32) - 0.5
                })
                .collect();
            let mut r = l.clone();
            run(&mut d, &mut l, &mut r);
            assert!(l.iter().all(|v| v.is_finite()), "model {model} produced NaN");
            assert!(
                l.iter().chain(r.iter()).all(|v| v.abs() < 8.0),
                "model {model} ran away"
            );
        }
    }
}

//! Delay section — six engines from clean digital to tape echo and ping-pong.
//!
//! ## Owner
//! Owned by the **Time FX** work stream.

use crate::dsp::biquad::{self, StereoBiquad};
use crate::dsp::delay::DelayLine;
use crate::dsp::math::{clamp, flush, map_range, tanh_fast, TAU};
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

/// Seconds per note value at 120 BPM for the sync table.
fn note_beats(index: usize) -> f32 {
    match index {
        0 => 0.125, // 1/32
        1 => 1.0 / 6.0, // 1/16T
        2 => 0.25,  // 1/16
        3 => 1.0 / 3.0, // 1/8T
        4 => 0.375, // 1/16D
        5 => 0.5,   // 1/8
        6 => 2.0 / 3.0, // 1/4T
        7 => 0.75,  // 1/8D
        8 => 1.0,   // 1/4
        9 => 2.0,   // 1/2
        _ => 4.0,   // 1/1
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
    tone_l: StereoBiquad,
    tone_hp: StereoBiquad,
    fb_l: f32,
    fb_r: f32,
    mod_phase: f32,
    mod_phase2: f32,
    wow: f32,
    flutter: f32,
    duck_env: f32,
    delay_samples: f32,
    delay_samples_r: f32,
}

impl Delay {
    /// Create the block.
    pub fn new() -> Self {
        Self {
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
            fb_l: 0.0,
            fb_r: 0.0,
            mod_phase: 0.0,
            mod_phase2: 0.0,
            wow: 0.0,
            flutter: 0.0,
            duck_env: 0.0,
            delay_samples: 0.0,
            delay_samples_r: 0.0,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.dl.prepare((self.sr * 2.2) as usize);
        self.dr.prepare((self.sr * 2.2) as usize);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.dl.reset();
        self.dr.reset();
        self.tone_l.reset();
        self.tone_hp.reset();
        self.fb_l = 0.0;
        self.fb_r = 0.0;
        self.mod_phase = 0.0;
        self.mod_phase2 = 0.33;
        self.duck_env = 0.0;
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
        self.delay_samples_r = match self.model {
            DUAL => (samples * 1.5).min(self.sr * 2.0),
            PINGPONG => samples,
            _ => samples,
        };

        // Tone goes from dark to open; the feedback path is filtered.
        let lp_hz = map_range(self.tone, 0.0, 1.0, 900.0, 14000.0);
        self.tone_l.set(biquad::lowpass(self.sr, lp_hz, 0.7));
        let hp_hz = if self.model == FILTERED {
            map_range(self.tone, 0.0, 1.0, 800.0, 60.0)
        } else {
            35.0
        };
        self.tone_hp.set(biquad::highpass(self.sr, hp_hz, 0.7));
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let n = l.len().min(r.len());
        let fb = self.feedback.clamp(0.0, 1.12);
        let mod_amt = self.modulation;
        let model = self.model;
        let wow_rate = 0.62;
        let flutter_rate = 5.9;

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
            self.wow = (TAU * self.mod_phase).sin();
            self.flutter = (TAU * self.mod_phase2).sin();

            let wobble = match model {
                TAPE => 1.0 + (self.wow * 0.0035 + self.flutter * 0.0012) * mod_amt * 12.0,
                ANALOG => 1.0 + self.wow * 0.0008 * mod_amt * 8.0,
                _ => 1.0 + self.wow * 0.0004 * mod_amt * 6.0,
            };
            let d_l = (self.delay_samples * wobble).max(1.0);
            let d_r = (self.delay_samples_r * wobble).max(1.0);

            let tap_l = self.dl.read_cubic(d_l);
            let tap_r = self.dr.read_cubic(d_r);

            let mut wl = tap_l;
            let mut wr = tap_r;
            if model == ANALOG || model == TAPE {
                let (a, b) = self.tone_l.process(wl, wr);
                wl = tanh_fast(a * 1.1) * 0.95;
                wr = tanh_fast(b * 1.1) * 0.95;
            }
            let (fl, fr) = self.tone_hp.process(wl, wr);
            wl = fl;
            wr = fr;

            // Stereo width: pull the two taps towards the centre.
            let mid = (wl + wr) * 0.5;
            wl = wl * self.widen + mid * (1.0 - self.widen);
            wr = wr * self.widen + mid * (1.0 - self.widen);

            // Feedback path (already tone-filtered), then write input + feedback.
            let fbl = wl * fb;
            let fbr = wr * fb;
            if model == PINGPONG {
                self.dl.push(dry_l + fbr);
                self.dr.push(dry_r + fbl);
            } else {
                self.dl.push(dry_l + fbl);
                self.dr.push(dry_r + fbr);
            }
            self.fb_l = flush(fbl);
            self.fb_r = flush(fbr);

            let m = self.mix;
            l[i] = dry_l * (1.0 - m) + wl * m;
            r[i] = dry_r * (1.0 - m) + wr * m;
        }
    }
}

impl Default for Delay {
    fn default() -> Self {
        Self::new()
    }
}

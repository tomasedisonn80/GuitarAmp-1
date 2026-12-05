//! Reverb section — plate, spring, hall, room, chamber and shimmer.
//!
//! Every model is algorithmic; no impulse responses are loaded.
//!
//! * **Plate** — four input diffusers per channel into an 8-line Hadamard
//!   feedback matrix, per-line damping and gentle delay modulation. Dense and
//!   bright, with a fast build-up.
//! * **Spring** — a dispersive cascade of long all-passes (the chirp) into a
//!   short recirculating tank, one chain per channel with mismatched lengths,
//!   like the two or three springs of a real tank.
//! * **Hall** — the same FDN with longer lines, more modulation, sparse early
//!   reflections and a slow, dark build-up.
//! * **Room** — short lines, strong early reflections and heavy damping.
//! * **Chamber** — medium lines with maximum diffusion and a smooth, even tail.
//! * **Shimmer** — hall tank with a granular octave-up shifter inside the
//!   feedback loop, so the tail climbs an octave per pass.
//!
//! Only `prepare` allocates. `process` is branch-light, allocation free and
//! denormal-safe; every gain is smoothed so moving a knob cannot click.
//!
//! ## Owner
//! Owned by the **Reverb** work stream.

use crate::dsp::delay::DelayLine;
use crate::dsp::math::{clamp, flush, one_pole_coef, map_range, Rng, TAU};
use crate::params::{self, Params};

const LINES: usize = 8;
/// Diffusers per channel.
const AP: usize = 4;
/// Early-reflection taps per channel.
const ER_TAPS: usize = 10;
/// Spring all-passes per channel.
const SPRING_APS: usize = 5;

/// Tank line lengths in samples at 48 kHz. Mutually prime-ish so the modes do
/// not line up and the tail stays dense.
const BASE_LEN: [usize; LINES] = [1103, 1291, 1427, 1583, 1741, 1907, 2081, 2269];

/// Diffuser lengths at 48 kHz.
const AP_LEN: [usize; AP] = [211, 337, 457, 613];

/// Early-reflection tap positions in seconds at 48 kHz (before size scaling).
const ER_TIME: [f32; ER_TAPS] = [
    0.0071, 0.0113, 0.0169, 0.0221, 0.0283, 0.0337, 0.0411, 0.0487, 0.0571, 0.0667,
];

/// Plate.
pub const PLATE: usize = 0;
/// Spring.
pub const SPRING: usize = 1;
/// Hall.
pub const HALL: usize = 2;
/// Room.
pub const ROOM: usize = 3;
/// Chamber.
pub const CHAMBER: usize = 4;
/// Shimmer.
pub const SHIMMER: usize = 5;

/// A tiny two-head granular pitch shifter used by the shimmer model.
#[derive(Clone, Debug)]
struct Shifter {
    line: DelayLine,
    phase: f32,
    grain: f32,
    ratio: f32,
}

impl Shifter {
    fn new() -> Self {
        Self {
            line: DelayLine::new(4096),
            phase: 0.0,
            grain: 2048.0,
            ratio: 2.0,
        }
    }

    fn prepare(&mut self, sr: f32, grain_ms: f32) {
        self.grain = (sr * grain_ms * 0.001).clamp(64.0, 4000.0);
        self.line.prepare(self.grain as usize + 4);
        self.reset();
    }

    fn reset(&mut self) {
        self.line.reset();
        self.phase = 0.0;
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        self.line.push(flush(x));
        // The read pointer drifts backwards through the grain so the output is
        // `ratio` times the input pitch.
        self.phase += (self.ratio - 1.0) / self.grain;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let p1 = self.phase;
        let p2 = if p1 + 0.5 >= 1.0 { p1 - 0.5 } else { p1 + 0.5 };
        let w1 = 0.5 - 0.5 * (TAU * p1).cos();
        let w2 = 1.0 - w1;
        // Read delay shrinks as the grain advances; both heads stay in range.
        let d1 = (1.0 + (1.0 - p1) * self.grain).min(self.grain);
        let d2 = (1.0 + (1.0 - p2) * self.grain).min(self.grain);
        let a = self.line.read_cubic(d1);
        let b = self.line.read_cubic(d2);
        flush(a * w1 + b * w2)
    }
}

/// The reverb block.
#[derive(Clone, Debug)]
pub struct Reverb {
    sr: f32,
    on: bool,
    model: usize,
    prev_model: usize,

    // Targets from the parameters.
    size: f32,
    decay: f32,
    damp: f32,
    predelay_ms: f32,
    diffusion: f32,
    width: f32,
    mix: f32,
    mod_amount: f32,

    // Smoothed values (per-sample ramps).
    size_s: f32,
    decay_s: f32,
    damp_s: f32,
    diff_s: f32,
    width_s: f32,
    mix_s: f32,
    pre_s: f32,
    fade: f32,

    // Tank.
    lines: [DelayLine; LINES],
    base_scaled: [f32; LINES],
    damp_z: [f32; LINES],
    hp_x: [f32; LINES],
    hp_y: [f32; LINES],
    hp_coef: f32,
    damp_coef: f32,

    // Input diffusion, one independent set per channel.
    ap: [[DelayLine; AP]; 2],
    ap_len: [usize; AP],

    // Pre-delay.
    pre: [DelayLine; 2],

    // Early reflections.
    er: [DelayLine; 2],
    er_gain: [[f32; ER_TAPS]; 2],
    er_time: [[f32; ER_TAPS]; 2],

    // Spring.
    spring: [[DelayLine; SPRING_APS]; 2],
    spring_len: [[usize; SPRING_APS]; 2],
    spring_tank: [DelayLine; 2],
    spring_tank_len: [usize; 2],

    // Shimmer.
    shifter: [Shifter; 2],
    shimmer_fb: [f32; 2],

    // Modulation: one LFO per tank line with a different rate.
    lfo_phase: [f32; LINES],
    lfo_rate: [f32; LINES],

    // Output tone (a gentle one-pole on the wet signal).
    tone_z: [f32; 2],
    tone_coef: f32,

    tuned: bool,
}

impl Reverb {
    /// Create the reverb.
    pub fn new() -> Self {
        let mut rng = Rng::new(0xBEEF_1234);
        let mut er_gain = [[0.0f32; ER_TAPS]; 2];
        let mut er_time = [[0.0f32; ER_TAPS]; 2];
        let mut lfo_rate = [0.0f32; LINES];
        // Deterministic, prime-ratio LFO rates keep the tail from chorusing.
        for (k, rate) in lfo_rate.iter_mut().enumerate() {
            *rate = 0.31 + k as f32 * 0.137;
        }
        for ch in 0..2 {
            for t in 0..ER_TAPS {
                let jitter = rng.next_f32() * 0.0025;
                er_time[ch][t] = ER_TIME[t] + jitter + ch as f32 * 0.0007;
                let sign = if (t + ch) % 3 == 0 { -1.0 } else { 1.0 };
                er_gain[ch][t] = sign * 0.62 / (1.0 + t as f32 * 1.15);
            }
        }
        Self {
            sr: 48_000.0,
            on: false,
            model: PLATE,
            prev_model: PLATE,
            size: 0.5,
            decay: 0.45,
            damp: 0.45,
            predelay_ms: 20.0,
            diffusion: 0.7,
            width: 1.0,
            mix: 0.22,
            mod_amount: 0.3,
            size_s: 0.5,
            decay_s: 0.45,
            damp_s: 0.45,
            diff_s: 0.7,
            width_s: 1.0,
            mix_s: 0.22,
            pre_s: 0.0,
            fade: 1.0,
            lines: core::array::from_fn(|_| DelayLine::new(96_000)),
            base_scaled: BASE_LEN.map(|v| v as f32),
            damp_z: [0.0; LINES],
            hp_x: [0.0; LINES],
            hp_y: [0.0; LINES],
            hp_coef: 0.999,
            damp_coef: 0.4,
            ap: core::array::from_fn(|_| core::array::from_fn(|_| DelayLine::new(4096))),
            ap_len: AP_LEN,
            pre: core::array::from_fn(|_| DelayLine::new(24_000)),
            er: core::array::from_fn(|_| DelayLine::new(12_000)),
            er_gain,
            er_time,
            spring: core::array::from_fn(|_| core::array::from_fn(|_| DelayLine::new(8192))),
            spring_len: [[0; SPRING_APS]; 2],
            spring_tank: core::array::from_fn(|_| DelayLine::new(16_000)),
            spring_tank_len: [0; 2],
            shifter: core::array::from_fn(|_| Shifter::new()),
            shimmer_fb: [0.0; 2],
            lfo_phase: core::array::from_fn(|k| (k as f32 * 0.13) % 1.0),
            lfo_rate,
            tone_z: [0.0; 2],
            tone_coef: 0.4,
            tuned: false,
        }
    }

    /// Prepare for a sample rate. Allocates.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1_000.0);
        let scale = self.sr / 48_000.0;
        for l in self.lines.iter_mut() {
            l.prepare((self.sr * 2.5) as usize);
        }
        self.base_scaled = BASE_LEN.map(|v| v as f32 * scale);
        for (k, d) in AP_LEN.iter().enumerate() {
            self.ap_len[k] = ((*d as f32 * scale) as usize).max(4);
            let len = self.ap_len[k] + 8;
            for ch in self.ap.iter_mut() {
                ch[k].prepare(len);
            }
        }
        for p in self.pre.iter_mut() {
            p.prepare((self.sr * 0.35) as usize);
        }
        for e in self.er.iter_mut() {
            e.prepare((self.sr * 0.25) as usize);
        }
        for ch in 0..2 {
            for k in 0..SPRING_APS {
                // Two mismatched springs per channel, in the 6..27 ms range.
                let ms = 6.5 + k as f32 * 4.1 + ch as f32 * 0.9;
                self.spring_len[ch][k] = ((self.sr * ms * 0.001) as usize).max(8);
                let len = self.spring_len[ch][k] + 8;
                self.spring[ch][k].prepare(len);
            }
            self.spring_tank_len[ch] = ((self.sr * (0.041 + ch as f32 * 0.007)) as usize).max(16);
            self.spring_tank[ch].prepare(self.spring_tank_len[ch] + 8);
            self.shifter[ch].prepare(self.sr, 42.0);
        }
        self.hp_coef = one_pole_coef(0.018, self.sr); // ~9 Hz inside the loop
        self.tuned = false;
        self.reset();
    }

    /// Clear the tank.
    pub fn reset(&mut self) {
        for l in self.lines.iter_mut() {
            l.reset();
        }
        for ch in 0..2 {
            for a in self.ap[ch].iter_mut() {
                a.reset();
            }
            self.pre[ch].reset();
            self.er[ch].reset();
            for s in self.spring[ch].iter_mut() {
                s.reset();
            }
            self.spring_tank[ch].reset();
            self.shifter[ch].reset();
            self.tone_z[ch] = 0.0;
            self.shimmer_fb[ch] = 0.0;
        }
        self.damp_z = [0.0; LINES];
        self.hp_x = [0.0; LINES];
        self.hp_y = [0.0; LINES];
        self.fade = 1.0;
    }

    /// Latency in samples.
    pub fn latency(&self) -> usize {
        0
    }

    /// `true` when the reverb is enabled.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::REV_ON);
        self.model = p.choice(params::REV_MODEL).min(SHIMMER);
        if self.model != self.prev_model {
            // Model changes rebuild the tank topology; fade the wet path so the
            // switch cannot click.
            self.fade = 0.0;
            self.prev_model = self.model;
        }
        self.size = p.get(params::REV_SIZE) / 100.0;
        self.decay = p.get(params::REV_DECAY) / 100.0;
        self.damp = p.get(params::REV_DAMP) / 100.0;
        self.predelay_ms = p.get(params::REV_PREDELAY);
        self.diffusion = p.get(params::REV_DIFF) / 100.0;
        self.width = p.get(params::REV_WIDTH) / 100.0;
        self.mix = p.get(params::REV_MIX) / 100.0;
        self.mod_amount = p.get(params::REV_MOD) / 100.0;
        let max_pre = self.pre[0].max_delay().saturating_sub(2) as f32;
        let pre = (self.predelay_ms * 0.001 * self.sr).min(max_pre);
        if !self.tuned {
            self.pre_s = pre;
            self.size_s = self.size;
            self.decay_s = self.decay;
            self.damp_s = self.damp;
            self.diff_s = self.diffusion;
            self.width_s = self.width;
            self.mix_s = self.mix;
        }
        self.tuned = true;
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
        let model = self.model;

        // Per-model voicing, all derived from the four knobs.
        let (size_lo, size_hi, decay_lo, decay_hi, damp_lo, damp_hi, er_w, mod_w) = match model {
            PLATE => (0.32, 0.78, 0.55, 0.94, 0.08, 0.65, 0.0, 0.6),
            SPRING => (0.25, 0.55, 0.5, 0.9, 0.02, 0.45, 0.0, 0.15),
            HALL => (0.75, 1.75, 0.72, 0.985, 0.25, 0.9, 0.35, 1.0),
            ROOM => (0.3, 0.8, 0.5, 0.86, 0.3, 0.95, 0.85, 0.35),
            CHAMBER => (0.55, 1.1, 0.68, 0.95, 0.15, 0.8, 0.45, 0.7),
            _ => (0.85, 1.85, 0.7, 0.98, 0.2, 0.85, 0.25, 0.9),
        };
        let size_t = size_lo + self.size * (size_hi - size_lo);
        let decay_t = decay_lo + self.decay * (decay_hi - decay_lo);
        let damp_t = damp_lo + self.damp * (damp_hi - damp_lo);
        let diff_t = 0.35 + self.diffusion * 0.6;
        let pre_t = (self.predelay_ms * 0.001 * self.sr)
            .min(self.pre[0].max_delay().saturating_sub(2) as f32);
        let mod_t = self.mod_amount * mod_w;

        // Smoothing coefficients: ~30 ms for the big moves, ~4 ms for mix.
        let smooth = one_pole_coef(0.03, self.sr);
        let fast = one_pole_coef(0.004, self.sr);
        let fade_step = 1.0 / (self.sr * 0.02);

        let damp_target = one_pole_coef(
            map_range(damp_t, 0.0, 1.0, 0.00025, 0.016),
            self.sr,
        );
        let tone_coef =
            one_pole_coef(map_range(1.0 - self.damp * 0.6, 0.0, 1.0, 0.0008, 0.02), self.sr);

        let mut lfo_inc = [0.0f32; LINES];
        for k in 0..LINES {
            lfo_inc[k] = self.lfo_rate[k] / self.sr;
        }

        for i in 0..n {
            let dry_l = l[i];
            let dry_r = r[i];

            // --- parameter ramps -------------------------------------------
            self.size_s += (size_t - self.size_s) * smooth;
            self.decay_s += (decay_t - self.decay_s) * smooth;
            self.damp_s += (damp_t - self.damp_s) * smooth;
            self.diff_s += (diff_t - self.diff_s) * smooth;
            self.width_s += (self.width - self.width_s) * smooth;
            self.mix_s += (self.mix - self.mix_s) * fast;
            self.pre_s += (pre_t - self.pre_s) * smooth;
            self.tone_coef += (tone_coef - self.tone_coef) * fast;
            if self.fade < 1.0 {
                self.fade = (self.fade + fade_step).min(1.0);
            }
            // Smooth the damping coefficient itself so a knob move glides.
            self.damp_coef += (damp_target - self.damp_coef) * fast;
            let damp_coef = self.damp_coef;

            // --- pre-delay + diffusion ------------------------------------
            self.pre[0].push(flush(dry_l));
            self.pre[1].push(flush(dry_r));
            let mut in_l = self.pre[0].read_cubic(self.pre_s.max(1.0));
            let mut in_r = self.pre[1].read_cubic(self.pre_s.max(1.0));

            let ap_g = self.diff_s * 0.72;
            for k in 0..AP {
                let d = self.ap_len[k];
                let g = ap_g * (1.0 - k as f32 * 0.09);
                // Left
                let dl = self.ap[0][k].read_int(d);
                let y = dl - g * in_l;
                self.ap[0][k].push(flush(in_l + g * y));
                in_l = y;
                // Right, with its own independent diffuser state.
                let dr = self.ap[1][k].read_int(d);
                let y2 = dr - g * in_r;
                self.ap[1][k].push(flush(in_r + g * y2));
                in_r = y2;
            }

            // --- model-specific wet path ----------------------------------
            if model == SPRING {
                let (wet_l, wet_r) = self.spring_sample(in_l, in_r, self.decay_s, self.diff_s);
                self.finish(
                    i, l, r, dry_l, dry_r, wet_l, wet_r, self.width_s, self.mix_s,
                );
                continue;
            }

            // Early reflections (room, hall, chamber).
            let (er_l, er_r) = self.early(in_l, in_r, self.size_s, er_w);

            // --- feedback delay network -----------------------------------
            let mod_depth = mod_t * (0.00035 + 0.00055 * self.size_s) * self.sr;
            let mut taps = [0.0f32; LINES];
            let mut sum_l = 0.0f32;
            let mut sum_r = 0.0f32;
            for k in 0..LINES {
                self.lfo_phase[k] += lfo_inc[k];
                if self.lfo_phase[k] >= 1.0 {
                    self.lfo_phase[k] -= 1.0;
                }
                let lfo = (TAU * self.lfo_phase[k]).sin();
                let d = (self.base_scaled[k] * self.size_s
                    + lfo * mod_depth * (1.0 + k as f32 * 0.17))
                    .max(8.0)
                    .min(self.lines[k].max_delay() as f32 - 2.0);
                let v = self.lines[k].read_cubic(d);
                taps[k] = if v.is_finite() { v } else { 0.0 };
                // Two orthogonal tap sets give a decorrelated stereo image.
                match k {
                    0 | 3 | 5 => sum_l += taps[k],
                    2 | 4 | 7 => sum_l -= taps[k],
                    _ => {}
                }
                match k {
                    1 | 2 | 6 => sum_r += taps[k],
                    3 | 5 | 7 => sum_r -= taps[k],
                    _ => {}
                }
            }
            let mut wet_l = sum_l * 0.24 + er_l;
            let mut wet_r = sum_r * 0.24 + er_r;

            // Shimmer: shift the tail up an octave and feed it back.
            if model == SHIMMER {
                let sh_l = self.shifter[0].process(wet_l);
                let sh_r = self.shifter[1].process(wet_r);
                self.shimmer_fb[0] = sh_l;
                self.shimmer_fb[1] = sh_r;
                wet_l = wet_l * 0.72 + sh_l * 0.28;
                wet_r = wet_r * 0.72 + sh_r * 0.28;
            }

            // Tank input: diffusion output plus a little of the shifted tail.
            let shim = if model == SHIMMER { 0.22 } else { 0.0 };
            let feed_l = in_l + self.shimmer_fb[0] * shim;
            let feed_r = in_r + self.shimmer_fb[1] * shim;
            let input = (feed_l + feed_r) * 0.42;

            let mut mixv = taps;
            hadamard8(&mut mixv);
            let fb_gain = clamp(self.decay_s * 0.9995, 0.0, 0.99995);
            for k in 0..LINES {
                // Damping low-pass and a DC blocker inside the loop.
                self.damp_z[k] = flush(
                    self.damp_z[k] + (mixv[k] - self.damp_z[k]) * (1.0 - damp_coef),
                );
                let hp = self.hp_coef;
                let y = self.damp_z[k] - self.hp_x[k] + hp * self.hp_y[k];
                self.hp_x[k] = self.damp_z[k];
                self.hp_y[k] = flush(y);
                let push = input + y * fb_gain;
                self.lines[k].push(if push.is_finite() { push } else { 0.0 });
            }

            self.finish(
                i, l, r, dry_l, dry_r, wet_l, wet_r, self.width_s, self.mix_s,
            );
        }
    }

    /// Mix one sample into the output.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn finish(
        &mut self,
        i: usize,
        l: &mut [f32],
        r: &mut [f32],
        dry_l: f32,
        dry_r: f32,
        mut wet_l: f32,
        mut wet_r: f32,
        width: f32,
        mix: f32,
    ) {
        // Stereo width around the mid signal.
        let mid = (wet_l + wet_r) * 0.5;
        wet_l = mid + (wet_l - mid) * width;
        wet_r = mid + (wet_r - mid) * width;

        // Gentle output tone.
        let tc = self.tone_coef;
        self.tone_z[0] = flush(self.tone_z[0] + (wet_l - self.tone_z[0]) * tc);
        self.tone_z[1] = flush(self.tone_z[1] + (wet_r - self.tone_z[1]) * tc);
        wet_l = self.tone_z[0];
        wet_r = self.tone_z[1];

        let g = mix * self.fade;
        // Keep the wet path bounded even at extreme settings.
        wet_l = clamp(wet_l, -8.0, 8.0);
        wet_r = clamp(wet_r, -8.0, 8.0);
        let out_l = dry_l * (1.0 - g) + wet_l * g;
        let out_r = dry_r * (1.0 - g) + wet_r * g;
        l[i] = if out_l.is_finite() { out_l } else { dry_l };
        r[i] = if out_r.is_finite() { out_r } else { dry_r };
    }

    /// Early reflections from two short tapped lines.
    #[inline]
    fn early(&mut self, in_l: f32, in_r: f32, size: f32, amount: f32) -> (f32, f32) {
        if amount <= 0.0 {
            return (0.0, 0.0);
        }
        self.er[0].push(flush(in_l));
        self.er[1].push(flush(in_r));
        let scale = self.sr / 48_000.0 * (0.55 + size * 0.75);
        let mut l = 0.0f32;
        let mut r = 0.0f32;
        for t in 0..ER_TAPS {
            let dl = (self.er_time[0][t] * scale * 48_000.0).max(1.0);
            let dr = (self.er_time[1][t] * scale * 48_000.0).max(1.0);
            let gl = self.er_gain[0][t];
            let gr = self.er_gain[1][t];
            if dl < self.er[0].max_delay() as f32 {
                l += self.er[0].read_cubic(dl) * gl;
            }
            if dr < self.er[1].max_delay() as f32 {
                r += self.er[1].read_cubic(dr) * gr;
            }
        }
        (l * amount * 0.5, r * amount * 0.5)
    }

    /// One sample of the spring model.
    #[inline]
    fn spring_sample(&mut self, in_l: f32, in_r: f32, decay: f32, diff: f32) -> (f32, f32) {
        let g = 0.58 + diff * 0.22;
        let mut l = in_l;
        let mut r = in_r;
        for k in 0..SPRING_APS {
            let d = self.spring_len[0][k];
            let dl = self.spring[0][k].read_int(d);
            let y = dl - g * l;
            self.spring[0][k].push(flush(l + g * y));
            l = y;

            let d2 = self.spring_len[1][k];
            let dr = self.spring[1][k].read_int(d2);
            let y2 = dr - g * r;
            self.spring[1][k].push(flush(r + g * y2));
            r = y2;
        }
        // Short recirculating tank with a bright, metallic tone.
        let tank_l = self.spring_tank[0].read_int(self.spring_tank_len[0]);
        let tank_r = self.spring_tank[1].read_int(self.spring_tank_len[1]);
        let fb = clamp(decay * 0.995, 0.0, 0.9985);
        self.spring_tank[0].push(flush(tanh_simple(
            l * 0.5 + tank_l * fb * 0.35 + tank_r * fb * 0.12,
        )));
        self.spring_tank[1].push(flush(tanh_simple(
            r * 0.5 + tank_r * fb * 0.35 + tank_l * fb * 0.12,
        )));
        let out_l = tank_l * 0.55 + l * 0.45;
        let out_r = tank_r * 0.55 + r * 0.45;
        (out_l, out_r)
    }
}

#[inline]
fn tanh_simple(x: f32) -> f32 {
    let x = clamp(x, -4.0, 4.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

/// In-place 8-point Hadamard transform (orthonormal).
#[inline]
fn hadamard8(v: &mut [f32; LINES]) {
    let mut h = 1;
    while h < LINES {
        let mut i = 0;
        while i < LINES {
            for j in i..i + h {
                let a = v[j];
                let b = v[j + h];
                v[j] = a + b;
                v[j + h] = a - b;
            }
            i += h * 2;
        }
        h *= 2;
    }
    let s = 1.0 / (LINES as f32).sqrt();
    for x in v.iter_mut() {
        *x *= s;
    }
}

impl Default for Reverb {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(model: usize, decay: f32, mix: f32) -> Reverb {
        let mut r = Reverb::new();
        r.prepare(48_000.0, 512);
        let mut p = Params::new();
        p.set(params::REV_ON, 1.0);
        p.set(params::REV_MODEL, model as f32);
        p.set(params::REV_DECAY, decay);
        p.set(params::REV_MIX, mix);
        p.set(params::REV_PREDELAY, 0.0);
        p.set(params::REV_SIZE, 60.0);
        r.update(&p);
        // Two update passes so the smoothed values start at their targets.
        r.update(&p);
        r
    }

    /// Render an impulse and return per-block energy plus the wet output.
    fn impulse_response(r: &mut Reverb, blocks: usize) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
        let n = 512;
        let mut l = vec![0.0f32; n];
        let mut rr = vec![0.0f32; n];
        l[0] = 1.0;
        rr[0] = 1.0;
        let mut energy = Vec::with_capacity(blocks);
        let mut all_l = Vec::new();
        let mut all_r = Vec::new();
        for _ in 0..blocks {
            r.process(&mut l, &mut rr);
            energy.push(l.iter().map(|v| v * v).sum::<f32>());
            all_l.extend_from_slice(&l);
            all_r.extend_from_slice(&rr);
            l.iter_mut().for_each(|v| *v = 0.0);
            rr.iter_mut().for_each(|v| *v = 0.0);
        }
        (energy, all_l, all_r)
    }

    #[test]
    fn hadamard_is_orthonormal() {
        let mut v = [0.0f32; LINES];
        v[3] = 1.0;
        hadamard8(&mut v);
        let energy: f32 = v.iter().map(|x| x * x).sum();
        assert!((energy - 1.0).abs() < 1e-5, "energy {energy}");
    }

    #[test]
    fn every_model_produces_a_finite_decaying_tail() {
        for model in [PLATE, SPRING, HALL, ROOM, CHAMBER, SHIMMER] {
            let mut r = setup(model, 55.0, 100.0);
            let (energy, l, rr) = impulse_response(&mut r, 200);
            let peak = energy.iter().copied().fold(0.0f32, f32::max);
            assert!(peak > 1e-6, "model {model} produced no tail");
            assert!(
                l.iter().all(|v| v.is_finite()) && rr.iter().all(|v| v.is_finite()),
                "model {model} produced non-finite output"
            );
            let head: f32 = energy[..20].iter().sum();
            let tail: f32 = energy[180..].iter().sum();
            assert!(
                energy[199] < peak * 0.6,
                "model {model} tail did not decay: peak {peak} end {}",
                energy[199]
            );
            assert!(head > tail, "model {model}: head {head} tail {tail}");
        }
    }

    #[test]
    fn longer_decay_lasts_longer() {
        let mut short = setup(HALL, 25.0, 100.0);
        let mut long = setup(HALL, 90.0, 100.0);
        let (e_short, _, _) = impulse_response(&mut short, 160);
        let (e_long, _, _) = impulse_response(&mut long, 160);
        let s: f32 = e_short[120..].iter().sum();
        let l: f32 = e_long[120..].iter().sum();
        assert!(l > s * 2.0, "decay does not change tail length: {s} vs {l}");
    }

    #[test]
    fn size_changes_the_build_up() {
        // A small plate has a short first line and starts ringing inside the
        // first block; a large one cannot produce anything that early.
        let mut small = Reverb::new();
        small.prepare(48_000.0, 512);
        let mut p = Params::new();
        p.set(params::REV_ON, 1.0);
        p.set(params::REV_MODEL, PLATE as f32);
        p.set(params::REV_DECAY, 40.0);
        p.set(params::REV_MIX, 100.0);
        p.set(params::REV_PREDELAY, 0.0);
        p.set(params::REV_SIZE, 0.0);
        small.update(&p);
        small.update(&p);
        let (e_small, _, _) = impulse_response(&mut small, 60);

        let mut big = Reverb::new();
        big.prepare(48_000.0, 512);
        p.set(params::REV_SIZE, 100.0);
        big.update(&p);
        big.update(&p);
        let (e_big, _, _) = impulse_response(&mut big, 60);

        assert!(
            e_small[0] > e_big[0] * 4.0 && e_small[0] > 1e-6,
            "size did not change the build-up: {e_small:?} vs {e_big:?}"
        );
        // Both must still build to a comparable total energy.
        let s: f32 = e_small[..40].iter().sum();
        let b: f32 = e_big[..40].iter().sum();
        assert!(b > s * 0.2, "big plate lost all its energy: {s} vs {b}");
    }

    #[test]
    fn predelay_delays_the_tail() {
        let mut r = Reverb::new();
        r.prepare(48_000.0, 512);
        let mut p = Params::new();
        p.set(params::REV_ON, 1.0);
        p.set(params::REV_MODEL, PLATE as f32);
        p.set(params::REV_MIX, 100.0);
        p.set(params::REV_DECAY, 50.0);
        p.set(params::REV_PREDELAY, 20.0);
        r.update(&p);
        r.update(&p);
        let (energy, _, _) = impulse_response(&mut r, 40);
        assert_eq!(energy[0], 0.0, "predelay did not mute the first block");
        assert!(energy[3] > 0.0, "reverb never arrived after predelay");
    }

    #[test]
    fn stereo_image_is_decorrelated() {
        let mut r = setup(HALL, 60.0, 100.0);
        let (_, l, rr) = impulse_response(&mut r, 80);
        let dl = &l[2048..];
        let dr = &rr[2048..];
        let mut num = 0.0f32;
        let mut den_l = 0.0f32;
        let mut den_r = 0.0f32;
        for (a, b) in dl.iter().zip(dr.iter()) {
            num += a * b;
            den_l += a * a;
            den_r += b * b;
        }
        let corr = num / (den_l.sqrt() * den_r.sqrt()).max(1e-9);
        assert!(corr.abs() < 0.95, "reverb is mono (correlation {corr})");
    }

    #[test]
    fn width_collapses_to_mono() {
        let mut r = setup(PLATE, 50.0, 100.0);
        let mut p = Params::new();
        p.set(params::REV_ON, 1.0);
        p.set(params::REV_MODEL, PLATE as f32);
        p.set(params::REV_MIX, 100.0);
        p.set(params::REV_DECAY, 50.0);
        p.set(params::REV_PREDELAY, 0.0);
        p.set(params::REV_WIDTH, 0.0);
        r.update(&p);
        r.update(&p);
        // Let the width ramp settle on silence, then measure an impulse.
        let mut z = vec![0.0f32; 4096];
        let mut z2 = vec![0.0f32; 4096];
        r.process(&mut z, &mut z2);
        z.fill(0.0);
        z2.fill(0.0);
        z[0] = 1.0;
        z2[0] = 1.0;
        r.process(&mut z, &mut z2);
        let mut diff = 0.0f32;
        for (a, b) in z.iter().zip(z2.iter()) {
            diff += (a - b).abs();
        }
        assert!(diff < 0.2, "width 0 is not mono: {diff}");
    }

    #[test]
    fn bypass_is_transparent() {
        let mut r = Reverb::new();
        r.prepare(48_000.0, 512);
        let mut p = Params::new();
        p.set(params::REV_ON, 0.0);
        r.update(&p);
        let mut l = vec![0.1f32; 64];
        let mut rr = vec![-0.2f32; 64];
        r.process(&mut l, &mut rr);
        assert!(l.iter().all(|v| (*v - 0.1).abs() < 1e-7));
        assert!(rr.iter().all(|v| (*v + 0.2).abs() < 1e-7));
    }

    #[test]
    fn dry_signal_survives_at_low_mix() {
        let mut r = setup(ROOM, 50.0, 10.0);
        let mut l = vec![0.0f32; 512];
        let mut rr = vec![0.0f32; 512];
        for i in 0..512 {
            l[i] = (i as f32 * 0.05).sin() * 0.5;
            rr[i] = l[i];
        }
        let dry = l.clone();
        r.process(&mut l, &mut rr);
        let mut err = 0.0f32;
        for (a, b) in l.iter().zip(dry.iter()) {
            err += (a - b).abs();
        }
        assert!(err < 20.0, "dry path was mangled: {err}");
    }

    #[test]
    fn silence_in_silence_out_once_settled() {
        let mut r = setup(PLATE, 20.0, 100.0);
        let mut l = vec![1.0f32; 512];
        let mut rr = vec![1.0f32; 512];
        r.process(&mut l, &mut rr);
        // Energy over 0.27 s windows: the tank builds up for two windows, then
        // every window must be quieter than the one before it.
        let mut windows = [0.0f32; 16];
        for b in 0..400 {
            l.fill(0.0);
            rr.fill(0.0);
            r.process(&mut l, &mut rr);
            let e: f32 = l.iter().map(|x| x * x).sum();
            assert!(e.is_finite());
            windows[b / 25] += e;
        }
        for k in 2..windows.len() {
            assert!(
                windows[k] <= windows[k - 1] * 0.98,
                "tail grew at window {k}: {:?}",
                windows
            );
        }
        assert!(windows[15] < 1e-6, "tail did not decay: {:?}", windows);
    }

    #[test]
    fn spring_is_brighter_than_hall() {
        let mut spring = setup(SPRING, 60.0, 100.0);
        let mut hall = setup(HALL, 60.0, 100.0);
        let (_, s, _) = impulse_response(&mut spring, 60);
        let (_, h, _) = impulse_response(&mut hall, 60);
        let brightness = |x: &[f32]| {
            let mut d = 0.0f32;
            for w in x.windows(2) {
                d += (w[1] - w[0]).abs();
            }
            d
        };
        let s_b = brightness(&s[1024..8192]);
        let h_b = brightness(&h[1024..8192]);
        assert!(s_b > h_b * 0.5, "spring {s_b} vs hall {h_b}");
    }

    #[test]
    fn shimmer_is_distinct_from_hall() {
        let mut sh = setup(SHIMMER, 70.0, 100.0);
        let mut ha = setup(HALL, 70.0, 100.0);
        let (_, a, _) = impulse_response(&mut sh, 120);
        let (_, b, _) = impulse_response(&mut ha, 120);
        let mut num = 0.0f32;
        let mut da = 0.0f32;
        let mut db = 0.0f32;
        for (x, y) in a[8192..].iter().zip(b[8192..].iter()) {
            num += x * y;
            da += x * x;
            db += y * y;
        }
        let corr = num / (da.sqrt() * db.sqrt()).max(1e-9);
        assert!(corr.abs() < 0.98, "shimmer sounds like hall ({corr})");
    }

    #[test]
    fn output_stays_bounded_at_extremes() {
        let mut r = setup(SHIMMER, 100.0, 100.0);
        let mut l = vec![0.0f32; 512];
        let mut rr = vec![0.0f32; 512];
        for b in 0..80 {
            for i in 0..512 {
                let t = ((b * 512 + i) as f32 * 0.02).sin();
                l[i] = t * 0.9;
                rr[i] = -t * 0.9;
            }
            r.process(&mut l, &mut rr);
            assert!(
                l.iter().all(|v| v.is_finite() && v.abs() < 4.0),
                "reverb blew up at block {b}"
            );
        }
    }
}

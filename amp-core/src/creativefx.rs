//! Creative effects — granular pitch shifting, lo-fi destruction and an
//! envelope-controlled auto-wah.
//!
//! These three blocks fill the gaps a guitar rig normally covers with pedals
//! the amp sim has no other home for: an octaver/pitch shifter at the front of
//! the chain, a funk auto-wah after the manual wah, and a bit-crusher/sample
//! rate reducer between the cabinet and the time-based effects.
//!
//! Everything runs per sample with smoothed controls, allocates only in
//! [`Pitch::prepare`] / [`LoFi::prepare`] / [`AutoWah::prepare`], and is
//! block-size invariant.

use crate::dsp::delay::DelayLine;
use crate::dsp::math::{clamp, exp2, flush, one_pole_coef, Rng, TAU};
use crate::dsp::svf::{Svf, SvfMode};
use crate::params::{self, Params};

/// One-pole control smoother (retention-factor style).
#[derive(Clone, Copy, Debug, Default)]
struct Smooth {
    cur: f32,
    coef: f32,
}

impl Smooth {
    fn new(sr: f32, ms: f32) -> Self {
        Self {
            cur: 0.0,
            coef: 1.0 - one_pole_coef((ms * 0.001).max(1.0 / sr), sr.max(1.0)),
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

/// Crossfade width as a fraction of the grain. Most of each grain runs at full
/// gain; only the splice regions crossfade, so the shifted pitch stays clean.
const SPLICE: f32 = 0.08;

#[inline]
fn smoothstep(x: f32) -> f32 {
    let t = clamp(x, 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Weights for the two grain taps, `phase` in turns.
#[inline]
fn tap_weights(p: f32) -> (f32, f32) {
    let w1 = if p < SPLICE {
        smoothstep(p / SPLICE)
    } else if p < 0.5 {
        1.0
    } else if p < 0.5 + SPLICE {
        1.0 - smoothstep((p - 0.5) / SPLICE)
    } else {
        0.0
    };
    (w1, 1.0 - w1)
}

/// Two-grain read with short splices between grains.
#[inline]
fn read_grain(dl: &DelayLine, dr: &DelayLine, phase: f32, span: f32) -> (f32, f32) {
    let p1 = phase - phase.floor();
    let p2 = (p1 + 0.5) - (p1 + 0.5).floor();
    let d1 = 4.0 + p1 * span;
    let d2 = 4.0 + p2 * span;
    let (w1, w2) = tap_weights(p1);
    (
        dl.read_cubic(d1) * w1 + dl.read_cubic(d2) * w2,
        dr.read_cubic(d1) * w1 + dr.read_cubic(d2) * w2,
    )
}

/// Granular pitch shifter with an octave-up and octave-down layer.
///
/// The main voice shifts by `Pitch Shift` semitones plus `Pitch Detune` cents.
/// Two extra voices can add an octave below and above; all voices share the
/// same delay line and read positions, so the stereo image stays stable.
#[derive(Clone, Debug)]
pub struct Pitch {
    sr: f32,
    on: bool,
    shift: f32,
    detune: f32,
    oct_down: f32,
    oct_up: f32,
    grain_ms: f32,
    mix: f32,

    dl: DelayLine,
    dr: DelayLine,
    phase_main: f32,
    phase_down: f32,
    phase_up: f32,

    shift_s: Smooth,
    grain_s: Smooth,
    mix_s: Smooth,
}

impl Pitch {
    /// Create the block (bypassed).
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            shift: 0.0,
            detune: 0.0,
            oct_down: 0.0,
            oct_up: 0.0,
            grain_ms: 40.0,
            mix: 1.0,
            dl: DelayLine::new(24_000),
            dr: DelayLine::new(24_000),
            phase_main: 0.0,
            phase_down: 0.0,
            phase_up: 0.0,
            shift_s: Smooth::default(),
            grain_s: Smooth::default(),
            mix_s: Smooth::default(),
        }
    }

    /// Prepare for a sample rate and maximum block size.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        let max = (self.sr * 0.135) as usize + 8;
        self.dl.prepare(max);
        self.dr.prepare(max);
        self.shift_s = Smooth::new(self.sr, 30.0);
        self.grain_s = Smooth::new(self.sr, 40.0);
        self.mix_s = Smooth::new(self.sr, 15.0);
        self.reset();
    }

    /// Clear delay memory and grain phases.
    pub fn reset(&mut self) {
        self.dl.reset();
        self.dr.reset();
        self.phase_main = 0.0;
        self.phase_down = 0.0;
        self.phase_up = 0.0;
        self.shift_s.snap(self.shift + self.detune * 0.01);
        self.grain_s.snap(self.grain_ms);
        self.mix_s.snap(self.mix);
    }

    /// `true` when the block is enabled.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::PITCH_ON);
        self.shift = p.get(params::PITCH_SHIFT);
        self.detune = p.get(params::PITCH_DETUNE);
        self.oct_down = clamp(p.get(params::PITCH_OCT_DOWN) / 100.0, 0.0, 1.0);
        self.oct_up = clamp(p.get(params::PITCH_OCT_UP) / 100.0, 0.0, 1.0);
        self.grain_ms = p.get(params::PITCH_GRAIN);
        self.mix = clamp(p.get(params::PITCH_MIX) / 100.0, 0.0, 1.0);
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
        for i in 0..n {
            let dry_l = flush(l[i]);
            let dry_r = flush(r[i]);
            self.dl.push(dry_l);
            self.dr.push(dry_r);

            let semis = self.shift_s.tick(self.shift + self.detune * 0.01);
            let grain_ms = self.grain_s.tick(self.grain_ms);
            let mix = self.mix_s.tick(self.mix);

            let span = (grain_ms * 0.001 * self.sr).max(32.0);
            let main_on = semis.abs() > 0.01;
            let mut wet_l = 0.0;
            let mut wet_r = 0.0;
            let mut weight = 0.0;

            if main_on {
                let ratio = exp2(semis / 12.0);
                self.phase_main += (1.0 - ratio) / span;
                self.phase_main -= self.phase_main.floor();
                let (a, b) = read_grain(&self.dl, &self.dr, self.phase_main, span);
                wet_l += a;
                wet_r += b;
                weight += 1.0;
            }
            if self.oct_down > 0.0001 {
                self.phase_down += 0.5 / span;
                self.phase_down -= self.phase_down.floor();
                let (a, b) = read_grain(&self.dl, &self.dr, self.phase_down, span);
                wet_l += a * self.oct_down;
                wet_r += b * self.oct_down;
                weight += self.oct_down;
            }
            if self.oct_up > 0.0001 {
                self.phase_up -= 1.0 / span;
                self.phase_up -= self.phase_up.floor();
                let (a, b) = read_grain(&self.dl, &self.dr, self.phase_up, span);
                wet_l += a * self.oct_up;
                wet_r += b * self.oct_up;
                weight += self.oct_up;
            }
            if weight < 1e-6 {
                // Nothing to shift: leave the dry signal alone even at 100% mix.
                continue;
            }
            let inv = 1.0 / weight.max(1.0);
            wet_l = flush(wet_l * inv);
            wet_r = flush(wet_r * inv);
            l[i] = dry_l * (1.0 - mix) + wet_l * mix;
            r[i] = dry_r * (1.0 - mix) + wet_r * mix;
        }
    }
}

impl Default for Pitch {
    fn default() -> Self {
        Self::new()
    }
}

/// Bit-crusher / sample-rate reducer with a tone control.
#[derive(Clone, Debug)]
pub struct LoFi {
    sr: f32,
    on: bool,
    bits: f32,
    divide: f32,
    jitter: f32,
    tone: f32,
    mix: f32,

    bits_s: Smooth,
    divide_s: Smooth,
    jitter_s: Smooth,
    tone_s: Smooth,
    mix_s: Smooth,
    tone_coef: f32,
    lp_l: f32,
    lp_r: f32,

    hold: f32,
    period: f32,
    held_l: f32,
    held_r: f32,
    rng: Rng,
}

impl LoFi {
    /// Create the block (bypassed).
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            bits: 14.0,
            divide: 1.0,
            jitter: 0.0,
            tone: 12_000.0,
            mix: 1.0,
            bits_s: Smooth::default(),
            divide_s: Smooth::default(),
            jitter_s: Smooth::default(),
            tone_s: Smooth::default(),
            mix_s: Smooth::default(),
            tone_coef: 0.5,
            lp_l: 0.0,
            lp_r: 0.0,
            hold: 0.0,
            period: 1.0,
            held_l: 0.0,
            held_r: 0.0,
            rng: Rng::new(0x10F1),
        }
    }

    /// Prepare for a sample rate and maximum block size.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.bits_s = Smooth::new(self.sr, 25.0);
        self.divide_s = Smooth::new(self.sr, 30.0);
        self.jitter_s = Smooth::new(self.sr, 40.0);
        self.tone_s = Smooth::new(self.sr, 30.0);
        self.mix_s = Smooth::new(self.sr, 15.0);
        self.reset();
    }

    /// Clear hold and filter state.
    pub fn reset(&mut self) {
        self.bits_s.snap(self.bits);
        self.divide_s.snap(self.divide);
        self.jitter_s.snap(self.jitter);
        self.tone_s.snap(self.tone);
        self.mix_s.snap(self.mix);
        self.hold = 0.0;
        self.period = self.divide.max(1.0);
        self.held_l = 0.0;
        self.held_r = 0.0;
        self.lp_l = 0.0;
        self.lp_r = 0.0;
        self.tone_coef = ((TAU * self.tone / self.sr).min(1.0)).max(0.001);
    }

    /// `true` when the block is enabled.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::LOFI_ON);
        self.bits = clamp(p.get(params::LOFI_BITS), 1.0, 16.0);
        self.divide = clamp(p.get(params::LOFI_DIV), 1.0, 32.0);
        self.jitter = clamp(p.get(params::LOFI_JITTER) / 100.0, 0.0, 1.0);
        self.tone = clamp(p.get(params::LOFI_TONE), 500.0, 16_000.0);
        self.mix = clamp(p.get(params::LOFI_MIX) / 100.0, 0.0, 1.0);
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
        for i in 0..n {
            let dry_l = flush(l[i]);
            let dry_r = flush(r[i]);
            let bits = self.bits_s.tick(self.bits);
            let div = self.divide_s.tick(self.divide);
            let jit = self.jitter_s.tick(self.jitter);
            let tone = self.tone_s.tick(self.tone);
            let mix = self.mix_s.tick(self.mix);

            self.hold += 1.0;
            if self.hold >= self.period {
                self.hold -= self.period;
                self.held_l = dry_l;
                self.held_r = dry_r;
                let wobble = if jit > 0.0001 {
                    1.0 + jit * 0.9 * self.rng.next_bipolar()
                } else {
                    1.0
                };
                self.period = (div * wobble).clamp(1.0, 33.0);
            }

            let levels = exp2(clamp(bits, 1.0, 16.0) - 1.0);
            let quant = |x: f32| (x * levels).round() / levels;
            let mut wet_l = quant(self.held_l);
            let mut wet_r = quant(self.held_r);

            // `tone_s` already smooths the cutoff; deriving the coefficient
            // directly keeps a fully-open tone control transparent.
            let coef = ((TAU * tone / self.sr).min(1.0)).max(0.001);
            self.tone_coef = coef;
            self.lp_l += (wet_l - self.lp_l) * coef;
            self.lp_r += (wet_r - self.lp_r) * coef;
            wet_l = flush(self.lp_l).clamp(-1.2, 1.2);
            wet_r = flush(self.lp_r).clamp(-1.2, 1.2);

            l[i] = dry_l * (1.0 - mix) + wet_l * mix;
            r[i] = dry_r * (1.0 - mix) + wet_r * mix;
        }
    }
}

impl Default for LoFi {
    fn default() -> Self {
        Self::new()
    }
}

/// Envelope-controlled state-variable filter.
///
/// The envelope follows the mono sum of the input, so both channels get the
/// same cutoff and the filter stays centred. Attack and release are separate,
/// which is what gives a wah its vowel-like sweep instead of a tremolo.
#[derive(Clone, Debug)]
pub struct AutoWah {
    sr: f32,
    on: bool,
    sens: f32,
    attack: f32,
    release: f32,
    resonance: f32,
    mode: usize,
    mix: f32,

    env: f32,
    cutoff: f32,
    filt_l: Svf,
    filt_r: Svf,
    att_coef: f32,
    rel_coef: f32,
    sens_s: Smooth,
    res_s: Smooth,
    mix_s: Smooth,
}

impl AutoWah {
    /// Create the block (bypassed).
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            sens: 5.0,
            attack: 8.0,
            release: 180.0,
            resonance: 3.5,
            mode: 1,
            mix: 1.0,
            env: 0.0,
            cutoff: 300.0,
            filt_l: Svf::default(),
            filt_r: Svf::default(),
            att_coef: 0.01,
            rel_coef: 0.0001,
            sens_s: Smooth::default(),
            res_s: Smooth::default(),
            mix_s: Smooth::default(),
        }
    }

    /// Prepare for a sample rate and maximum block size.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.sens_s = Smooth::new(self.sr, 20.0);
        self.res_s = Smooth::new(self.sr, 30.0);
        self.mix_s = Smooth::new(self.sr, 15.0);
        self.filt_l
            .set(400.0, self.resonance, self.sr);
        self.filt_r
            .set(400.0, self.resonance, self.sr);
        self.reset();
    }

    /// Clear envelope and filter state.
    pub fn reset(&mut self) {
        self.env = 0.0;
        self.cutoff = 300.0;
        self.filt_l.reset();
        self.filt_r.reset();
        self.sens_s.snap(self.sens);
        self.res_s.snap(self.resonance);
        self.mix_s.snap(self.mix);
    }

    /// `true` when the block is enabled.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Current filter cutoff in Hz (useful for metering and tests).
    pub fn cutoff_hz(&self) -> f32 {
        self.cutoff
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.on = p.on(params::AW_ON);
        self.sens = clamp(p.get(params::AW_SENS), 0.0, 10.0);
        self.attack = clamp(p.get(params::AW_ATTACK), 1.0, 200.0);
        self.release = clamp(p.get(params::AW_RELEASE), 20.0, 1000.0);
        self.resonance = clamp(p.get(params::AW_RES), 0.5, 12.0);
        self.mode = p.choice(params::AW_MODE).min(2);
        self.mix = clamp(p.get(params::AW_MIX) / 100.0, 0.0, 1.0);
        self.att_coef = 1.0 - one_pole_coef((self.attack * 0.001).max(0.0001), self.sr);
        self.rel_coef = 1.0 - one_pole_coef((self.release * 0.001).max(0.0001), self.sr);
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
        let mode = match self.mode {
            1 => SvfMode::BandNorm,
            2 => SvfMode::High,
            _ => SvfMode::Low,
        };
        self.filt_l.set_mode(mode);
        self.filt_r.set_mode(mode);
        for i in 0..n {
            let dry_l = flush(l[i]);
            let dry_r = flush(r[i]);
            let sens = self.sens_s.tick(self.sens);
            let res = self.res_s.tick(self.resonance);
            let mix = self.mix_s.tick(self.mix);

            let mid = (dry_l + dry_r) * 0.5;
            let level = mid.abs() * (0.35 + sens * 0.33);
            let target = level.min(1.4);
            let coef = if target > self.env {
                self.att_coef
            } else {
                self.rel_coef
            };
            self.env = flush(self.env + (target - self.env) * coef);

            // 220 Hz closed, ~5 kHz open; a little above the envelope so the
            // filter never chokes on quiet picking.
            let e = clamp(self.env * 1.15, 0.0, 1.0);
            self.cutoff = 220.0 * exp2(e * 4.5);
            self.filt_l.set(self.cutoff, res, self.sr);
            self.filt_r.set(self.cutoff, res, self.sr);
            let wet_l = self.filt_l.process(dry_l);
            let wet_r = self.filt_r.process(dry_r);

            l[i] = dry_l * (1.0 - mix) + wet_l * mix;
            r[i] = dry_r * (1.0 - mix) + wet_r * mix;
        }
    }
}

impl Default for AutoWah {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pitch(p: &Params, sr: f32) -> Pitch {
        let mut b = Pitch::new();
        b.prepare(sr, 256);
        b.update(p);
        b.reset();
        b
    }

    fn lofi(p: &Params) -> LoFi {
        let mut b = LoFi::new();
        b.prepare(48_000.0, 256);
        b.update(p);
        b.reset();
        b
    }

    fn autowah(p: &Params) -> AutoWah {
        let mut b = AutoWah::new();
        b.prepare(48_000.0, 256);
        b.update(p);
        b.reset();
        b
    }

    fn sine_block(l: &mut [f32], r: &mut [f32], offset: usize, freq: f32, amp: f32) {
        for i in 0..l.len() {
            let t = (offset + i) as f32 / 48_000.0;
            let v = (TAU * freq * t).sin() * amp;
            l[i] = v;
            r[i] = v;
        }
    }

    /// Magnitude of `signal` at `freq` (single-bin DFT with a Hann window).
    fn mag_at(signal: &[f32], freq: f32, sr: f32) -> f32 {
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        let n = signal.len();
        let mut wsum = 0.0f64;
        for (i, &x) in signal.iter().enumerate() {
            let w =
                0.5 - 0.5 * (core::f64::consts::TAU * i as f64 / n.max(2) as f64).cos();
            let p = (core::f64::consts::TAU as f32) * freq * i as f32 / sr;
            re += (x as f64 * w * p.cos() as f64) as f64;
            im += (x as f64 * w * p.sin() as f64) as f64;
            wsum += w;
        }
        ((re * re + im * im).sqrt() / wsum.max(1.0)) as f32
    }

    /// Coarse peak-frequency estimate (1 Hz grid, Hann window).
    fn peak_freq(signal: &[f32], lo: f32, hi: f32, sr: f32) -> f32 {
        let mut best = (0.0f32, 0.0f32);
        let mut f = lo;
        while f <= hi {
            let m = mag_at(signal, f, sr);
            if m > best.1 {
                best = (f, m);
            }
            f += 1.0;
        }
        best.0
    }

    fn render_pitch(shift: f32) -> Vec<f32> {
        let mut p = Params::new();
        p.set(params::PITCH_ON, 1.0);
        p.set(params::PITCH_SHIFT, shift);
        p.set(params::PITCH_MIX, 100.0);
        p.set(params::PITCH_GRAIN, 100.0);
        let mut b = pitch(&p, 48_000.0);
        let mut out = Vec::new();
        let mut off = 0usize;
        for _ in 0..90 {
            let mut l = [0.0f32; 256];
            let mut r = [0.0f32; 256];
            sine_block(&mut l, &mut r, off, 220.0, 0.35);
            b.process(&mut l, &mut r);
            out.extend_from_slice(&l[..]);
            off += 256;
        }
        out
    }

    #[test]
    fn pitch_bypass_is_bit_transparent() {
        let mut p = Params::new();
        p.set(params::PITCH_ON, 0.0);
        let mut b = pitch(&p, 48_000.0);
        let mut l = [0.123f32; 128];
        let mut r = [-0.456f32; 128];
        b.process(&mut l, &mut r);
        assert!(l.iter().all(|v| *v == 0.123));
        assert!(r.iter().all(|v| *v == -0.456));
    }

    #[test]
    fn pitch_shifts_up_and_down() {
        // Analyse the settled second half only: the first grains are a fade-in.
        let up = render_pitch(12.0);
        let down = render_pitch(-12.0);
        let tail = |v: &[f32]| v[v.len() / 2..].to_vec();
        let up_tail = tail(&up);
        let down_tail = tail(&down);
        let up_at_440 = mag_at(&up_tail, 440.0, 48_000.0);
        let up_at_220 = mag_at(&up_tail, 220.0, 48_000.0);
        let down_at_110 = mag_at(&down_tail, 110.0, 48_000.0);
        let down_at_220 = mag_at(&down_tail, 220.0, 48_000.0);
        assert!(
            up_at_440 > up_at_220 * 3.0,
            "octave up weak: 440 {up_at_440}, 220 {up_at_220}"
        );
        assert!(
            down_at_110 > down_at_220 * 3.0,
            "octave down weak: 110 {down_at_110}, 220 {down_at_220}"
        );
        let up_hz = peak_freq(&up_tail, 300.0, 560.0, 48_000.0);
        let down_hz = peak_freq(&down_tail, 70.0, 170.0, 48_000.0);
        assert!((up_hz - 440.0).abs() < 8.0, "octave up landed at {up_hz} Hz");
        assert!(
            (down_hz - 110.0).abs() < 8.0,
            "octave down landed at {down_hz} Hz"
        );
    }

    #[test]
    fn pitch_is_block_size_invariant() {
        let mut p = Params::new();
        p.set(params::PITCH_ON, 1.0);
        p.set(params::PITCH_SHIFT, 5.0);
        p.set(params::PITCH_OCT_DOWN, 50.0);
        p.set(params::PITCH_MIX, 100.0);
        let mut a = pitch(&p, 48_000.0);
        let mut b = pitch(&p, 48_000.0);
        let mut la = [0.0f32; 512];
        let mut ra = [0.0f32; 512];
        let mut lb = [0.0f32; 512];
        let mut rb = [0.0f32; 512];
        sine_block(&mut la, &mut ra, 0, 180.0, 0.4);
        lb.copy_from_slice(&la);
        rb.copy_from_slice(&ra);
        a.process(&mut la, &mut ra);
        for i in 0..lb.len() {
            b.process(&mut lb[i..=i], &mut rb[i..=i]);
        }
        let err = (0..la.len())
            .map(|i| (la[i] - lb[i]).abs().max((ra[i] - rb[i]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err < 1e-5, "pitch block size changed output: {err}");
    }

    #[test]
    fn lofi_stays_finite_at_extremes() {
        let mut p = Params::new();
        p.set(params::LOFI_ON, 1.0);
        p.set(params::LOFI_BITS, 1.0);
        p.set(params::LOFI_DIV, 32.0);
        p.set(params::LOFI_JITTER, 100.0);
        p.set(params::LOFI_TONE, 500.0);
        p.set(params::LOFI_MIX, 100.0);
        let mut b = lofi(&p);
        let mut peak = 0.0f32;
        for k in 0..20 {
            let mut l = [0.0f32; 128];
            let mut r = [0.0f32; 128];
            sine_block(&mut l, &mut r, k * 128, 330.0, 0.8);
            b.process(&mut l, &mut r);
            for (&x, &y) in l.iter().zip(r.iter()) {
                assert!(x.is_finite() && y.is_finite());
                peak = peak.max(x.abs()).max(y.abs());
            }
        }
        assert!(peak < 1.3, "lo-fi exploded: {peak}");
    }

    #[test]
    fn lofi_quantises_the_signal() {
        let mut p = Params::new();
        p.set(params::LOFI_ON, 1.0);
        p.set(params::LOFI_BITS, 2.0);
        p.set(params::LOFI_MIX, 100.0);
        p.set(params::LOFI_TONE, 16_000.0);
        let mut b = lofi(&p);
        let mut l = [0.0f32; 1024];
        let mut r = [0.0f32; 1024];
        sine_block(&mut l, &mut r, 0, 110.0, 0.9);
        b.process(&mut l, &mut r);
        let mut levels: Vec<i32> = l
            .iter()
            .map(|v| (v * 1000.0).round() as i32)
            .collect();
        levels.sort_unstable();
        levels.dedup();
        assert!(
            levels.len() <= 8,
            "2-bit output had {} distinct levels",
            levels.len()
        );
    }

    #[test]
    fn lofi_bypass_is_bit_transparent() {
        let mut p = Params::new();
        p.set(params::LOFI_ON, 0.0);
        let mut b = lofi(&p);
        let mut l = [0.123f32; 128];
        let mut r = [-0.456f32; 128];
        b.process(&mut l, &mut r);
        assert!(l.iter().all(|v| *v == 0.123));
        assert!(r.iter().all(|v| *v == -0.456));
    }

    #[test]
    fn autowah_follows_the_envelope() {
        let mut p = Params::new();
        p.set(params::AW_ON, 1.0);
        p.set(params::AW_SENS, 8.0);
        p.set(params::AW_ATTACK, 2.0);
        p.set(params::AW_RELEASE, 40.0);
        p.set(params::AW_MIX, 100.0);
        let mut b = autowah(&p);
        // Loud burst raises the cutoff.
        let mut l = [0.0f32; 256];
        let mut r = [0.0f32; 256];
        sine_block(&mut l, &mut r, 0, 160.0, 0.8);
        b.process(&mut l, &mut r);
        let loud = b.cutoff_hz();
        // Silence lets the envelope fall and the filter close again.
        for k in 0..40 {
            let mut l = [0.0f32; 256];
            let mut r = [0.0f32; 256];
            sine_block(&mut l, &mut r, 256 + k * 256, 160.0, 0.0);
            b.process(&mut l, &mut r);
        }
        let quiet = b.cutoff_hz();
        assert!(loud > 900.0, "auto-wah never opened: {loud}");
        assert!(quiet < loud * 0.4, "auto-wah never closed: {quiet} vs {loud}");
    }

    #[test]
    fn autowah_is_block_size_invariant() {
        let mut p = Params::new();
        p.set(params::AW_ON, 1.0);
        p.set(params::AW_SENS, 6.0);
        p.set(params::AW_RES, 6.0);
        p.set(params::AW_MIX, 100.0);
        let mut a = autowah(&p);
        let mut b = autowah(&p);
        let mut la = [0.0f32; 512];
        let mut ra = [0.0f32; 512];
        let mut lb = [0.0f32; 512];
        let mut rb = [0.0f32; 512];
        sine_block(&mut la, &mut ra, 0, 90.0, 0.6);
        lb.copy_from_slice(&la);
        rb.copy_from_slice(&ra);
        a.process(&mut la, &mut ra);
        for i in 0..lb.len() {
            b.process(&mut lb[i..=i], &mut rb[i..=i]);
        }
        let err = (0..la.len())
            .map(|i| (la[i] - lb[i]).abs().max((ra[i] - rb[i]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err < 1e-5, "auto-wah block size changed output: {err}");
    }

    #[test]
    fn every_block_survives_noise_at_extreme_settings() {
        let mut p = Params::new();
        p.set(params::PITCH_ON, 1.0);
        p.set(params::PITCH_SHIFT, 24.0);
        p.set(params::PITCH_OCT_UP, 100.0);
        p.set(params::PITCH_OCT_DOWN, 100.0);
        p.set(params::PITCH_GRAIN, 10.0);
        p.set(params::LOFI_ON, 1.0);
        p.set(params::LOFI_BITS, 1.0);
        p.set(params::LOFI_DIV, 32.0);
        p.set(params::AW_ON, 1.0);
        p.set(params::AW_SENS, 10.0);
        p.set(params::AW_RES, 12.0);
        p.set(params::AW_MODE, 2.0);
        let mut pi = pitch(&p, 48_000.0);
        let mut lo = lofi(&p);
        let mut aw = autowah(&p);
        let mut rng = Rng::new(7);
        for _ in 0..30 {
            let mut l = [0.0f32; 128];
            let mut r = [0.0f32; 128];
            for i in 0..128 {
                l[i] = rng.next_bipolar() * 0.9;
                r[i] = rng.next_bipolar() * 0.9;
            }
            pi.process(&mut l, &mut r);
            assert!(l.iter().chain(r.iter()).all(|v| v.is_finite()));
            lo.process(&mut l, &mut r);
            assert!(l.iter().chain(r.iter()).all(|v| v.is_finite()));
            aw.process(&mut l, &mut r);
            assert!(l.iter().chain(r.iter()).all(|v| v.is_finite()));
            assert!(l.iter().chain(r.iter()).all(|v| v.abs() < 6.0));
        }
    }
}

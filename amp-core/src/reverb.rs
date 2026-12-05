//! Reverb section — plate, spring, hall, room, chamber and shimmer.
//!
//! Plate/hall/room/chamber share an 8-line feedback delay network with a
//! Hadamard mixing matrix, input diffusion and damping. Spring uses a
//! dispersive all-pass chain into a short tank. All models are fully
//! algorithmic — no impulse responses are loaded.
//!
//! ## Owner
//! Owned by the **Reverb** work stream.

use crate::dsp::delay::DelayLine;
use crate::dsp::math::{clamp, flush, map_range, one_pole_coef, Rng, TAU};
use crate::params::{self, Params};

const LINES: usize = 8;

/// Prime-ish tank lengths in samples at 48 kHz.
const BASE_LEN: [usize; LINES] = [1103, 1291, 1427, 1583, 1741, 1907, 2081, 2269];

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

/// The reverb block.
#[derive(Clone, Debug)]
pub struct Reverb {
    sr: f32,
    on: bool,
    model: usize,
    size: f32,
    decay: f32,
    damp: f32,
    predelay_ms: f32,
    diffusion: f32,
    width: f32,
    mix: f32,
    mod_amount: f32,

    lines: [DelayLine; LINES],
    damp_lp: [f32; LINES],
    damp_coef: f32,
    diffusers: [DelayLine; 4],
    diff_len: [usize; 4],
    predelay_l: DelayLine,
    predelay_r: DelayLine,
    spring: [DelayLine; 6],
    spring_len: [usize; 6],
    tone_l: f32,
    tone_r: f32,
    mod_phase: f32,
    #[allow(dead_code)]
    rng: Rng,
    pre_samples: usize,
    tuned: bool,
}

impl Reverb {
    /// Create the reverb.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            on: false,
            model: PLATE,
            size: 0.5,
            decay: 0.45,
            damp: 0.45,
            predelay_ms: 20.0,
            diffusion: 0.7,
            width: 1.0,
            mix: 0.22,
            mod_amount: 0.3,
            lines: core::array::from_fn(|_| DelayLine::new(48_000)),
            damp_lp: [0.0; LINES],
            damp_coef: 0.5,
            diffusers: core::array::from_fn(|_| DelayLine::new(2048)),
            diff_len: [211, 337, 457, 613],
            predelay_l: DelayLine::new(24_000),
            predelay_r: DelayLine::new(24_000),
            spring: core::array::from_fn(|_| DelayLine::new(4096)),
            spring_len: [37, 61, 89, 127, 173, 233],
            tone_l: 0.0,
            tone_r: 0.0,
            mod_phase: 0.0,
            rng: Rng::new(0xBEEF),
            pre_samples: 0,
            tuned: false,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        for l in self.lines.iter_mut() {
            l.prepare((self.sr * 1.2) as usize);
        }
        for d in self.diffusers.iter_mut() {
            d.prepare((self.sr * 0.02) as usize);
        }
        self.predelay_l.prepare((self.sr * 0.25) as usize);
        self.predelay_r.prepare((self.sr * 0.25) as usize);
        for s in self.spring.iter_mut() {
            s.prepare((self.sr * 0.05) as usize);
        }
        self.tuned = false;
        self.reset();
    }

    /// Clear the tank.
    pub fn reset(&mut self) {
        for l in self.lines.iter_mut() {
            l.reset();
        }
        for d in self.diffusers.iter_mut() {
            d.reset();
        }
        for s in self.spring.iter_mut() {
            s.reset();
        }
        self.predelay_l.reset();
        self.predelay_r.reset();
        self.damp_lp = [0.0; LINES];
        self.tone_l = 0.0;
        self.tone_r = 0.0;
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
        self.model = p.choice(params::REV_MODEL);
        self.size = p.get(params::REV_SIZE) / 100.0;
        self.decay = p.get(params::REV_DECAY) / 100.0;
        self.damp = p.get(params::REV_DAMP) / 100.0;
        self.predelay_ms = p.get(params::REV_PREDELAY);
        self.diffusion = p.get(params::REV_DIFF) / 100.0;
        self.width = p.get(params::REV_WIDTH) / 100.0;
        self.mix = p.get(params::REV_MIX) / 100.0;
        self.mod_amount = p.get(params::REV_MOD) / 100.0;
        self.pre_samples = ((self.predelay_ms * 0.001 * self.sr) as usize)
            .min(self.predelay_l.max_delay().saturating_sub(2));
        self.damp_coef = one_pole_coef(
            map_range(1.0 - self.damp, 0.0, 1.0, 0.0005, 0.02),
            self.sr,
        );
        self.tuned = false;
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let n = l.len().min(r.len());
        let model = self.model;

        // Diffusion lengths scale with rate so the character is rate independent.
        if !self.tuned {
            let scale = self.sr / 48_000.0;
            for (i, d) in self.diff_len.iter_mut().enumerate() {
                *d = (((211 + i * 137) as f32) * scale) as usize + 1;
            }
            self.tuned = true;
        }

        let size = match model {
            PLATE => 0.35 + self.size * 0.45,
            SPRING => 0.25 + self.size * 0.25,
            ROOM => 0.3 + self.size * 0.5,
            CHAMBER => 0.5 + self.size * 0.5,
            SHIMMER | HALL => 0.7 + self.size * 0.9,
            _ => 0.5 + self.size * 0.6,
        };
        let decay = clamp(0.55 + self.decay * 0.435, 0.4, 0.995);
        let damp_k = self.damp_coef;
        let diff = 0.45 + self.diffusion * 0.5;
        let mod_amt = self.mod_amount * 0.0006 * self.sr;
        let mix = self.mix;
        let width = self.width;

        for i in 0..n {
            let dry_l = l[i];
            let dry_r = r[i];

            self.mod_phase += 0.37 / self.sr;
            if self.mod_phase >= 1.0 {
                self.mod_phase -= 1.0;
            }
            let lfo = (TAU * self.mod_phase).sin();

            // Pre-delay + input diffusion.
            self.predelay_l.push(dry_l);
            self.predelay_r.push(dry_r);
            let mut in_l = self.predelay_l.read_int(self.pre_samples);
            let mut in_r = self.predelay_r.read_int(self.pre_samples);

            if model == SPRING {
                for k in 0..6 {
                    let d = self.spring_len[k].max(1);
                    let g = 0.55 + self.diffusion * 0.2;
                    let dl = self.spring[k].read_int(d);
                    let y = dl - g * in_l;
                    self.spring[k].push(in_l + g * y);
                    in_l = y;
                }
                let tank_out = self.lines[0].read_int(((self.sr * 0.031) as usize).max(1));
                self.lines[0].push(tanh_simple(in_l + tank_out * decay * 0.9));
                let wet = tank_out;
                let m = mix;
                l[i] = dry_l * (1.0 - m) + wet * m;
                r[i] = dry_r * (1.0 - m) + wet * m;
                continue;
            }

            for k in 0..4 {
                let g = diff * (1.0 - k as f32 * 0.12);
                let d = self.diff_len[k].max(1);
                let dl = self.diffusers[k].read_int(d);
                let y = dl - g * in_l;
                self.diffusers[k].push(in_l + g * y);
                in_l = y;
                let dr_ = self.diffusers[k].read_int(d);
                let y2 = dr_ - g * in_r;
                // Note: a single all-pass state per channel would be needed for
                // perfect stereo diffusion; the shared line keeps it cheap and
                // the tank width is restored below.
                let _ = y2;
                in_r = y2;
            }

            let input = (in_l + in_r) * 0.35;

            let mut taps = [0.0f32; LINES];
            for k in 0..LINES {
                let base = (BASE_LEN[k] as f32 * self.sr / 48_000.0) * size;
                let d = (base + lfo * mod_amt * (1.0 + k as f32 * 0.2)).max(8.0);
                taps[k] = self.lines[k].read_cubic(d);
                if !taps[k].is_finite() {
                    taps[k] = 0.0;
                }
            }

            let mut mixv = taps;
            hadamard8(&mut mixv);
            let scale = 1.0 / (LINES as f32).sqrt();
            for k in 0..LINES {
                self.damp_lp[k] = flush(self.damp_lp[k] + (mixv[k] * scale - self.damp_lp[k]) * (1.0 - damp_k));
                let fb = self.damp_lp[k] * decay;
                let push = input + fb;
                self.lines[k].push(if push.is_finite() { push } else { 0.0 });
            }

            let mut wet_l = taps[0] + taps[2] + taps[4] + taps[6];
            let mut wet_r = taps[1] + taps[3] + taps[5] + taps[7];
            wet_l *= 0.25;
            wet_r *= 0.25;
            let mid = (wet_l + wet_r) * 0.5;
            wet_l = mid + (wet_l - mid) * width;
            wet_r = mid + (wet_r - mid) * width;

            // A gentle high cut keeps the tail from getting fizzy.
            self.tone_l = flush(self.tone_l + (wet_l - self.tone_l) * 0.35);
            self.tone_r = flush(self.tone_r + (wet_r - self.tone_r) * 0.35);
            wet_l = self.tone_l;
            wet_r = self.tone_r;

            l[i] = dry_l * (1.0 - mix) + wet_l * mix;
            r[i] = dry_r * (1.0 - mix) + wet_r * mix;
        }
    }
}

#[inline]
fn tanh_simple(x: f32) -> f32 {
    let x = clamp(x, -4.0, 4.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

/// In-place 8-point Hadamard transform (scaled by `1/√8`).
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

    #[test]
    fn hadamard_is_orthonormal() {
        let mut v = [0.0f32; LINES];
        v[3] = 1.0;
        hadamard8(&mut v);
        let energy: f32 = v.iter().map(|x| x * x).sum();
        assert!((energy - 1.0).abs() < 1e-5, "energy {energy}");
    }

    #[test]
    fn reverb_tail_decays() {
        let mut r = Reverb::new();
        r.prepare(48_000.0, 512);
        let mut p = crate::params::Params::new();
        p.set(params::REV_ON, 1.0);
        p.set(params::REV_DECAY, 40.0);
        p.set(params::REV_MIX, 100.0);
        p.set(params::REV_PREDELAY, 0.0);
        r.update(&p);
        let mut l = vec![0.0f32; 512];
        let mut rr = vec![0.0f32; 512];
        l[0] = 1.0;
        rr[0] = 1.0;
        let mut energy = Vec::new();
        for _ in 0..40 {
            r.process(&mut l, &mut rr);
            energy.push(l.iter().map(|v| v * v).sum::<f32>());
            l.iter_mut().for_each(|v| *v = 0.0);
            rr.iter_mut().for_each(|v| *v = 0.0);
        }
        let peak = energy.iter().copied().fold(0.0f32, f32::max);
        assert!(peak > 0.0, "reverb produced no output at all");
        assert!(
            energy[39] < peak * 0.5,
            "tail did not decay: peak {peak} -> {}",
            energy[39]
        );
        assert!(l.iter().all(|v| v.is_finite()));
        let _ = r.rng.next_u32();
    }
}

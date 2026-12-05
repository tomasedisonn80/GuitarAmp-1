//! Procedural impulse-response synthesis.
//!
//! Cabinets are modelled as a small set of resonant "modes" (cone, box, coil,
//! breakup) plus a noise-excited broadband component, an early-reflection
//! cluster and a diffuse tail. That gives an IR with the time-domain shape of a
//! close-miked cabinet without shipping any sample data.

use super::math::{blackman, Rng};
use super::noise::Noise;

/// One resonant mode of a speaker / cabinet.
#[derive(Clone, Copy, Debug)]
pub struct Mode {
    /// Resonant frequency in Hz.
    pub freq: f32,
    /// Quality factor.
    pub q: f32,
    /// Relative level in dB.
    pub gain_db: f32,
    /// Decay time in milliseconds (`0` = derive from Q).
    pub decay_ms: f32,
}

impl Mode {
    /// Build a mode.
    pub const fn new(freq: f32, q: f32, gain_db: f32, decay_ms: f32) -> Self {
        Self {
            freq,
            q,
            gain_db,
            decay_ms,
        }
    }
}

/// Synthesise an IR from modal data.
///
/// `noise` blends in a noise-excited broadband excitation (`0..1`), which is
/// what makes the response sound like a *moving* cone rather than a synth.
pub fn modal_ir(modes: &[Mode], len: usize, sr: f32, seed: u32, noise: f32, out: &mut [f32]) {
    out.iter_mut().take(len).for_each(|v| *v = 0.0);
    if len == 0 || sr <= 0.0 {
        return;
    }
    let mut rng = Rng::new(seed);
    for m in modes {
        let f = m.freq.clamp(10.0, sr * 0.48);
        let q = m.q.max(0.1);
        let decay_s = if m.decay_ms > 0.0 {
            m.decay_ms * 0.001
        } else {
            (q / (core::f32::consts::PI * f)).clamp(0.002, 0.6)
        };
        let amp = super::math::db_to_gain(m.gain_db);
        let phase = rng.next_f32() * core::f32::consts::TAU;
        let w = 2.0 * core::f32::consts::PI * f / sr;
        let mut env = 1.0f32;
        let decay_per_sample = (-1.0 / (decay_s * sr)).exp();
        for (n, o) in out.iter_mut().take(len).enumerate() {
            let s = (w * n as f32 + phase).sin() * env * amp;
            *o += s;
            env *= decay_per_sample;
        }
    }
    if noise > 0.0 {
        let mut nz = Noise::new(seed ^ 0x51ED_270B);
        let mut lp = 0.0f32;
        let mut hp = 0.0f32;
        let mut prev = 0.0f32;
        let k = noise;
        for (n, o) in out.iter_mut().take(len).enumerate() {
            let w = nz.white();
            lp = lp * 0.82 + w * 0.18;
            hp = 0.94 * (hp + lp - prev);
            prev = lp;
            let click_env = if n < 48 { 1.0 } else { 0.0 };
            // The noise component decays with the cone, so the IR tail stays tight.
            let env = (-3.5 * n as f32 / len as f32).exp();
            *o += (lp * 0.5 + hp * 0.35) * k * env + w * click_env * k * 0.4;
        }
    }
    // Short fade-out so the IR never clicks at its end.
    let fade = (len / 8).max(1);
    for i in 0..fade {
        let g = i as f32 / fade as f32;
        out[len - 1 - i] *= g;
    }
}

/// Add a cluster of early reflections.
pub fn add_early_reflections(ir: &mut [f32], sr: f32, seed: u32, amount: f32, spread_ms: f32) {
    if amount <= 0.0 || ir.len() < 64 {
        return;
    }
    let mut rng = Rng::new(seed);
    let count = 14;
    let max_delay = (sr * spread_ms * 0.001) as usize;
    for _ in 0..count {
        let d = (rng.next_f32() * max_delay as f32) as usize + 1;
        if d >= ir.len() {
            continue;
        }
        let g = (0.2 + rng.next_f32() * 0.55) * amount * (1.0 - d as f32 / max_delay as f32);
        let sign = if rng.next_f32() > 0.5 { 1.0 } else { -1.0 };
        for k in d..ir.len() {
            ir[k] += ir[k - d] * g * sign;
        }
    }
}

/// Apply a smooth spectral tilt to an IR (positive = brighter).
pub fn tilt(ir: &mut [f32], sr: f32, tilt_db: f32) {
    if tilt_db.abs() < 1e-3 {
        return;
    }
    let mut lp = 0.0f32;
    let k = super::math::one_pole_coef(0.0002, sr);
    let g = super::math::db_to_gain(tilt_db);
    for v in ir.iter_mut() {
        lp = lp * k + *v * (1.0 - k);
        *v = lp + (*v - lp) * g;
    }
}

/// Windowed-sinc low pass applied directly to an IR.
pub fn brickwall_lowpass(len: usize, cutoff: f32, sr: f32, taps: usize) -> Vec<f32> {
    let n = (taps.max(9) | 1).min(63);
    let c = (n - 1) / 2;
    let fc = (cutoff / sr).clamp(0.001, 0.49);
    let mut h = [0.0f32; 64];
    for j in 0..n {
        let x = (j as f32 - c as f32) * 2.0 * fc;
        h[j] = 2.0 * fc * super::math::sinc(x) * blackman(j, n);
    }
    let sum: f32 = h[..n].iter().sum();
    if sum.abs() > 1e-9 {
        h[..n].iter_mut().for_each(|v| *v /= sum);
    }
    let _ = len;
    h[..n].to_vec()
}

/// Apply a windowed-sinc low pass directly to an IR (design-time only).
pub fn lowpass_fir(ir: &mut [f32], cutoff: f32, sr: f32, taps: usize) {
    if ir.is_empty() || cutoff <= 0.0 || sr <= 0.0 {
        return;
    }
    // Allocation-free: this runs when a host changes a cab/mic parameter, so
    // it must not touch the heap. The IR is at most `MAX_IR` taps.
    let n = (taps.max(9) | 1).min(63);
    let c = (n - 1) / 2;
    let fc = (cutoff / sr).clamp(0.001, 0.49);
    let mut h = [0.0f32; 64];
    for j in 0..n {
        let x = (j as f32 - c as f32) * 2.0 * fc;
        h[j] = 2.0 * fc * super::math::sinc(x) * blackman(j, n);
    }
    let sum: f32 = h[..n].iter().sum();
    if sum.abs() > 1e-9 {
        h[..n].iter_mut().for_each(|v| *v /= sum);
    }
    let len = ir.len().min(crate::cab::MAX_IR);
    let mut orig = [0.0f32; crate::cab::MAX_IR];
    orig[..len].copy_from_slice(&ir[..len]);
    for i in 0..len {
        let mut acc = 0.0f32;
        for k in 0..n {
            if i >= k {
                acc += orig[i - k] * h[k];
            }
        }
        ir[i] = acc;
    }
}

/// Scale so the IR's total energy matches `target` (a loudness proxy that does
/// not favour dark or bright cabinets), then keep the peak inside ±0.98.
pub fn normalize_energy(ir: &mut [f32], target: f32) {
    let energy = ir.iter().map(|v| v * v).sum::<f32>().sqrt();
    if energy > 1e-9 {
        let g = target / energy;
        ir.iter_mut().for_each(|v| *v *= g);
    }
    let p = ir.iter().fold(0.0f32, |a, b| a.max(b.abs()));
    if p > 0.98 {
        let g = 0.98 / p;
        ir.iter_mut().for_each(|v| *v *= g);
    }
}

/// Average magnitude of an IR across `lo..hi` Hz.
///
/// Energy normalization is bandwidth-dependent: a 96 kHz IR carries content
/// up to 48 kHz, so its in-band level would drop compared with a 48 kHz IR.
/// Measuring (and normalizing) the average magnitude over the guitar band
/// keeps the cabinet's loudness and tonal balance identical at every rate.
pub fn band_level(ir: &[f32], sr: f32, lo: f32, hi: f32) -> f32 {
    if ir.is_empty() || sr <= 0.0 {
        return 0.0;
    }
    let points = 24usize;
    let mut sum = 0.0f32;
    for k in 0..points {
        let t = k as f32 / (points - 1) as f32;
        let f = lo * (hi / lo).powf(t);
        let w = core::f32::consts::TAU * f / sr;
        let (mut re, mut im) = (0.0f32, 0.0f32);
        for (i, x) in ir.iter().enumerate() {
            let ph = w * i as f32;
            re += x * ph.cos();
            im -= x * ph.sin();
        }
        sum += (re * re + im * im).sqrt();
    }
    sum / points as f32
}

/// Normalize an IR so its average magnitude across `lo..hi` Hz is `target`.
pub fn normalize_band(ir: &mut [f32], sr: f32, lo: f32, hi: f32, target: f32) {
    let avg = band_level(ir, sr, lo, hi);
    if avg > 1e-9 && avg.is_finite() {
        let g = target / avg;
        ir.iter_mut().for_each(|v| *v *= g);
    }
}

/// Delay an IR by `n` samples, filling the head with silence.
pub fn delay_in_place(ir: &mut [f32], n: usize) {
    if n == 0 || n >= ir.len() {
        return;
    }
    ir.copy_within(0..ir.len() - n, n);
    ir[..n].iter_mut().for_each(|v| *v = 0.0);
}

/// Peak-normalise an IR.
pub fn normalize(ir: &mut [f32], peak: f32) {
    let p = ir.iter().fold(0.0f32, |a, b| a.max(b.abs()));
    if p > 1e-9 {
        let g = peak / p;
        ir.iter_mut().for_each(|v| *v *= g);
    }
}

/// Remove the DC component of an IR.
pub fn remove_dc(ir: &mut [f32]) {
    if ir.is_empty() {
        return;
    }
    let mean = ir.iter().sum::<f32>() / ir.len() as f32;
    ir.iter_mut().for_each(|v| *v -= mean);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::conv::{convolve, Convolver};

    #[test]
    fn modal_ir_is_finite_and_decays() {
        let modes = [Mode::new(110.0, 1.2, 0.0, 60.0), Mode::new(820.0, 2.0, -3.0, 30.0)];
        let mut ir = vec![0.0f32; 2048];
        modal_ir(&modes, 2048, 48_000.0, 7, 0.3, &mut ir);
        assert!(ir.iter().all(|v| v.is_finite()));
        let head: f32 = ir[0..128].iter().map(|v| v.abs()).sum();
        let tail: f32 = ir[1800..].iter().map(|v| v.abs()).sum();
        assert!(head > tail * 1.5, "head {head} tail {tail}");
    }

    #[test]
    fn ir_normalises_to_requested_peak() {
        let modes = [Mode::new(200.0, 1.0, 0.0, 40.0)];
        let mut ir = vec![0.0f32; 512];
        modal_ir(&modes, 512, 48_000.0, 3, 0.0, &mut ir);
        normalize(&mut ir, 0.9);
        let p = ir.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        assert!((p - 0.9).abs() < 1e-4);
    }

    #[test]
    fn convolution_with_ir_works() {
        let modes = [Mode::new(150.0, 1.0, 0.0, 30.0)];
        let mut ir = vec![0.0f32; 256];
        modal_ir(&modes, 256, 48_000.0, 11, 0.0, &mut ir);
        normalize(&mut ir, 0.5);
        let input: Vec<f32> = (0..128).map(|i| (i as f32 * 0.1).sin()).collect();
        let want = convolve(&input, &ir);
        let mut c = Convolver::new(128, 256);
        c.set_ir(&ir);
        let mut got = input.clone();
        c.process(&mut got);
        for i in 0..128 {
            assert!((got[i] - want[i]).abs() < 1e-4);
        }
    }
}

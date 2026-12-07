//! Offline loudness measurement (ITU-R BS.1770-4 style).
//!
//! This is a measurement tool, not part of the real-time path. It implements
//! the two K-weighting biquads, 400 ms blocks with 75% overlap, absolute and
//! relative gating, and a 4x-oversampled true-peak estimate. Everything uses
//! the crate's own biquad and oversampler primitives — no external crates and
//! no platform meters.
//!
//! The returned integrated value is the familiar LUFS/LKFS number:
//! `-0.691 + 10 log10(mean square)` after K-weighting and gating. A mono
//! signal in one channel reads 3 dB lower than the same signal in both, as the
//! standard specifies.

use crate::dsp::biquad::{BiquadCoefs, StereoBiquad};
use crate::dsp::math::TAU;
use crate::dsp::oversample::Oversampler;

/// Result of an offline loudness measurement.
#[derive(Clone, Copy, Debug, Default)]
pub struct Loudness {
    /// Gated integrated loudness in LUFS. `-inf` when the signal is silent.
    pub integrated_lufs: f32,
    /// 4x-oversampled true peak as a linear amplitude.
    pub true_peak: f32,
    /// True peak in dBTP.
    pub true_peak_db: f32,
    /// Highest sample value (not oversampled).
    pub sample_peak: f32,
    /// Number of 400 ms blocks considered.
    pub blocks: usize,
    /// Number of blocks that survived both gates.
    pub gated_blocks: usize,
    /// Loudness of the ungated absolute-pass blocks, before the relative gate.
    pub ungated_lufs: f32,
}

/// ITU-R BS.1770 absolute gate.
pub const ABSOLUTE_GATE_LUFS: f32 = -70.0;
/// ITU-R BS.1770 relative gate, in LU below the ungated loudness.
pub const RELATIVE_GATE_LU: f32 = -10.0;
/// Block length in seconds.
pub const BLOCK_SECONDS: f32 = 0.4;
/// Block overlap/hop in seconds (75% overlap).
pub const HOP_SECONDS: f32 = 0.1;

/// K-weighting coefficients for `sample_rate`.
///
/// The shelf and high-pass are designed from the analog prototypes used by
/// BS.1770 at any sample rate, rather than hard-coding the 48 kHz table.
pub fn k_weighting(sample_rate: f32) -> (BiquadCoefs, BiquadCoefs) {
    let sr = sample_rate.max(8_000.0) as f64;

    // Stage 1: high shelf (+4 dB at high frequencies).
    let f0 = 1681.974_450_955_533_f64;
    let gain_db = 3.999_843_853_973_347_f64;
    let q = 0.707_175_236_955_419_6_f64;
    let k = (std::f64::consts::PI * f0 / sr).tan();
    let vh = 10f64.powf(gain_db / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let shelf = coefs(
        (vh + vb * k / q + k * k) / a0,
        2.0 * (k * k - vh) / a0,
        (vh - vb * k / q + k * k) / a0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / q + k * k) / a0,
    );

    // Stage 2: 38 Hz high-pass.
    let f0 = 38.135_470_876_024_44_f64;
    let q = 0.500_327_037_323_877_3_f64;
    let k = (std::f64::consts::PI * f0 / sr).tan();
    let a0 = 1.0 + k / q + k * k;
    let hp = coefs(
        1.0,
        -2.0,
        1.0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / q + k * k) / a0,
    );
    (shelf, hp)
}

fn coefs(b0: f64, b1: f64, b2: f64, a1: f64, a2: f64) -> BiquadCoefs {
    BiquadCoefs {
        b0: b0 as f32,
        b1: b1 as f32,
        b2: b2 as f32,
        a1: a1 as f32,
        a2: a2 as f32,
    }
}

/// Convert a linear energy to LUFS (the BS.1770 offset).
#[inline]
pub fn energy_to_lufs(energy: f32) -> f32 {
    if energy <= 1e-20 {
        f32::NEG_INFINITY
    } else {
        -0.691 + 10.0 * energy.log10()
    }
}

/// Convert LUFS to linear energy (inverse of [`energy_to_lufs`]).
#[inline]
pub fn lufs_to_energy(lufs: f32) -> f32 {
    10f32.powf((lufs + 0.691) / 10.0)
}

/// K-weight both channels into new buffers.
fn k_weight(l: &[f32], r: &[f32], sample_rate: f32) -> (Vec<f32>, Vec<f32>) {
    let (shelf, hp) = k_weighting(sample_rate);
    let mut s1 = StereoBiquad::new();
    s1.set(shelf);
    let mut s2 = StereoBiquad::new();
    s2.set(hp);
    let n = l.len().min(r.len());
    let mut wl = Vec::with_capacity(n);
    let mut wr = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = s1.process(l[i], r[i]);
        let (a, b) = s2.process(a, b);
        wl.push(a);
        wr.push(b);
    }
    (wl, wr)
}

/// Mean square of one stereo frame pair, summed over channels (BS.1770 uses
/// channel weights of 1.0 for L/R, not an average).
#[inline]
fn frame_energy(l: f32, r: f32) -> f32 {
    l * l + r * r
}

/// 4x-oversampled true peak for one channel.
fn channel_true_peak(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    let mut os = Oversampler::new(x.len().max(1));
    os.set_factor(4);
    let mut hi = vec![0.0f32; x.len() * 8 + 32];
    let n = os.upsample(x, &mut hi);
    let mut peak = 0.0f32;
    for &v in &hi[..n] {
        peak = peak.max(v.abs());
    }
    for &v in x {
        peak = peak.max(v.abs());
    }
    peak
}

/// Measure a rendered stereo buffer.
///
/// Buffers shorter than one 400 ms block are measured as a single partial block
/// (useful for one-shot tests); normal preset renders are 1 s or longer.
pub fn measure(l: &[f32], r: &[f32], sample_rate: f32) -> Loudness {
    let sr = sample_rate.max(8_000.0);
    let n = l.len().min(r.len());
    if n == 0 {
        return Loudness {
            integrated_lufs: f32::NEG_INFINITY,
            true_peak_db: f32::NEG_INFINITY,
            ..Loudness::default()
        };
    }

    let sample_peak = l[..n]
        .iter()
        .chain(r[..n].iter())
        .fold(0.0f32, |a, v| a.max(v.abs()));
    let true_peak = channel_true_peak(&l[..n]).max(channel_true_peak(&r[..n]));
    let true_peak_db = 20.0 * true_peak.max(1e-9).log10();

    let (wl, wr) = k_weight(&l[..n], &r[..n], sr);
    let block_len = ((sr * BLOCK_SECONDS).round() as usize).max(1).min(n);
    let hop = ((sr * HOP_SECONDS).round() as usize).max(1);

    let mut energies = Vec::new();
    if n < block_len {
        let sum: f32 = (0..n).map(|i| frame_energy(wl[i], wr[i])).sum();
        energies.push(sum / n as f32);
    } else {
        let mut start = 0usize;
        while start + block_len <= n {
            let sum: f32 = (start..start + block_len)
                .map(|i| frame_energy(wl[i], wr[i]))
                .sum();
            energies.push(sum / block_len as f32);
            start += hop;
        }
    }

    // Absolute gate: discard near-silence.
    let abs_floor = lufs_to_energy(ABSOLUTE_GATE_LUFS);
    let above_abs: Vec<f32> = energies
        .iter()
        .copied()
        .filter(|&e| e > abs_floor)
        .collect();
    if above_abs.is_empty() {
        return Loudness {
            integrated_lufs: f32::NEG_INFINITY,
            true_peak,
            true_peak_db,
            sample_peak,
            blocks: energies.len(),
            gated_blocks: 0,
            ungated_lufs: f32::NEG_INFINITY,
        };
    }
    let ungated_energy = above_abs.iter().sum::<f32>() / above_abs.len() as f32;
    let ungated_lufs = energy_to_lufs(ungated_energy);

    // Relative gate: discard blocks more than 10 LU below the ungated level.
    let rel_floor = lufs_to_energy(ungated_lufs + RELATIVE_GATE_LU);
    let gated: Vec<f32> = above_abs
        .iter()
        .copied()
        .filter(|&e| e > rel_floor)
        .collect();
    let (integrated_lufs, gated_blocks) = if gated.is_empty() {
        (ungated_lufs, 0)
    } else {
        let mean = gated.iter().sum::<f32>() / gated.len() as f32;
        (energy_to_lufs(mean), gated.len())
    };

    Loudness {
        integrated_lufs,
        true_peak,
        true_peak_db,
        sample_peak,
        blocks: energies.len(),
        gated_blocks,
        ungated_lufs,
    }
}

/// Convenience: integrated loudness only.
pub fn integrated_lufs(l: &[f32], r: &[f32], sample_rate: f32) -> f32 {
    measure(l, r, sample_rate).integrated_lufs
}

/// Convenience: true peak only, in dBTP.
pub fn true_peak_db(l: &[f32], r: &[f32]) -> f32 {
    let peak = channel_true_peak(l).max(channel_true_peak(r));
    20.0 * peak.max(1e-9).log10()
}

/// The K-weighting response magnitude at 1 kHz, for diagnostics/tests.
pub fn k_weight_gain_at_1k(sample_rate: f32) -> f32 {
    let (shelf, hp) = k_weighting(sample_rate);
    // Evaluate the cascade on a 1 kHz sine over an integer number of cycles
    // and compare its RMS with the input's.
    let sr = sample_rate.max(8_000.0);
    let freq = 1000.0f32;
    let n = ((sr / freq).round() as usize * 64).max(64);
    let mut s1 = StereoBiquad::new();
    s1.set(shelf);
    let mut s2 = StereoBiquad::new();
    s2.set(hp);
    let mut in_sq = 0.0f64;
    let mut out_sq = 0.0f64;
    for i in 0..n {
        let x = (TAU * freq * i as f32 / sr).sin();
        let (a, b) = s1.process(x, x);
        let (a, _) = s2.process(a, b);
        // Ignore the filter's start-up transient.
        if i > 256 {
            in_sq += (x as f64) * (x as f64);
            out_sq += (a as f64) * (a as f64);
        }
    }
    10.0 * (out_sq.max(1e-20) / in_sq.max(1e-20)).log10() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(n: usize, sr: f32, freq: f32, amp: f32) -> (Vec<f32>, Vec<f32>) {
        let mut l = Vec::with_capacity(n);
        let mut r = Vec::with_capacity(n);
        for i in 0..n {
            let v = amp * (TAU * freq * i as f32 / sr).sin();
            l.push(v);
            r.push(v);
        }
        (l, r)
    }

    #[test]
    fn k_weighting_matches_the_reference_curve() {
        // BS.1770's K-weighting is about +0.7 dB at 1 kHz; the -0.691 offset
        // is chosen so a full-scale stereo 1 kHz sine reads 0 LUFS.
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            let gain = k_weight_gain_at_1k(sr);
            assert!(
                (0.5..0.9).contains(&gain),
                "K-weighting at 1 kHz is {gain:+.2} dB at {sr} Hz"
            );
        }
    }

    #[test]
    fn k_weighting_matches_the_published_48k_coefficients() {
        // The analog-prototype design must reproduce the BS.1770 table at the
        // standard 48 kHz rate, not merely a similar-looking curve.
        let (shelf, hp) = k_weighting(48_000.0);
        let want_shelf = [1.535_124_9, -2.691_696_2, 1.198_392_8, -1.690_659_3, 0.732_480_8];
        let want_hp = [1.0, -2.0, 1.0, -1.990_047_5, 0.990_072_25];
        let got_shelf = [shelf.b0, shelf.b1, shelf.b2, shelf.a1, shelf.a2];
        let got_hp = [hp.b0, hp.b1, hp.b2, hp.a1, hp.a2];
        for (got, want) in got_shelf.iter().zip(want_shelf) {
            assert!((got - want).abs() < 1e-5, "shelf coefficient {got} != {want}");
        }
        for (got, want) in got_hp.iter().zip(want_hp) {
            assert!((got - want).abs() < 1e-5, "high-pass coefficient {got} != {want}");
        }
    }

    #[test]
    fn stereo_sine_matches_the_bs1770_formula() {
        let sr = 48_000.0;
        let (l, r) = sine(sr as usize, sr, 1000.0, 0.5);
        let m = measure(&l, &r, sr);
        // A full-scale stereo 1 kHz sine reads 0 LUFS; at amp 0.5 it reads
        // -6.02 LUFS (the K-weighting gain at 1 kHz is absorbed by the offset).
        assert!(
            (m.integrated_lufs - (-6.0206)).abs() < 0.15,
            "measured {} LUFS",
            m.integrated_lufs
        );
        assert!(
            (m.true_peak_db - (-6.0206)).abs() < 0.5,
            "true peak {} dBTP for amp 0.5",
            m.true_peak_db
        );
    }

    #[test]
    fn absolute_gate_ignores_silence() {
        let sr = 48_000.0;
        let silent = vec![0.0f32; sr as usize / 2];
        let (tl, tr) = sine(sr as usize / 2, sr, 1000.0, 0.25);
        let mut l = silent.clone();
        let mut r = silent;
        l.extend_from_slice(&tl);
        r.extend_from_slice(&tr);
        let m = measure(&l, &r, sr);
        let tone = measure(&tl, &tr, sr).integrated_lufs;
        assert!(
            (m.integrated_lufs - tone).abs() < 2.0,
            "gated loudness {} vs tone-only {tone}",
            m.integrated_lufs
        );
        assert!(m.gated_blocks < m.blocks, "silence was not gated out");
    }

    #[test]
    fn mono_channel_reads_three_lu_lower() {
        let sr = 48_000.0;
        let (l, r) = sine(sr as usize, sr, 1000.0, 0.5);
        let stereo = measure(&l, &r, sr).integrated_lufs;
        let zeros = vec![0.0f32; r.len()];
        let mono = measure(&l, &zeros, sr).integrated_lufs;
        assert!(
            (stereo - mono - 3.01).abs() < 0.1,
            "stereo {stereo}, mono {mono}"
        );
    }

    #[test]
    fn true_peak_catches_inter_sample_peaks() {
        // A full-scale sine at 1 kHz is easy for the oversampler; the measured
        // true peak should be close to its sample peak (0 dBTP at amp 1).
        let sr = 48_000.0;
        let (l, r) = sine(sr as usize / 2, sr, 1000.0, 0.999);
        let m = measure(&l, &r, sr);
        assert!(
            (m.true_peak_db - (-0.0087)).abs() < 0.35,
            "true peak {} dBTP",
            m.true_peak_db
        );
        assert!(m.true_peak >= m.sample_peak - 1e-3);
    }

    #[test]
    fn true_peak_catches_fs4_inter_sample_overshoot() {
        // At fs/4 with a 45-degree phase, every sample lands at 1/sqrt(2) of
        // the peak, so a sample-peak meter reads -3 dB low while the waveform
        // itself reaches full amplitude between samples.
        let sr = 48_000.0f32;
        let n = (sr as usize) / 2;
        let amp = 0.8f32;
        let mut l = Vec::with_capacity(n);
        let mut r = Vec::with_capacity(n);
        for i in 0..n {
            let v = amp * (TAU * (sr / 4.0) * i as f32 / sr + TAU / 8.0).sin();
            l.push(v);
            r.push(v);
        }
        let m = measure(&l, &r, sr);
        assert!(
            (m.sample_peak - amp / 2f32.sqrt()).abs() < 0.01,
            "sample peak {} should be {:.3}",
            m.sample_peak,
            amp / 2f32.sqrt()
        );
        assert!(
            m.true_peak > 0.75 && m.true_peak > m.sample_peak * 1.3,
            "true peak {} did not catch the inter-sample peak (sample {})",
            m.true_peak,
            m.sample_peak
        );
    }

    #[test]
    fn silence_is_negative_infinity() {
        let zeros = vec![0.0f32; 48_000];
        let m = measure(&zeros, &zeros, 48_000.0);
        assert!(m.integrated_lufs.is_infinite() && m.integrated_lufs < 0.0);
        assert_eq!(m.gated_blocks, 0);
    }
}

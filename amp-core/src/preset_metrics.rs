//! The single owner of factory-preset rendering, measurements and the
//! loudness/peak/limiter contract.
//!
//! `ampforge check`, `ampforge loudness --preset` and the audio-quality suite
//! all call [`measure_preset`], so a change to the signal path or metric cannot
//! make the command and the test disagree. The diagnostic signal and the
//! contract block size are fixed here as well.
//!
//! The measurement is a reference: one second of the deterministic
//! Karplus–Strong pluck at MIDI 52, rendered at 48 kHz in 512-sample blocks.
//! The limiter minimum is tracked per sample inside the master, so this number
//! is the deepest reduction reached anywhere in the render, not a block-edge
//! sample.

use crate::chain::{Engine, PrepareCtx};
use crate::loudness;
use crate::params::{ParamId, Params};
use crate::preset::{Preset, LOUDNESS_MAX_LUFS, LOUDNESS_MIN_LUFS};
use std::time::Instant;

/// The one block size used by the factory-preset contract and its commands.
pub const CONTRACT_BLOCK: usize = 512;
/// The reference sample rate for factory-preset measurements.
pub const CONTRACT_SAMPLE_RATE: u32 = 48_000;
/// The reference render length for factory-preset measurements.
pub const CONTRACT_SECONDS: f32 = 1.0;
/// The reference MIDI note for factory-preset measurements.
pub const CONTRACT_NOTE: f32 = 52.0;
/// Hard sample-peak ceiling (with a 0.0005 numerical tolerance).
pub const PEAK_CEILING: f32 = 0.7005;
/// Limiter gain-reduction guideline in dB.
pub const LIMITER_GUIDELINE_DB: f32 = -4.0;
/// Numerical tolerance applied to the limiter guideline.
pub const LIMITER_TOLERANCE_DB: f32 = 0.05;

/// Every contract-relevant measurement for one preset render.
#[derive(Clone, Copy, Debug, Default)]
pub struct PresetMetrics {
    /// Final aligned sample peak.
    pub sample_peak: f32,
    /// Final aligned RMS across both channels.
    pub rms: f32,
    /// BS.1770-style gated integrated loudness.
    pub integrated_lufs: f32,
    /// Oversampled true peak in dBTP.
    pub true_peak_db: f32,
    /// Deepest per-sample limiter gain reduction in dB (0 = none).
    pub limiter_min_db: f32,
    /// Whether every output sample was finite.
    pub finite: bool,
    /// Wall-clock render time in milliseconds (diagnostic, not a contract metric).
    pub render_ms: f64,
}

impl PresetMetrics {
    /// Peak-to-RMS ratio in dB.
    pub fn crest_db(&self) -> f32 {
        20.0 * (self.sample_peak.max(1e-9) / self.rms.max(1e-9)).log10()
    }
}

/// A contract failure with the measured value and the limit it broke.
#[derive(Clone, Copy, Debug)]
pub enum ContractViolation {
    /// Integrated loudness was outside the preset's declared range.
    Loudness {
        /// Measured integrated loudness.
        measured: f32,
        /// Declared lower bound.
        min: f32,
        /// Declared upper bound.
        max: f32,
    },
    /// Sample peak exceeded the global ceiling.
    Peak {
        /// Measured sample peak.
        measured: f32,
        /// Allowed ceiling.
        limit: f32,
    },
    /// Limiter reduction went beyond the guideline.
    Limiter {
        /// Measured deepest reduction.
        measured: f32,
        /// Allowed floor.
        limit: f32,
    },
    /// The render was effectively silent.
    Silent {
        /// Measured sample peak.
        peak: f32,
        /// Measured RMS.
        rms: f32,
    },
    /// A non-finite sample escaped the engine.
    NonFinite,
}

impl std::fmt::Display for ContractViolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ContractViolation::Loudness { measured, min, max } => write!(
                f,
                "integrated loudness {measured:.1} LUFS outside the declared {min:.1}..{max:.1} LUFS range"
            ),
            ContractViolation::Peak { measured, limit } => {
                write!(f, "sample peak {measured:.3} above the {limit:.3} ceiling")
            }
            ContractViolation::Limiter { measured, limit } => write!(
                f,
                "limiter gain reduction {measured:.1} dB beyond the {limit:.1} dB guideline"
            ),
            ContractViolation::Silent { peak, rms } => write!(
                f,
                "silent output (peak {peak:.4}, rms {rms:.5})"
            ),
            ContractViolation::NonFinite => write!(f, "non-finite output"),
        }
    }
}

/// The evaluated contract for one preset and one measurement.
#[derive(Clone, Debug)]
pub struct ContractReport {
    /// Preset name, for diagnostics.
    pub preset: &'static str,
    /// Integrated-loudness bounds the preset declared.
    pub bounds: (f32, f32),
    /// Measurement used by the report.
    pub metrics: PresetMetrics,
    /// Every failed contract clause.
    pub violations: Vec<ContractViolation>,
}

impl ContractReport {
    /// Evaluate a measurement against a preset's loudness range and the
    /// global peak/limiter/silence rules.
    pub fn evaluate(preset: &Preset, metrics: PresetMetrics) -> Self {
        let bounds = preset.loudness_bounds();
        let mut violations = Vec::new();
        if !metrics.finite {
            violations.push(ContractViolation::NonFinite);
        }
        if metrics.integrated_lufs < bounds.0 || metrics.integrated_lufs > bounds.1 {
            violations.push(ContractViolation::Loudness {
                measured: metrics.integrated_lufs,
                min: bounds.0,
                max: bounds.1,
            });
        }
        if metrics.sample_peak > PEAK_CEILING {
            violations.push(ContractViolation::Peak {
                measured: metrics.sample_peak,
                limit: PEAK_CEILING,
            });
        }
        let limiter_floor = LIMITER_GUIDELINE_DB - LIMITER_TOLERANCE_DB;
        if metrics.limiter_min_db < limiter_floor {
            violations.push(ContractViolation::Limiter {
                measured: metrics.limiter_min_db,
                limit: LIMITER_GUIDELINE_DB,
            });
        }
        if metrics.sample_peak < 0.005 || metrics.rms < 0.0005 {
            violations.push(ContractViolation::Silent {
                peak: metrics.sample_peak,
                rms: metrics.rms,
            });
        }
        Self {
            preset: preset.name,
            bounds,
            metrics,
            violations,
        }
    }

    /// `true` when every contract clause passed.
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }

    /// One diagnostic line per violation, each naming the preset and value.
    pub fn diagnostics(&self) -> Vec<String> {
        self.violations
            .iter()
            .map(|v| format!("{}: {v}", self.preset))
            .collect()
    }
}

/// Render one preset through the real engine and measure the contract metrics.
///
/// This is the only implementation used by the CLI and the quality suite. It
/// uses [`CONTRACT_BLOCK`], the documented shared block size.
pub fn measure_preset(preset: &Preset, overrides: &[(ParamId, f32)]) -> Result<PresetMetrics, String> {
    measure_preset_at_block(
        preset,
        overrides,
        CONTRACT_SAMPLE_RATE,
        CONTRACT_SECONDS,
        CONTRACT_NOTE,
        CONTRACT_BLOCK,
    )
}

/// Render/measure at an explicit block size for the block-invariance test.
///
/// Production callers should use [`measure_preset`] so the contract stays at
/// one block size. This entry point exists only to prove that the measured
/// limiter minimum is independent of host buffer size.
pub fn measure_preset_at_block(
    preset: &Preset,
    overrides: &[(ParamId, f32)],
    sample_rate: u32,
    seconds: f32,
    note: f32,
    block: usize,
) -> Result<PresetMetrics, String> {
    let block = block.clamp(1, crate::MAX_BLOCK_SIZE);
    let (input_l, input_r) = diagnostic_pluck(note, seconds, sample_rate);
    let frames = input_l.len();
    let mut engine = Engine::new();
    engine.prepare(&PrepareCtx {
        sample_rate: sample_rate as f32,
        max_block: block,
    });
    engine.apply_preset(preset)?;
    if !overrides.is_empty() {
        let mut p: Params = *engine.params();
        for &(id, v) in overrides {
            p.set(id, v);
        }
        engine.set_params(&p);
    }
    engine.reset_limiter_min();

    let mut out_l = Vec::with_capacity(frames);
    let mut out_r = Vec::with_capacity(frames);
    let mut bl = vec![0.0f32; block];
    let mut br = vec![0.0f32; block];
    let start = Instant::now();
    let mut pos = 0usize;
    while pos < frames {
        let n = block.min(frames - pos);
        bl[..n].copy_from_slice(&input_l[pos..pos + n]);
        br[..n].copy_from_slice(&input_r[pos..pos + n]);
        engine.process(&mut bl[..n], &mut br[..n]);
        out_l.extend_from_slice(&bl[..n]);
        out_r.extend_from_slice(&br[..n]);
        pos += n;
    }
    let render_ms = start.elapsed().as_secs_f64() * 1000.0;
    let limiter_min_db = engine.limiter_min_reduction_db();

    // Match the file-render path: drop the engine latency from the head and
    // pad the tail, so every metric (especially true peak) is measured on the
    // aligned signal a host receives.
    let latency = engine.latency() as usize;
    if latency > 0 && latency < out_l.len() {
        out_l.drain(..latency);
        out_r.drain(..latency);
        out_l.resize(frames, 0.0);
        out_r.resize(frames, 0.0);
    }

    let mut finite = true;
    let mut sample_peak = 0.0f32;
    let mut sum_sq = 0.0f64;
    for (&a, &b) in out_l.iter().zip(out_r.iter()) {
        if !a.is_finite() || !b.is_finite() {
            finite = false;
            continue;
        }
        sample_peak = sample_peak.max(a.abs()).max(b.abs());
        sum_sq += (a as f64) * (a as f64) + (b as f64) * (b as f64);
    }
    let count = (out_l.len() + out_r.len()).max(1) as f64;
    let rms = (sum_sq / count).sqrt() as f32;
    let loud = loudness::measure(&out_l, &out_r, sample_rate as f32);
    Ok(PresetMetrics {
        sample_peak,
        rms,
        integrated_lufs: loud.integrated_lufs,
        true_peak_db: loud.true_peak_db,
        limiter_min_db,
        finite,
        render_ms,
    })
}

/// The deterministic diagnostic pluck shared by the CLI and the contract.
pub fn diagnostic_pluck(note: f32, seconds: f32, sample_rate: u32) -> (Vec<f32>, Vec<f32>) {
    let sr = sample_rate as f32;
    let freq = 440.0 * 2f32.powf((note - 69.0) / 12.0);
    let n = (seconds * sr) as usize;
    let period = (sr / freq).round().max(2.0) as usize;
    let mut buf = vec![0.0f32; period];
    let mut seed = 0x1234_5678u32;
    for v in buf.iter_mut() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *v = (seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0;
    }
    let mut out = Vec::with_capacity(n);
    let mut idx = 0usize;
    let mut prev = 0.0f32;
    for i in 0..n {
        let v = buf[idx];
        let mixed = 0.5 * (v + prev) * 0.996;
        prev = v;
        buf[idx] = mixed;
        idx = (idx + 1) % period;
        let env = if i < 64 { i as f32 / 64.0 } else { 1.0 };
        let body = (i as f32 * 0.0009).sin() * 0.03;
        out.push((v + body) * env * 0.7);
    }
    (out.clone(), out)
}

/// The standard window as documented by the preset module.
pub fn standard_bounds() -> (f32, f32) {
    (LOUDNESS_MIN_LUFS, LOUDNESS_MAX_LUFS)
}

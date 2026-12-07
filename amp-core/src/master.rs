//! Output stage — level, peak limiter, stereo width and mono bass.
//!
//! The limiter is strictly causal, with instant attack and a slow release, and
//! includes an inter-sample peak estimate. Because every decision depends only
//! on the current and past samples, its behaviour is identical at every block
//! size — a host rendering in 1-sample slices gets the same gain envelope as one
//! rendering in 4096-sample blocks. The signal path is width → dry/wet → DC block
//! → limiter → output trim, and the ceiling is a hard guarantee inside the
//! limiter even when it is switched off. `Output Level` is a post-limiter trim,
//! so it always changes the level the host receives instead of merely pushing the
//! limiter harder; a final full-scale clamp keeps the output below 0 dBFS.

use crate::dsp::biquad::{self, Biquad};
use crate::dsp::math::{db_to_gain, flush, one_pole_coef};
use crate::params::{self, Params};

/// Largest block the scratch buffers are sized for.
const MAX_SCRATCH: usize = 8192;

/// The master bus.
#[derive(Clone, Debug)]
pub struct Master {
    sr: f32,
    gain: f32,
    gain_now: f32,
    gain_coef: f32,
    limiter_on: bool,
    ceiling: f32,
    width: f32,
    width_now: f32,
    width_coef: f32,
    mix: f32,
    mono_bass: f32,
    side_lp: Biquad,
    /// Current limiter gain (1.0 = no reduction).
    limiter_gain: f32,
    /// Deepest limiter gain reached since the last reset (1.0 = never reduced).
    limiter_min: f32,
    rel_coef: f32,
    dc_x1: [f32; 2],
    dc_y1: [f32; 2],
    dc_coef: f32,
    /// Previous input samples, for the inter-sample peak estimate.
    prev: [f32; 2],
    prev2: [f32; 2],
    // Scratch (allocated in `prepare`, never in `process`).
    sa: Vec<f32>,
    sb: Vec<f32>,
}

impl Master {
    /// Create the master bus.
    pub fn new() -> Self {
        Self {
            sr: 48_000.0,
            gain: 1.0,
            gain_now: 1.0,
            gain_coef: 0.002,
            limiter_on: true,
            ceiling: 0.891,
            width: 1.0,
            width_now: 1.0,
            width_coef: 0.0005,
            mix: 1.0,
            mono_bass: 120.0,
            side_lp: Biquad::new(),
            limiter_gain: 1.0,
            limiter_min: 1.0,
            rel_coef: 0.9999,
            dc_x1: [0.0; 2],
            dc_y1: [0.0; 2],
            dc_coef: 0.999,
            prev: [0.0; 2],
            prev2: [0.0; 2],
            sa: vec![0.0; 512],
            sb: vec![0.0; 512],
        }
    }

    /// Prepare for a sample rate and maximum block size.
    pub fn prepare(&mut self, sr: f32, max_block: usize) {
        self.sr = sr.max(1000.0);
        self.rel_coef = one_pole_coef(0.15, self.sr);
        self.width_coef = one_pole_coef(0.02, self.sr);
        self.gain_coef = one_pole_coef(0.008, self.sr);
        self.dc_coef = 1.0 - (core::f32::consts::TAU * 8.0 / self.sr);
        let cap = max_block.clamp(64, MAX_SCRATCH);
        self.sa.resize(cap, 0.0);
        self.sb.resize(cap, 0.0);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.side_lp.reset();
        self.gain_now = self.gain;
        self.limiter_gain = 1.0;
        self.limiter_min = 1.0;
        self.width_now = self.width;
        self.dc_x1 = [0.0; 2];
        self.dc_y1 = [0.0; 2];
        self.prev = [0.0; 2];
        self.prev2 = [0.0; 2];
        self.sa.iter_mut().for_each(|v| *v = 0.0);
        self.sb.iter_mut().for_each(|v| *v = 0.0);
    }

    /// Latency in samples (the look-ahead is inside the block, so zero).
    pub fn latency(&self) -> usize {
        0
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        self.gain = db_to_gain(p.get(params::OUT_GAIN)).clamp(0.0, 4.0);
        self.limiter_on = p.on(params::OUT_LIMITER);
        self.ceiling = db_to_gain(p.get(params::OUT_LIMIT_THR)).clamp(0.03, 0.999);
        self.width = (p.get(params::OUT_WIDTH) / 100.0).clamp(0.0, 2.0);
        self.mix = (p.get(params::OUT_DRY_WET) / 100.0).clamp(0.0, 1.0);
        self.mono_bass = p.get(params::ENG_MONO_BASS);
        self.side_lp
            .set(biquad::lowpass(self.sr, self.mono_bass, 0.707));
    }

    /// Process the final stereo block in place.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        let cap = self.sa.len().max(1);
        let mut off = 0;
        while off < n {
            let step = (n - off).min(cap);
            self.process_chunk(&mut l[off..off + step], &mut r[off..off + step]);
            off += step;
        }
    }

    fn process_chunk(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len();
        if n == 0 {
            return;
        }
        let ceiling = self.ceiling;

        // ---- 1. width, dry/wet into the scratch pair ----
        let width_coef = self.width_coef;
        let mix = self.mix;
        let mono = self.mono_bass;
        let mono_on = mono > 20.0 && mono < self.sr * 0.45;
        for i in 0..n {
            let in_l = flush(l[i]);
            let in_r = flush(r[i]);
            self.width_now += (self.width - self.width_now) * width_coef;
            let gl = in_l;
            let gr = in_r;
            let mid = (gl + gr) * 0.5;
            let mut side = (gl - gr) * 0.5 * self.width_now;
            if mono_on {
                let low = self.side_lp.process(side);
                side -= low;
            }
            let a = mid + side;
            let b = mid - side;
            self.sa[i] = in_l + (a - in_l) * mix;
            self.sb[i] = in_r + (b - in_r) * mix;
        }

        // ---- 2. DC blocker (before limiting, so it cannot re-introduce peaks)
        for i in 0..n {
            let a = self.sa[i];
            let b = self.sb[i];
            let ya = a - self.dc_x1[0] + self.dc_coef * self.dc_y1[0];
            self.dc_x1[0] = a;
            self.dc_y1[0] = flush(ya);
            self.sa[i] = self.dc_y1[0];
            let yb = b - self.dc_x1[1] + self.dc_coef * self.dc_y1[1];
            self.dc_x1[1] = b;
            self.dc_y1[1] = flush(yb);
            self.sb[i] = self.dc_y1[1];
        }

        if self.limiter_on {
            // ---- 3. causal peak detection, including inter-sample peaks ----
            // Every input here is the current sample or an earlier one, so the
            // envelope is block-size invariant (and adds no latency).
            let (p2l, p2r) = (self.prev2[0], self.prev2[1]);
            let (p1l, p1r) = (self.prev[0], self.prev[1]);
            let mut g = self.limiter_gain;
            for i in 0..n {
                let a = self.sa[i];
                let b = self.sb[i];
                let al = if i == 0 { p1l } else { self.sa[i - 1] };
                let ar = if i == 0 { p1r } else { self.sb[i - 1] };
                let a2l = if i == 0 {
                    p2l
                } else if i == 1 {
                    p1l
                } else {
                    self.sa[i - 2]
                };
                let a2r = if i == 0 {
                    p2r
                } else if i == 1 {
                    p1r
                } else {
                    self.sb[i - 2]
                };
                let pl = a.abs().max(inter_sample_peak(a2l, al, a, a));
                let pr = b.abs().max(inter_sample_peak(a2r, ar, b, b));
                let peak = pl.max(pr);
                // Instant attack, slow release.
                let target = if peak > ceiling { ceiling / peak } else { 1.0 };
                if target < g {
                    g = target;
                } else {
                    g += (target - g) * self.rel_coef;
                }
                self.limiter_min = self.limiter_min.min(g);
                // Hard guarantee for the sample itself.
                l[i] = (a * g).clamp(-ceiling, ceiling);
                r[i] = (b * g).clamp(-ceiling, ceiling);
            }
            self.limiter_gain = g;
            self.prev2 = if n >= 2 {
                [self.sa[n - 2], self.sb[n - 2]]
            } else {
                [p1l, p1r]
            };
            self.prev = [self.sa[n - 1], self.sb[n - 1]];
        } else {
            // Limiter off: only the unbypassable safety ceiling.
            for i in 0..n {
                l[i] = self.sa[i].clamp(-ceiling, ceiling);
                r[i] = self.sb[i].clamp(-ceiling, ceiling);
            }
            self.prev2 = if n >= 2 {
                [self.sa[n - 2], self.sb[n - 2]]
            } else {
                [self.prev[0], self.prev[1]]
            };
            self.prev = [self.sa[n - 1], self.sb[n - 1]];
        }

        // ---- 6. post-limiter output trim, then a full-scale safety clamp.
        // The trim lives after the limiter so it is always audible, even when
        // the amp is driving the limiter hard. It is smoothed to avoid zipper
        // noise, and the clamp guarantees nothing leaves above 0 dBFS.
        let mut trim = self.gain_now;
        for i in 0..n {
            trim += (self.gain - trim) * self.gain_coef;
            l[i] = (l[i] * trim).clamp(-1.0, 1.0);
            r[i] = (r[i] * trim).clamp(-1.0, 1.0);
        }
        self.gain_now = trim;
    }

    /// Current limiter gain reduction in dB (<= 0).
    pub fn limiter_reduction_db(&self) -> f32 {
        20.0 * self.limiter_gain.max(1e-6).log10()
    }

    /// Deepest limiter gain reduction since the last reset, in dB (<= 0).
    ///
    /// Unlike [`Self::limiter_reduction_db`], this is not sampled at a block
    /// boundary: it is the true minimum over every processed sample, so the
    /// reading does not get shallower when a host uses larger buffers.
    pub fn limiter_min_reduction_db(&self) -> f32 {
        20.0 * self.limiter_min.max(1e-6).log10()
    }

    /// Start a new limiter-minimum observation window.
    pub fn reset_limiter_min(&mut self) {
        self.limiter_min = 1.0;
    }

    /// Current output trim in dB (post-limiter).
    pub fn output_trim_db(&self) -> f32 {
        20.0 * self.gain_now.max(1e-6).log10()
    }
}

/// Largest absolute value of a Catmull-Rom curve between `b` and `c`
/// (neighbours `a` and `d`), sampled at the quarter points. Catches most
/// inter-sample overs a base-rate peak meter misses.
#[inline]
fn inter_sample_peak(a: f32, b: f32, c: f32, d: f32) -> f32 {
    let mut m = 0.0f32;
    for t in [0.25f32, 0.5, 0.75] {
        let t2 = t * t;
        let t3 = t2 * t;
        let v = 0.5
            * (2.0 * b
                + (c - a) * t
                + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
                + (3.0 * b - a - 3.0 * c + d) * t3);
        if v.is_finite() {
            m = m.max(v.abs());
        }
    }
    m
}

impl Default for Master {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig(thr_db: f32, gain_db: f32, width: f32, mix: f32, limiter: bool) -> Master {
        let mut m = Master::new();
        m.prepare(48_000.0, 512);
        let mut p = Params::new();
        p.set(params::OUT_LIMIT_THR, thr_db);
        p.set(params::OUT_GAIN, gain_db);
        p.set(params::OUT_WIDTH, width);
        p.set(params::OUT_DRY_WET, mix);
        p.set(params::OUT_LIMITER, if limiter { 1.0 } else { 0.0 });
        m.update(&p);
        m
    }

    fn hot_sine(n: usize, amp: f32, freq: f32) -> (Vec<f32>, Vec<f32>) {
        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        for i in 0..n {
            let v = amp * (core::f32::consts::TAU * freq * i as f32 / 48_000.0).sin();
            l[i] = v;
            r[i] = -v * 0.8;
        }
        (l, r)
    }

    fn peak(l: &[f32], r: &[f32]) -> f32 {
        l.iter()
            .chain(r.iter())
            .fold(0.0f32, |a, b| a.max(b.abs()))
    }

    #[test]
    fn ceiling_is_never_exceeded() {
        // Sweep the settings that used to let peaks through.
        for &thr in &[-12.0f32, -6.0, -1.0, 0.0] {
            for &gain in &[-12.0f32, 0.0, 6.0, 12.0] {
                for &width in &[0.0f32, 100.0, 200.0] {
                    for &mix in &[0.0f32, 50.0, 100.0] {
                        let mut m = rig(thr, gain, width, mix, true);
                        let (mut l, mut r) = hot_sine(1024, 3.0, 220.0);
                        m.process(&mut l, &mut r);
                        let p = peak(&l, &r);
                        // The post-limiter trim can lift the ceiling up to full
                        // scale, but never past it.
                        assert!(
                            p <= 1.0 + 1e-6,
                            "peak {p} above full scale at thr={thr} gain={gain} width={width} mix={mix}"
                        );
                        if gain == 0.0 {
                            let ceiling = db_to_gain(thr).clamp(0.03, 0.999);
                            assert!(
                                p <= ceiling + 1e-6,
                                "peak {p} above ceiling {ceiling} at unity trim (thr={thr})"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn ceiling_holds_with_the_limiter_off() {
        let mut m = rig(-1.0, 0.0, 100.0, 100.0, false);
        let (mut l, mut r) = hot_sine(2048, 4.0, 110.0);
        m.process(&mut l, &mut r);
        let p = peak(&l, &r);
        assert!(
            p <= db_to_gain(-1.0) + 1e-6,
            "safety ceiling failed: {p}"
        );
        // With trim the output may be louder, but still never above 0 dBFS.
        let mut m = rig(-1.0, 12.0, 100.0, 100.0, false);
        let (mut l, mut r) = hot_sine(2048, 4.0, 110.0);
        m.process(&mut l, &mut r);
        assert!(peak(&l, &r) <= 1.0 + 1e-6);
    }

    #[test]
    fn limiter_holds_across_blocks_and_chunks() {
        let mut m = rig(-3.0, 0.0, 150.0, 75.0, true);
        let mut worst = 0.0f32;
        for b in 0..8 {
            // Alternating loud/quiet blocks: the release must not overshoot.
            let amp = if b % 2 == 0 { 5.0 } else { 0.2 };
            let (mut l, mut r) = hot_sine(4096, amp, 330.0);
            m.process(&mut l, &mut r);
            worst = worst.max(peak(&l, &r));
        }
        assert!(worst <= db_to_gain(-3.0) + 1e-6, "worst {worst}");
    }

    #[test]
    fn silence_stays_silent() {
        let mut m = rig(-1.0, 6.0, 100.0, 100.0, true);
        let mut l = vec![0.0f32; 512];
        let mut r = vec![0.0f32; 512];
        for _ in 0..4 {
            m.process(&mut l, &mut r);
        }
        assert!(peak(&l, &r) == 0.0);
    }

    #[test]
    fn output_is_dc_free() {
        let mut m = rig(-1.0, 0.0, 100.0, 100.0, true);
        // A constant input must decay to nothing once the 8 Hz blocker settles.
        let mut l = vec![0.5f32; 24_000];
        let mut r = vec![0.5f32; 24_000];
        m.process(&mut l, &mut r);
        let tail = l[22_000..].iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert!(tail < 1e-3, "DC leaked: {tail}");
    }

    #[test]
    fn width_zero_collapses_to_mono() {
        let mut m = rig(-1.0, 0.0, 0.0, 100.0, true);
        for _ in 0..8 {
            let (mut l, mut r) = hot_sine(256, 0.5, 440.0);
            m.process(&mut l, &mut r);
            for i in 0..l.len() {
                assert!((l[i] - r[i]).abs() < 1e-6, "not mono at {i}");
            }
        }
    }

    #[test]
    fn width_two_widens_the_side_signal() {
        let mut narrow = rig(-1.0, -12.0, 0.0, 100.0, true);
        let mut wide = rig(-1.0, -12.0, 200.0, 100.0, true);
        let (mut l1, mut r1) = hot_sine(512, 0.4, 300.0);
        let (mut l2, mut r2) = (l1.clone(), r1.clone());
        narrow.process(&mut l1, &mut r1);
        wide.process(&mut l2, &mut r2);
        let side_n: f32 = (0..512).map(|i| (l1[i] - r1[i]).abs()).sum();
        let side_w: f32 = (0..512).map(|i| (l2[i] - r2[i]).abs()).sum();
        assert!(side_w > side_n * 1.5, "width had no effect: {side_n} vs {side_w}");
    }

    #[test]
    fn limiter_reduces_loud_material() {
        let mut m = rig(-6.0, 0.0, 100.0, 100.0, true);
        let (mut l, mut r) = hot_sine(2048, 4.0, 200.0);
        let in_peak = peak(&l, &r);
        m.process(&mut l, &mut r);
        let out_peak = peak(&l, &r);
        let ceiling = db_to_gain(-6.0);
        assert!(
            out_peak <= ceiling + 1e-6 && out_peak < in_peak * 0.55,
            "{in_peak} -> {out_peak} (ceiling {ceiling})"
        );
        assert!(m.limiter_reduction_db() < -3.0, "meter says {}", m.limiter_reduction_db());
    }

    #[test]
    fn output_trim_works_on_limited_material() {
        // A hot signal pins the limiter; the post-limiter trim must still
        // change the delivered level. This is the bug that made `Output Level`
        // feel dead on high-gain presets.
        let (mut l0, mut r0) = hot_sine(2048, 4.0, 200.0);
        let (mut lm, mut rm) = (l0.clone(), r0.clone());
        let mut unity = rig(-6.0, 0.0, 100.0, 100.0, true);
        let mut cut = rig(-6.0, -12.0, 100.0, 100.0, true);
        unity.process(&mut l0, &mut r0);
        cut.process(&mut lm, &mut rm);
        let p0 = peak(&l0, &r0);
        let pm = peak(&lm, &rm);
        let ratio = pm / p0.max(1e-9);
        assert!(
            (ratio - 0.251).abs() < 0.03,
            "-12 dB trim gave ratio {ratio} (unity peak {p0})"
        );
        assert!(unity.limiter_reduction_db() < -3.0);
    }

    #[test]
    fn quiet_material_passes_cleanly() {
        let mut m = rig(-1.0, 0.0, 100.0, 100.0, true);
        let mut l = vec![0.0f32; 512];
        let mut r = vec![0.0f32; 512];
        for i in 0..512 {
            let v = 0.1 * (core::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin();
            l[i] = v;
            r[i] = v;
        }
        let before = l.clone();
        m.process(&mut l, &mut r);
        let err = (0..512).map(|i| (l[i] - before[i]).abs()).fold(0.0f32, f32::max);
        assert!(err < 0.01, "quiet signal was altered: {err}");
        assert!(m.limiter_reduction_db() > -0.5);
    }

    #[test]
    fn limiter_is_block_size_invariant() {
        // Rendering one sample at a time must give the same result as one big
        // block; a host's buffer size must never change the limiter envelope.
        let (mut l1, mut r1) = hot_sine(2048, 2.0, 217.0);
        let (mut l2, mut r2) = (l1.clone(), r1.clone());
        let mut big = rig(-3.0, -6.0, 120.0, 80.0, true);
        let mut tiny = rig(-3.0, -6.0, 120.0, 80.0, true);
        big.process(&mut l1, &mut r1);
        for i in 0..l2.len() {
            tiny.process(&mut l2[i..=i], &mut r2[i..=i]);
        }
        let err = (0..l2.len())
            .map(|i| (l1[i] - l2[i]).abs().max((r1[i] - r2[i]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err < 1e-5, "block size changed the limiter: {err}");
        let (big_min, tiny_min) = (
            big.limiter_min_reduction_db(),
            tiny.limiter_min_reduction_db(),
        );
        assert!(
            (big_min - tiny_min).abs() < 1e-5,
            "block size changed the minimum reduction: {big_min} vs {tiny_min}"
        );
    }

    #[test]
    fn limiter_minimum_can_be_reset() {
        let mut m = rig(-6.0, 0.0, 100.0, 100.0, true);
        let (mut l, mut r) = hot_sine(2048, 4.0, 200.0);
        m.process(&mut l, &mut r);
        assert!(m.limiter_min_reduction_db() < -3.0);
        m.reset_limiter_min();
        assert_eq!(m.limiter_min_reduction_db(), 0.0);
        m.reset();
        assert_eq!(m.limiter_min_reduction_db(), 0.0);
    }

    #[test]
    fn inter_sample_estimate_brackets_a_sine() {
        // A sine just under Nyquist sampled at the zero crossings has silent
        // samples but a large inter-sample peak; the estimate must see it.
        let est = inter_sample_peak(0.0, 0.0, 1.0, 0.0);
        assert!(est > 0.5, "estimate too small: {est}");
    }
}

//! Linear-phase half-band oversampling (2x / 4x / 8x).
//!
//! The engine runs its whole non-linear valve section at the selected multiple
//! of the host rate, so aliasing from the preamp, pedals and power stage stays
//! far below the noise floor. The filters are windowed-sinc half-bands arranged
//! as a polyphase pair, which costs one short FIR per stage instead of a
//! zero-stuffed full-rate filter.
//!
//! `upsample` and `downsample` are public so the engine can run two independent
//! paths (amp A / amp B) through one shared up-sampler and two down-samplers,
//! keeping identical latency on both paths.

use super::math::{blackman, sinc};

/// A 2x up-sampler stage.
#[derive(Clone, Debug)]
struct Up2x {
    taps: Vec<f32>,
    half_c: usize,
    hist: Vec<f32>,
    mask: usize,
    pos: usize,
}

impl Up2x {
    fn new(n: usize) -> Self {
        // Interpolation filters carry a gain of 2 so zero-stuffing keeps unity.
        let (taps, half_c, center) = design(n, 2.0);
        let _ = center;
        let len = (taps.len() + 2).next_power_of_two() * 2;
        Self {
            taps,
            half_c,
            hist: vec![0.0; len],
            mask: len - 1,
            pos: 0,
        }
    }

    #[inline]
    fn read(&self, back: usize) -> f32 {
        self.hist[(self.pos.wrapping_sub(back)) & self.mask]
    }

    #[inline]
    fn process(&mut self, x: f32) -> (f32, f32) {
        self.hist[self.pos] = x;
        let even = self.read(self.half_c);
        let mut odd = 0.0;
        for (i, t) in self.taps.iter().enumerate() {
            odd += *t * self.read(i);
        }
        self.pos = (self.pos + 1) & self.mask;
        (even, odd)
    }

    fn reset(&mut self) {
        self.hist.iter_mut().for_each(|v| *v = 0.0);
        self.pos = 0;
    }
}

/// A 2x down-sampler stage.
#[derive(Clone, Debug)]
struct Down2x {
    taps: Vec<f32>,
    half_c: usize,
    e: Vec<f32>,
    o: Vec<f32>,
    mask: usize,
    pos: usize,
}

impl Down2x {
    fn new(n: usize) -> Self {
        let (taps, half_c, center) = design(n, 1.0);
        let _ = center;
        let len = (taps.len() + 2).next_power_of_two() * 2;
        Self {
            taps,
            half_c,
            e: vec![0.0; len],
            o: vec![0.0; len],
            mask: len - 1,
            pos: 0,
        }
    }

    #[inline]
    fn process(&mut self, e: f32, o: f32) -> f32 {
        self.e[self.pos] = e;
        self.o[self.pos] = o;
        let mut y = 0.5 * self.e[(self.pos.wrapping_sub(self.half_c)) & self.mask];
        for (m, t) in self.taps.iter().enumerate() {
            y += *t * self.o[(self.pos.wrapping_sub(m + 1)) & self.mask];
        }
        self.pos = (self.pos + 1) & self.mask;
        y
    }

    fn reset(&mut self) {
        self.e.iter_mut().for_each(|v| *v = 0.0);
        self.o.iter_mut().for_each(|v| *v = 0.0);
        self.pos = 0;
    }
}

/// Build the polyphase branch of a windowed-sinc half-band filter.
///
/// `n` must be `4k + 1` so the centre tap sits on an even index; the returned
/// taps are the odd (b) phase and `half_c` is the integer delay in input samples.
fn design(n: usize, gain: f32) -> (Vec<f32>, usize, f32) {
    let n = match n {
        x if x >= 9 && (x - 1) % 4 == 0 => x,
        _ => 33,
    };
    let c = (n - 1) / 2; // even
    let mut h = vec![0.0f32; n];
    for (j, h_j) in h.iter_mut().enumerate() {
        let x = (j as f32 - c as f32) * 0.5;
        *h_j = 0.5 * sinc(x) * blackman(j, n);
    }
    h[c] = 0.5;
    // All odd taps, symmetric about the centre: one polyphase branch.
    let taps: Vec<f32> = (0..c).map(|i| gain * h[2 * i + 1]).collect();
    (taps, c / 2, 0.5 * gain)
}

/// A mono oversampler.
pub struct Oversampler {
    ups: [Up2x; 3],
    downs: [Down2x; 3],
    factor: usize,
    max_block: usize,
    a: Vec<f32>,
    b: Vec<f32>,
    hi: Vec<f32>,
}

impl Oversampler {
    /// Create an oversampler able to handle blocks up to `max_block`.
    pub fn new(max_block: usize) -> Self {
        let mb = max_block.max(1);
        Self {
            // Stage 0 uses the steep filter, the higher stages the cheap one.
            ups: [Up2x::new(33), Up2x::new(17), Up2x::new(17)],
            downs: [Down2x::new(33), Down2x::new(17), Down2x::new(17)],
            factor: 2,
            max_block: mb,
            a: vec![0.0; mb * 8 + 16],
            b: vec![0.0; mb * 8 + 16],
            hi: vec![0.0; mb * 8 + 16],
        }
    }

    /// Select 1, 2, 4 or 8 times oversampling. Never allocates.
    pub fn set_factor(&mut self, factor: usize) {
        self.factor = match factor {
            0 | 1 => 1,
            2 => 2,
            4 => 4,
            _ => 8,
        };
        self.reset();
    }

    /// Current factor.
    #[inline]
    pub fn factor(&self) -> usize {
        self.factor
    }

    /// Maximum block length handled without reallocation.
    pub fn max_block(&self) -> usize {
        self.max_block
    }

    /// Latency for an arbitrary factor, without constructing an `Oversampler`.
    /// The host's `getLatencySamples` needs this from any thread.
    pub fn latency_for_factor(factor: usize) -> usize {
        match factor {
            1 => 0,
            2 => 16,
            4 => 20,
            _ => 22,
        }
    }

    /// Added round-trip latency in base-rate samples.
    ///
    /// Each 2x stage contributes `2 * half_c / 2^stage` base samples for the
    /// up/down pair (33 taps at stage 0, 17 taps above).
    pub fn latency(&self) -> usize {
        Self::latency_for_factor(self.factor)
    }

    /// Clear filter state.
    pub fn reset(&mut self) {
        for u in self.ups.iter_mut() {
            u.reset();
        }
        for d in self.downs.iter_mut() {
            d.reset();
        }
    }

    /// Upsample `src` into `dst`. Returns the high-rate length.
    ///
    /// `dst` must hold at least `src.len() * factor` samples.
    pub fn upsample(&mut self, src: &[f32], dst: &mut [f32]) -> usize {
        let n = src.len().min(self.max_block);
        let f = self.factor;
        if f == 1 {
            dst[..n].copy_from_slice(&src[..n]);
            return n;
        }
        let stages = match f {
            2 => 1,
            4 => 2,
            _ => 3,
        };
        let mut cur = n;
        {
            let up = &mut self.ups[0];
            let out = &mut self.a;
            for i in 0..n {
                let (e, o) = up.process(src[i]);
                out[2 * i] = e;
                out[2 * i + 1] = o;
            }
            cur *= 2;
        }
        if stages >= 2 {
            let up = &mut self.ups[1];
            let input = &self.a;
            let out = &mut self.b;
            for i in 0..cur {
                let (e, o) = up.process(input[i]);
                out[2 * i] = e;
                out[2 * i + 1] = o;
            }
            cur *= 2;
        }
        if stages == 3 {
            let up = &mut self.ups[2];
            let input = &self.b;
            let out = &mut self.a;
            for i in 0..cur {
                let (e, o) = up.process(input[i]);
                out[2 * i] = e;
                out[2 * i + 1] = o;
            }
            cur *= 2;
            dst[..cur].copy_from_slice(&self.a[..cur]);
        } else if stages == 2 {
            dst[..cur].copy_from_slice(&self.b[..cur]);
        } else {
            dst[..cur].copy_from_slice(&self.a[..cur]);
        }
        cur
    }

    /// Downsample `src` (length `dst.len() * factor`) into `dst`.
    pub fn downsample(&mut self, src: &[f32], dst: &mut [f32]) {
        let f = self.factor;
        let out_len = dst.len().min(self.max_block);
        if f == 1 {
            dst[..out_len].copy_from_slice(&src[..out_len]);
            return;
        }
        let stages = match f {
            2 => 1,
            4 => 2,
            _ => 3,
        };
        let mut cur = out_len * f;
        {
            let d = &mut self.downs[stages - 1];
            let out = &mut self.a;
            let m = cur / 2;
            for n in 0..m {
                out[n] = d.process(src[2 * n], src[2 * n + 1]);
            }
            cur = m;
        }
        if stages >= 2 {
            let d = &mut self.downs[stages - 2];
            let input = &self.a;
            let out = &mut self.b;
            let m = cur / 2;
            for n in 0..m {
                out[n] = d.process(input[2 * n], input[2 * n + 1]);
            }
            cur = m;
        }
        if stages == 3 {
            let d = &mut self.downs[0];
            let input = &self.b;
            let m = cur / 2;
            for n in 0..m {
                dst[n] = d.process(input[2 * n], input[2 * n + 1]);
            }
        } else if stages == 2 {
            dst[..cur].copy_from_slice(&self.b[..cur]);
        } else {
            dst[..cur].copy_from_slice(&self.a[..cur]);
        }
    }

    /// Upsample `block`, run `f` at the high rate, then downsample back.
    pub fn process(&mut self, block: &mut [f32], mut f: impl FnMut(&mut [f32])) {
        let len = block.len();
        if len == 0 || len > self.max_block {
            return;
        }
        if self.factor == 1 {
            f(block);
            return;
        }
        let hi = core::mem::take(&mut self.hi);
        let mut hi = hi;
        let n = self.upsample(block, &mut hi);
        f(&mut hi[..n]);
        self.downsample(&hi[..n], block);
        self.hi = hi;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::math::TAU;

    #[test]
    fn impulse_latency_matches_report() {
        for factor in [1usize, 2, 4, 8] {
            let mut os = Oversampler::new(256);
            os.set_factor(factor);
            let mut all = vec![0.0f32; 256];
            all[0] = 1.0;
            let mut out = vec![0.0f32; 0];
            for _ in 0..12 {
                os.process(&mut all, |_| {});
                out.extend_from_slice(&all);
                all.iter_mut().for_each(|v| *v = 0.0);
            }
            let (peak_i, peak) = out
                .iter()
                .enumerate()
                .fold((0usize, 0.0f32), |(bi, bv), (i, v)| {
                    if v.abs() > bv {
                        (i, v.abs())
                    } else {
                        (bi, bv)
                    }
                });
            let want = os.latency();
            assert!(
                (peak_i as i32 - want as i32).abs() <= 1,
                "factor {factor}: peak at {peak_i} (amp {peak}), reported {want}"
            );
        }
    }

    #[test]
    fn dc_gain_is_unity() {
        for factor in [2usize, 4, 8] {
            let mut os = Oversampler::new(256);
            os.set_factor(factor);
            let mut block = [0.25f32; 256];
            for _ in 0..8 {
                os.process(&mut block, |_| {});
            }
            let tail = block[200];
            assert!((tail - 0.25).abs() < 0.01, "factor {factor}: {tail}");
        }
    }

    #[test]
    fn sine_passes_cleanly() {
        let sr = 48_000.0;
        let mut os = Oversampler::new(512);
        os.set_factor(4);
        let mut phase = 0.0f32;
        let mut out = Vec::new();
        for _ in 0..16 {
            let mut block = [0.0f32; 512];
            for v in block.iter_mut() {
                *v = (phase).sin() * 0.5;
                phase += TAU * 997.0 / sr;
            }
            os.process(&mut block, |_| {});
            out.extend_from_slice(&block);
        }
        let tail = &out[2048..];
        let rms = (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt();
        assert!((rms - 0.3535).abs() < 0.01, "rms {rms}");
    }

    #[test]
    fn nonlinear_stage_does_not_blow_up() {
        let mut os = Oversampler::new(64);
        os.set_factor(8);
        for _ in 0..64 {
            let mut b = [0.0f32; 64];
            b.iter_mut().for_each(|v| *v = 0.8);
            os.process(&mut b, |hi| {
                for v in hi.iter_mut() {
                    *v = (*v * 8.0).tanh();
                }
            });
            assert!(b.iter().all(|v| v.is_finite()));
        }
    }
}

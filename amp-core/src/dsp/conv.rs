//! Zero-latency FIR convolution for cabinet and room impulse responses.
//!
//! Direct-form with a contiguous (non-wrapping) history window so the inner
//! loop is a plain dot product the optimiser can vectorise. Zero latency keeps
//! the amp feeling immediate; IR lengths are kept short (<= 1024 taps) so the
//! cost stays well inside a real-time budget.

/// A mono FIR convolver.
#[derive(Clone, Debug)]
pub struct Convolver {
    ir_rev: Vec<f32>,
    taps: usize,
    hist: Vec<f32>,
    w: usize,
    max_block: usize,
}

impl Convolver {
    /// Create for blocks up to `max_block` and IRs up to `max_taps`.
    pub fn new(max_block: usize, max_taps: usize) -> Self {
        let mb = max_block.max(1);
        let taps = max_taps.max(1);
        Self {
            ir_rev: vec![0.0; taps],
            taps: 1,
            hist: vec![0.0; taps + mb + 1],
            w: taps,
            max_block: mb,
        }
    }

    /// Added latency (always zero: the first IR tap applies to the current sample).
    pub fn latency(&self) -> usize {
        0
    }

    /// Maximum IR length.
    pub fn max_taps(&self) -> usize {
        self.hist.len().saturating_sub(self.max_block + 1)
    }

    /// Install a new impulse response, reversed for the dot product.
    pub fn set_ir(&mut self, ir: &[f32]) {
        let max = self.max_taps();
        let len = ir.len().min(max).max(1);
        self.taps = len;
        self.ir_rev.clear();
        self.ir_rev.extend(ir[..len].iter().rev().copied());
        if self.ir_rev.is_empty() {
            self.ir_rev.push(1.0);
        }
        self.w = len;
        self.hist.iter_mut().for_each(|v| *v = 0.0);
    }

    /// Bypass (unit impulse).
    pub fn set_bypass(&mut self) {
        self.set_ir(&[1.0]);
    }

    /// Clear history without changing the IR.
    pub fn reset(&mut self) {
        self.hist.iter_mut().for_each(|v| *v = 0.0);
        self.w = self.taps;
    }

    /// `true` when the convolver is a pure delay/identity.
    pub fn is_bypass(&self) -> bool {
        self.taps == 1 && self.ir_rev[0] == 1.0
    }

    /// In-place block convolution.
    pub fn process(&mut self, block: &mut [f32]) {
        if self.is_bypass() {
            return;
        }
        let taps = self.taps;
        let n = block.len().min(self.max_block);
        for x in block.iter_mut().take(n) {
            if self.w >= self.hist.len() {
                self.hist.copy_within(self.w - taps..self.w, 0);
                self.w = taps;
            }
            self.hist[self.w] = *x;
            self.w += 1;
            let win = &self.hist[self.w - taps..self.w];
            let mut acc = 0.0f32;
            for (a, b) in self.ir_rev.iter().zip(win.iter()) {
                acc += a * b;
            }
            *x = acc;
        }
        // Compact so the next block starts with a full history.
        if self.w > taps {
            let keep = self.w.min(taps);
            self.hist.copy_within(self.w - keep..self.w, 0);
            self.w = keep;
        }
    }

    /// Convolve a whole buffer (allocates — offline use only).
    pub fn process_all(&mut self, buf: &mut [f32]) {
        for chunk in buf.chunks_mut(self.max_block) {
            self.process(chunk);
        }
    }
}

/// Convolve two signals directly (offline helper for IR design and tests).
pub fn convolve(a: &[f32], b: &[f32]) -> Vec<f32> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let mut out = vec![0.0f32; a.len() + b.len() - 1];
    for (i, x) in a.iter().enumerate() {
        if *x == 0.0 {
            continue;
        }
        for (j, y) in b.iter().enumerate() {
            out[i + j] += x * y;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_ir_reuses_its_buffer() {
        let mut c = Convolver::new(128, 2048);
        c.set_ir(&vec![0.1f32; 1_700]);
        let ptr = c.ir_rev.as_ptr();
        let cap = c.ir_rev.capacity();
        c.set_ir(&vec![0.2f32; 300]);
        assert_eq!(c.ir_rev.as_ptr(), ptr, "IR buffer reallocated");
        assert_eq!(c.ir_rev.capacity(), cap);
    }

    #[test]
    fn convolver_matches_direct_convolution() {
        let ir: Vec<f32> = (0..64).map(|i| (i as f32 * 0.21).sin() * (-i as f32 * 0.02).exp()).collect();
        let input: Vec<f32> = (0..256).map(|i| (i as f32 * 0.05).sin()).collect();
        let want = convolve(&input, &ir);

        let mut c = Convolver::new(64, 128);
        c.set_ir(&ir);
        let mut got = input.clone();
        c.process_all(&mut got);
        for i in 0..input.len() {
            let w = if i < want.len() { want[i] } else { 0.0 };
            assert!((got[i] - w).abs() < 1e-4, "sample {i}: {} vs {}", got[i], w);
        }
    }

    #[test]
    fn bypass_is_transparent() {
        let mut c = Convolver::new(128, 64);
        c.set_bypass();
        let mut b: Vec<f32> = (0..128).map(|i| i as f32 * 0.01).collect();
        let orig = b.clone();
        c.process(&mut b);
        assert_eq!(b, orig);
    }

    #[test]
    fn works_across_odd_block_sizes() {
        let mut c = Convolver::new(128, 32);
        c.set_ir(&[0.5, 0.5]);
        let mut total = Vec::new();
        for block_len in [1usize, 7, 13, 64, 3] {
            let mut b = vec![1.0f32; block_len];
            c.process(&mut b);
            total.extend_from_slice(&b);
        }
        // First output is 0.5; everything after is 1.0 (average of two ones).
        assert!((total[0] - 0.5).abs() < 1e-6, "{}", total[0]);
        assert!((total[1] - 1.0).abs() < 1e-6, "{}", total[1]);
    }
}

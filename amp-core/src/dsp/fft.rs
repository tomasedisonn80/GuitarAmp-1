//! Minimal radix-2 complex FFT (no dependencies, no allocation per call).

use core::ops::{Add, AddAssign, Div, Mul, Sub};

/// A complex number in `f32`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cpx {
    /// Real part.
    pub re: f32,
    /// Imaginary part.
    pub im: f32,
}

impl Cpx {
    /// Construct.
    #[inline]
    pub fn new(re: f32, im: f32) -> Self {
        Self { re, im }
    }

    /// `e^{iθ}`.
    #[inline]
    pub fn exp_i(theta: f32) -> Self {
        Self::new(theta.cos(), theta.sin())
    }

    /// Squared magnitude.
    #[inline]
    pub fn norm_sqr(&self) -> f32 {
        self.re * self.re + self.im * self.im
    }

    /// Conjugate.
    #[inline]
    pub fn conj(&self) -> Self {
        Self::new(self.re, -self.im)
    }
}

impl Add for Cpx {
    type Output = Self;
    #[inline]
    fn add(self, o: Self) -> Self {
        Self::new(self.re + o.re, self.im + o.im)
    }
}

impl AddAssign for Cpx {
    #[inline]
    fn add_assign(&mut self, o: Self) {
        self.re += o.re;
        self.im += o.im;
    }
}

impl Sub for Cpx {
    type Output = Self;
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self::new(self.re - o.re, self.im - o.im)
    }
}

impl Mul for Cpx {
    type Output = Self;
    #[inline]
    fn mul(self, o: Self) -> Self {
        Self::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
}

impl Div<f32> for Cpx {
    type Output = Self;
    #[inline]
    fn div(self, s: f32) -> Self {
        Self::new(self.re / s, self.im / s)
    }
}

/// A pre-planned FFT of a fixed power-of-two size.
#[derive(Clone, Debug)]
pub struct Fft {
    n: usize,
    rev: Vec<u32>,
    twiddles: Vec<Cpx>,
}

impl Fft {
    /// Plan an FFT of `n` points (`n` is rounded up to a power of two).
    pub fn new(n: usize) -> Self {
        let n = n.max(2).next_power_of_two();
        let bits = n.trailing_zeros();
        let mut rev = vec![0u32; n];
        for (i, r) in rev.iter_mut().enumerate() {
            *r = (i as u32).reverse_bits() >> (32 - bits);
        }
        let twiddles = (0..n / 2)
            .map(|k| Cpx::exp_i(-2.0 * core::f32::consts::PI * k as f32 / n as f32))
            .collect();
        Self { n, rev, twiddles }
    }

    /// Number of points.
    pub fn len(&self) -> usize {
        self.n
    }

    /// `true` if the transform has zero length (never, but clippy likes it).
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// In-place forward transform.
    pub fn forward(&self, buf: &mut [Cpx]) {
        self.run(buf, false);
    }

    /// In-place inverse transform (scaled by `1/n`).
    pub fn inverse(&self, buf: &mut [Cpx]) {
        self.run(buf, true);
    }

    fn run(&self, buf: &mut [Cpx], inverse: bool) {
        let n = self.n;
        assert_eq!(buf.len(), n, "FFT buffer length mismatch");
        for i in 0..n {
            let j = self.rev[i] as usize;
            if j > i {
                buf.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let half = len / 2;
            let step = n / len;
            for start in (0..n).step_by(len) {
                for k in 0..half {
                    let tw = self.twiddles[k * step];
                    let w = if inverse { tw.conj() } else { tw };
                    let a = buf[start + k];
                    let b = buf[start + k + half] * w;
                    buf[start + k] = a + b;
                    buf[start + k + half] = a - b;
                }
            }
            len <<= 1;
        }
        if inverse {
            // The unnormalised inverse DFT produces n·x; scale back by 1/n.
            for v in buf.iter_mut() {
                *v = *v / n as f32;
            }
        }
    }
}

/// Real-input forward transform into a half-spectrum (DC .. Nyquist).
pub fn rfft(fft: &Fft, input: &[f32], out: &mut [Cpx]) {
    let mut buf = vec![Cpx::default(); fft.len()];
    for (i, x) in input.iter().take(fft.len()).enumerate() {
        buf[i] = Cpx::new(*x, 0.0);
    }
    fft.forward(&mut buf);
    let half = fft.len() / 2 + 1;
    out[..half].copy_from_slice(&buf[..half]);
}

/// Inverse of [`rfft`] — writes `n` real samples.
pub fn irfft(fft: &Fft, input: &[Cpx], out: &mut [f32]) {
    let n = fft.len();
    let mut buf = vec![Cpx::default(); n];
    let half = n / 2 + 1;
    buf[..half].copy_from_slice(&input[..half]);
    for k in 1..n / 2 {
        buf[n - k] = input[k].conj();
    }
    fft.inverse(&mut buf);
    for (i, o) in out.iter_mut().take(n).enumerate() {
        *o = buf[i].re;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_of_impulse_is_flat() {
        let fft = Fft::new(64);
        let mut buf = vec![Cpx::default(); 64];
        buf[0] = Cpx::new(1.0, 0.0);
        fft.forward(&mut buf);
        for v in buf {
            assert!((v.re - 1.0).abs() < 1e-5 && v.im.abs() < 1e-5);
        }
    }

    #[test]
    fn round_trip_is_identity() {
        let fft = Fft::new(128);
        let mut buf: Vec<Cpx> = (0..128)
            .map(|i| Cpx::new((i as f32 * 0.3).sin(), 0.5 * (i as f32 * 0.11).cos()))
            .collect();
        let orig = buf.clone();
        fft.forward(&mut buf);
        fft.inverse(&mut buf);
        for (a, b) in buf.iter().zip(orig.iter()) {
            // f32 relative precision for a 128-point transform.
            let err = ((a.re - b.re).powi(2) + (a.im - b.im).powi(2)).sqrt();
            let mag = (b.re * b.re + b.im * b.im).sqrt();
            assert!(err < 3e-3 * (1.0 + mag), "err {err} at {b:?}");
        }
    }

    #[test]
    fn sine_lands_in_one_bin() {
        let n = 256;
        let fft = Fft::new(n);
        let mut buf: Vec<Cpx> = (0..n)
            .map(|i| Cpx::new((2.0 * core::f32::consts::PI * 8.0 * i as f32 / n as f32).sin(), 0.0))
            .collect();
        fft.forward(&mut buf);
        let mags: Vec<f32> = buf.iter().map(|c| c.norm_sqr().sqrt()).collect();
        let peak = mags
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap();
        assert!(
            peak.0 == 8 || peak.0 == n - 8,
            "peak bin {} mag {}",
            peak.0,
            peak.1
        );
    }
}

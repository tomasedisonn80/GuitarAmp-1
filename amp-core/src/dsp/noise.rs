//! Noise generators and dither.

use super::math::Rng;

/// White, pink and brown noise from one deterministic source.
#[derive(Clone, Debug)]
pub struct Noise {
    rng: Rng,
    pink: [f32; 7],
    brown: f32,
}

impl Noise {
    /// Seed the generator.
    pub fn new(seed: u32) -> Self {
        Self {
            rng: Rng::new(seed),
            pink: [0.0; 7],
            brown: 0.0,
        }
    }

    /// Uniform white noise in `-1..1`.
    #[inline]
    pub fn white(&mut self) -> f32 {
        self.rng.next_bipolar()
    }

    /// Pink noise (~-3 dB/octave), Voss-McCartney style.
    #[inline]
    pub fn pink(&mut self) -> f32 {
        let w = self.rng.next_bipolar();
        self.pink[0] = 0.99886 * self.pink[0] + w * 0.0555179;
        self.pink[1] = 0.99332 * self.pink[1] + w * 0.0750759;
        self.pink[2] = 0.96900 * self.pink[2] + w * 0.1538520;
        self.pink[3] = 0.86650 * self.pink[3] + w * 0.3104856;
        self.pink[4] = 0.55000 * self.pink[4] + w * 0.5329522;
        self.pink[5] = -0.7616 * self.pink[5] - w * 0.0168980;
        let out = self.pink[0]
            + self.pink[1]
            + self.pink[2]
            + self.pink[3]
            + self.pink[4]
            + self.pink[5]
            + self.pink[6]
            + w * 0.5362;
        self.pink[6] = w * 0.115926;
        out * 0.18
    }

    /// Brown / red noise (integrated white), bounded.
    #[inline]
    pub fn brown(&mut self) -> f32 {
        self.brown = (self.brown + self.rng.next_bipolar() * 0.02).clamp(-1.0, 1.0);
        self.brown
    }

    /// Flat dither of ±1 LSB for a given bit depth.
    #[inline]
    pub fn dither(&mut self, bits: u32) -> f32 {
        let lsb = 1.0 / (1u32 << (bits.min(24) - 1)) as f32;
        self.rng.next_bipolar() * lsb
    }
}

/// Very short transient burst, used by the cabinet room synthesiser.
pub fn burst(len: usize, seed: u32, decay: f32) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let mut v = Vec::with_capacity(len);
    let mut env = 1.0f32;
    for _ in 0..len {
        v.push(rng.next_bipolar() * env);
        env *= decay;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_noise_is_bounded_and_centred() {
        let mut n = Noise::new(7);
        let mut sum = 0.0;
        for _ in 0..100_000 {
            let v = n.white();
            assert!((-1.0..=1.0).contains(&v));
            sum += v;
        }
        assert!((sum / 100_000.0).abs() < 0.01);
    }

    #[test]
    fn pink_noise_is_bounded() {
        let mut n = Noise::new(9);
        for _ in 0..100_000 {
            let v = n.pink();
            assert!(v.abs() < 4.0, "{v}");
        }
    }

    #[test]
    fn generators_are_deterministic() {
        let mut a = Noise::new(42);
        let mut b = Noise::new(42);
        for _ in 0..1000 {
            assert_eq!(a.white(), b.white());
        }
    }
}

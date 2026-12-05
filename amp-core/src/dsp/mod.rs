//! Building blocks used by every part of the engine.
//!
//! Everything here is deterministic, allocation-free at run time and written
//! from scratch: filters, delay lines, saturation curves, FFT, convolution,
//! oversampling, WAV I/O and impulse-response synthesis.

pub mod biquad;
pub mod conv;
pub mod delay;
pub mod fft;
pub mod ir;
pub mod ir_spec;
pub mod ladder;
pub mod math;
pub mod noise;
pub mod oversample;
pub mod sat;
pub mod smooth;
pub mod svf;
pub mod wav;

pub use biquad::{Biquad, BiquadCoefs, StereoBiquad};
pub use conv::Convolver;
pub use delay::DelayLine;
pub use math::{db_to_gain, flush, tanh_fast, Rng};
pub use oversample::Oversampler;
pub use smooth::{Ramp, Smoother};
pub use svf::{Svf, SvfMode};

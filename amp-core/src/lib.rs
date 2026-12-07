//! AmpForge — a complete, from-scratch guitar amplifier / effect engine in pure Rust.
//!
//! `amp-core` is the whole signal engine: a valve preamp and power-amp simulator,
//! procedurally-synthesised cabinets, eighteen drive pedals, a granular pitch
//! shifter, a lo-fi bit-crusher, an envelope auto-wah, ten modulation units, six
//! delay models, six reverbs, a dynamics section, a full mastering strip and a
//! preset library. No external crates, no copied DSP code, no C/C++.
//!
//! The crate is deliberately host-agnostic: it renders into plain interleaved-free
//! (`&mut [f32]`) stereo blocks, so the same engine powers the VST3 plug-in and the
//! offline `ampforge` render tool.
//!
//! # Threading contract
//! * [`Engine::prepare`] may allocate. Call it from the setup thread only.
//! * [`Engine::process`] never allocates, locks or panics on valid input.
//! * [`Engine::set_params`] is real-time safe: it copies plain values, and a
//!   changed cab/mic combination is rebuilt from preallocated buffers without
//!   allocating.

#![deny(unsafe_code)]
#![forbid(missing_docs)]

pub mod amp;
pub mod cab;
pub mod chain;
pub mod creativefx;
pub mod drive;
pub mod dsp;
pub mod dynfx;
pub mod eqfx;
pub mod loudness;
pub mod master;
pub mod modfx;
pub mod params;
pub mod preset;
pub mod preset_metrics;
pub mod reverb;
pub mod timefx;

pub use chain::{Engine, EngineInfo, PrepareCtx};
pub use loudness::{integrated_lufs, measure, true_peak_db, Loudness};
pub use params::{ParamId, ParamInfo, Params, PARAM_COUNT, PARAM_INFO};
pub use preset::{presets, Preset, PresetCategory};

/// Sample rate used when a host does not provide one.
pub const DEFAULT_SAMPLE_RATE: f32 = 48_000.0;

/// Maximum block size the engine is guaranteed to handle without re-preparing.
pub const MAX_BLOCK_SIZE: usize = 4096;

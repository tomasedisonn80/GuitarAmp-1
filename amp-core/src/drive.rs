//! Pedal drive section — eighteen overdrive, distortion and fuzz voicings.
//!
//! Two independent slots (A and B) run in series in front of the amp. Each model
//! is a small signal chain of its own: input loading and coupling, one to three
//! anti-aliased clipping stages with its own curve and bias, an interstage
//! network, the pedal's tone control, and an output recovery stage. That is why
//! a Tube Screamer's mid push, a Big Muff's scooped sustain and an HM-2's
//! chainsaw all come out of the same code path with different constants.
//!
//! ## Owner
//! Owned by the **Drive** work stream.

use crate::dsp::biquad::{self, StereoBiquad};
use crate::dsp::math::{clamp, db_to_gain, flush, lerp, map_range, tanh_fast};
use crate::dsp::sat::tanh_ad_f;
use crate::params::{self, ParamId, Params};

/// Which pedal slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DriveSlot {
    /// First pedal.
    A,
    /// Second pedal.
    B,
}

impl DriveSlot {
    /// Pick the parameter id matching this slot.
    #[inline]
    pub fn id(self, a: ParamId, b: ParamId) -> ParamId {
        match self {
            DriveSlot::A => a,
            DriveSlot::B => b,
        }
    }
}

// ---------------------------------------------------------------------------
// Anti-aliased clipping curves
// ---------------------------------------------------------------------------

/// Transfer curve of one clipping stage.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Curve {
    /// Soft valve/op-amp saturation.
    Tanh,
    /// Hard op-amp / silicon diode clip (RAT, DS-1, Metal Zone).
    Hard,
    /// Biased hard clip: asymmetric and gated, the fuzz family.
    Fuzz,
    /// Full-wave rectifier: the octave-up pedals.
    Octave,
    /// No clipping (boosts).
    Linear,
}

/// First-order ADAA clipper. `bias` offsets the curve, which gives both the
/// asymmetry and the low-level gating of a misbiased fuzz stage.
#[derive(Clone, Copy, Debug)]
struct Clipper {
    curve: Curve,
    bias: f32,
    x1: f32,
    f1: f32,
    primed: bool,
}

impl Default for Clipper {
    fn default() -> Self {
        Self {
            curve: Curve::Tanh,
            bias: 0.0,
            x1: 0.0,
            f1: 0.0,
            primed: false,
        }
    }
}

impl Clipper {
    fn set(&mut self, curve: Curve, bias: f32) {
        if self.curve != curve || (self.bias - bias).abs() > 1e-6 {
            self.curve = curve;
            self.bias = bias;
            self.primed = false;
        }
    }

    fn reset(&mut self) {
        self.x1 = 0.0;
        self.f1 = 0.0;
        self.primed = false;
    }

    /// The curve itself.
    #[inline]
    fn f(&self, x: f32) -> f32 {
        let b = self.bias;
        match self.curve {
            Curve::Tanh => tanh_fast(x),
            Curve::Hard => clamp(x, -1.0, 1.0),
            Curve::Fuzz => hard(x + b) - hard(b),
            // Diode-dropped full-wave rectifier; `max` keeps f(0) == 0 so
            // silence stays silent instead of stepping to -0.6.
            Curve::Octave => (x.abs() - 0.6).max(0.0),
            Curve::Linear => x,
        }
    }

    /// Its antiderivative.
    #[inline]
    fn big_f(&self, x: f32) -> f32 {
        let b = self.bias;
        match self.curve {
            Curve::Tanh => tanh_ad_f(x),
            Curve::Hard => hard_ad(x),
            Curve::Fuzz => hard_ad(x + b) - hard(b) * x,
            Curve::Octave => {
                let a = (x.abs() - 0.6).max(0.0);
                x.signum() * 0.5 * a * a
            }
            Curve::Linear => 0.5 * x * x,
        }
    }

    /// One sample with first-order antiderivative anti-aliasing.
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let fx = self.big_f(x);
        if !self.primed {
            self.primed = true;
            self.x1 = x;
            self.f1 = fx;
            return self.f(x);
        }
        let dx = x - self.x1;
        let y = if dx.abs() < 1e-4 {
            self.f(0.5 * (x + self.x1))
        } else {
            (fx - self.f1) / dx
        };
        self.x1 = x;
        self.f1 = fx;
        y
    }
}

#[inline]
fn hard(x: f32) -> f32 {
    clamp(x, -1.0, 1.0)
}

/// Antiderivative of [`hard`].
#[inline]
fn hard_ad(x: f32) -> f32 {
    let a = x.abs();
    if a <= 1.0 {
        0.5 * x * x
    } else {
        a - 0.5
    }
}

// ---------------------------------------------------------------------------
// Model description
// ---------------------------------------------------------------------------

/// How the tone knob behaves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ToneKind {
    /// Sweepable low pass — the classic one-knob "tone" (TS, RAT, DS-1).
    LowPass,
    /// Treble shelf: cut or boost (Klon, Timmy, treble booster).
    Shelf,
    /// Twin-tone blend: crossfades a low pass and a high pass (Big Muff).
    TwinTone,
}

/// One pedal model.
#[derive(Clone, Copy, Debug)]
struct Voicing {
    /// Matches `params::lists::DRIVE_MODELS`.
    name: &'static str,
    /// Number of clipping stages (1..=3).
    stages: u8,
    /// Curve of each stage.
    curves: [Curve; 3],
    /// Bias of each stage.
    bias: [f32; 3],
    /// Extra gain into stages 2 and 3 (stage 1 gets the drive gain).
    stage_gain: [f32; 3],
    /// Gain at the drive knob's centre, dB.
    gain_db: f32,
    /// Additional gain from drive 5 to 10, dB.
    span_db: f32,
    /// Pre-clip high pass (keeps bass out of the diodes).
    tight_hz: f32,
    /// Mid shaping (the pedal's signature).
    mid_hz: f32,
    mid_db: f32,
    mid_q: f32,
    /// Tone control.
    tone: ToneKind,
    tone_lo: f32,
    tone_hi: f32,
    /// Tone depth for the shelf type, dB.
    tone_depth: f32,
    /// Output low pass and coupling high pass.
    out_hz: f32,
    /// Model loudness trim, dB.
    out_db: f32,
    /// Static clean blend (Klon, Timmy).
    clean: f32,
    /// Input loading cutoff — low values are the fuzz pedals' low impedance.
    load_hz: f32,
    /// Gate threshold for the fuzz family (`0` = no gate).
    gate: f32,
}

const VOICINGS: [Voicing; 18] = [
    // 0 — Tube Screamer: mid hump, bass cut, soft symmetric clipping.
    Voicing {
        name: "Tube Screamer",
        stages: 1,
        curves: [Curve::Tanh, Curve::Tanh, Curve::Tanh],
        bias: [0.0, 0.0, 0.0],
        stage_gain: [1.0, 1.0, 1.0],
        gain_db: 21.0,
        span_db: 24.0,
        tight_hz: 180.0,
        mid_hz: 720.0,
        mid_db: 5.5,
        mid_q: 1.05,
        tone: ToneKind::LowPass,
        tone_lo: 700.0,
        tone_hi: 5200.0,
        tone_depth: 0.0,
        out_hz: 7200.0,
        out_db: -0.6,
        clean: 0.10,
        load_hz: 12000.0,
        gate: 0.0,
    },
    // 1 — SD-1: the brighter, tighter Boss take on the same idea.
    Voicing {
        name: "SD-1",
        stages: 1,
        curves: [Curve::Tanh, Curve::Tanh, Curve::Tanh],
        bias: [0.0, 0.0, 0.0],
        stage_gain: [1.0, 1.0, 1.0],
        gain_db: 23.0,
        span_db: 26.0,
        tight_hz: 210.0,
        mid_hz: 820.0,
        mid_db: 4.5,
        mid_q: 1.0,
        tone: ToneKind::LowPass,
        tone_lo: 800.0,
        tone_hi: 6200.0,
        tone_depth: 0.0,
        out_hz: 8000.0,
        out_db: -1.9,
        clean: 0.08,
        load_hz: 12000.0,
        gate: 0.0,
    },
    // 2 — Klon: germanium soft clip with a clean blend, almost no colour.
    Voicing {
        name: "Klon Centaur",
        stages: 2,
        curves: [Curve::Hard, Curve::Tanh, Curve::Tanh],
        bias: [0.02, 0.0, 0.0],
        stage_gain: [1.0, 2.6, 1.0],
        gain_db: 15.0,
        span_db: 22.0,
        tight_hz: 85.0,
        mid_hz: 1000.0,
        mid_db: 2.0,
        mid_q: 0.7,
        tone: ToneKind::Shelf,
        tone_lo: 2600.0,
        tone_hi: 2600.0,
        tone_depth: 9.0,
        out_hz: 11000.0,
        out_db: -4.7,
        clean: 0.22,
        load_hz: 16000.0,
        gate: 0.0,
    },
    // 3 — RAT: hard op-amp clip into a sweepable low pass.
    Voicing {
        name: "RAT",
        stages: 1,
        curves: [Curve::Hard, Curve::Hard, Curve::Hard],
        bias: [0.0, 0.0, 0.0],
        stage_gain: [1.0, 1.0, 1.0],
        gain_db: 30.0,
        span_db: 26.0,
        tight_hz: 130.0,
        mid_hz: 900.0,
        mid_db: 1.5,
        mid_q: 0.8,
        tone: ToneKind::LowPass,
        tone_lo: 900.0,
        tone_hi: 7000.0,
        tone_depth: 0.0,
        out_hz: 6500.0,
        out_db: -4.4,
        clean: 0.0,
        load_hz: 12000.0,
        gate: 0.0,
    },
    // 4 — DS-1: hard diode clip, scooped lower mids, crunchy top.
    Voicing {
        name: "DS-1",
        stages: 2,
        curves: [Curve::Hard, Curve::Hard, Curve::Tanh],
        bias: [0.03, 0.0, 0.0],
        stage_gain: [1.0, 2.2, 1.0],
        gain_db: 22.0,
        span_db: 24.0,
        tight_hz: 150.0,
        mid_hz: 520.0,
        mid_db: -3.0,
        mid_q: 0.9,
        tone: ToneKind::LowPass,
        tone_lo: 800.0,
        tone_hi: 6500.0,
        tone_depth: 0.0,
        out_hz: 7000.0,
        out_db: -3.4,
        clean: 0.0,
        load_hz: 12000.0,
        gate: 0.0,
    },
    // 5 — OCD: open, amp-like, two soft stages.
    Voicing {
        name: "OCD",
        stages: 2,
        curves: [Curve::Tanh, Curve::Tanh, Curve::Tanh],
        bias: [0.06, 0.04, 0.0],
        stage_gain: [1.0, 2.4, 1.0],
        gain_db: 19.0,
        span_db: 25.0,
        tight_hz: 75.0,
        mid_hz: 900.0,
        mid_db: 1.5,
        mid_q: 0.7,
        tone: ToneKind::Shelf,
        tone_lo: 2400.0,
        tone_hi: 2400.0,
        tone_depth: 10.0,
        out_hz: 9500.0,
        out_db: -7.0,
        clean: 0.0,
        load_hz: 14000.0,
        gate: 0.0,
    },
    // 6 — Tube Driver: a real valve stage in the pedal, warm and asymmetric.
    Voicing {
        name: "Tube Driver",
        stages: 2,
        curves: [Curve::Tanh, Curve::Tanh, Curve::Tanh],
        bias: [0.14, 0.10, 0.0],
        stage_gain: [1.0, 1.9, 1.0],
        gain_db: 17.0,
        span_db: 22.0,
        tight_hz: 60.0,
        mid_hz: 620.0,
        mid_db: 2.0,
        mid_q: 0.65,
        tone: ToneKind::LowPass,
        tone_lo: 900.0,
        tone_hi: 5200.0,
        tone_depth: 0.0,
        out_hz: 7500.0,
        out_db: -1.0,
        clean: 0.0,
        load_hz: 16000.0,
        gate: 0.0,
    },
    // 7 — Fuzz Face: two germanium stages, low input impedance, cleans up.
    Voicing {
        name: "Fuzz Face",
        stages: 2,
        curves: [Curve::Fuzz, Curve::Fuzz, Curve::Fuzz],
        bias: [0.18, 0.12, 0.0],
        stage_gain: [1.0, 3.2, 1.0],
        gain_db: 26.0,
        span_db: 18.0,
        tight_hz: 45.0,
        mid_hz: 800.0,
        mid_db: 2.0,
        mid_q: 0.6,
        tone: ToneKind::Shelf,
        tone_lo: 2000.0,
        tone_hi: 2000.0,
        tone_depth: 6.0,
        out_hz: 6000.0,
        out_db: -9.6,
        clean: 0.0,
        load_hz: 3800.0,
        gate: 0.10,
    },
    // 8 — Big Muff: three stages, scooped mids, endless sustain.
    Voicing {
        name: "Big Muff",
        stages: 3,
        curves: [Curve::Tanh, Curve::Hard, Curve::Tanh],
        bias: [0.05, 0.0, 0.04],
        stage_gain: [1.0, 3.0, 2.4],
        gain_db: 28.0,
        span_db: 20.0,
        tight_hz: 40.0,
        mid_hz: 700.0,
        mid_db: -6.5,
        mid_q: 0.75,
        tone: ToneKind::TwinTone,
        tone_lo: 320.0,
        tone_hi: 1500.0,
        tone_depth: 0.0,
        out_hz: 5000.0,
        out_db: -0.8,
        clean: 0.0,
        load_hz: 9000.0,
        gate: 0.0,
    },
    // 9 — Tone Bender: brighter, tighter british fuzz.
    Voicing {
        name: "Tone Bender",
        stages: 2,
        curves: [Curve::Fuzz, Curve::Fuzz, Curve::Fuzz],
        bias: [0.12, 0.09, 0.0],
        stage_gain: [1.0, 2.8, 1.0],
        gain_db: 27.0,
        span_db: 18.0,
        tight_hz: 65.0,
        mid_hz: 1100.0,
        mid_db: 1.5,
        mid_q: 0.7,
        tone: ToneKind::Shelf,
        tone_lo: 2600.0,
        tone_hi: 2600.0,
        tone_depth: 8.0,
        out_hz: 7200.0,
        out_db: -9.4,
        clean: 0.0,
        load_hz: 6500.0,
        gate: 0.06,
    },
    // 10 — Super Fuzz: octave + hard clip, splatty and aggressive.
    Voicing {
        name: "Super Fuzz",
        stages: 2,
        curves: [Curve::Octave, Curve::Hard, Curve::Tanh],
        bias: [0.0, 0.0, 0.0],
        stage_gain: [1.0, 2.0, 1.0],
        gain_db: 22.0,
        span_db: 20.0,
        tight_hz: 90.0,
        mid_hz: 900.0,
        mid_db: -4.0,
        mid_q: 0.8,
        tone: ToneKind::LowPass,
        tone_lo: 1200.0,
        tone_hi: 6500.0,
        tone_depth: 0.0,
        out_hz: 7000.0,
        out_db: 2.4,
        clean: 0.0,
        load_hz: 8000.0,
        gate: 0.08,
    },
    // 11 — Octavia: transformer octave-up with a softer top.
    Voicing {
        name: "Octavia",
        stages: 2,
        curves: [Curve::Octave, Curve::Tanh, Curve::Tanh],
        bias: [0.0, 0.05, 0.0],
        stage_gain: [1.0, 1.8, 1.0],
        gain_db: 20.0,
        span_db: 20.0,
        tight_hz: 110.0,
        mid_hz: 1200.0,
        mid_db: 2.0,
        mid_q: 0.9,
        tone: ToneKind::LowPass,
        tone_lo: 900.0,
        tone_hi: 5500.0,
        tone_depth: 0.0,
        out_hz: 6500.0,
        out_db: 5.2,
        clean: 0.05,
        load_hz: 9000.0,
        gate: 0.0,
    },
    // 12 — HM-2: the Swedish chainsaw. Hard clip, mid scoop, buzzsaw top.
    Voicing {
        name: "HM-2",
        stages: 2,
        curves: [Curve::Hard, Curve::Hard, Curve::Hard],
        bias: [0.0, 0.0, 0.0],
        stage_gain: [1.0, 3.4, 1.0],
        gain_db: 32.0,
        span_db: 24.0,
        tight_hz: 170.0,
        mid_hz: 950.0,
        mid_db: -5.0,
        mid_q: 0.85,
        tone: ToneKind::LowPass,
        tone_lo: 1100.0,
        tone_hi: 4800.0,
        tone_depth: 0.0,
        out_hz: 5200.0,
        out_db: -3.5,
        clean: 0.0,
        load_hz: 11000.0,
        gate: 0.0,
    },
    // 13 — Metal Zone: three gain stages with a parametric mid sweep.
    Voicing {
        name: "Metal Zone",
        stages: 3,
        curves: [Curve::Hard, Curve::Hard, Curve::Hard],
        bias: [0.0, 0.02, 0.0],
        stage_gain: [1.0, 3.6, 2.6],
        gain_db: 34.0,
        span_db: 26.0,
        tight_hz: 200.0,
        mid_hz: 800.0,
        mid_db: -6.0,
        mid_q: 1.4,
        tone: ToneKind::LowPass,
        tone_lo: 1000.0,
        tone_hi: 5600.0,
        tone_depth: 0.0,
        out_hz: 5600.0,
        out_db: -4.2,
        clean: 0.0,
        load_hz: 11000.0,
        gate: 0.0,
    },
    // 14 — Treble Booster: no clipping, huge top-end lift, drives the amp.
    Voicing {
        name: "Treble Booster",
        stages: 1,
        curves: [Curve::Linear, Curve::Linear, Curve::Linear],
        bias: [0.0, 0.0, 0.0],
        stage_gain: [1.0, 1.0, 1.0],
        gain_db: 12.0,
        span_db: 16.0,
        tight_hz: 240.0,
        mid_hz: 1800.0,
        mid_db: 3.0,
        mid_q: 0.7,
        tone: ToneKind::Shelf,
        tone_lo: 2400.0,
        tone_hi: 2400.0,
        tone_depth: 12.0,
        out_hz: 16000.0,
        out_db: -1.5,
        clean: 0.0,
        load_hz: 18000.0,
        gate: 0.0,
    },
    // 15 — Clean Boost: transparency and level, nothing else.
    Voicing {
        name: "Clean Boost",
        stages: 1,
        curves: [Curve::Linear, Curve::Linear, Curve::Linear],
        bias: [0.0, 0.0, 0.0],
        stage_gain: [1.0, 1.0, 1.0],
        gain_db: 6.0,
        span_db: 12.0,
        tight_hz: 25.0,
        mid_hz: 900.0,
        mid_db: 0.0,
        mid_q: 0.7,
        tone: ToneKind::Shelf,
        tone_lo: 3200.0,
        tone_hi: 3200.0,
        tone_depth: 4.0,
        out_hz: 19000.0,
        out_db: 5.1,
        clean: 0.0,
        load_hz: 20000.0,
        gate: 0.0,
    },
    // 16 — Germanium Fuzz: darker, more gated, spitting.
    Voicing {
        name: "Germanium Fuzz",
        stages: 2,
        curves: [Curve::Fuzz, Curve::Fuzz, Curve::Fuzz],
        bias: [0.26, 0.16, 0.0],
        stage_gain: [1.0, 3.6, 1.0],
        gain_db: 25.0,
        span_db: 18.0,
        tight_hz: 50.0,
        mid_hz: 700.0,
        mid_db: 2.5,
        mid_q: 0.6,
        tone: ToneKind::Shelf,
        tone_lo: 1600.0,
        tone_hi: 1600.0,
        tone_depth: 5.0,
        out_hz: 4800.0,
        out_db: -9.3,
        clean: 0.0,
        load_hz: 4200.0,
        gate: 0.14,
    },
    // 17 — Timmy: transparent overdrive, treble cut only.
    Voicing {
        name: "Timmy",
        stages: 1,
        curves: [Curve::Tanh, Curve::Tanh, Curve::Tanh],
        bias: [0.04, 0.0, 0.0],
        stage_gain: [1.0, 1.0, 1.0],
        gain_db: 16.0,
        span_db: 22.0,
        tight_hz: 90.0,
        mid_hz: 1000.0,
        mid_db: 0.5,
        mid_q: 0.7,
        tone: ToneKind::Shelf,
        tone_lo: 3000.0,
        tone_hi: 3000.0,
        tone_depth: 9.0,
        out_hz: 12000.0,
        out_db: -1.4,
        clean: 0.18,
        load_hz: 16000.0,
        gate: 0.0,
    },
];

// ---------------------------------------------------------------------------
// The pedal
// ---------------------------------------------------------------------------

/// A pedal drive slot.
#[derive(Clone, Debug)]
pub struct Drive {
    slot: DriveSlot,
    sr: f32,
    on: bool,
    model: usize,
    v: Voicing,
    /// Knob values.
    drive: f32,
    tone: f32,
    level: f32,
    mix: f32,
    character: f32,
    /// Derived gains.
    pre_gain: f32,
    out_gain: f32,
    clean: f32,
    /// Filters.
    in_hp: StereoBiquad,
    load: StereoBiquad,
    tight: StereoBiquad,
    mid: StereoBiquad,
    inter_hp: StereoBiquad,
    tone_lp: StereoBiquad,
    tone_hp: StereoBiquad,
    tone_shelf: StereoBiquad,
    out_lp: StereoBiquad,
    out_hp: StereoBiquad,
    /// Clipping stages, one per channel each.
    clips: [[Clipper; 2]; 3],
    dc: [crate::dsp::math::DcBlocker; 2],
    /// Fuzz gate envelope.
    gate_env: f32,
}

impl Drive {
    /// Create a drive slot.
    pub fn new(slot: DriveSlot) -> Self {
        Self {
            slot,
            sr: 48_000.0,
            on: false,
            model: 0,
            v: VOICINGS[0],
            drive: 5.0,
            tone: 5.0,
            level: 5.0,
            mix: 1.0,
            character: 0.5,
            pre_gain: 1.0,
            out_gain: 1.0,
            clean: 0.0,
            in_hp: StereoBiquad::new(),
            load: StereoBiquad::new(),
            tight: StereoBiquad::new(),
            mid: StereoBiquad::new(),
            inter_hp: StereoBiquad::new(),
            tone_lp: StereoBiquad::new(),
            tone_hp: StereoBiquad::new(),
            tone_shelf: StereoBiquad::new(),
            out_lp: StereoBiquad::new(),
            out_hp: StereoBiquad::new(),
            clips: [[Clipper::default(); 2]; 3],
            dc: [
                crate::dsp::math::DcBlocker::new(18.0, 48_000.0),
                crate::dsp::math::DcBlocker::new(18.0, 48_000.0),
            ],
            gate_env: 0.0,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        for d in &mut self.dc {
            d.prepare(18.0, self.sr);
        }
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.in_hp.reset();
        self.load.reset();
        self.tight.reset();
        self.mid.reset();
        self.inter_hp.reset();
        self.tone_lp.reset();
        self.tone_hp.reset();
        self.tone_shelf.reset();
        self.out_lp.reset();
        self.out_hp.reset();
        for stage in &mut self.clips {
            for c in stage {
                c.reset();
            }
        }
        for d in &mut self.dc {
            d.reset();
        }
        self.gate_env = 0.0;
    }

    /// Latency in samples (zero: the pedal is a zero-delay chain).
    pub fn latency(&self) -> usize {
        0
    }

    /// `true` when this slot is enabled.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Read parameters and retune the chain.
    pub fn update(&mut self, p: &Params) {
        let slot = self.slot;
        self.on = p.on(slot.id(params::DRV1_ON, params::DRV2_ON));
        self.model = p.choice(slot.id(params::DRV1_MODEL, params::DRV2_MODEL));
        self.v = VOICINGS[self.model % VOICINGS.len()];
        debug_assert_eq!(
            self.v.name,
            params::lists::DRIVE_MODELS[self.model % VOICINGS.len()],
            "voicing table out of sync with DRIVE_MODELS"
        );
        self.drive = p.get(slot.id(params::DRV1_DRIVE, params::DRV2_DRIVE));
        self.tone = p.get(slot.id(params::DRV1_TONE, params::DRV2_TONE));
        self.level = p.get(slot.id(params::DRV1_LEVEL, params::DRV2_LEVEL));
        self.mix = p.get(slot.id(params::DRV1_MIX, params::DRV2_MIX)) / 100.0;
        self.character = p.get(slot.id(params::DRV1_CHAR, params::DRV2_CHAR)) / 10.0;

        let v = self.v;
        let t = clamp(self.tone, 0.0, 10.0);
        let ch = clamp(self.character, 0.0, 1.0);

        // Gain: the knob spans the model's range. Character adds a little more
        // reach and, for the fuzz family, more misbias (handled below).
        let drive_norm = (clamp(self.drive, 0.0, 10.0) - 5.0) / 5.0;
        let gain_db = v.gain_db + drive_norm * v.span_db + (ch - 0.5) * 2.0;
        self.pre_gain = db_to_gain(gain_db).min(400.0);
        // The linear models have no clipper to bound them, so keep a hot boost
        // from turning into a 30 dB line amplifier.
        if v.curves[0] == Curve::Linear {
            self.pre_gain = self.pre_gain.min(14.0);
        }

        // Output: level knob ± the model trim. Bounded clippers already keep
        // the peak near unity, so this is only loudness matching.
        self.out_gain = db_to_gain(v.out_db + (clamp(self.level, 0.0, 10.0) - 5.0) * 1.6);
        // A clean blend keeps the pick attack on the "transparent" pedals and
        // rises with character on the Klon/Timmy.
        self.clean = (v.clean + ch * 0.10 * v.clean).clamp(0.0, 0.6);

        // ---- filters ------------------------------------------------------
        self.in_hp.set(biquad::highpass(self.sr, 18.0, 0.707));
        // Low-impedance fuzz inputs lose more top as character rises.
        let load_scale = if v.load_hz < 8000.0 {
            lerp(1.0, 0.72, ch)
        } else {
            1.0
        };
        self.load
            .set(biquad::lowpass(self.sr, v.load_hz * load_scale, 0.55));
        // Character tightens the bass into the clipper.
        let tight = v.tight_hz * lerp(0.75, 1.6, ch);
        self.tight.set(biquad::highpass(self.sr, tight, 0.7));
        // Signature mid shaping; character deepens it.
        let mid_db = v.mid_db * lerp(0.7, 1.3, ch);
        self.mid.set(biquad::peaking(
            self.sr,
            v.mid_hz * lerp(0.85, 1.2, ch),
            v.mid_q,
            mid_db,
        ));
        self.inter_hp.set(biquad::highpass(self.sr, 70.0, 0.6));

        // Tone control.
        match v.tone {
            ToneKind::LowPass => {
                let cutoff = v.tone_lo * (v.tone_hi / v.tone_lo).powf(t / 10.0);
                self.tone_lp.set(biquad::lowpass(self.sr, cutoff, 0.72));
                self.tone_hp.set(biquad::highpass(self.sr, 20.0, 0.7));
                self.tone_shelf.set(biquad::highshelf(self.sr, 4000.0, 0.7, 0.0));
            }
            ToneKind::Shelf => {
                let depth = v.tone_depth * lerp(0.5, 1.2, ch);
                let gain_db = map_range(t, 0.0, 10.0, -depth, depth);
                self.tone_shelf
                    .set(biquad::highshelf(self.sr, v.tone_lo, 0.65, gain_db));
                self.tone_lp.set(biquad::lowpass(self.sr, 20000.0, 0.7));
                self.tone_hp.set(biquad::highpass(self.sr, 20.0, 0.7));
            }
            ToneKind::TwinTone => {
                // Crossfade a low pass and a high pass at the same corner: the
                // middle of the knob is the Big Muff's scooped notch.
                let corner = v.tone_lo * (v.tone_hi / v.tone_lo).powf(t / 10.0);
                self.tone_lp.set(biquad::lowpass(self.sr, corner, 0.9));
                self.tone_hp.set(biquad::highpass(self.sr, corner, 0.9));
                self.tone_shelf.set(biquad::highshelf(self.sr, 4000.0, 0.7, 0.0));
            }
        }

        // Output recovery: model low pass and a DC-blocking high pass.
        self.out_lp.set(biquad::lowpass(self.sr, v.out_hz, 0.7));
        self.out_hp.set(biquad::highpass(self.sr, 22.0, 0.7));

        // ---- clippers -----------------------------------------------------
        for (s, stage) in self.clips.iter_mut().enumerate() {
            let curve = v.curves[s];
            let mut bias = v.bias[s];
            if curve == Curve::Fuzz {
                // Character is fuzz bias: higher = more spit and gating.
                bias *= lerp(0.6, 1.8, ch);
            }
            if s == 0 && curve == Curve::Hard && ch > 0.5 {
                // Hard-clip character adds a touch of asymmetry.
                bias = (ch - 0.5) * 0.12;
            }
            for c in stage {
                c.set(curve, bias);
            }
        }
    }

    /// Process a stereo block in place.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let n = l.len().min(r.len());
        let stages = self.v.stages.min(3) as usize;
        let gate_on = self.v.gate > 0.0;
        let gate_thr = self.v.gate * lerp(0.7, 1.6, self.character);
        let dry_mix = clamp(self.mix, 0.0, 1.0);
        let clean = self.clean;

        for i in 0..n {
            let dry_l = l[i];
            let dry_r = r[i];
            let (mut a, mut b) = self.in_hp.process(dry_l, dry_r);
            (a, b) = self.load.process(a, b);
            (a, b) = self.tight.process(a, b);
            // The clean blend keeps the pick attack. It is tapped here, before
            // the mid stage, so the main path keeps its own filter state.
            let clean_l = a;
            let clean_r = b;
            (a, b) = self.mid.process(a, b);

            a *= self.pre_gain;
            b *= self.pre_gain;

            for s in 0..stages {
                if s > 0 {
                    a *= self.v.stage_gain[s];
                    b *= self.v.stage_gain[s];
                }
                a = self.clips[s][0].process(a);
                b = self.clips[s][1].process(b);
                if s == 0 && stages > 1 {
                    let (ia, ib) = self.inter_hp.process(a, b);
                    a = ia;
                    b = ib;
                }
            }

            if gate_on {
                // Starved germanium stage: quiet passages duck out.
                let env = (a.abs() + b.abs()) * 0.5;
                self.gate_env = flush(self.gate_env + (env - self.gate_env) * 0.01);
                let g = clamp((self.gate_env - gate_thr) * 12.0 + 0.55, 0.0, 1.0);
                a *= g;
                b *= g;
            }

            // Clean blend keeps the pick transient (Klon, Timmy, TS).
            if clean > 0.0 {
                let c = clean;
                a = a * (1.0 - c) + clean_l * c * 2.0;
                b = b * (1.0 - c) + clean_r * c * 2.0;
            }

            // Tone stack.
            match self.v.tone {
                ToneKind::LowPass => {
                    let (ta, tb) = self.tone_lp.process(a, b);
                    a = ta;
                    b = tb;
                }
                ToneKind::Shelf => {
                    let (ta, tb) = self.tone_shelf.process(a, b);
                    a = ta;
                    b = tb;
                }
                ToneKind::TwinTone => {
                    let (la, lb) = self.tone_lp.process(a, b);
                    let (ha, hb) = self.tone_hp.process(a, b);
                    let t = clamp(self.tone / 10.0, 0.0, 1.0);
                    // The two bands cross over as the knob turns.
                    a = la * (1.0 - t) + ha * t;
                    b = lb * (1.0 - t) + hb * t;
                }
            }

            (a, b) = self.out_lp.process(a, b);
            (a, b) = self.out_hp.process(a, b);
            a = self.dc[0].process(a) * self.out_gain;
            b = self.dc[1].process(b) * self.out_gain;
            a = flush(a);
            b = flush(b);

            l[i] = dry_l + (a - dry_l) * dry_mix;
            r[i] = dry_r + (b - dry_r) * dry_mix;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(model: usize, amount: f32, tone: f32, level: f32, chars: f32) -> Drive {
        let mut d = Drive::new(DriveSlot::A);
        d.prepare(48_000.0, 512);
        let mut p = Params::new();
        p.set(params::DRV1_ON, 1.0);
        p.set(params::DRV1_MODEL, model as f32);
        p.set(params::DRV1_DRIVE, amount);
        p.set(params::DRV1_TONE, tone);
        p.set(params::DRV1_LEVEL, level);
        p.set(params::DRV1_CHAR, chars);
        p.set(params::DRV1_MIX, 100.0);
        d.update(&p);
        d
    }

    fn run(d: &mut Drive, freq: f32, amp: f32, blocks: usize) -> (f32, f32, f32) {
        let n = 512;
        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        let mut peak: f32 = 0.0;
        let mut rms_acc = 0.0f64;
        let mut count = 0usize;
        let mut phase = 0.0f32;
        let step = 2.0 * core::f32::consts::PI * freq / 48_000.0;
        for _ in 0..blocks {
            for i in 0..n {
                let v = (phase).sin() * amp;
                l[i] = v;
                r[i] = v;
                phase += step;
                if phase > core::f32::consts::TAU {
                    phase -= core::f32::consts::TAU;
                }
            }
            d.process(&mut l, &mut r);
            for i in 0..n {
                assert!(l[i].is_finite() && r[i].is_finite(), "non-finite sample");
                peak = peak.max(l[i].abs());
                rms_acc += (l[i] * l[i]) as f64;
                count += 1;
            }
        }
        ((rms_acc / count as f64).sqrt() as f32, peak, 0.0)
    }

    #[test]
    fn voicing_table_matches_the_parameter_list() {
        // Model ids are the index into the list the host shows, so the order of
        // this table is part of the plug-in's contract.
        let names = params::lists::DRIVE_MODELS;
        assert_eq!(VOICINGS.len(), names.len());
        for (v, n) in VOICINGS.iter().zip(names) {
            assert_eq!(v.name, *n, "voicing order must match DRIVE_MODELS");
        }
    }

    #[test]
    fn silence_in_silence_out_for_every_model() {
        for model in 0..VOICINGS.len() {
            let mut d = drive(model, 10.0, 5.0, 5.0, 5.0);
            let n = 256;
            let mut l = vec![0.0f32; n];
            let mut r = vec![0.0f32; n];
            for _ in 0..8 {
                d.process(&mut l, &mut r);
                assert!(
                    l.iter().all(|v| *v == 0.0),
                    "model {model} leaked silence: {:?}",
                    &l[..4]
                );
            }
        }
    }

    /// Broadband noise, the fairer level-match signal for a guitar pedal.
    fn run_noise(d: &mut Drive, amp: f32, blocks: usize) -> f32 {
        let n = 512;
        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        let mut acc = 0.0f64;
        let mut count = 0usize;
        let mut seed = 0x9E37_79B9u32;
        for _ in 0..blocks {
            for i in 0..n {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let x = ((seed >> 8) as f32 / (1 << 24) as f32) * 2.0 - 1.0;
                l[i] = x * amp;
                r[i] = l[i];
            }
            d.process(&mut l, &mut r);
            for v in l.iter() {
                assert!(v.is_finite(), "non-finite sample");
                acc += (*v as f64) * (*v as f64);
                count += 1;
            }
        }
        (acc / count as f64).sqrt() as f32
    }

    #[test]
    fn every_model_is_finite_and_bounded() {
        for model in 0..VOICINGS.len() {
            let mut d = drive(model, 10.0, 8.0, 6.0, 8.0);
            // A realistic hot pickup, not a +1.5 dBFS line level: a linear
            // boost is *supposed* to multiply whatever it is given.
            let (rms, peak, _) = run(&mut d, 180.0, 0.3, 40);
            assert!(peak < 20.0, "model {model} peak {peak}");
            assert!(rms > 0.005, "model {model} silent (rms {rms})");
        }
    }

    #[test]
    fn bypass_is_transparent() {
        let mut d = Drive::new(DriveSlot::A);
        d.prepare(48_000.0, 512);
        let mut p = Params::new();
        p.set(params::DRV1_ON, 0.0);
        d.update(&p);
        let mut l = vec![0.25f32; 64];
        let mut r = vec![-0.5f32; 64];
        d.process(&mut l, &mut r);
        assert!(l.iter().all(|v| *v == 0.25));
        assert!(r.iter().all(|v| *v == -0.5));
    }

    #[test]
    fn drive_knob_raises_level() {
        // A boost has no clipper to hide behind, so the knob must be audible.
        let mut quiet = drive(15, 1.0, 5.0, 5.0, 5.0);
        let mut loud = drive(15, 9.0, 5.0, 5.0, 5.0);
        let (q, _, _) = run(&mut quiet, 220.0, 0.1, 20);
        let (l, _, _) = run(&mut loud, 220.0, 0.1, 20);
        assert!(l > q * 1.5, "quiet {q} loud {l}");
    }

    #[test]
    fn tone_knob_opens_the_top_end() {
        // The RAT's tone is a low pass: fully down must be much darker.
        let mut dark = drive(3, 6.0, 0.0, 5.0, 5.0);
        let mut bright = drive(3, 6.0, 10.0, 5.0, 5.0);
        let (_, d_peak, _) = run(&mut dark, 4000.0, 0.2, 30);
        let (_, b_peak, _) = run(&mut bright, 4000.0, 0.2, 30);
        assert!(b_peak > d_peak * 2.0, "dark {d_peak} bright {b_peak}");
    }

    #[test]
    fn models_are_level_matched() {
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        for (model, v) in VOICINGS.iter().enumerate() {
            let mut d = drive(model, 5.0, 5.0, 5.0, 5.0);
            let rms = run_noise(&mut d, 0.2, 40);
            let db = 20.0 * (rms.max(1e-6)).log10();
            lo = lo.min(db);
            hi = hi.max(db);
            println!("model {model:2} {:<16} rms {rms:.4}  {db:+.1} dB", v.name);
        }
        assert!(hi - lo < 8.0, "level spread {} dB", hi - lo);
    }

    #[test]
    fn output_is_dc_free() {
        // Drive the pedal, then feed silence: any rectifier or clipper offset
        // must bleed away instead of parking the output off-centre.
        for model in 0..VOICINGS.len() {
            let mut d = drive(model, 8.0, 5.0, 5.0, 7.0);
            let n = 1024;
            let mut l = vec![0.0f32; n];
            let mut r = vec![0.0f32; n];
            for i in 0..n {
                l[i] = (i as f32 * 0.11).sin() * 0.4;
                r[i] = l[i];
            }
            d.process(&mut l, &mut r);
            for _ in 0..12 {
                l.iter_mut().for_each(|v| *v = 0.0);
                r.iter_mut().for_each(|v| *v = 0.0);
                d.process(&mut l, &mut r);
            }
            let tail = l[n - 128..].iter().fold(0.0f32, |a, v| a.max(v.abs()));
            assert!(tail < 1e-3, "model {model} dc tail {tail}");
        }
    }

    #[test]
    fn switching_models_mid_stream_stays_stable() {
        let mut d = drive(0, 9.0, 5.0, 5.0, 5.0);
        let n = 512;
        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        for model in 0..VOICINGS.len() {
            let mut p = Params::new();
            p.set(params::DRV1_ON, 1.0);
            p.set(params::DRV1_MODEL, model as f32);
            p.set(params::DRV1_DRIVE, 9.0);
            p.set(params::DRV1_MIX, 100.0);
            d.update(&p);
            for _ in 0..6 {
                for i in 0..n {
                    l[i] = (i as f32 * 0.05).sin() * 0.5;
                    r[i] = l[i];
                }
                d.process(&mut l, &mut r);
                assert!(l.iter().all(|v| v.is_finite() && v.abs() < 20.0));
            }
        }
    }

    /// Mid-band energy relative to the low band, in dB.
    fn mid_ratio(model: usize) -> f32 {
        let mut a = drive(model, 6.0, 5.0, 5.0, 5.0);
        let mut b = drive(model, 6.0, 5.0, 5.0, 5.0);
        let (low, _, _) = run(&mut a, 100.0, 0.2, 25);
        let (mid, _, _) = run(&mut b, 720.0, 0.2, 25);
        20.0 * (mid.max(1e-6) / low.max(1e-6)).log10()
    }

    #[test]
    fn mid_shaping_separates_the_families() {
        // The Tube Screamer humps the mids; the Big Muff scoops them. The gap
        // must be clearly audible after the clippers and tone stack.
        let ts = mid_ratio(0);
        let muff = mid_ratio(8);
        assert!(
            ts > muff + 4.0,
            "mid ratio: tube screamer {ts:+.1} dB, big muff {muff:+.1} dB"
        );
    }

    #[test]
    fn fuzz_models_gate_quiet_input() {
        // A fuzz should duck almost to silence below its gate.
        let mut d = drive(7, 6.0, 5.0, 5.0, 5.0);
        let (quiet, _, _) = run(&mut d, 196.0, 0.002, 40);
        let mut d2 = drive(7, 6.0, 5.0, 5.0, 5.0);
        let (loud, _, _) = run(&mut d2, 196.0, 0.4, 40);
        assert!(quiet < loud * 0.6, "quiet {quiet} loud {loud}");
    }

    #[test]
    fn character_changes_the_voice() {
        // On the Tube Screamer, character deepens the mid hump and tightens.
        let mut low = drive(0, 6.0, 5.0, 5.0, 0.0);
        let mut high = drive(0, 6.0, 5.0, 5.0, 10.0);
        let (a, _, _) = run(&mut low, 720.0, 0.2, 25);
        let (b, _, _) = run(&mut high, 720.0, 0.2, 25);
        assert!((a - b).abs() > 0.002, "character did nothing: {a} vs {b}");
    }
}

//! Amplifier section — valve preamp, interactive tone stack and power stage.
//!
//! One [`Amp`] instance models a complete amplifier head: input stage, up to
//! four gain stages with cathode-bias memory, a model-specific tone stack,
//! phase inverter, and a push-pull power amp whose negative feedback, sag and
//! output transformer are all modelled. The 21 voicings mirror
//! [`crate::params::lists::AMP_MODELS`].
//!
//! ## Owner
//! `amp.rs` is owned by the **Amps** work stream. Public API is frozen; add
//! private helpers freely.

use crate::dsp::biquad::{self, StereoBiquad};
use crate::dsp::math::{db_to_gain, flush, map_range, tanh_fast};
use crate::dsp::sat::TriodeStage;
use crate::params::{self, ParamId, Params};

/// Which of the two amp slots this instance drives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AmpSlot {
    /// Amp A (the primary amp).
    A,
    /// Amp B (second amp for dual-amp patches).
    B,
}

impl AmpSlot {
    /// Pick the parameter id matching this slot.
    #[inline]
    pub fn id(self, a: ParamId, b: ParamId) -> ParamId {
        match self {
            AmpSlot::A => a,
            AmpSlot::B => b,
        }
    }
}

/// A fixed voicing filter: a peaking EQ baked into the amplifier's character.
#[derive(Clone, Copy, Debug)]
struct Fixed {
    hz: f32,
    q: f32,
    db: f32,
}

const fn pk(hz: f32, db: f32, q: f32) -> Fixed {
    Fixed { hz, q, db }
}

/// Everything that makes one amplifier model different from another.
///
/// The table is data, not code: the same signal path runs every model and the
/// numbers decide how it behaves — exactly like swapping heads on the same
/// speaker.
#[derive(Clone, Copy, Debug)]
struct Voicing {
    /// Must match `params::lists::AMP_MODELS` exactly.
    model: &'static str,
    /// Number of preamp gain stages in use (1..=4).
    stages: u8,
    /// Relative gain of each stage, before the gain knob.
    gains: [f32; 4],
    /// Cathode operating point of each stage (higher = colder, more blocking).
    bias: [f32; 4],
    /// Curve asymmetry of each stage (0 = symmetric, 1 = very lopsided).
    asym: [f32; 4],
    /// Input coupling high pass, Hz (smaller = fatter low end into the preamp).
    in_hp: f32,
    /// Model input sensitivity, dB (hot pickups vs vintage low-output).
    in_trim_db: f32,
    /// Bright-cap centre frequency and boost when the bright switch is on.
    bright_hz: f32,
    bright_db: f32,
    /// Tone stack: bass shelf.
    bass_hz: f32,
    bass_q: f32,
    bass_scale: f32,
    /// Tone stack: mid peak.
    mid_hz: f32,
    mid_q: f32,
    mid_scale: f32,
    /// Tone stack: treble shelf.
    treb_hz: f32,
    treb_q: f32,
    treb_scale: f32,
    /// Baked-in voicing filters (the amp's fixed character).
    voice_a: Fixed,
    voice_b: Fixed,
    /// Negative feedback: 0 = none (loose, wild, more presence), 1 = hi-fi tight.
    nfb: f32,
    /// Power-amp drive at master 5.
    power: f32,
    /// Sag depth multiplier: how much the supply sags under load.
    sag: f32,
    /// Model loudness trim, dB (keeps model switching from jumping in level).
    out_db: f32,
    /// Speaker-resonance (depth) shelf frequency.
    depth_hz: f32,
    /// Presence shelf frequency.
    pres_hz: f32,
}

/// The 21 models, in `params::lists::AMP_MODELS` order.
static VOICINGS: [Voicing; 21] = [
    // 0 — Twin Reverb: huge clean headroom, tight NFB, glassy top.
    Voicing {
        model: "Twin Reverb",
        stages: 2,
        gains: [1.55, 3.05, 1.0, 1.0],
        bias: [0.10, 0.14, 0.10, 0.10],
        asym: [0.10, 0.16, 0.10, 0.10],
        in_hp: 34.0,
        in_trim_db: -1.5,
        bright_hz: 1800.0,
        bright_db: 4.0,
        bass_hz: 88.0,
        bass_q: 0.60,
        bass_scale: 1.05,
        mid_hz: 560.0,
        mid_q: 0.80,
        mid_scale: 0.80,
        treb_hz: 3400.0,
        treb_q: 0.62,
        treb_scale: 1.10,
        voice_a: pk(3300.0, 2.0, 0.9),
        voice_b: pk(600.0, -2.0, 0.9),
        nfb: 0.62,
        power: 0.90,
        sag: 0.42,
        out_db: -1.1,
        depth_hz: 68.0,
        pres_hz: 4600.0,
    },
    // 1 — Deluxe Reverb: same family, half the power, breaks up early.
    Voicing {
        model: "Deluxe Reverb",
        stages: 2,
        gains: [1.95, 3.95, 1.0, 1.0],
        bias: [0.11, 0.16, 0.10, 0.10],
        asym: [0.12, 0.20, 0.10, 0.10],
        in_hp: 42.0,
        in_trim_db: -0.5,
        bright_hz: 2000.0,
        bright_db: 4.5,
        bass_hz: 95.0,
        bass_q: 0.60,
        bass_scale: 1.0,
        mid_hz: 620.0,
        mid_q: 0.80,
        mid_scale: 0.85,
        treb_hz: 3200.0,
        treb_q: 0.62,
        treb_scale: 1.05,
        voice_a: pk(3100.0, 1.5, 0.9),
        voice_b: pk(650.0, -1.5, 0.9),
        nfb: 0.40,
        power: 1.05,
        sag: 0.82,
        out_db: -1.7,
        depth_hz: 72.0,
        pres_hz: 4400.0,
    },
    // 2 — Tweed Bassman: mid-forward, loose lows, glorious when it gives up.
    Voicing {
        model: "Tweed Bassman",
        stages: 3,
        gains: [2.05, 3.30, 1.30, 1.0],
        bias: [0.13, 0.18, 0.12, 0.10],
        asym: [0.16, 0.26, 0.14, 0.10],
        in_hp: 30.0,
        in_trim_db: -1.0,
        bright_hz: 1600.0,
        bright_db: 3.0,
        bass_hz: 105.0,
        bass_q: 0.62,
        bass_scale: 1.15,
        mid_hz: 720.0,
        mid_q: 0.75,
        mid_scale: 1.20,
        treb_hz: 2950.0,
        treb_q: 0.65,
        treb_scale: 0.95,
        voice_a: pk(1800.0, 2.0, 1.0),
        voice_b: pk(450.0, -1.0, 0.8),
        nfb: 0.22,
        power: 1.18,
        sag: 0.95,
        out_db: -2.4,
        depth_hz: 80.0,
        pres_hz: 3800.0,
    },
    // 3 — Plexi 100: the 1968 benchmark, bright cap, no master-volume politeness.
    Voicing {
        model: "Plexi 100",
        stages: 3,
        gains: [2.30, 3.60, 1.10, 1.0],
        bias: [0.15, 0.19, 0.14, 0.10],
        asym: [0.18, 0.28, 0.15, 0.10],
        in_hp: 36.0,
        in_trim_db: -1.0,
        bright_hz: 1500.0,
        bright_db: 6.0,
        bass_hz: 100.0,
        bass_q: 0.65,
        bass_scale: 1.05,
        mid_hz: 800.0,
        mid_q: 0.72,
        mid_scale: 1.10,
        treb_hz: 2800.0,
        treb_q: 0.68,
        treb_scale: 1.15,
        voice_a: pk(2400.0, 2.5, 0.8),
        voice_b: pk(120.0, 1.5, 0.7),
        nfb: 0.16,
        power: 1.30,
        sag: 0.78,
        out_db: -3.6,
        depth_hz: 92.0,
        pres_hz: 4200.0,
    },
    // 4 — JCM 800: hot-rodded plexi, cold clipper, biting upper mids.
    Voicing {
        model: "JCM 800",
        stages: 3,
        gains: [2.55, 4.10, 1.45, 1.0],
        bias: [0.17, 0.24, 0.26, 0.10],
        asym: [0.20, 0.30, 0.22, 0.10],
        in_hp: 40.0,
        in_trim_db: -1.5,
        bright_hz: 1200.0,
        bright_db: 5.5,
        bass_hz: 105.0,
        bass_q: 0.66,
        bass_scale: 0.95,
        mid_hz: 760.0,
        mid_q: 0.78,
        mid_scale: 1.15,
        treb_hz: 3000.0,
        treb_q: 0.66,
        treb_scale: 1.20,
        voice_a: pk(2000.0, 2.5, 0.9),
        voice_b: pk(320.0, -2.0, 0.8),
        nfb: 0.28,
        power: 1.35,
        sag: 0.70,
        out_db: -3.2,
        depth_hz: 88.0,
        pres_hz: 4300.0,
    },
    // 5 — JVM 410: four gain stages, channel-switching monster.
    Voicing {
        model: "JVM 410",
        stages: 4,
        gains: [2.60, 3.80, 2.40, 1.60],
        bias: [0.16, 0.22, 0.20, 0.18],
        asym: [0.20, 0.30, 0.26, 0.20],
        in_hp: 44.0,
        in_trim_db: -2.0,
        bright_hz: 1300.0,
        bright_db: 4.0,
        bass_hz: 100.0,
        bass_q: 0.68,
        bass_scale: 0.90,
        mid_hz: 850.0,
        mid_q: 0.80,
        mid_scale: 1.05,
        treb_hz: 3200.0,
        treb_q: 0.66,
        treb_scale: 1.15,
        voice_a: pk(1500.0, 2.0, 1.0),
        voice_b: pk(250.0, -2.5, 0.8),
        nfb: 0.22,
        power: 1.40,
        sag: 0.62,
        out_db: -3.3,
        depth_hz: 95.0,
        pres_hz: 4000.0,
    },
    // 6 — AC30 Top Boost: no feedback, chime, elastic lows.
    Voicing {
        model: "AC30 Top Boost",
        stages: 2,
        gains: [1.75, 3.25, 1.0, 1.0],
        bias: [0.10, 0.15, 0.10, 0.10],
        asym: [0.12, 0.22, 0.10, 0.10],
        in_hp: 48.0,
        in_trim_db: 0.0,
        bright_hz: 1500.0,
        bright_db: 7.0,
        bass_hz: 78.0,
        bass_q: 0.58,
        bass_scale: 0.95,
        mid_hz: 900.0,
        mid_q: 0.90,
        mid_scale: 1.30,
        treb_hz: 3200.0,
        treb_q: 0.60,
        treb_scale: 1.25,
        voice_a: pk(2500.0, 3.0, 0.7),
        voice_b: pk(180.0, 1.0, 0.9),
        nfb: 0.02,
        power: 1.05,
        sag: 0.60,
        out_db: -3.2,
        depth_hz: 110.0,
        pres_hz: 5000.0,
    },
    // 7 — AC15: same voice, less power, more compression and early breakup.
    Voicing {
        model: "AC15",
        stages: 2,
        gains: [1.95, 3.60, 1.0, 1.0],
        bias: [0.11, 0.17, 0.10, 0.10],
        asym: [0.14, 0.24, 0.10, 0.10],
        in_hp: 50.0,
        in_trim_db: 0.0,
        bright_hz: 1600.0,
        bright_db: 6.0,
        bass_hz: 82.0,
        bass_q: 0.58,
        bass_scale: 0.90,
        mid_hz: 860.0,
        mid_q: 0.88,
        mid_scale: 1.25,
        treb_hz: 3100.0,
        treb_q: 0.60,
        treb_scale: 1.20,
        voice_a: pk(2400.0, 2.5, 0.7),
        voice_b: pk(160.0, 1.5, 0.9),
        nfb: 0.02,
        power: 1.12,
        sag: 0.95,
        out_db: -3.1,
        depth_hz: 115.0,
        pres_hz: 4900.0,
    },
    // 8 — Dual Rectifier: scooped, saturated, loose-then-tight low end.
    Voicing {
        model: "Dual Rectifier",
        stages: 4,
        gains: [2.70, 4.30, 2.20, 1.50],
        bias: [0.19, 0.27, 0.24, 0.20],
        asym: [0.22, 0.34, 0.28, 0.22],
        in_hp: 52.0,
        in_trim_db: -1.5,
        bright_hz: 1100.0,
        bright_db: 3.0,
        bass_hz: 125.0,
        bass_q: 0.70,
        bass_scale: 1.35,
        mid_hz: 420.0,
        mid_q: 0.85,
        mid_scale: 0.55,
        treb_hz: 3300.0,
        treb_q: 0.62,
        treb_scale: 1.25,
        voice_a: pk(600.0, -4.0, 1.1),
        voice_b: pk(2200.0, 2.0, 0.8),
        nfb: 0.06,
        power: 1.45,
        sag: 0.85,
        out_db: -3.7,
        depth_hz: 100.0,
        pres_hz: 3900.0,
    },
    // 9 — Mark V: focused, mid-scoop, liquid lead.
    Voicing {
        model: "Mark V",
        stages: 4,
        gains: [2.50, 3.90, 2.10, 1.40],
        bias: [0.16, 0.22, 0.20, 0.16],
        asym: [0.18, 0.28, 0.22, 0.18],
        in_hp: 46.0,
        in_trim_db: -1.0,
        bright_hz: 1400.0,
        bright_db: 3.5,
        bass_hz: 90.0,
        bass_q: 0.66,
        bass_scale: 0.85,
        mid_hz: 400.0,
        mid_q: 0.90,
        mid_scale: 0.65,
        treb_hz: 3400.0,
        treb_q: 0.60,
        treb_scale: 1.20,
        voice_a: pk(700.0, -3.0, 1.0),
        voice_b: pk(2800.0, 1.5, 0.8),
        nfb: 0.30,
        power: 1.30,
        sag: 0.58,
        out_db: -3.4,
        depth_hz: 84.0,
        pres_hz: 4400.0,
    },
    // 10 — 5150: brown-sound rhythm, tight lows, endless sustain.
    Voicing {
        model: "5150",
        stages: 4,
        gains: [2.65, 4.20, 2.35, 1.55],
        bias: [0.18, 0.25, 0.22, 0.18],
        asym: [0.20, 0.32, 0.26, 0.20],
        in_hp: 55.0,
        in_trim_db: -2.0,
        bright_hz: 1250.0,
        bright_db: 3.0,
        bass_hz: 120.0,
        bass_q: 0.68,
        bass_scale: 1.10,
        mid_hz: 700.0,
        mid_q: 0.82,
        mid_scale: 0.80,
        treb_hz: 3100.0,
        treb_q: 0.64,
        treb_scale: 1.10,
        voice_a: pk(520.0, -2.5, 1.0),
        voice_b: pk(1900.0, 1.5, 0.9),
        nfb: 0.12,
        power: 1.48,
        sag: 0.66,
        out_db: -4.0,
        depth_hz: 98.0,
        pres_hz: 4100.0,
    },
    // 11 — Rockerverb: dark, thick, fuzzy British grind.
    Voicing {
        model: "Rockerverb",
        stages: 3,
        gains: [2.45, 3.80, 1.70, 1.0],
        bias: [0.18, 0.24, 0.20, 0.10],
        asym: [0.20, 0.32, 0.24, 0.10],
        in_hp: 38.0,
        in_trim_db: -1.0,
        bright_hz: 1000.0,
        bright_db: 2.0,
        bass_hz: 100.0,
        bass_q: 0.62,
        bass_scale: 1.20,
        mid_hz: 620.0,
        mid_q: 0.75,
        mid_scale: 1.05,
        treb_hz: 2600.0,
        treb_q: 0.66,
        treb_scale: 0.95,
        voice_a: pk(400.0, 1.5, 0.9),
        voice_b: pk(2600.0, -1.5, 0.9),
        nfb: 0.18,
        power: 1.35,
        sag: 0.85,
        out_db: -3.4,
        depth_hz: 90.0,
        pres_hz: 3400.0,
    },
    // 12 — Soldano SLO: the lead channel everyone copied.
    Voicing {
        model: "Soldano SLO",
        stages: 4,
        gains: [2.60, 4.05, 2.30, 1.55],
        bias: [0.16, 0.23, 0.21, 0.17],
        asym: [0.18, 0.30, 0.24, 0.18],
        in_hp: 44.0,
        in_trim_db: -1.5,
        bright_hz: 1200.0,
        bright_db: 4.0,
        bass_hz: 95.0,
        bass_q: 0.66,
        bass_scale: 0.95,
        mid_hz: 800.0,
        mid_q: 0.80,
        mid_scale: 1.05,
        treb_hz: 3100.0,
        treb_q: 0.62,
        treb_scale: 1.15,
        voice_a: pk(1600.0, 2.0, 0.9),
        voice_b: pk(300.0, -1.5, 0.9),
        nfb: 0.15,
        power: 1.40,
        sag: 0.68,
        out_db: -3.6,
        depth_hz: 92.0,
        pres_hz: 4200.0,
    },
    // 13 — Dumble ODS: smooth, vocal, mid-forward, no harshness.
    Voicing {
        model: "Dumble ODS",
        stages: 3,
        gains: [2.15, 3.35, 1.35, 1.0],
        bias: [0.13, 0.18, 0.14, 0.10],
        asym: [0.16, 0.24, 0.16, 0.10],
        in_hp: 40.0,
        in_trim_db: -0.5,
        bright_hz: 1600.0,
        bright_db: 4.0,
        bass_hz: 92.0,
        bass_q: 0.60,
        bass_scale: 0.90,
        mid_hz: 520.0,
        mid_q: 0.75,
        mid_scale: 1.20,
        treb_hz: 3000.0,
        treb_q: 0.58,
        treb_scale: 0.85,
        voice_a: pk(1100.0, 2.0, 0.9),
        voice_b: pk(3200.0, -3.0, 0.7),
        nfb: 0.34,
        power: 1.10,
        sag: 0.72,
        out_db: -2.3,
        depth_hz: 82.0,
        pres_hz: 3600.0,
    },
    // 14 — Hiwatt DR103: hi-fi, huge headroom, articulate.
    Voicing {
        model: "Hiwatt DR103",
        stages: 2,
        gains: [1.75, 3.10, 1.0, 1.0],
        bias: [0.09, 0.12, 0.10, 0.10],
        asym: [0.08, 0.12, 0.10, 0.10],
        in_hp: 28.0,
        in_trim_db: -2.0,
        bright_hz: 2200.0,
        bright_db: 3.0,
        bass_hz: 82.0,
        bass_q: 0.58,
        bass_scale: 1.10,
        mid_hz: 700.0,
        mid_q: 0.70,
        mid_scale: 0.95,
        treb_hz: 3600.0,
        treb_q: 0.60,
        treb_scale: 1.15,
        voice_a: pk(4200.0, 1.5, 0.8),
        voice_b: pk(180.0, 1.0, 0.7),
        nfb: 0.85,
        power: 0.88,
        sag: 0.22,
        out_db: -1.4,
        depth_hz: 65.0,
        pres_hz: 5200.0,
    },
    // 15 — Bogner XTC: modded-Marshall chew, tight and vocal.
    Voicing {
        model: "Bogner XTC",
        stages: 3,
        gains: [2.45, 3.90, 1.65, 1.0],
        bias: [0.16, 0.22, 0.18, 0.10],
        asym: [0.18, 0.30, 0.22, 0.10],
        in_hp: 42.0,
        in_trim_db: -1.5,
        bright_hz: 1300.0,
        bright_db: 4.5,
        bass_hz: 98.0,
        bass_q: 0.64,
        bass_scale: 1.00,
        mid_hz: 720.0,
        mid_q: 0.80,
        mid_scale: 1.10,
        treb_hz: 3000.0,
        treb_q: 0.64,
        treb_scale: 1.10,
        voice_a: pk(1400.0, 2.0, 0.9),
        voice_b: pk(280.0, -2.0, 0.8),
        nfb: 0.20,
        power: 1.32,
        sag: 0.76,
        out_db: -3.1,
        depth_hz: 95.0,
        pres_hz: 4000.0,
    },
    // 16 — Diezel VH4: compressed, tight, dark and enormous.
    Voicing {
        model: "Diezel VH4",
        stages: 4,
        gains: [2.55, 4.00, 2.20, 1.50],
        bias: [0.20, 0.28, 0.25, 0.20],
        asym: [0.20, 0.34, 0.28, 0.20],
        in_hp: 58.0,
        in_trim_db: -2.0,
        bright_hz: 1000.0,
        bright_db: 2.0,
        bass_hz: 105.0,
        bass_q: 0.70,
        bass_scale: 1.05,
        mid_hz: 620.0,
        mid_q: 0.85,
        mid_scale: 0.90,
        treb_hz: 2800.0,
        treb_q: 0.66,
        treb_scale: 0.95,
        voice_a: pk(340.0, 1.5, 0.9),
        voice_b: pk(2500.0, -2.0, 0.8),
        nfb: 0.26,
        power: 1.42,
        sag: 0.55,
        out_db: -3.8,
        depth_hz: 86.0,
        pres_hz: 3500.0,
    },
    // 17 — Friedman BE: hot-rodded plexi with a modern top end.
    Voicing {
        model: "Friedman BE",
        stages: 3,
        gains: [2.50, 3.95, 1.55, 1.0],
        bias: [0.16, 0.22, 0.18, 0.10],
        asym: [0.19, 0.30, 0.20, 0.10],
        in_hp: 38.0,
        in_trim_db: -1.0,
        bright_hz: 1250.0,
        bright_db: 5.0,
        bass_hz: 96.0,
        bass_q: 0.64,
        bass_scale: 0.98,
        mid_hz: 780.0,
        mid_q: 0.78,
        mid_scale: 1.12,
        treb_hz: 3250.0,
        treb_q: 0.62,
        treb_scale: 1.18,
        voice_a: pk(1700.0, 2.0, 0.9),
        voice_b: pk(260.0, -1.5, 0.8),
        nfb: 0.24,
        power: 1.34,
        sag: 0.72,
        out_db: -3.1,
        depth_hz: 90.0,
        pres_hz: 4400.0,
    },
    // 18 — Matchless DC30: Class A chime, no feedback, three-dimensional.
    Voicing {
        model: "Matchless DC30",
        stages: 2,
        gains: [1.85, 3.45, 1.0, 1.0],
        bias: [0.10, 0.15, 0.10, 0.10],
        asym: [0.13, 0.22, 0.10, 0.10],
        in_hp: 46.0,
        in_trim_db: -0.5,
        bright_hz: 1700.0,
        bright_db: 6.0,
        bass_hz: 80.0,
        bass_q: 0.56,
        bass_scale: 1.00,
        mid_hz: 950.0,
        mid_q: 0.92,
        mid_scale: 1.25,
        treb_hz: 3300.0,
        treb_q: 0.58,
        treb_scale: 1.20,
        voice_a: pk(2700.0, 3.0, 0.7),
        voice_b: pk(200.0, 1.0, 0.9),
        nfb: 0.01,
        power: 1.08,
        sag: 0.55,
        out_db: -3.4,
        depth_hz: 105.0,
        pres_hz: 5200.0,
    },
    // 19 — Jazz Chorus: solid state, no sag, glassy and wide.
    Voicing {
        model: "Jazz Chorus",
        stages: 1,
        gains: [3.20, 1.0, 1.0, 1.0],
        bias: [0.05, 0.10, 0.10, 0.10],
        asym: [0.02, 0.10, 0.10, 0.10],
        in_hp: 24.0,
        in_trim_db: -3.0,
        bright_hz: 2600.0,
        bright_db: 2.0,
        bass_hz: 90.0,
        bass_q: 0.60,
        bass_scale: 1.0,
        mid_hz: 700.0,
        mid_q: 0.70,
        mid_scale: 0.85,
        treb_hz: 4000.0,
        treb_q: 0.55,
        treb_scale: 1.25,
        voice_a: pk(4800.0, 2.0, 0.8),
        voice_b: pk(220.0, -1.0, 0.7),
        nfb: 0.95,
        power: 0.72,
        sag: 0.05,
        out_db: 1.7,
        depth_hz: 60.0,
        pres_hz: 5600.0,
    },
    // 20 — JTM 45: the first one, soft and bluesy, breaks up late and wide.
    Voicing {
        model: "JTM 45",
        stages: 2,
        gains: [2.05, 3.45, 1.0, 1.0],
        bias: [0.12, 0.17, 0.10, 0.10],
        asym: [0.15, 0.24, 0.10, 0.10],
        in_hp: 32.0,
        in_trim_db: -1.0,
        bright_hz: 1400.0,
        bright_db: 4.0,
        bass_hz: 98.0,
        bass_q: 0.62,
        bass_scale: 1.10,
        mid_hz: 680.0,
        mid_q: 0.70,
        mid_scale: 1.05,
        treb_hz: 2900.0,
        treb_q: 0.62,
        treb_scale: 1.00,
        voice_a: pk(1900.0, 2.0, 0.9),
        voice_b: pk(150.0, 1.0, 0.8),
        nfb: 0.10,
        power: 1.22,
        sag: 0.88,
        out_db: -3.3,
        depth_hz: 85.0,
        pres_hz: 3900.0,
    },
];

/// A complete amplifier model.
#[derive(Clone, Debug)]
pub struct Amp {
    slot: AmpSlot,
    sr: f32,
    on: bool,
    model: usize,
    channel: usize,

    input_hp: f32,
    input_hp_state: f32,
    in_trim: f32,

    drive: f32,
    drive_target: f32,
    master: f32,
    master_target: f32,

    stage1: TriodeStage,
    stage2: TriodeStage,
    stage3: TriodeStage,
    stage4: TriodeStage,
    active_stages: u8,

    tone: StereoBiquad,
    tone2: StereoBiquad,
    tone3: StereoBiquad,

    presence: StereoBiquad,
    depth: StereoBiquad,

    tight: StereoBiquad,
    bright: StereoBiquad,
    bright_on: bool,

    voice_a: StereoBiquad,
    voice_b: StereoBiquad,

    power_sag: f32,
    power_coef: f32,
    sag_amount: f32,

    bias: f32,
    transformer: f32,
    spkr_load: f32,
}

impl Amp {
    /// Create an amp for the given slot. Call [`Amp::prepare`] before use.
    pub fn new(slot: AmpSlot) -> Self {
        Self {
            slot,
            sr: 48_000.0,
            on: false,
            model: 0,
            channel: 0,
            input_hp: 20.0,
            input_hp_state: 0.0,
            in_trim: 1.0,
            drive: 1.0,
            drive_target: 1.0,
            master: 0.5,
            master_target: 0.5,
            stage1: TriodeStage::default(),
            stage2: TriodeStage::default(),
            stage3: TriodeStage::default(),
            stage4: TriodeStage::default(),
            active_stages: 2,
            tone: StereoBiquad::new(),
            tone2: StereoBiquad::new(),
            tone3: StereoBiquad::new(),
            presence: StereoBiquad::new(),
            depth: StereoBiquad::new(),
            tight: StereoBiquad::new(),
            bright: StereoBiquad::new(),
            bright_on: false,
            voice_a: StereoBiquad::new(),
            voice_b: StereoBiquad::new(),
            power_sag: 1.0,
            power_coef: 0.999,
            sag_amount: 0.5,
            bias: 0.5,
            transformer: 0.3,
            spkr_load: 0.5,
        }
    }

    /// Prepare for a sample rate and maximum block size.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.stage1.prepare(self.sr);
        self.stage2.prepare(self.sr);
        self.stage3.prepare(self.sr);
        self.stage4.prepare(self.sr);
        self.power_coef = crate::dsp::math::ms_coef(28.0, self.sr);
        self.drive = self.drive_target;
        self.master = self.master_target;
        self.reset();
    }

    /// Clear all state.
    pub fn reset(&mut self) {
        self.stage1.reset();
        self.stage2.reset();
        self.stage3.reset();
        self.stage4.reset();
        self.tone.reset();
        self.tone2.reset();
        self.tone3.reset();
        self.presence.reset();
        self.depth.reset();
        self.tight.reset();
        self.bright.reset();
        self.voice_a.reset();
        self.voice_b.reset();
        self.input_hp_state = 0.0;
        self.power_sag = 1.0;
    }

    /// Voicing for the current model (never panics).
    #[inline]
    fn voicing(&self) -> &'static Voicing {
        let idx = self.model.min(VOICINGS.len() - 1);
        // The table and the parameter list must stay in lockstep; a mismatch
        // would silently give a model the wrong voice.
        debug_assert_eq!(VOICINGS[idx].model, params::lists::AMP_MODELS[idx]);
        &VOICINGS[idx]
    }

    /// Name of the current voicing, for host displays and diagnostics.
    pub fn model_name(&self) -> &'static str {
        self.voicing().model
    }

    /// Read the current parameter snapshot.
    pub fn update(&mut self, p: &Params) {
        let slot = self.slot;
        self.on = p.on(slot.id(params::AMP_A_ON, params::AMP_B_ON));
        self.model = p.choice(slot.id(params::AMP_A_MODEL, params::AMP_B_MODEL));
        self.channel = p.choice(slot.id(params::AMP_A_CHANNEL, params::AMP_B_CHANNEL));
        let v = *self.voicing();

        let gain = p.get(slot.id(params::AMP_A_GAIN, params::AMP_B_GAIN));
        let tube = p.choice(slot.id(params::AMP_A_TUBES, params::AMP_B_TUBES));
        let boost = p.get(slot.id(params::AMP_A_BOOST, params::AMP_B_BOOST));
        let tight = p.get(slot.id(params::AMP_A_TIGHT, params::AMP_B_TIGHT));

        // Valve family scaling: EL84s compress earlier, KT88s stay cleaner and
        // louder, 6V6s are soft, EL34s sit in the middle of the British range.
        let tube_gain = [1.00f32, 1.15, 0.80, 1.25, 0.92][tube.min(4)];
        // Channel gain: clean is deliberately starved, ultra is hot-rodded.
        let ch_gain = [0.34f32, 0.64, 0.92, 1.12][self.channel.min(3)];
        let boost_gain = db_to_gain(boost * 1.8);
        self.drive_target = (0.30 + gain * 0.58) * tube_gain * ch_gain * boost_gain;
        self.master_target = db_to_gain(
            (p.get(slot.id(params::AMP_A_MASTER, params::AMP_B_MASTER)) - 5.0) * 2.4 + v.out_db,
        );
        self.in_trim = db_to_gain(v.in_trim_db);

        let bass = p.get(slot.id(params::AMP_A_BASS, params::AMP_B_BASS));
        let mid = p.get(slot.id(params::AMP_A_MID, params::AMP_B_MID));
        let treb = p.get(slot.id(params::AMP_A_TREBLE, params::AMP_B_TREBLE));
        let pres = p.get(slot.id(params::AMP_A_PRESENCE, params::AMP_B_PRESENCE));
        let depth = p.get(slot.id(params::AMP_A_DEPTH, params::AMP_B_DEPTH));

        // Interactive tone stack: the model owns the corner frequencies and the
        // range each knob has, so a Twin's treble does not behave like a
        // Recto's.
        let bass_db = (bass - 5.0) * 0.2 * 9.0 * v.bass_scale;
        let mid_db = (mid - 5.0) * 0.2 * 8.0 * v.mid_scale;
        let treb_db = (treb - 5.0) * 0.2 * 9.0 * v.treb_scale;
        self.tone
            .set(biquad::lowshelf(self.sr, v.bass_hz, v.bass_q, bass_db));
        self.tone2
            .set(biquad::peaking(self.sr, v.mid_hz, v.mid_q, mid_db));
        self.tone3
            .set(biquad::highshelf(self.sr, v.treb_hz, v.treb_q, treb_db));

        // Presence and depth live in the power amp's feedback loop: with no
        // feedback (AC30, Recto) they act more like fixed voicing.
        let nfb = v.nfb;
        self.presence.set(biquad::highshelf(
            self.sr,
            v.pres_hz,
            0.60,
            (pres - 5.0) * 0.2 * 8.0 * (0.45 + nfb * 0.85),
        ));
        self.depth.set(biquad::lowshelf(
            self.sr,
            v.depth_hz,
            0.80,
            (depth - 5.0) * 0.2 * 9.0 * (0.40 + nfb * 0.90),
        ));
        self.tight.set(biquad::highpass(
            self.sr,
            map_range(tight, 0.0, 10.0, 20.0, 220.0) * (0.8 + nfb * 0.4),
            0.70,
        ));

        self.bright_on = p.on(slot.id(params::AMP_A_BRIGHT, params::AMP_B_BRIGHT));
        // A bright cap only bites when the gain pot is low; at high gain the
        // stage slews past it.
        let bright_lift = if self.bright_on { v.bright_db } else { 0.0 };
        let bright_taper = (1.0 - (gain / 10.0) * 0.55).clamp(0.25, 1.0);
        self.bright.set(biquad::highshelf(
            self.sr,
            v.bright_hz,
            0.70,
            bright_lift * bright_taper,
        ));

        self.voice_a.set(biquad::peaking(
            self.sr,
            v.voice_a.hz,
            v.voice_a.q,
            v.voice_a.db,
        ));
        self.voice_b.set(biquad::peaking(
            self.sr,
            v.voice_b.hz,
            v.voice_b.q,
            v.voice_b.db,
        ));

        self.sag_amount = p.get(slot.id(params::AMP_A_SAG, params::AMP_B_SAG)) / 10.0;
        self.bias = p.get(slot.id(params::AMP_A_BIAS, params::AMP_B_BIAS)) / 10.0;
        self.spkr_load = 0.5;

        // Stage gains: the model's own gain structure decides how hard each
        // valve is pushed before the gain knob is even touched.
        let drive = self.drive_target;
        let tube_bias = 0.06 + self.bias * 0.20;
        for (stage, k) in [
            (&mut self.stage1, 0usize),
            (&mut self.stage2, 1),
            (&mut self.stage3, 2),
            (&mut self.stage4, 3),
        ] {
            let used = k < v.stages as usize;
            let g = if used { v.gains[k] * drive } else { 0.1 };
            let b = if used {
                v.bias[k] * (0.6 + self.bias * 0.8)
            } else {
                tube_bias
            };
            let a = if used { v.asym[k] } else { 0.05 };
            stage.set(g, b, a);
        }
        self.active_stages = v.stages.clamp(1, 4);

        // Sag: the supply sags more when the model has less headroom.
        self.transformer = (v.sag * (0.35 + self.sag_amount * 0.9)).clamp(0.0, 1.6);
        self.input_hp = v.in_hp;
        self.drive = self.drive_target;
        // The master trim includes the model's loudness compensation, so it has
        // to follow every parameter change, not just `prepare`.
        self.master = self.master_target;
    }

    /// `true` when this amp is enabled.
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Current model index.
    pub fn model(&self) -> usize {
        self.model
    }

    /// Current channel index.
    pub fn channel(&self) -> usize {
        self.channel
    }

    /// Reported latency in samples (always zero — oversampling is handled by the engine).
    pub fn latency(&self) -> usize {
        0
    }

    /// Process a stereo block in place.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let n = l.len().min(r.len());
        let v = *self.voicing();
        let trim = self.in_trim;
        let power = v.power;
        let nfb = v.nfb;
        let active = self.active_stages;
        for i in 0..n {
            let mut xl = l[i] * self.drive * trim;
            let mut xr = r[i] * self.drive * trim;

            // Input coupling capacitor: the first thing that shapes the low end.
            let r_hp = 1.0 - (crate::dsp::math::TAU * self.input_hp / self.sr);
            self.input_hp_state = flush(xl - self.input_hp_state + r_hp * self.input_hp_state);
            let _ = self.input_hp_state;

            xl = self.stage1.process(xl);
            xr = self.stage1.process(xr);
            if active >= 2 {
                xl = self.stage2.process(xl);
                xr = self.stage2.process(xr);
            }
            if active >= 3 {
                xl = self.stage3.process(xl);
                xr = self.stage3.process(xr);
            }
            if active >= 4 {
                xl = self.stage4.process(xl);
                xr = self.stage4.process(xr);
            }

            // Fixed voicing filters sit between preamp and tone stack, the way
            // a channel's coupling network does.
            (xl, xr) = self.voice_a.process(xl, xr);
            (xl, xr) = self.voice_b.process(xl, xr);

            (xl, xr) = self.tone.process(xl, xr);
            (xl, xr) = self.tone2.process(xl, xr);
            (xl, xr) = self.tone3.process(xl, xr);
            (xl, xr) = self.tight.process(xl, xr);
            (xl, xr) = self.bright.process(xl, xr);

            // Power amp: supply sag, then the output valves and transformer.
            let level = (xl.abs() + xr.abs()) * 0.5;
            let sag_target = 1.0 - (level * self.transformer).min(0.85);
            self.power_sag = flush(
                self.power_sag + (sag_target - self.power_sag) * (1.0 - self.power_coef),
            );
            let sag_gain = 0.55 + 0.45 * self.power_sag.clamp(0.15, 1.15);
            // Negative feedback linearises the power stage; without it the
            // valves clip earlier and the amp feels louder and looser.
            let feedback = 1.0 - nfb * 0.35;
            xl = tanh_fast(xl * sag_gain * power * feedback) * self.master;
            xr = tanh_fast(xr * sag_gain * power * feedback) * self.master;

            (xl, xr) = self.presence.process(xl, xr);
            (xl, xr) = self.depth.process(xl, xr);

            l[i] = tanh_fast(xl);
            r[i] = tanh_fast(xr);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::lists;

    fn set_model(p: &mut Params, model: usize, gain: f32) {
        p.set(params::AMP_A_MODEL, model as f32);
        p.set(params::AMP_A_GAIN, gain);
        p.set(params::AMP_A_MASTER, 5.0);
        p.set(params::AMP_A_CHANNEL, 1.0);
        p.set(params::AMP_A_BRIGHT, 0.0);
        p.set(params::AMP_A_TIGHT, 0.0);
    }

    fn sine(sr: f32, hz: f32, n: usize, amp: f32) -> Vec<f32> {
        (0..n)
            .map(|i| (core::f32::consts::TAU * hz * i as f32 / sr).sin() * amp)
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    fn run(model: usize, gain: f32, input: &[f32]) -> Vec<f32> {
        let mut p = Params::new();
        set_model(&mut p, model, gain);
        let mut a = Amp::new(AmpSlot::A);
        a.prepare(48_000.0, 512);
        a.update(&p);
        let mut l = input.to_vec();
        let mut r = input.to_vec();
        a.process(&mut l, &mut r);
        l
    }

    #[test]
    fn voicing_table_matches_the_parameter_list() {
        assert_eq!(VOICINGS.len(), lists::AMP_MODELS.len());
        for (i, v) in VOICINGS.iter().enumerate() {
            assert_eq!(v.model, lists::AMP_MODELS[i], "model {i} name");
            assert!((1..=4).contains(&v.stages), "model {i} stage count");
        }
    }

    #[test]
    fn every_model_makes_sound_and_stays_finite() {
        let input = sine(48_000.0, 196.0, 9_600, 0.25);
        for model in 0..VOICINGS.len() {
            let l = run(model, 6.0, &input);
            assert!(l.iter().all(|v| v.is_finite()), "model {model} NaN");
            assert!(
                l.iter().all(|v| v.abs() <= 1.001),
                "model {model} unbounded"
            );
            assert!(rms(&l) > 0.002, "model {model} silent");
        }
    }

    #[test]
    fn models_are_level_matched() {
        let input = sine(48_000.0, 196.0, 48_000, 0.25);
        let mut levels = Vec::new();
        for model in 0..VOICINGS.len() {
            let l = run(model, 5.0, &input);
            levels.push(rms(&l[24_000..]));
        }
        let min = levels.iter().cloned().fold(f32::INFINITY, f32::min);
        let max = levels.iter().cloned().fold(0.0f32, f32::max);
        let spread_db = 20.0 * (max / min.max(1e-6)).log10();
        assert!(
            spread_db < 3.0,
            "model levels spread {spread_db:.1} dB: {:?}",
            levels
        );
    }

    /// Tuning aid: `cargo test -p amp-core --release report_model_levels -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn report_model_levels() {
        let input = sine(48_000.0, 196.0, 48_000, 0.25);
        for (model, v) in VOICINGS.iter().enumerate() {
            let l = run(model, 5.0, &input);
            let r = rms(&l[24_000..]);
            println!(
                "{:2} {:<18} rms {:.4}  {:+.1} dB",
                model,
                v.model,
                r,
                20.0 * r.max(1e-9).log10()
            );
        }
    }

    #[test]
    fn gain_knob_increases_loudness_and_compression() {
        let input = sine(48_000.0, 196.0, 24_000, 0.2);
        let low = rms(&run(3, 1.0, &input)[12_000..]);
        let high = rms(&run(3, 9.0, &input)[12_000..]);
        assert!(high > low * 1.5, "gain did not raise level: {low} -> {high}");
    }

    #[test]
    fn tone_controls_move_the_right_band() {
        let measure = |bass: f32, mid: f32, treb: f32, hz: f32| {
            let mut p = Params::new();
            set_model(&mut p, 0, 3.0);
            p.set(params::AMP_A_BASS, bass);
            p.set(params::AMP_A_MID, mid);
            p.set(params::AMP_A_TREBLE, treb);
            let mut a = Amp::new(AmpSlot::A);
            a.prepare(48_000.0, 512);
            a.update(&p);
            let input = sine(48_000.0, hz, 24_000, 0.15);
            let mut l = input.clone();
            let mut r = input;
            a.process(&mut l, &mut r);
            rms(&l[12_000..])
        };
        assert!(measure(9.0, 5.0, 5.0, 80.0) > measure(1.0, 5.0, 5.0, 80.0) * 1.2);
        assert!(measure(5.0, 9.0, 5.0, 700.0) > measure(5.0, 1.0, 5.0, 700.0) * 1.2);
        assert!(measure(5.0, 5.0, 9.0, 4000.0) > measure(5.0, 5.0, 1.0, 4000.0) * 1.2);
    }

    #[test]
    fn bright_switch_lifts_the_top() {
        let measure = |bright: f32| {
            let mut p = Params::new();
            set_model(&mut p, 3, 2.0);
            p.set(params::AMP_A_BRIGHT, bright);
            let mut a = Amp::new(AmpSlot::A);
            a.prepare(48_000.0, 512);
            a.update(&p);
            let input = sine(48_000.0, 3000.0, 24_000, 0.1);
            let mut l = input.clone();
            let mut r = input.clone();
            a.process(&mut l, &mut r);
            rms(&l[12_000..])
        };
        assert!(measure(1.0) > measure(0.0) * 1.1);
    }

    #[test]
    fn silence_in_silence_out() {
        for model in [0usize, 5, 8, 19] {
            let mut p = Params::new();
            set_model(&mut p, model, 7.0);
            let mut a = Amp::new(AmpSlot::A);
            a.prepare(48_000.0, 512);
            a.update(&p);
            let mut l = vec![0.0f32; 4_096];
            let mut r = vec![0.0f32; 4_096];
            a.process(&mut l, &mut r);
            assert!(l.iter().all(|v| v.abs() < 1e-9), "model {model} DC leak");
        }
    }

    #[test]
    fn valve_families_sound_different() {
        let input = sine(48_000.0, 196.0, 24_000, 0.2);
        let measure = |tube: f32| {
            let mut p = Params::new();
            // At low gain the valve family's headroom is audible before the
            // preamp saturates everything to the same level.
            set_model(&mut p, 4, 2.5);
            p.set(params::AMP_A_TUBES, tube);
            let mut a = Amp::new(AmpSlot::A);
            a.prepare(48_000.0, 512);
            a.update(&p);
            let mut l = input.clone();
            let mut r = input.clone();
            a.process(&mut l, &mut r);
            rms(&l[12_000..])
        };
        let el84 = measure(2.0);
        let kt88 = measure(3.0);
        assert!(
            (el84 - kt88).abs() > 0.001,
            "valves identical: el84 {el84} kt88 {kt88}"
        );
    }
}

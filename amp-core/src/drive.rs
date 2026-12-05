//! Pedal drive section — eighteen overdrive, distortion and fuzz voicings.
//!
//! Two independent slots (A and B) run in series in front of the amp. Each model
//! carries its own input impedance, clipping topology, tone-stack position and
//! output recovery stage, so a Tube Screamer's mid push and a Big Muff's
//! scooped sustain come out of the same code path with different constants.
//!
//! ## Owner
//! Owned by the **Drive** work stream.

use crate::dsp::biquad::{self, StereoBiquad};
use crate::dsp::math::{db_to_gain, flush, map_range, tanh_fast};
use crate::dsp::sat::{diode_asym, diode_clip, triode_curve, TriodeStage};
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

/// Per-model constants.
#[derive(Clone, Copy, Debug)]
struct Voicing {
    /// Linear gain into the clipper at "amount" 5.
    input_gain: f32,
    /// Clipping curve selector.
    kind: ClipKind,
    /// Asymmetry of the curve (0 = symmetric).
    asym: f32,
    /// Tone control centre in Hz.
    tone_hz: f32,
    /// Pre-clip high pass (tightens bass into the diodes).
    tight_hz: f32,
    /// Post-clip low pass.
    smooth_hz: f32,
    /// Output trim in dB (level matching between models).
    out_db: f32,
    /// Blend of the tone control into the signal.
    tone_depth: f32,
}

#[derive(Clone, Copy, Debug)]
enum ClipKind {
    OpAmp,
    Diode,
    Fuzz,
    Transistor,
    Boost,
    Octave,
}

const VOICINGS: [Voicing; 18] = [
    // Tube Screamer: mid hump, soft clipping, bass cut.
    Voicing { input_gain: 9.0, kind: ClipKind::OpAmp, asym: 0.05, tone_hz: 720.0, tight_hz: 180.0, smooth_hz: 7200.0, out_db: -3.0, tone_depth: 0.9 },
    // SD-1: symmetric, a touch brighter.
    Voicing { input_gain: 10.0, kind: ClipKind::OpAmp, asym: 0.0, tone_hz: 820.0, tight_hz: 200.0, smooth_hz: 7600.0, out_db: -3.5, tone_depth: 0.9 },
    // Klon: clean blend, germanium, mid presence.
    Voicing { input_gain: 6.5, kind: ClipKind::Diode, asym: 0.08, tone_hz: 1100.0, tight_hz: 90.0, smooth_hz: 9000.0, out_db: -1.5, tone_depth: 0.6 },
    // RAT: hard-ish opamp clip, filter.
    Voicing { input_gain: 22.0, kind: ClipKind::OpAmp, asym: 0.02, tone_hz: 1500.0, tight_hz: 120.0, smooth_hz: 5200.0, out_db: -6.0, tone_depth: 1.0 },
    // DS-1: bright, crunchy.
    Voicing { input_gain: 18.0, kind: ClipKind::Diode, asym: 0.06, tone_hz: 1400.0, tight_hz: 140.0, smooth_hz: 6400.0, out_db: -5.0, tone_depth: 1.0 },
    // OCD: amp-like, open.
    Voicing { input_gain: 14.0, kind: ClipKind::OpAmp, asym: 0.12, tone_hz: 1800.0, tight_hz: 70.0, smooth_hz: 8600.0, out_db: -3.0, tone_depth: 0.7 },
    // Tube Driver: valve stage in the pedal.
    Voicing { input_gain: 7.0, kind: ClipKind::Transistor, asym: 0.2, tone_hz: 900.0, tight_hz: 60.0, smooth_hz: 7000.0, out_db: -1.0, tone_depth: 0.7 },
    // Fuzz Face: germanium, impedance sensitive, cleans up on the guitar.
    Voicing { input_gain: 26.0, kind: ClipKind::Fuzz, asym: 0.3, tone_hz: 1800.0, tight_hz: 45.0, smooth_hz: 6200.0, out_db: -8.0, tone_depth: 0.5 },
    // Big Muff: two clipping stages, scooped mids, long sustain.
    Voicing { input_gain: 34.0, kind: ClipKind::Fuzz, asym: 0.0, tone_hz: 900.0, tight_hz: 40.0, smooth_hz: 4800.0, out_db: -9.0, tone_depth: 1.2 },
    // Tone Bender: brighter fuzz.
    Voicing { input_gain: 30.0, kind: ClipKind::Fuzz, asym: 0.22, tone_hz: 2100.0, tight_hz: 55.0, smooth_hz: 6600.0, out_db: -8.0, tone_depth: 0.5 },
    // Super Fuzz: octave-ish, splatty.
    Voicing { input_gain: 28.0, kind: ClipKind::Octave, asym: 0.35, tone_hz: 1600.0, tight_hz: 80.0, smooth_hz: 5800.0, out_db: -8.0, tone_depth: 0.6 },
    // Octavia: ring-y octave up.
    Voicing { input_gain: 24.0, kind: ClipKind::Octave, asym: 0.4, tone_hz: 1900.0, tight_hz: 100.0, smooth_hz: 6000.0, out_db: -8.0, tone_depth: 0.4 },
    // HM-2: Swedish chainsaw.
    Voicing { input_gain: 38.0, kind: ClipKind::Diode, asym: 0.0, tone_hz: 1200.0, tight_hz: 160.0, smooth_hz: 4200.0, out_db: -10.0, tone_depth: 1.3 },
    // Metal Zone: mid-scooped, high gain.
    Voicing { input_gain: 44.0, kind: ClipKind::Diode, asym: 0.0, tone_hz: 1000.0, tight_hz: 180.0, smooth_hz: 4600.0, out_db: -11.0, tone_depth: 1.4 },
    // Treble Booster: no clipping, big top-end lift.
    Voicing { input_gain: 4.0, kind: ClipKind::Boost, asym: 0.0, tone_hz: 2600.0, tight_hz: 240.0, smooth_hz: 15000.0, out_db: 0.0, tone_depth: 0.9 },
    // Clean Boost: transparent level.
    Voicing { input_gain: 3.2, kind: ClipKind::Boost, asym: 0.0, tone_hz: 900.0, tight_hz: 30.0, smooth_hz: 18000.0, out_db: 0.0, tone_depth: 0.3 },
    // Germanium Fuzz: warm, gated.
    Voicing { input_gain: 24.0, kind: ClipKind::Fuzz, asym: 0.28, tone_hz: 1500.0, tight_hz: 50.0, smooth_hz: 5600.0, out_db: -7.0, tone_depth: 0.5 },
    // Timmy: transparent overdrive with a treble cut.
    Voicing { input_gain: 7.5, kind: ClipKind::OpAmp, asym: 0.1, tone_hz: 2400.0, tight_hz: 80.0, smooth_hz: 9200.0, out_db: -2.0, tone_depth: 0.8 },
];

/// A pedal drive slot.
#[derive(Clone, Debug)]
pub struct Drive {
    slot: DriveSlot,
    sr: f32,
    on: bool,
    model: usize,
    voicing: Voicing,
    amount: f32,
    level: f32,
    mix: f32,
    char_amount: f32,
    input_gain: f32,
    tight: StereoBiquad,
    smooth: StereoBiquad,
    tone: StereoBiquad,
    stage: TriodeStage,
    dc: crate::dsp::math::DcBlocker,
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
            voicing: VOICINGS[0],
            amount: 5.0,
            level: 1.0,
            mix: 1.0,
            char_amount: 0.5,
            input_gain: 1.0,
            tight: StereoBiquad::new(),
            smooth: StereoBiquad::new(),
            tone: StereoBiquad::new(),
            stage: TriodeStage::default(),
            dc: crate::dsp::math::DcBlocker::new(18.0, 48_000.0),
            gate_env: 0.0,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr.max(1000.0);
        self.stage.prepare(self.sr);
        self.dc.prepare(18.0, self.sr);
        self.reset();
    }

    /// Clear state.
    pub fn reset(&mut self) {
        self.tight.reset();
        self.smooth.reset();
        self.tone.reset();
        self.stage.reset();
        self.dc.reset();
        self.gate_env = 0.0;
    }

    /// Latency in samples (zero).
    pub fn latency(&self) -> usize {
        0
    }

    /// `true` when this slot is enabled.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Read parameters.
    pub fn update(&mut self, p: &Params) {
        let slot = self.slot;
        self.on = p.on(slot.id(params::DRV1_ON, params::DRV2_ON));
        self.model = p.choice(slot.id(params::DRV1_MODEL, params::DRV2_MODEL));
        self.voicing = VOICINGS[self.model % VOICINGS.len()];
        self.amount = p.get(slot.id(params::DRV1_DRIVE, params::DRV2_DRIVE));
        let tone = p.get(slot.id(params::DRV1_TONE, params::DRV2_TONE));
        let level = p.get(slot.id(params::DRV1_LEVEL, params::DRV2_LEVEL));
        self.mix = p.get(slot.id(params::DRV1_MIX, params::DRV2_MIX)) / 100.0;
        self.char_amount = p.get(slot.id(params::DRV1_CHAR, params::DRV2_CHAR)) / 10.0;

        let v = self.voicing;
        self.input_gain = v.input_gain * db_to_gain((self.amount - 5.0) * 3.2);
        self.level = db_to_gain(v.out_db + (level - 5.0) * 2.6);

        self.tight.set(biquad::highpass(self.sr, v.tight_hz, 0.72));
        self.smooth.set(biquad::lowpass(self.sr, v.smooth_hz, 0.72));
        // Tone control sweeps from dark to bright around the model's centre.
        let tilt = map_range(tone, 0.0, 10.0, -12.0, 10.0) * v.tone_depth;
        self.tone.set(biquad::highshelf(self.sr, v.tone_hz, 0.65, tilt));
        self.stage
            .set(self.input_gain, 0.12 + self.char_amount * 0.25, v.asym);
    }

    /// Process a stereo block in place.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        let n = l.len().min(r.len());
        for i in 0..n {
            let dry_l = l[i];
            let dry_r = r[i];
            let (mut a, mut b) = self.tight.process(dry_l, dry_r);

            let drive = self.input_gain;
            match self.voicing.kind {
                ClipKind::OpAmp => {
                    a = tanh_fast(a * drive) * (1.0 / (1.0 + drive * 0.12));
                    b = tanh_fast(b * drive) * (1.0 / (1.0 + drive * 0.12));
                }
                ClipKind::Diode => {
                    let k = 0.62 - self.char_amount * 0.18;
                    a = diode_clip(a * drive, k) * (1.0 / (1.0 + drive * 0.08));
                    b = diode_clip(b * drive, k) * (1.0 / (1.0 + drive * 0.08));
                }
                ClipKind::Fuzz => {
                    a = diode_asym(a * drive, 0.35, self.voicing.asym) * (1.0 / (1.0 + drive * 0.05));
                    b = diode_asym(b * drive, 0.35, self.voicing.asym) * (1.0 / (1.0 + drive * 0.05));
                    // Fuzz gates at low levels, like a starved germanium stage.
                    let env = (a.abs() + b.abs()) * 0.5;
                    self.gate_env = flush(self.gate_env + (env - self.gate_env) * 0.004);
                    let g = (self.gate_env * 40.0).clamp(0.0, 1.0);
                    a *= 0.35 + 0.65 * g;
                    b *= 0.35 + 0.65 * g;
                }
                ClipKind::Transistor => {
                    a = triode_curve(a, drive, self.voicing.asym) * 1.4;
                    b = triode_curve(b, drive, self.voicing.asym) * 1.4;
                }
                ClipKind::Boost => {
                    a = a * drive * 0.4;
                    b = b * drive * 0.4;
                }
                ClipKind::Octave => {
                    // Full-wave rectification adds the octave, then clip.
                    let ra = (a * drive).abs() - 0.35;
                    let rb = (b * drive).abs() - 0.35;
                    a = tanh_fast(ra * 1.6) * 0.7;
                    b = tanh_fast(rb * 1.6) * 0.7;
                }
            }

            a = self.stage.process(a);
            b = self.stage.process(b);
            (a, b) = self.smooth.process(a, b);
            (a, b) = self.tone.process(a, b);
            a = self.dc.process(a) * self.level;
            b = self.dc.process(b) * self.level;

            l[i] = dry_l + (a - dry_l) * self.mix;
            r[i] = dry_r + (b - dry_r) * self.mix;
        }
    }
}

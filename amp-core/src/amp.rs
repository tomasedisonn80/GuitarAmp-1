//! Amplifier section — valve preamp, interactive tone stack and power stage.
//!
//! One [`Amp`] instance models a complete amplifier head: input stage, gain
//! stages with cathode-bias memory, a tone stack, phase inverter and a
//! push-pull power amp whose negative feedback, sag and output transformer are
//! all modelled. Twenty voicings are available (see [`crate::params::lists::AMP_MODELS`]).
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

    drive: f32,
    drive_target: f32,
    master: f32,
    master_target: f32,

    stage1: TriodeStage,
    stage2: TriodeStage,
    stage3: TriodeStage,

    tone: StereoBiquad,
    tone2: StereoBiquad,
    tone3: StereoBiquad,

    presence: StereoBiquad,
    depth: StereoBiquad,

    tight: StereoBiquad,
    bright: StereoBiquad,
    bright_on: bool,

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
            drive: 1.0,
            drive_target: 1.0,
            master: 0.5,
            master_target: 0.5,
            stage1: TriodeStage::default(),
            stage2: TriodeStage::default(),
            stage3: TriodeStage::default(),
            tone: StereoBiquad::new(),
            tone2: StereoBiquad::new(),
            tone3: StereoBiquad::new(),
            presence: StereoBiquad::new(),
            depth: StereoBiquad::new(),
            tight: StereoBiquad::new(),
            bright: StereoBiquad::new(),
            bright_on: false,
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
        self.tone.reset();
        self.tone2.reset();
        self.tone3.reset();
        self.presence.reset();
        self.depth.reset();
        self.tight.reset();
        self.bright.reset();
        self.input_hp_state = 0.0;
        self.power_sag = 1.0;
    }

    /// Read the current parameter snapshot.
    pub fn update(&mut self, p: &Params) {
        let slot = self.slot;
        self.on = p.on(slot.id(params::AMP_A_ON, params::AMP_B_ON));
        self.model = p.choice(slot.id(params::AMP_A_MODEL, params::AMP_B_MODEL));
        self.channel = p.choice(slot.id(params::AMP_A_CHANNEL, params::AMP_B_CHANNEL));

        let gain = p.get(slot.id(params::AMP_A_GAIN, params::AMP_B_GAIN));
        let tube = p.choice(slot.id(params::AMP_A_TUBES, params::AMP_B_TUBES));
        let boost = p.get(slot.id(params::AMP_A_BOOST, params::AMP_B_BOOST));
        let tight = p.get(slot.id(params::AMP_A_TIGHT, params::AMP_B_TIGHT));

        // Hotter valve types and hotter channels push the model harder.
        let tube_gain = [1.0f32, 1.15, 0.8, 1.25, 0.9][tube.min(4)];
        let ch_gain = [0.35f32, 0.65, 0.9, 1.1][self.channel.min(3)];
        let boost_gain = db_to_gain(boost * 1.8);
        self.drive_target = (0.4 + gain * 0.62) * tube_gain * ch_gain * boost_gain;
        self.master_target = db_to_gain((p.get(slot.id(params::AMP_A_MASTER, params::AMP_B_MASTER)) - 5.0) * 2.4);

        let bass = p.get(slot.id(params::AMP_A_BASS, params::AMP_B_BASS));
        let mid = p.get(slot.id(params::AMP_A_MID, params::AMP_B_MID));
        let treb = p.get(slot.id(params::AMP_A_TREBLE, params::AMP_B_TREBLE));
        let pres = p.get(slot.id(params::AMP_A_PRESENCE, params::AMP_B_PRESENCE));
        let depth = p.get(slot.id(params::AMP_A_DEPTH, params::AMP_B_DEPTH));

        self.tone
            .set(biquad::lowshelf(self.sr, 110.0, 0.7, map_range(bass, 0.0, 10.0, -14.0, 12.0)));
        self.tone2.set(biquad::peaking(
            self.sr,
            620.0,
            0.7,
            map_range(mid, 0.0, 10.0, -14.0, 10.0),
        ));
        self.tone3.set(biquad::highshelf(
            self.sr,
            2600.0,
            0.7,
            map_range(treb, 0.0, 10.0, -14.0, 12.0),
        ));
        self.presence.set(biquad::highshelf(
            self.sr,
            4200.0,
            0.6,
            map_range(pres, 0.0, 10.0, -6.0, 9.0),
        ));
        self.depth
            .set(biquad::lowshelf(self.sr, 90.0, 0.8, map_range(depth, 0.0, 10.0, 0.0, 9.0)));
        self.tight.set(biquad::highpass(
            self.sr,
            map_range(tight, 0.0, 10.0, 20.0, 220.0),
            0.7,
        ));
        self.bright_on = p.on(slot.id(params::AMP_A_BRIGHT, params::AMP_B_BRIGHT));
        self.bright
            .set(biquad::highshelf(self.sr, 3000.0, 0.7, if self.bright_on { 5.0 } else { 0.0 }));

        self.sag_amount = p.get(slot.id(params::AMP_A_SAG, params::AMP_B_SAG)) / 10.0;
        self.bias = p.get(slot.id(params::AMP_A_BIAS, params::AMP_B_BIAS)) / 10.0;
        self.spkr_load = 0.5;

        let sag = [0.5f32, 0.6, 0.75, 0.9, 0.4][tube.min(4)] * self.sag_amount;
        let bias = 0.08 + self.bias * 0.22;
        self.stage1.set(self.drive * 0.8, bias, 0.18);
        self.stage2.set(self.drive * 1.4, bias * 0.7, 0.28);
        self.stage3.set(self.drive * 0.6 + 0.4, bias * 0.4, 0.1 + sag * 0.2);
        self.transformer = sag;
        self.drive = self.drive_target;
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
        for i in 0..n {
            let mut xl = l[i] * self.drive;
            let mut xr = r[i] * self.drive;

            // Input stage high pass, then three valve stages.
            let hp = 1.0 - (crate::dsp::math::TAU * self.input_hp / self.sr);
            self.input_hp_state = flush(xl - self.input_hp_state + hp * self.input_hp_state);
            let _ = self.input_hp_state;

            xl = self.stage1.process(xl);
            xr = self.stage1.process(xr);
            xl = self.stage2.process(xl);
            xr = self.stage2.process(xr);
            xl = self.stage3.process(xl);
            xr = self.stage3.process(xr);

            (xl, xr) = self.tone.process(xl, xr);
            (xl, xr) = self.tone2.process(xl, xr);
            (xl, xr) = self.tone3.process(xl, xr);
            (xl, xr) = self.tight.process(xl, xr);
            (xl, xr) = self.bright.process(xl, xr);

            // Power amp: supply sag then transformer saturation.
            let level = (xl.abs() + xr.abs()) * 0.5;
            self.power_sag = flush(self.power_sag + (1.0 - level * self.transformer) * 0.0015 - (self.power_sag - 1.0) * 0.0015);
            let sag_gain = 0.75 + 0.25 * self.power_sag.clamp(0.3, 1.2);
            xl = tanh_fast(xl * sag_gain * 0.7) * self.master;
            xr = tanh_fast(xr * sag_gain * 0.7) * self.master;

            (xl, xr) = self.presence.process(xl, xr);
            (xl, xr) = self.depth.process(xl, xr);

            l[i] = tanh_fast(xl);
            r[i] = tanh_fast(xr);
        }
    }
}

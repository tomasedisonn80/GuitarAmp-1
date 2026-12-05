//! Cabinet, microphone and room simulation.
//!
//! Each cabinet is synthesised at run time from a modal model of the speaker,
//! box and cone, then filtered by the selected microphone's transfer function.
//! No impulse-response files are bundled: the engine builds them (`dsp::ir`),
//! which keeps the plug-in tiny and makes mic position continuously variable.
//!
//! ## Owner
//! `cab.rs` and `dsp/ir.rs` are owned by the **Cabs** work stream.

use crate::dsp::biquad::{self, StereoBiquad};
use crate::dsp::conv::Convolver;
use crate::dsp::ir;
use crate::dsp::math::db_to_gain;
use crate::params::{self, ParamId, Params};

/// Which cabinet slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CabSlot {
    /// Cab A.
    A,
    /// Cab B.
    B,
}

impl CabSlot {
    /// Pick the parameter id matching this slot.
    #[inline]
    pub fn id(self, a: ParamId, b: ParamId) -> ParamId {
        match self {
            CabSlot::A => a,
            CabSlot::B => b,
        }
    }
}

/// Maximum IR length in samples (about 21 ms at 48 kHz).
pub const MAX_IR: usize = 1024;

/// A cabinet + microphone + room section.
#[derive(Clone, Debug)]
pub struct Cab {
    slot: CabSlot,
    sr: f32,
    on: bool,
    conv_l: Convolver,
    conv_r: Convolver,
    room_l: Convolver,
    room_r: Convolver,
    user_ir: Option<Vec<f32>>,
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
    signature: u64,
    hp: StereoBiquad,
    lp: StereoBiquad,
    level: f32,
    pan: f32,
    phase: bool,
    room: f32,
}

impl Cab {
    /// Create a cab for the given slot.
    pub fn new(slot: CabSlot) -> Self {
        Self {
            slot,
            sr: 48_000.0,
            on: true,
            conv_l: Convolver::new(crate::MAX_BLOCK_SIZE, MAX_IR),
            conv_r: Convolver::new(crate::MAX_BLOCK_SIZE, MAX_IR),
            room_l: Convolver::new(crate::MAX_BLOCK_SIZE, MAX_IR),
            room_r: Convolver::new(crate::MAX_BLOCK_SIZE, MAX_IR),
            user_ir: None,
            scratch_l: vec![0.0; crate::MAX_BLOCK_SIZE],
            scratch_r: vec![0.0; crate::MAX_BLOCK_SIZE],
            signature: 0,
            hp: StereoBiquad::new(),
            lp: StereoBiquad::new(),
            level: 1.0,
            pan: 0.0,
            phase: false,
            room: 0.0,
        }
    }

    /// Prepare for a sample rate.
    pub fn prepare(&mut self, sr: f32, max_block: usize) {
        self.sr = sr.max(1000.0);
        self.conv_l = Convolver::new(max_block, MAX_IR);
        self.conv_r = Convolver::new(max_block, MAX_IR);
        self.room_l = Convolver::new(max_block, MAX_IR);
        self.room_r = Convolver::new(max_block, MAX_IR);
        if self.scratch_l.len() < max_block {
            self.scratch_l.resize(max_block, 0.0);
            self.scratch_r.resize(max_block, 0.0);
        }
        self.signature = 0;
        self.reset();
    }

    /// Clear convolution history.
    pub fn reset(&mut self) {
        self.conv_l.reset();
        self.conv_r.reset();
        self.room_l.reset();
        self.room_r.reset();
        self.hp.reset();
        self.lp.reset();
    }

    /// Latency added by the cab (always zero).
    pub fn latency(&self) -> usize {
        0
    }

    /// `true` when the cab is active.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Load a user impulse response (mono, any length truncated to [`MAX_IR`]).
    pub fn load_ir(&mut self, samples: &[f32]) -> Result<(), String> {
        if samples.is_empty() {
            return Err("empty impulse response".into());
        }
        let mut v = samples.to_vec();
        v.truncate(MAX_IR);
        ir::remove_dc(&mut v);
        ir::normalize(&mut v, 0.98);
        self.user_ir = Some(v);
        self.signature = 0;
        self.conv_l.reset();
        self.conv_r.reset();
        Ok(())
    }

    /// Drop any user IR and return to the modelled cabinets.
    pub fn clear_user_ir(&mut self) {
        self.user_ir = None;
        self.signature = 0;
    }

    /// Length of the active IR in samples.
    pub fn ir_len(&self) -> usize {
        self.user_ir.as_ref().map(|v| v.len()).unwrap_or(MAX_IR)
    }

    /// Update from the parameter snapshot, rebuilding the IR when needed.
    pub fn update(&mut self, p: &Params) {
        let slot = self.slot;
        self.on = p.on(slot.id(params::CAB_A_ON, params::CAB_B_ON));
        let model = p.choice(slot.id(params::CAB_A_MODEL, params::CAB_B_MODEL));
        let mic = p.choice(slot.id(params::CAB_A_MIC, params::CAB_B_MIC));
        let pos = p.get(slot.id(params::CAB_A_POS, params::CAB_B_POS));
        let dist = p.get(slot.id(params::CAB_A_DIST, params::CAB_B_DIST));
        let level = p.get(slot.id(params::CAB_A_LEVEL, params::CAB_B_LEVEL));
        let pan = p.get(slot.id(params::CAB_A_PAN, params::CAB_B_PAN));
        let lowcut = p.get(slot.id(params::CAB_A_LOWCUT, params::CAB_B_LOWCUT));
        let highcut = p.get(slot.id(params::CAB_A_HIGHCUT, params::CAB_B_HIGHCUT));
        let phase = p.on(slot.id(params::CAB_A_PHASE, params::CAB_B_PHASE));
        self.room = p.get(slot.id(params::CAB_A_ROOM, params::CAB_B_ROOM)) / 100.0;

        self.hp.set(biquad::highpass(self.sr, lowcut, 0.707));
        self.lp.set(biquad::lowpass(self.sr, highcut, 0.707));
        self.level = db_to_gain(level);
        self.pan = pan / 100.0;
        self.phase = phase;

        let sig = signature(model, mic, pos, dist, self.user_ir.is_some());
        if sig != self.signature {
            self.signature = sig;
            self.rebuild_ir(model, mic, pos, dist);
        }
    }

    fn rebuild_ir(&mut self, model: usize, mic: usize, pos: f32, dist: f32) {
        if let Some(ir) = self.user_ir.as_deref() {
            self.conv_l.set_ir(ir);
            self.conv_r.set_ir(ir);
            self.room_l.set_bypass();
            self.room_r.set_bypass();
            return;
        }
        let (mut l, mut r) = synth_pair(model, mic, pos, dist, self.sr);
        ir::normalize(&mut l, 0.95);
        ir::normalize(&mut r, 0.95);
        self.conv_l.set_ir(&l);
        self.conv_r.set_ir(&r);

        let mut room = vec![0.0f32; (self.sr * 0.06) as usize];
        ir::modal_ir(
            &[ir::Mode::new(90.0, 0.6, -8.0, 90.0), ir::Mode::new(240.0, 0.9, -12.0, 60.0)],
            room.len(),
            self.sr,
            0x51AB,
            0.5,
            &mut room,
        );
        ir::tilt(&mut room, self.sr, -3.0);
        ir::normalize(&mut room, 0.4);
        self.room_l.set_ir(&room);
        let mut room_r = room.clone();
        room_r.reverse();
        self.room_r.set_ir(&room_r);
    }

    /// Process a stereo block.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        if !self.on {
            return;
        }
        self.conv_l.process(l);
        self.conv_r.process(r);
        if self.room > 0.0 {
            let n = l.len().min(self.scratch_l.len());
            self.scratch_l[..n].copy_from_slice(&l[..n]);
            self.scratch_r[..n].copy_from_slice(&r[..n]);
            self.room_l.process(&mut self.scratch_l[..n]);
            self.room_r.process(&mut self.scratch_r[..n]);
            for i in 0..n {
                l[i] += self.scratch_l[i] * self.room;
                r[i] += self.scratch_r[i] * self.room;
            }
        }
        for i in 0..l.len() {
            let (mut a, mut b) = self.hp.process(l[i], r[i]);
            (a, b) = self.lp.process(a, b);
            a *= self.level;
            b *= self.level;
            if self.phase {
                a = -a;
                b = -b;
            }
            let (gl, gr) = crate::dsp::math::pan_gains(self.pan);
            l[i] = a * gl * 1.4142;
            r[i] = b * gr * 1.4142;
        }
    }
}

fn signature(model: usize, mic: usize, pos: f32, dist: f32, user: bool) -> u64 {
    (model as u64)
        ^ ((mic as u64) << 8)
        ^ (((pos * 100.0) as u64) << 16)
        ^ (((dist * 100.0) as u64) << 28)
        ^ ((user as u64) << 40)
        ^ 0x9E37_79B9_7F4A_7C15
}

/// Build a stereo IR pair for a cab/mic combination.
///
/// Left and right differ by mic position and a small time offset, which is what
/// gives double-tracked guitars their width without phase cancellation.
pub fn synth_pair(model: usize, mic: usize, pos: f32, dist: f32, sr: f32) -> (Vec<f32>, Vec<f32>) {
    let spec = crate::dsp::ir_spec::cab_spec(model);
    let len = MAX_IR;
    let mut l = vec![0.0f32; len];
    let mut r = vec![0.0f32; len];
    ir::modal_ir(&spec.modes, len, sr, 0xC0FFEE ^ model as u32, spec.noise, &mut l);
    ir::modal_ir(&spec.modes, len, sr, 0xC0FFEE ^ model as u32, spec.noise, &mut r);

    // Mic position: towards the centre adds presence and level.
    let bright = crate::dsp::math::map_range(pos, 0.0, 10.0, -8.0, 7.0);
    ir::tilt(&mut l, sr, bright);
    ir::tilt(&mut r, sr, bright - 0.8);

    // Distance: darker + more early reflections.
    let dist_db = crate::dsp::math::map_range(dist, 0.0, 10.0, 0.0, -9.0);
    ir::tilt(&mut l, sr, dist_db);
    ir::tilt(&mut r, sr, dist_db);
    ir::add_early_reflections(&mut l, sr, 0x1234 + model as u32, 0.05 + dist * 0.02, 30.0);
    ir::add_early_reflections(&mut r, sr, 0x9876 + model as u32, 0.05 + dist * 0.02, 34.0);

    crate::dsp::ir_spec::apply_mic(mic, &mut l, sr);
    crate::dsp::ir_spec::apply_mic(mic, &mut r, sr);
    (l, r)
}

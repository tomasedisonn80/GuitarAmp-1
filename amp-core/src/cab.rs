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
pub const MAX_IR: usize = 2048;

/// IR length for a sample rate: a fixed ~21 ms window, so the cabinet's time
/// length (and therefore its low-end weight) does not change with the host
/// sample rate. Capped by [`MAX_IR`] for very high rates.
fn taps_for(sr: f32) -> usize {
    ((0.0213 * sr.max(1000.0)) as usize).clamp(256, MAX_IR)
}

/// Room IRs are shorter than cabinet IRs: ~11 ms is plenty for ambience.
fn room_taps_for(sr: f32) -> usize {
    ((0.0107 * sr.max(1000.0)) as usize).clamp(128, MAX_IR)
}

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
    /// Preallocated IR scratch so parameter changes never allocate.
    ir_l: Vec<f32>,
    ir_r: Vec<f32>,
    room_ir_l: Vec<f32>,
    room_ir_r: Vec<f32>,
    signature: u64,
    hp: StereoBiquad,
    lp: StereoBiquad,
    level: f32,
    level_sm: f32,
    pan: f32,
    pan_sm: f32,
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
            ir_l: vec![0.0; MAX_IR],
            ir_r: vec![0.0; MAX_IR],
            room_ir_l: vec![0.0; MAX_IR],
            room_ir_r: vec![0.0; MAX_IR],
            signature: 0,
            hp: StereoBiquad::new(),
            lp: StereoBiquad::new(),
            level: 1.0,
            level_sm: 1.0,
            pan: 0.0,
            pan_sm: 0.0,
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
        if self.ir_l.len() < MAX_IR {
            self.ir_l.resize(MAX_IR, 0.0);
            self.ir_r.resize(MAX_IR, 0.0);
            self.room_ir_l.resize(MAX_IR, 0.0);
            self.room_ir_r.resize(MAX_IR, 0.0);
        }
        self.signature = 0;
        self.level_sm = self.level;
        self.pan_sm = self.pan;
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

    /// Length of the active modelled IR at the current sample rate.
    fn model_ir_len(&self) -> usize {
        taps_for(self.sr)
    }

    /// Load a user impulse response (mono, any length truncated to [`MAX_IR`]).
    pub fn load_ir(&mut self, samples: &[f32]) -> Result<(), String> {
        if samples.is_empty() {
            return Err("empty impulse response".into());
        }
        let mut v = samples.to_vec();
        v.truncate(MAX_IR);
        ir::remove_dc(&mut v);
        // Match the modelled cabinets' in-band loudness so swapping IRs
        // changes the tone, not the level.
        ir::normalize_band(&mut v, self.sr, 100.0, 8_000.0, 5.0);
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
        self.user_ir
            .as_ref()
            .map(|v| v.len())
            .unwrap_or_else(|| self.model_ir_len())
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
        synth_pair_into(
            model,
            mic,
            pos,
            dist,
            self.sr,
            &mut self.ir_l,
            &mut self.ir_r,
        );
        self.conv_l.set_ir(&self.ir_l);
        self.conv_r.set_ir(&self.ir_r);
        synth_room_into(model, self.sr, &mut self.room_ir_l, &mut self.room_ir_r);
        self.room_l.set_ir(&self.room_ir_l);
        self.room_r.set_ir(&self.room_ir_r);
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
        // Level and pan are smoothed per sample so knob moves never zipper.
        let lvl_coef = crate::dsp::math::ms_coef(8.0, self.sr);
        let pan_coef = crate::dsp::math::ms_coef(12.0, self.sr);
        for i in 0..l.len() {
            let (mut a, mut b) = self.hp.process(l[i], r[i]);
            (a, b) = self.lp.process(a, b);
            self.level_sm += (self.level - self.level_sm) * lvl_coef;
            self.pan_sm += (self.pan - self.pan_sm) * pan_coef;
            a *= self.level_sm;
            b *= self.level_sm;
            if self.phase {
                a = -a;
                b = -b;
            }
            let (gl, gr) = crate::dsp::math::pan_gains(self.pan_sm);
            // Constant-power pan: 1/sin(45°) restores unity at the centre.
            const PAN_UNITY: f32 = core::f32::consts::SQRT_2;
            l[i] = a * gl * PAN_UNITY;
            r[i] = b * gr * PAN_UNITY;
        }
    }
}

/// Synthesis of the short room/ambience IR used by the cab's room control.
fn synth_room_into(model: usize, sr: f32, l: &mut Vec<f32>, r: &mut Vec<f32>) {
    let len = room_taps_for(sr);
    l.clear();
    l.resize(len, 0.0);
    r.clear();
    r.resize(len, 0.0);
    let modes = [
        ir::Mode::new(70.0, 0.85, -5.0, 55.0),
        ir::Mode::new(185.0, 0.7, -8.0, 38.0),
        ir::Mode::new(640.0, 0.55, -12.0, 22.0),
    ];
    ir::modal_ir(
        &modes,
        len,
        sr,
        0x51AB ^ (model as u32).wrapping_mul(2654435761),
        0.85,
        l,
    );
    ir::modal_ir(
        &modes,
        len,
        sr,
        0x51AC ^ (model as u32).wrapping_mul(40503),
        0.85,
        r,
    );
    ir::add_early_reflections(l, sr, 0x9E01, 0.55, 20.0);
    ir::add_early_reflections(r, sr, 0x9E02, 0.55, 25.0);
    ir::tilt(l, sr, -3.5);
    ir::tilt(r, sr, -3.0);
    ir::normalize_band(l, sr, 100.0, 8_000.0, 2.5);
    ir::normalize_band(r, sr, 100.0, 8_000.0, 2.5);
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
    let len = taps_for(sr);
    let mut l = vec![0.0f32; len];
    let mut r = vec![0.0f32; len];
    synth_pair_slices(model, mic, pos, dist, sr, &mut l, &mut r);
    (l, r)
}

/// Allocation-free variant used by the live cab: writes into caller-owned
/// buffers preallocated at `prepare` time.
pub fn synth_pair_into(
    model: usize,
    mic: usize,
    pos: f32,
    dist: f32,
    sr: f32,
    l: &mut Vec<f32>,
    r: &mut Vec<f32>,
) {
    let len = taps_for(sr);
    l.clear();
    l.resize(len, 0.0);
    r.clear();
    r.resize(len, 0.0);
    synth_pair_slices(model, mic, pos, dist, sr, l, r);
}

fn synth_pair_slices(
    model: usize,
    mic: usize,
    pos: f32,
    dist: f32,
    sr: f32,
    l: &mut [f32],
    r: &mut [f32],
) {
    let spec = crate::dsp::ir_spec::cab_spec(model);
    let len = l.len().min(r.len());
    let seed = 0xC0FFEE ^ (model as u32).wrapping_mul(2_654_435_761);
    ir::modal_ir(spec.modes, len, sr, seed, spec.noise * 0.55, l);
    ir::modal_ir(spec.modes, len, sr, seed ^ 0x55AA, spec.noise * 0.55, r);

    // The pick attack: a very short broadband transient over the cone modes.
    add_transient(l);
    add_transient(r);

    // Cabinet voicing (bright/thick/dark character of the model).
    ir::tilt(l, sr, spec.character_db);
    ir::tilt(r, sr, spec.character_db);

    // The two mics of the stereo pair sit a little apart on the cone.
    let pos_l = pos.clamp(0.0, 9.0);
    let pos_r = (pos + 1.1).clamp(0.0, 10.0);
    crate::dsp::ir_spec::apply_mic_full(mic, l, sr, spec.lp, pos_l, dist);
    crate::dsp::ir_spec::apply_mic_full(mic, r, sr, spec.lp, pos_r, dist);

    // Baffle and floor reflections grow with distance; open backs add an
    // out-of-phase rear reflection cluster.
    let amount = 0.10 + dist * 0.012;
    ir::add_early_reflections(
        l,
        sr,
        0x1234 ^ (model as u32),
        amount,
        9.0 + dist * 1.5,
    );
    ir::add_early_reflections(
        r,
        sr,
        0x9876 ^ (model as u32),
        amount * 0.9,
        11.0 + dist * 1.5,
    );
    if spec.open_back {
        ir::add_early_reflections(l, sr, 0x77AA ^ (model as u32), -0.10, 16.0);
        ir::add_early_reflections(r, sr, 0x77BB ^ (model as u32), -0.09, 18.0);
    }

    // Stereo pair: a sub-millisecond arrival difference plus a level offset.
    let d = (spec.pair_ms * 0.001 * sr) as usize;
    ir::delay_in_place(r, d.max(1));
    let g = crate::dsp::math::db_to_gain(-spec.spread_db);
    r.iter_mut().for_each(|v| *v *= g);

    // Level-match in the guitar band: a 4x12 and a 1x10 end up the same
    // loudness, and because the reference is a frequency range rather than
    // total energy, an IR synthesized at 96 kHz has exactly the same in-band
    // level as one at 44.1 kHz. The cab stays a tone block, not a gain stage.
    ir::normalize_band(l, sr, 100.0, 8_000.0, 5.0);
    ir::normalize_band(r, sr, 100.0, 8_000.0, 5.0);
}

/// A short alternating burst that gives the IR a real transient instead of a
/// soft swell: this is the click of the pick reaching the mic diaphragm.
fn add_transient(ir: &mut [f32]) {
    let mut amp = 0.85f32;
    for (n, v) in ir.iter_mut().take(10).enumerate() {
        *v += if n % 2 == 0 { amp } else { -amp * 0.72 };
        amp *= 0.68;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::biquad::Biquad;

    fn peak(ir: &[f32]) -> f32 {
        ir.iter().fold(0.0f32, |a, b| a.max(b.abs()))
    }

    fn energy(ir: &[f32]) -> f32 {
        ir.iter().map(|v| v * v).sum::<f32>().sqrt()
    }

    /// Fraction of the IR's energy above `f` — a cheap brightness measure.
    fn band_ratio(ir: &[f32], sr: f32, f: f32) -> f32 {
        let mut b = Biquad::new();
        b.set(biquad::highpass(sr, f, 0.707));
        let mut hi = 0.0f32;
        let mut all = 0.0f32;
        for v in ir {
            let y = b.process(*v);
            hi += y * y;
            all += v * v;
        }
        hi / all.max(1e-20)
    }

    fn low_ratio(ir: &[f32], sr: f32, f: f32) -> f32 {
        let mut b = Biquad::new();
        b.set(biquad::lowpass(sr, f, 0.707));
        let mut lo = 0.0f32;
        let mut all = 0.0f32;
        for v in ir {
            let y = b.process(*v);
            lo += y * y;
            all += v * v;
        }
        lo / all.max(1e-20)
    }

    #[test]
    fn live_ir_changes_reuse_allocated_buffers() {
        // A host can change cab/mic parameters at any time; the rebuild must
        // not reallocate on the audio thread.
        let mut cab = Cab::new(CabSlot::A);
        cab.prepare(48_000.0, 64);
        let mut p = crate::params::Params::new();
        cab.update(&p);
        let l_ptr = cab.ir_l.as_ptr();
        let l_cap = cab.ir_l.capacity();
        let r_ptr = cab.ir_r.as_ptr();
        let r_cap = cab.ir_r.capacity();
        let room_ptr = cab.room_ir_l.as_ptr();
        let room_cap = cab.room_ir_l.capacity();
        p.set(crate::params::CAB_A_MODEL, 7.0);
        cab.update(&p);
        assert_eq!(cab.ir_l.as_ptr(), l_ptr, "left IR reallocated");
        assert_eq!(cab.ir_l.capacity(), l_cap);
        assert_eq!(cab.ir_r.as_ptr(), r_ptr, "right IR reallocated");
        assert_eq!(cab.ir_r.capacity(), r_cap);
        assert_eq!(cab.room_ir_l.as_ptr(), room_ptr, "room IR reallocated");
        assert_eq!(cab.room_ir_l.capacity(), room_cap);
    }

    #[test]
    fn every_cab_and_mic_makes_a_bounded_ir() {
        let sr = 48_000.0;
        for model in 0..12 {
            for mic in 0..8 {
                let (l, r) = synth_pair(model, mic, 5.0, 1.5, sr);
                assert_eq!(l.len(), taps_for(sr));
                assert!(l.iter().chain(r.iter()).all(|v| v.is_finite()));
                assert!(peak(&l) <= 0.98 + 1e-4, "model {model} mic {mic}");
                assert!(energy(&l) > 0.1);
                assert!(energy(&r) > 0.1);
            }
        }
    }

    #[test]
    fn cabinets_are_level_matched() {
        let sr = 48_000.0;
        let mut e = Vec::new();
        for model in 0..12 {
            let (l, _) = synth_pair(model, 0, 5.0, 1.5, sr);
            e.push(ir::band_level(&l, sr, 100.0, 8_000.0));
        }
        let min = e.iter().cloned().fold(f32::INFINITY, f32::min);
        let max = e.iter().cloned().fold(0.0f32, f32::max);
        let spread_db = 20.0 * (max / min).log10();
        assert!(spread_db < 0.1, "cabinets differ by {spread_db:.2} dB");
    }

    #[test]
    fn cone_centre_is_brighter_than_the_edge() {
        let sr = 48_000.0;
        let (centre, _) = synth_pair(4, 0, 0.0, 1.5, sr);
        let (edge, _) = synth_pair(4, 0, 10.0, 1.5, sr);
        let bc = band_ratio(&centre, sr, 3500.0);
        let be = band_ratio(&edge, sr, 3500.0);
        assert!(bc > be * 1.4, "centre {bc} edge {be}");
    }

    #[test]
    fn distance_darkens_the_mic() {
        let sr = 48_000.0;
        let (near, _) = synth_pair(3, 0, 5.0, 0.0, sr);
        let (far, _) = synth_pair(3, 0, 5.0, 10.0, sr);
        let bn = band_ratio(&near, sr, 3000.0);
        let bf = band_ratio(&far, sr, 3000.0);
        assert!(bn > bf * 1.2, "near {bn} far {bf}");
    }

    #[test]
    fn microphones_have_distinct_top_ends() {
        // Isolate the microphone: a flat IR through each mic model.
        let sr = 48_000.0;
        let ratio = |mic: usize| {
            let mut ir = vec![0.0f32; 512];
            ir[0] = 1.0;
            crate::dsp::ir_spec::apply_mic_full(mic, &mut ir, sr, 12_000.0, 0.0, 1.0);
            band_ratio(&ir, sr, 6000.0)
        };
        let ribbon = ratio(4);
        let dynamic = ratio(0);
        let condenser = ratio(5);
        assert!(condenser > dynamic, "U87 {condenser} vs SM57 {dynamic}");
        assert!(dynamic > ribbon, "SM57 {dynamic} vs R121 {ribbon}");
    }

    #[test]
    fn cabinets_have_distinct_low_ends() {
        let sr = 48_000.0;
        let bass = synth_pair(10, 0, 5.0, 1.5, sr).0;
        let champ = synth_pair(9, 0, 5.0, 1.5, sr).0;
        let bl = low_ratio(&bass, sr, 140.0);
        let cl = low_ratio(&champ, sr, 140.0);
        assert!(bl > cl * 1.3, "1x15 {bl} vs 1x10 {cl}");
    }

    fn cab_with(params: &Params) -> Cab {
        let mut c = Cab::new(CabSlot::A);
        c.prepare(48_000.0, 512);
        c.update(params);
        c
    }

    #[test]
    fn silence_in_is_silence_out() {
        let mut c = cab_with(&Params::new());
        let mut l = vec![0.0f32; 256];
        let mut r = vec![0.0f32; 256];
        for _ in 0..4 {
            c.process(&mut l, &mut r);
        }
        assert!(l.iter().chain(r.iter()).all(|v| v.abs() < 1e-9));
    }

    #[test]
    fn phase_inverts_and_pan_moves_the_image() {
        let mut p = Params::new();
        p.set(params::CAB_A_LOWCUT, 20.0);
        p.set(params::CAB_A_HIGHCUT, 20000.0);
        p.set(params::CAB_A_ROOM, 0.0);
        let mut normal = cab_with(&p);
        p.set(params::CAB_A_PHASE, 1.0);
        let mut flipped = cab_with(&p);
        p.set(params::CAB_A_PHASE, 0.0);
        p.set(params::CAB_A_PAN, -100.0);
        let mut panned = cab_with(&p);

        let mut nl = Vec::new();
        let mut fl = Vec::new();
        let mut pl = Vec::new();
        let mut pr = Vec::new();
        for block in 0..4 {
            let mut a = vec![0.0f32; 128];
            let mut b = vec![0.0f32; 128];
            if block == 0 {
                a[0] = 0.5;
                b[0] = 0.5;
            }
            let (mut a2, mut b2) = (a.clone(), b.clone());
            let (mut a3, mut b3) = (a.clone(), b.clone());
            normal.process(&mut a, &mut b);
            flipped.process(&mut a2, &mut b2);
            panned.process(&mut a3, &mut b3);
            nl.extend_from_slice(&a);
            fl.extend_from_slice(&a2);
            pl.extend_from_slice(&a3);
            pr.extend_from_slice(&b3);
        }
        let dot: f32 = nl.iter().zip(fl.iter()).map(|(x, y)| x * y).sum();
        let e: f32 = nl.iter().map(|v| v * v).sum();
        assert!(dot < -0.9 * e, "phase flip did not invert ({dot} vs {e})");
        let peak_r = pr.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        let peak_l = pl.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        assert!(peak_l > 1e-4 && peak_r < peak_l * 0.02, "pan failed {peak_l} {peak_r}");
    }

    #[test]
    fn user_ir_is_used_and_can_be_cleared() {
        let mut c = Cab::new(CabSlot::A);
        c.prepare(48_000.0, 64);
        let ir: Vec<f32> = (0..32).map(|i| (-(i as f32) * 0.2).exp()).collect();
        c.load_ir(&ir).unwrap();
        assert_eq!(c.ir_len(), 32);
        c.clear_user_ir();
        assert_eq!(c.ir_len(), taps_for(48_000.0));
        assert!(c.load_ir(&[]).is_err());
    }

    #[test]
    fn ir_length_follows_the_sample_rate() {
        // A fixed time window keeps the cabinet's low end consistent when a
        // host runs at 96 kHz instead of 48 kHz.
        assert!(taps_for(96_000.0) > taps_for(48_000.0));
        assert!(taps_for(48_000.0) > taps_for(44_100.0));
        assert!(taps_for(192_000.0) <= MAX_IR);
        let a = synth_pair(4, 0, 5.0, 1.5, 44_100.0);
        let b = synth_pair(4, 0, 5.0, 1.5, 96_000.0);
        assert!(b.0.len() as f32 > a.0.len() as f32 * 1.9);
        assert!(a.0.iter().chain(b.0.iter()).all(|v| v.is_finite()));
    }

    #[test]
    fn room_control_adds_a_tail() {
        let mut dry = Params::new();
        dry.set(params::CAB_A_ROOM, 0.0);
        let mut wet = Params::new();
        wet.set(params::CAB_A_ROOM, 100.0);
        let mut a = cab_with(&dry);
        let mut b = cab_with(&wet);
        let mut tail_a = 0.0f32;
        let mut tail_b = 0.0f32;
        for block in 0..10 {
            let mut l1 = vec![0.0f32; 128];
            let mut r1 = vec![0.0f32; 128];
            let (mut l2, mut r2) = (l1.clone(), r1.clone());
            if block < 2 {
                for i in 0..128 {
                    l1[i] = (i as f32 * 0.2).sin() * 0.4;
                    r1[i] = l1[i];
                }
                l2.copy_from_slice(&l1);
                r2.copy_from_slice(&r1);
            }
            a.process(&mut l1, &mut r1);
            b.process(&mut l2, &mut r2);
            if block >= 8 {
                tail_a += energy(&l1);
                tail_b += energy(&l2);
            }
        }
        assert!(tail_b > tail_a * 1.2, "room tail {tail_b} vs {tail_a}");
    }
}


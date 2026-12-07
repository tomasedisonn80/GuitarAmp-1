//! The complete signal chain and the engine facade.
//!
//! ```text
//! input ─ trim ─ phase ─ HP/LP ─ pitch ─ gate ─ wah ─ auto-wah ─ comp
//!        └─[ oversampled valve domain ]─ drive A ─ amp A ─┐
//!                                        drive B ─ amp B ─┤
//!                                                          ├─ cabs ─ blend ─ lo-fi
//!        ┌─────────────────────────────────────────────────┘
//!        └─ mod ─ delay ─ reverb ─ EQ ─ tape ─ master (limiter, width)
//! ```
//!
//! The amp/drive section runs at 2x, 4x or 8x the host rate with a shared
//! up-sampler and two down-samplers, so both amp paths have identical latency
//! and the host can compensate it exactly.

use crate::amp::{Amp, AmpSlot};
use crate::cab::{Cab, CabSlot};
use crate::creativefx::{AutoWah, LoFi, Pitch};
use crate::drive::{Drive, DriveSlot};
use crate::dsp::biquad::{self, StereoBiquad};
use crate::dsp::math::db_to_gain;
use crate::dsp::oversample::Oversampler;
use crate::dynfx::{Comp, Gate, Tape};
use crate::eqfx::{Eq, Wah};
use crate::master::Master;
use crate::modfx::ModFx;
use crate::params::{self, Params};
use crate::preset::Preset;
use crate::reverb::Reverb;
use crate::timefx::Delay;
use crate::MAX_BLOCK_SIZE;

/// Everything the engine needs to start processing.
#[derive(Clone, Copy, Debug)]
pub struct PrepareCtx {
    /// Host sample rate in Hz.
    pub sample_rate: f32,
    /// Maximum block length the host will send.
    pub max_block: usize,
}

impl Default for PrepareCtx {
    fn default() -> Self {
        Self {
            sample_rate: crate::DEFAULT_SAMPLE_RATE,
            max_block: 512,
        }
    }
}

/// Static description of the running engine.
#[derive(Clone, Copy, Debug)]
pub struct EngineInfo {
    /// Plug-in name.
    pub name: &'static str,
    /// Plug-in version.
    pub version: &'static str,
    /// Number of host parameters.
    pub parameters: usize,
    /// Reported latency in samples at the current rate.
    pub latency: u32,
    /// Current oversampling factor.
    pub oversampling: usize,
    /// Sample rate in Hz.
    pub sample_rate: f32,
}

/// The AmpForge engine.
pub struct Engine {
    sr: f32,
    max_block: usize,
    params: Params,
    tempo: f32,

    in_gain: f32,
    in_phase: bool,
    input_mode: usize,
    in_hp: StereoBiquad,
    in_lp: StereoBiquad,
    layout: usize,

    pitch: Pitch,
    gate: Gate,
    wah: Wah,
    autowah: AutoWah,
    comp: Comp,
    drive_a: Drive,
    drive_b: Drive,
    amp_a: Amp,
    amp_b: Amp,
    cab_a: Cab,
    cab_b: Cab,
    lofi: LoFi,
    modfx: ModFx,
    delay: Delay,
    reverb: Reverb,
    eq: Eq,
    tape: Tape,
    master: Master,

    os_up_l: Oversampler,
    os_up_r: Oversampler,
    os_dn_a_l: Oversampler,
    os_dn_a_r: Oversampler,
    os_dn_b_l: Oversampler,
    os_dn_b_r: Oversampler,
    os_factor: usize,

    hi_in_l: Vec<f32>,
    hi_in_r: Vec<f32>,
    hi_a_l: Vec<f32>,
    hi_a_r: Vec<f32>,
    hi_b_l: Vec<f32>,
    hi_b_r: Vec<f32>,
    base_a_l: Vec<f32>,
    base_a_r: Vec<f32>,
    base_b_l: Vec<f32>,
    base_b_r: Vec<f32>,

    last_peak: f32,
    active: bool,
}

impl Engine {
    /// Create an engine with factory defaults. Call [`Engine::prepare`] before audio.
    pub fn new() -> Self {
        let mb = 512;
        let hi = mb * 8 + 16;
        Self {
            sr: crate::DEFAULT_SAMPLE_RATE,
            max_block: mb,
            params: Params::new(),
            tempo: 120.0,
            in_gain: 1.0,
            in_phase: false,
            input_mode: 0,
            in_hp: StereoBiquad::new(),
            in_lp: StereoBiquad::new(),
            layout: 0,
            pitch: Pitch::new(),
            gate: Gate::new(),
            wah: Wah::new(),
            autowah: AutoWah::new(),
            comp: Comp::new(),
            drive_a: Drive::new(DriveSlot::A),
            drive_b: Drive::new(DriveSlot::B),
            amp_a: Amp::new(AmpSlot::A),
            amp_b: Amp::new(AmpSlot::B),
            cab_a: Cab::new(CabSlot::A),
            cab_b: Cab::new(CabSlot::B),
            lofi: LoFi::new(),
            modfx: ModFx::new(),
            delay: Delay::new(),
            reverb: Reverb::new(),
            eq: Eq::new(),
            tape: Tape::new(),
            master: Master::new(),
            os_up_l: Oversampler::new(mb),
            os_up_r: Oversampler::new(mb),
            os_dn_a_l: Oversampler::new(mb),
            os_dn_a_r: Oversampler::new(mb),
            os_dn_b_l: Oversampler::new(mb),
            os_dn_b_r: Oversampler::new(mb),
            os_factor: 4,
            hi_in_l: vec![0.0; hi],
            hi_in_r: vec![0.0; hi],
            hi_a_l: vec![0.0; hi],
            hi_a_r: vec![0.0; hi],
            hi_b_l: vec![0.0; hi],
            hi_b_r: vec![0.0; hi],
            base_a_l: vec![0.0; mb],
            base_a_r: vec![0.0; mb],
            base_b_l: vec![0.0; mb],
            base_b_r: vec![0.0; mb],
            last_peak: 0.0,
            active: false,
        }
    }

    /// Prepare for a host sample rate and block size. Allocates; call from the
    /// setup thread only.
    pub fn prepare(&mut self, ctx: &PrepareCtx) {
        self.sr = ctx.sample_rate.max(8_000.0);
        self.max_block = ctx.max_block.clamp(1, MAX_BLOCK_SIZE);
        let hi = self.max_block * 8 + 16;

        // The oversamplers hold their own scratch buffers and cap at the block
        // size they were built for. Rebuild them for the host's real block;
        // otherwise every block above 512 samples would be truncated.
        self.os_up_l = Oversampler::new(self.max_block);
        self.os_up_r = Oversampler::new(self.max_block);
        self.os_dn_a_l = Oversampler::new(self.max_block);
        self.os_dn_a_r = Oversampler::new(self.max_block);
        self.os_dn_b_l = Oversampler::new(self.max_block);
        self.os_dn_b_r = Oversampler::new(self.max_block);

        self.hi_in_l.resize(hi, 0.0);
        self.hi_in_r.resize(hi, 0.0);
        self.hi_a_l.resize(hi, 0.0);
        self.hi_a_r.resize(hi, 0.0);
        self.hi_b_l.resize(hi, 0.0);
        self.hi_b_r.resize(hi, 0.0);
        for v in [
            &mut self.base_a_l,
            &mut self.base_a_r,
            &mut self.base_b_l,
            &mut self.base_b_r,
        ] {
            v.resize(self.max_block, 0.0);
        }

        self.pitch.prepare(self.sr, self.max_block);
        self.gate.prepare(self.sr, self.max_block);
        self.wah.prepare(self.sr, self.max_block);
        self.autowah.prepare(self.sr, self.max_block);
        self.comp.prepare(self.sr, self.max_block);
        self.cab_a.prepare(self.sr, self.max_block);
        self.cab_b.prepare(self.sr, self.max_block);
        self.lofi.prepare(self.sr, self.max_block);
        self.modfx.prepare(self.sr, self.max_block);
        self.delay.prepare(self.sr, self.max_block);
        self.reverb.prepare(self.sr, self.max_block);
        self.eq.prepare(self.sr, self.max_block);
        self.tape.prepare(self.sr, self.max_block);
        self.master.prepare(self.sr, self.max_block);

        self.configure_oversampling();
        let p = self.params;
        self.set_params(&p);
        self.reset();
        self.active = true;
    }

    fn set_os_factor_on_all(&mut self, f: usize) {
        for os in [
            &mut self.os_up_l,
            &mut self.os_up_r,
            &mut self.os_dn_a_l,
            &mut self.os_dn_a_r,
            &mut self.os_dn_b_l,
            &mut self.os_dn_b_r,
        ] {
            os.set_factor(f);
        }
    }

    fn configure_oversampling(&mut self) {
        let f = self.os_factor;
        self.set_os_factor_on_all(f);
        let hi_sr = self.sr * f as f32;
        let mb = self.max_block * f;
        self.drive_a.prepare(hi_sr, mb);
        self.drive_b.prepare(hi_sr, mb);
        self.amp_a.prepare(hi_sr, mb);
        self.amp_b.prepare(hi_sr, mb);
    }

    /// Clear every delay line and filter state (transport stop, preset change).
    pub fn reset(&mut self) {
        self.pitch.reset();
        self.gate.reset();
        self.wah.reset();
        self.autowah.reset();
        self.comp.reset();
        self.drive_a.reset();
        self.drive_b.reset();
        self.amp_a.reset();
        self.amp_b.reset();
        self.cab_a.reset();
        self.cab_b.reset();
        self.lofi.reset();
        self.modfx.reset();
        self.delay.reset();
        self.reverb.reset();
        self.eq.reset();
        self.tape.reset();
        self.master.reset();
        self.set_os_factor_on_all(self.os_factor);
        self.last_peak = 0.0;
    }

    /// Host tempo in BPM (used by tempo-synced modulation and delay).
    pub fn set_tempo(&mut self, bpm: f32) {
        self.tempo = bpm.clamp(20.0, 300.0);
        self.modfx.set_tempo(self.tempo);
        self.delay.set_tempo(self.tempo);
    }

    /// Host tempo currently in use.
    pub fn tempo(&self) -> f32 {
        self.tempo
    }

    /// Current parameter snapshot.
    pub fn params(&self) -> &Params {
        &self.params
    }

    /// Apply a new parameter snapshot. Real-time safe except when the
    /// oversampling quality changes (which re-prepares the valve section).
    pub fn set_params(&mut self, p: &Params) {
        let want = match p.choice(params::ENG_OS) {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => 8,
        };
        if want != self.os_factor {
            self.os_factor = want;
            self.configure_oversampling();
        }
        self.params = *p;
        self.in_gain = db_to_gain(p.get(params::IN_TRIM));
        self.in_phase = p.on(params::IN_PHASE);
        self.input_mode = p.choice(params::ENG_INPUT);
        self.in_hp
            .set(biquad::highpass(self.sr, p.get(params::IN_HPF), 0.707));
        self.in_lp
            .set(biquad::lowpass(self.sr, p.get(params::IN_LPF), 0.707));
        self.layout = p.choice(params::ROUTE_LAYOUT).min(3);

        self.pitch.update(p);
        self.gate.update(p);
        self.wah.update(p);
        self.autowah.update(p);
        self.comp.update(p);
        self.drive_a.update(p);
        self.drive_b.update(p);
        self.amp_a.update(p);
        self.amp_b.update(p);
        self.cab_a.update(p);
        self.cab_b.update(p);
        self.lofi.update(p);
        self.modfx.update(p);
        self.delay.update(p);
        self.reverb.update(p);
        self.eq.update(p);
        self.tape.update(p);
        self.master.update(p);
    }

    /// Apply a factory preset.
    pub fn apply_preset(&mut self, preset: &Preset) -> Result<(), String> {
        let mut p = Params::new();
        preset.apply(&mut p)?;
        self.set_params(&p);
        self.reset();
        Ok(())
    }

    /// Load a user impulse response into cab A or B.
    pub fn load_user_ir(&mut self, slot: usize, ir: &[f32]) -> Result<(), String> {
        if slot == 0 {
            self.cab_a.load_ir(ir)
        } else {
            self.cab_b.load_ir(ir)
        }
    }

    /// Latency in samples at the host rate.
    pub fn latency(&self) -> u32 {
        self.os_up_l.latency() as u32
    }

    /// Latency (base-rate samples) for an `ENG_OS` choice, without mutating or
    /// touching a live engine. Real-time safe and suitable for the host's
    /// `getLatencySamples` from any thread.
    pub fn latency_for_os_choice(choice: usize) -> u32 {
        let factor = match choice {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => 8,
        };
        crate::dsp::oversample::Oversampler::latency_for_factor(factor) as u32
    }

    /// Engine description.
    pub fn info(&self) -> EngineInfo {
        EngineInfo {
            name: "AmpForge",
            version: env!("CARGO_PKG_VERSION"),
            parameters: params::PARAM_COUNT,
            latency: self.latency(),
            oversampling: self.os_factor,
            sample_rate: self.sr,
        }
    }

    /// Peak output level of the last block.
    pub fn output_peak(&self) -> f32 {
        self.last_peak
    }

    /// Compressor gain reduction in dB (<= 0).
    pub fn comp_reduction_db(&self) -> f32 {
        self.comp.reduction_db()
    }

    /// Limiter gain reduction in dB (<= 0).
    pub fn limiter_reduction_db(&self) -> f32 {
        self.master.limiter_reduction_db()
    }

    /// Deepest limiter gain reduction since the last reset, in dB (<= 0).
    pub fn limiter_min_reduction_db(&self) -> f32 {
        self.master.limiter_min_reduction_db()
    }

    /// Start a new limiter-minimum observation window.
    pub fn reset_limiter_min(&mut self) {
        self.master.reset_limiter_min();
    }

    /// Process one stereo block in place.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len()).min(self.max_block);
        if n == 0 {
            return;
        }

        // ---- input trim, phase, filters, input mode ----
        {
            let g = if self.in_phase { -self.in_gain } else { self.in_gain };
            let mode = self.input_mode;
            let hp = &mut self.in_hp;
            let lp = &mut self.in_lp;
            for i in 0..n {
                let mut a = l[i] * g;
                let mut b = r[i] * g;
                match mode {
                    1 => b = a,
                    2 => {
                        let m = (a + b) * 0.5;
                        a = m;
                        b = m;
                    }
                    _ => {}
                }
                let (x, y) = hp.process(a, b);
                let (x, y) = lp.process(x, y);
                l[i] = x;
                r[i] = y;
            }
        }

        // ---- pitch, gate, wah, auto-wah, compressor (base rate) ----
        self.pitch.process(&mut l[..n], &mut r[..n]);
        self.gate.process(&mut l[..n], &mut r[..n]);
        self.wah.process(&mut l[..n], &mut r[..n]);
        self.autowah.process(&mut l[..n], &mut r[..n]);
        self.comp.process(&mut l[..n], &mut r[..n]);

        // ---- valve domain, oversampled ----
        let hi_n = self.os_up_l.upsample(&l[..n], &mut self.hi_in_l);
        self.os_up_r.upsample(&r[..n], &mut self.hi_in_r);
        self.hi_a_l[..hi_n].copy_from_slice(&self.hi_in_l[..hi_n]);
        self.hi_a_r[..hi_n].copy_from_slice(&self.hi_in_r[..hi_n]);
        self.hi_b_l[..hi_n].copy_from_slice(&self.hi_in_l[..hi_n]);
        self.hi_b_r[..hi_n].copy_from_slice(&self.hi_in_r[..hi_n]);

        match self.layout {
            // Single A
            0 => {
                self.drive_a.process(&mut self.hi_a_l[..hi_n], &mut self.hi_a_r[..hi_n]);
                self.amp_a.process(&mut self.hi_a_l[..hi_n], &mut self.hi_a_r[..hi_n]);
            }
            // Single B
            1 => {
                self.drive_b.process(&mut self.hi_b_l[..hi_n], &mut self.hi_b_r[..hi_n]);
                self.amp_b.process(&mut self.hi_b_l[..hi_n], &mut self.hi_b_r[..hi_n]);
            }
            // Series A > B
            2 => {
                self.drive_a.process(&mut self.hi_a_l[..hi_n], &mut self.hi_a_r[..hi_n]);
                self.amp_a.process(&mut self.hi_a_l[..hi_n], &mut self.hi_a_r[..hi_n]);
                self.hi_b_l[..hi_n].copy_from_slice(&self.hi_a_l[..hi_n]);
                self.hi_b_r[..hi_n].copy_from_slice(&self.hi_a_r[..hi_n]);
                self.drive_b.process(&mut self.hi_b_l[..hi_n], &mut self.hi_b_r[..hi_n]);
                self.amp_b.process(&mut self.hi_b_l[..hi_n], &mut self.hi_b_r[..hi_n]);
            }
            // Parallel A + B
            _ => {
                self.drive_a.process(&mut self.hi_a_l[..hi_n], &mut self.hi_a_r[..hi_n]);
                self.amp_a.process(&mut self.hi_a_l[..hi_n], &mut self.hi_a_r[..hi_n]);
                self.drive_b.process(&mut self.hi_b_l[..hi_n], &mut self.hi_b_r[..hi_n]);
                self.amp_b.process(&mut self.hi_b_l[..hi_n], &mut self.hi_b_r[..hi_n]);
            }
        }

        // ---- back to base rate ----
        self.os_dn_a_l
            .downsample(&self.hi_a_l[..hi_n], &mut self.base_a_l[..n]);
        self.os_dn_a_r
            .downsample(&self.hi_a_r[..hi_n], &mut self.base_a_r[..n]);
        self.os_dn_b_l
            .downsample(&self.hi_b_l[..hi_n], &mut self.base_b_l[..n]);
        self.os_dn_b_r
            .downsample(&self.hi_b_r[..hi_n], &mut self.base_b_r[..n]);

        // ---- cabinets ----
        match self.layout {
            0 => self
                .cab_a
                .process(&mut self.base_a_l[..n], &mut self.base_a_r[..n]),
            1 | 2 => self
                .cab_b
                .process(&mut self.base_b_l[..n], &mut self.base_b_r[..n]),
            _ => {
                self.cab_a
                    .process(&mut self.base_a_l[..n], &mut self.base_a_r[..n]);
                self.cab_b
                    .process(&mut self.base_b_l[..n], &mut self.base_b_r[..n]);
            }
        }

        // ---- amp blend ----
        match self.layout {
            0 => {
                l[..n].copy_from_slice(&self.base_a_l[..n]);
                r[..n].copy_from_slice(&self.base_a_r[..n]);
            }
            1 | 2 => {
                l[..n].copy_from_slice(&self.base_b_l[..n]);
                r[..n].copy_from_slice(&self.base_b_r[..n]);
            }
            _ => {
                let blend = self.params.get(params::ROUTE_BLEND) / 100.0;
                let b_phase = if self.params.on(params::ROUTE_B_PHASE) {
                    -1.0
                } else {
                    1.0
                };
                // Equal-power blend keeps the perceived level constant.
                let a_gain = (1.0 - blend).sqrt();
                let b_gain = blend.sqrt() * b_phase;
                for i in 0..n {
                    l[i] = self.base_a_l[i] * a_gain + self.base_b_l[i] * b_gain;
                    r[i] = self.base_a_r[i] * a_gain + self.base_b_r[i] * b_gain;
                }
            }
        }

        // ---- post effects (base rate) ----
        self.lofi.process(&mut l[..n], &mut r[..n]);
        self.modfx.process(&mut l[..n], &mut r[..n]);
        self.delay.process(&mut l[..n], &mut r[..n]);
        self.reverb.process(&mut l[..n], &mut r[..n]);
        self.eq.process(&mut l[..n], &mut r[..n]);
        self.tape.process(&mut l[..n], &mut r[..n]);
        self.master.process(&mut l[..n], &mut r[..n]);

        let mut peak = 0.0f32;
        for i in 0..n {
            if !l[i].is_finite() {
                l[i] = 0.0;
            }
            if !r[i].is_finite() {
                r[i] = 0.0;
            }
            peak = peak.max(l[i].abs()).max(r[i].abs());
        }
        self.last_peak = peak;
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> PrepareCtx {
        PrepareCtx {
            sample_rate: 48_000.0,
            max_block: 256,
        }
    }

    #[test]
    fn engine_is_finite_with_everything_on() {
        let mut e = Engine::new();
        e.prepare(&ctx());
        let mut p = Params::new();
        for id in 0..params::PARAM_COUNT as u32 {
            let info = params::info(id);
            if matches!(info.curve, params::Curve::Bool) {
                p.set(id, 1.0);
            }
        }
        p.set(params::ROUTE_LAYOUT, 3.0);
        p.set(params::AMP_B_ON, 1.0);
        e.set_params(&p);
        let mut l = vec![0.0f32; 256];
        let mut r = vec![0.0f32; 256];
        for block in 0..64 {
            for i in 0..256 {
                let t = (block * 256 + i) as f32 / 48_000.0;
                l[i] = (t * 220.0 * core::f32::consts::TAU).sin() * 0.3;
                r[i] = l[i];
            }
            e.process(&mut l, &mut r);
            assert!(l.iter().all(|v| v.is_finite()));
            assert!(r.iter().all(|v| v.is_finite()));
            assert!(e.output_peak() < 4.0, "runaway output {}", e.output_peak());
        }
    }

    #[test]
    fn default_engine_makes_sound() {
        let mut e = Engine::new();
        e.prepare(&ctx());
        let mut p = Params::new();
        p.set(params::IN_TRIM, 0.0);
        p.set(params::AMP_A_GAIN, 6.0);
        p.set(params::AMP_A_MASTER, 6.0);
        e.set_params(&p);
        let mut l = vec![0.0f32; 256];
        let mut r = vec![0.0f32; 256];
        let mut energy = 0.0f32;
        for block in 0..80 {
            for i in 0..256 {
                let t = (block * 256 + i) as f32 / 48_000.0;
                l[i] = (t * 330.0 * core::f32::consts::TAU).sin() * 0.2;
                r[i] = l[i];
            }
            e.process(&mut l, &mut r);
            if block > 40 {
                energy += l.iter().map(|v| v * v).sum::<f32>();
            }
        }
        assert!(energy > 0.01, "engine output silent: {energy}");
    }

    #[test]
    fn silence_in_silence_out() {
        let mut e = Engine::new();
        e.prepare(&ctx());
        let mut l = vec![0.0f32; 256];
        let mut r = vec![0.0f32; 256];
        for _ in 0..10 {
            e.process(&mut l, &mut r);
        }
        if let Some((i, v)) = l.iter().enumerate().find(|(_, v)| **v != 0.0) {
            panic!("silence leaked at sample {i}: {v} (nan={}, finite={})", v.is_nan(), v.is_finite());
        }
        assert!(r.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn oversampling_change_is_safe() {
        let mut e = Engine::new();
        e.prepare(&ctx());
        let mut l = vec![0.1f32; 128];
        let mut r = vec![0.1f32; 128];
        for q in [0.0, 1.0, 2.0, 3.0, 1.0] {
            let mut p = Params::new();
            p.set(params::ENG_OS, q);
            e.set_params(&p);
            e.process(&mut l, &mut r);
            assert!(l.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn every_preset_renders() {
        let mut e = Engine::new();
        e.prepare(&ctx());
        for preset in crate::preset::presets() {
            e.apply_preset(preset)
                .unwrap_or_else(|err| panic!("{}: {err}", preset.name));
            let mut l = vec![0.0f32; 128];
            let mut r = vec![0.0f32; 128];
            for block in 0..6 {
                for i in 0..128 {
                    let t = (block * 128 + i) as f32 / 48_000.0;
                    l[i] = (t * 196.0 * core::f32::consts::TAU).sin() * 0.25;
                    r[i] = l[i];
                }
                e.process(&mut l, &mut r);
                assert!(
                    l.iter().chain(r.iter()).all(|v| v.is_finite()),
                    "preset {} produced non-finite output",
                    preset.name
                );
            }
        }
    }
}

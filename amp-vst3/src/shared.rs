//! State shared between the audio processor and the edit controller.
//!
//! The two halves of a VST3 plug-in live on different threads, so every shared
//! value is a lock-free atomic: parameter plain values as `f32` bits, plus a
//! change counter the audio thread polls once per block. Nothing here
//! allocates or blocks, so it is safe to touch from the real-time thread.

#![allow(dead_code)]

use core::ffi::c_void;
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering};

use amp_core::params::{self, Params, PARAM_COUNT};

use crate::stream;

/// Host state blob magic.
pub const STATE_MAGIC: [u8; 4] = *b"AFST";
/// Host state blob version.
pub const STATE_VERSION: u32 = 2;

/// Fields shared by the processor and the controller.
pub struct Shared {
    values: [AtomicU32; PARAM_COUNT],
    /// Incremented on every parameter write; the processor compares snapshots.
    pub generation: AtomicU32,
    /// Index of the last selected factory program, or -1.
    pub program: AtomicI32,
    /// Host tempo in BPM (f32 bits).
    pub tempo: AtomicU32,
    /// Host sample rate (f32 bits) as last reported by the processor.
    pub sample_rate: AtomicU32,
    /// Latency the component last reported, in samples.
    pub reported_latency: AtomicU32,
    /// Set when the controller changed the oversampling factor.
    pub latency_dirty: AtomicU32,
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

impl Shared {
    /// Create the shared block at factory defaults.
    pub fn new() -> Self {
        let p = Params::new();
        Self {
            values: core::array::from_fn(|i| AtomicU32::new(p.v[i].to_bits())),
            generation: AtomicU32::new(1),
            program: AtomicI32::new(-1),
            tempo: AtomicU32::new(120.0f32.to_bits()),
            sample_rate: AtomicU32::new((amp_core::DEFAULT_SAMPLE_RATE as f32).to_bits()),
            reported_latency: AtomicU32::new(0),
            latency_dirty: AtomicU32::new(0),
        }
    }

    /// Plain value of `id`.
    #[inline]
    pub fn get(&self, id: u32) -> f32 {
        f32::from_bits(self.values[id as usize].load(Ordering::Relaxed))
    }

    /// Current generation counter.
    #[inline]
    pub fn generation(&self) -> u32 {
        self.generation.load(Ordering::Acquire)
    }

    /// Store a plain value (clamped and snapped by the table).
    pub fn set(&self, id: u32, plain: f32) {
        let v = params::snap(id, plain);
        self.values[id as usize].store(v.to_bits(), Ordering::Release);
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Store a normalised (0..1) value.
    pub fn set_norm(&self, id: u32, normalized: f32) {
        self.set(id, params::to_plain(id, normalized.clamp(0.0, 1.0)));
    }

    /// Normalised value of `id`.
    pub fn get_norm(&self, id: u32) -> f32 {
        params::to_normalized(id, self.get(id))
    }

    /// Read the whole parameter set into `out`.
    pub fn snapshot(&self, out: &mut Params) {
        for (i, slot) in self.values.iter().enumerate() {
            out.v[i] = f32::from_bits(slot.load(Ordering::Relaxed));
        }
    }

    /// Replace every parameter.
    pub fn store_all(&self, p: &Params) {
        for (i, slot) in self.values.iter().enumerate() {
            slot.store(p.v[i].to_bits(), Ordering::Release);
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Copy every value out, plain.
    pub fn all(&self) -> [f32; PARAM_COUNT] {
        let mut v = [0.0f32; PARAM_COUNT];
        for (i, slot) in self.values.iter().enumerate() {
            v[i] = f32::from_bits(slot.load(Ordering::Relaxed));
        }
        v
    }

    /// `true` when the value equals the factory default.
    pub fn is_default(&self, id: u32) -> bool {
        (self.get(id) - params::info(id).default).abs() < 1e-6
    }

    /// Number of parameters that differ from their defaults.
    pub fn edited_count(&self) -> usize {
        (0..PARAM_COUNT as u32)
            .filter(|id| !self.is_default(*id))
            .count()
    }
}

/// Write a component/controller state blob.
pub unsafe fn save_state(shared: &Shared, stream_ptr: *mut c_void) -> bool {
    if stream_ptr.is_null() {
        return false;
    }
    if !stream::write_all(stream_ptr, &STATE_MAGIC) {
        return false;
    }
    if !stream::write_u32(stream_ptr, STATE_VERSION) {
        return false;
    }
    if !stream::write_u32(stream_ptr, PARAM_COUNT as u32) {
        return false;
    }
    for id in 0..PARAM_COUNT as u32 {
        if !stream::write_u32(stream_ptr, shared.get(id).to_bits()) {
            return false;
        }
    }
    // Program name (empty when the user edited a factory program).
    let name = shared
        .program
        .load(Ordering::Relaxed)
        .try_into()
        .ok()
        .and_then(|i: usize| amp_core::preset::presets().get(i))
        .map(|p| p.name)
        .unwrap_or("");
    let bytes = name.as_bytes();
    if !stream::write_u32(stream_ptr, bytes.len() as u32) {
        return false;
    }
    stream::write_all(stream_ptr, bytes)
}

/// Read a component/controller state blob.
pub unsafe fn load_state(shared: &Shared, stream_ptr: *mut c_void) -> bool {
    if stream_ptr.is_null() {
        return false;
    }
    let mut magic = [0u8; 4];
    if !stream::read_exact(stream_ptr, &mut magic) || magic != STATE_MAGIC {
        return false;
    }
    let Some(version) = stream::read_u32(stream_ptr) else {
        return false;
    };
    if version == 0 || version > STATE_VERSION {
        return false;
    }
    let Some(count) = stream::read_u32(stream_ptr) else {
        return false;
    };
    let n = count.min(PARAM_COUNT as u32);
    for id in 0..n {
        match stream::read_u32(stream_ptr) {
            Some(bits) => {
                let v = f32::from_bits(bits);
                shared.values[id as usize].store(params::snap(id, v).to_bits(), Ordering::Release);
            }
            None => return false,
        }
    }
    // Skip any parameters written by a newer version.
    for _ in n..count {
        if stream::read_u32(stream_ptr).is_none() {
            return false;
        }
    }
    let _ = stream::read_u32(stream_ptr).and_then(|len| {
        let mut name = vec![0u8; len.min(256) as usize];
        if stream::read_exact(stream_ptr, &mut name) {
            let s = String::from_utf8_lossy(&name).to_string();
            let idx = amp_core::preset::presets().iter().position(|p| p.name == s);
            shared.program.store(idx.map(|i| i as i32).unwrap_or(-1), Ordering::Relaxed);
        }
        Some(())
    });
    shared.generation.fetch_add(1, Ordering::AcqRel);
    true
}

/// Encode a preset as the text payload of `IProgramListData::getProgramData`.
pub fn preset_text(name: &str, p: &Params) -> Vec<u8> {
    let mut out = String::with_capacity(2048);
    out.push_str("AFPRESET 1\n");
    out.push_str("NAME=");
    out.push_str(name);
    out.push('\n');
    for id in 0..PARAM_COUNT as u32 {
        let info = params::info(id);
        let v = p.v[id as usize];
        if (v - info.default).abs() < 1e-9 {
            continue;
        }
        out.push_str(info.name);
        out.push('=');
        // Plain value with enough digits to round-trip a float exactly.
        out.push_str(&format!("{v:.6}"));
        out.push('\n');
    }
    out.into_bytes()
}

/// Decode a preset text payload. Unknown lines are ignored.
pub fn parse_preset_text(text: &[u8]) -> Option<(String, Params)> {
    let s = core::str::from_utf8(text).ok()?;
    let mut lines = s.lines();
    if lines.next()?.trim() != "AFPRESET 1" {
        return None;
    }
    let mut name = String::new();
    let mut p = Params::new();
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (k, v) = line.split_once('=')?;
        if k == "NAME" {
            name = v.to_string();
            continue;
        }
        let id = params::by_name(k)?;
        let plain: f32 = v.trim().parse().ok()?;
        p.set(id, plain);
    }
    Some((name, p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::MemoryStream;

    #[test]
    fn state_round_trips_through_a_stream() {
        let shared = Shared::new();
        shared.set(params::AMP_A_GAIN, 7.5);
        shared.set(params::REV_ON, 1.0);
        shared.program.store(3, Ordering::Relaxed);
        let mut s = MemoryStream::new();
        unsafe {
            assert!(save_state(&shared, s.as_ptr()));
            assert!(stream::seek(s.as_ptr(), 0, stream::K_SEEK_SET));
        }
        let back = Shared::new();
        unsafe {
            assert!(load_state(&back, s.as_ptr()));
        }
        assert!((back.get(params::AMP_A_GAIN) - 7.5).abs() < 1e-5);
        assert_eq!(back.get(params::REV_ON), 1.0);
        assert_eq!(back.program.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn rejects_foreign_state() {
        let shared = Shared::new();
        let mut s = MemoryStream::from_bytes(b"NOPE\x01\x00\x00\x00".to_vec());
        unsafe {
            assert!(!load_state(&shared, s.as_ptr()));
        }
    }

    #[test]
    fn preset_text_round_trips() {
        let mut p = Params::new();
        p.set(params::AMP_A_GAIN, 8.25);
        p.set(params::CAB_A_MODEL, 3.0);
        let text = preset_text("Test Crunch", &p);
        let (name, back) = parse_preset_text(&text).unwrap();
        assert_eq!(name, "Test Crunch");
        assert!((back.get(params::AMP_A_GAIN) - 8.25).abs() < 1e-5);
        assert_eq!(back.get(params::CAB_A_MODEL), 3.0);
        assert!((back.get(params::AMP_A_MASTER) - params::info(params::AMP_A_MASTER).default).abs() < 1e-6);
    }

    #[test]
    fn generation_tracks_edits() {
        let s = Shared::new();
        let g = s.generation();
        s.set(params::AMP_A_GAIN, 3.0);
        assert_ne!(s.generation(), g);
        assert_eq!(s.program.load(Ordering::Relaxed), -1);
    }
}

//! Speaker, cabinet and microphone data.
//!
//! Each cabinet is described as a handful of mechanical resonances: the box
//! tuning, the cone's fundamental, the surround, cone-breakup modes and the
//! dust-cap. The microphone section adds the colouration a real mic brings
//! (presence lift, proximity, high-frequency roll-off).
//!
//! ## Owner
//! Owned by the **Cabs** work stream.

use super::biquad::{self, Biquad};
use super::ir::{Mode, tilt};
use super::math::db_to_gain;

/// Static description of a cabinet.
pub struct CabSpec {
    /// Mechanical resonances of the cab/speaker.
    pub modes: &'static [Mode],
    /// Amount of noise excitation in the IR (`0..1`).
    pub noise: f32,
    /// Cone/coil high-frequency roll-off in Hz.
    pub lp: f32,
}

const M_DELUXE: &[Mode] = &[
    Mode::new(102.0, 1.3, 3.0, 70.0),
    Mode::new(196.0, 1.0, -1.0, 55.0),
    Mode::new(420.0, 1.4, -4.0, 40.0),
    Mode::new(880.0, 1.8, -2.0, 30.0),
    Mode::new(1650.0, 2.0, 1.5, 22.0),
    Mode::new(2800.0, 1.6, -2.5, 16.0),
    Mode::new(4200.0, 1.2, -7.0, 10.0),
];

const M_BLUE: &[Mode] = &[
    Mode::new(96.0, 1.4, 2.0, 68.0),
    Mode::new(210.0, 1.1, -1.5, 50.0),
    Mode::new(520.0, 1.5, -3.0, 38.0),
    Mode::new(1150.0, 1.9, -1.0, 28.0),
    Mode::new(2100.0, 2.2, 2.5, 20.0),
    Mode::new(3300.0, 1.8, -1.0, 14.0),
    Mode::new(4800.0, 1.4, -5.0, 9.0),
];

const M_2X12_GB: &[Mode] = &[
    Mode::new(84.0, 1.2, 3.5, 80.0),
    Mode::new(168.0, 1.1, -0.5, 60.0),
    Mode::new(380.0, 1.5, -4.5, 45.0),
    Mode::new(760.0, 2.0, 0.5, 34.0),
    Mode::new(1450.0, 2.4, 1.5, 24.0),
    Mode::new(2450.0, 1.9, -2.0, 16.0),
    Mode::new(3900.0, 1.3, -8.0, 10.0),
];

const M_4X12_GB: &[Mode] = &[
    Mode::new(80.0, 1.15, 4.0, 90.0),
    Mode::new(158.0, 1.05, 0.5, 70.0),
    Mode::new(365.0, 1.4, -3.5, 52.0),
    Mode::new(720.0, 1.9, 1.0, 38.0),
    Mode::new(1380.0, 2.2, 1.0, 27.0),
    Mode::new(2380.0, 1.8, -2.5, 18.0),
    Mode::new(3700.0, 1.25, -8.0, 11.0),
];

const M_V30: &[Mode] = &[
    Mode::new(88.0, 1.25, 4.0, 85.0),
    Mode::new(176.0, 1.1, 0.0, 66.0),
    Mode::new(410.0, 1.5, -3.0, 50.0),
    Mode::new(880.0, 2.1, 3.0, 36.0),
    Mode::new(1600.0, 2.4, 2.0, 25.0),
    Mode::new(2700.0, 1.9, -2.0, 17.0),
    Mode::new(4100.0, 1.3, -7.5, 10.0),
];

const M_T75: &[Mode] = &[
    Mode::new(78.0, 1.3, 4.5, 92.0),
    Mode::new(160.0, 1.1, 0.5, 68.0),
    Mode::new(340.0, 1.5, -2.5, 50.0),
    Mode::new(700.0, 2.0, -1.0, 36.0),
    Mode::new(1500.0, 2.5, 2.5, 25.0),
    Mode::new(2600.0, 2.0, -1.0, 17.0),
    Mode::new(4400.0, 1.4, -6.0, 10.0),
];

const M_CREAM: &[Mode] = &[
    Mode::new(86.0, 1.2, 3.5, 84.0),
    Mode::new(172.0, 1.1, 0.0, 64.0),
    Mode::new(395.0, 1.45, -3.5, 48.0),
    Mode::new(800.0, 1.9, 1.0, 35.0),
    Mode::new(1520.0, 2.3, 1.5, 24.0),
    Mode::new(2500.0, 1.8, -1.5, 17.0),
    Mode::new(3900.0, 1.3, -7.0, 10.0),
];

const M_ALNICO_2X12: &[Mode] = &[
    Mode::new(92.0, 1.35, 2.5, 74.0),
    Mode::new(205.0, 1.05, -0.5, 56.0),
    Mode::new(475.0, 1.4, -3.0, 42.0),
    Mode::new(1080.0, 1.8, 0.0, 30.0),
    Mode::new(1950.0, 2.1, 2.0, 21.0),
    Mode::new(3100.0, 1.7, -1.5, 14.0),
    Mode::new(4700.0, 1.3, -6.0, 9.0),
];

const M_4X10: &[Mode] = &[
    Mode::new(112.0, 1.5, 2.0, 60.0),
    Mode::new(240.0, 1.15, -1.0, 45.0),
    Mode::new(520.0, 1.5, -3.5, 34.0),
    Mode::new(1150.0, 2.0, 0.0, 25.0),
    Mode::new(2200.0, 2.3, 2.0, 17.0),
    Mode::new(3400.0, 1.8, -2.0, 12.0),
    Mode::new(5200.0, 1.4, -5.0, 8.0),
];

const M_1X10: &[Mode] = &[
    Mode::new(128.0, 1.6, 1.5, 52.0),
    Mode::new(268.0, 1.2, 0.0, 40.0),
    Mode::new(560.0, 1.55, -3.0, 30.0),
    Mode::new(1200.0, 2.0, 1.0, 22.0),
    Mode::new(2300.0, 2.2, 1.5, 15.0),
    Mode::new(3600.0, 1.7, -3.0, 10.0),
];

const M_1X15: &[Mode] = &[
    Mode::new(58.0, 1.2, 4.5, 110.0),
    Mode::new(118.0, 1.0, 1.0, 85.0),
    Mode::new(280.0, 1.4, -3.0, 62.0),
    Mode::new(620.0, 1.8, -2.0, 44.0),
    Mode::new(1250.0, 2.1, -1.0, 30.0),
    Mode::new(2200.0, 1.8, -3.0, 20.0),
    Mode::new(3400.0, 1.3, -9.0, 12.0),
];

const M_2X12_OPEN: &[Mode] = &[
    Mode::new(90.0, 1.3, 3.0, 78.0),
    Mode::new(180.0, 1.1, -0.5, 58.0),
    Mode::new(390.0, 1.45, -3.5, 44.0),
    Mode::new(820.0, 1.9, 0.5, 32.0),
    Mode::new(1600.0, 2.2, 1.5, 23.0),
    Mode::new(2650.0, 1.8, -2.0, 16.0),
    Mode::new(4050.0, 1.3, -7.0, 10.0),
];

const SPECS: [CabSpec; 12] = [
    CabSpec { modes: M_DELUXE, noise: 0.30, lp: 6200.0 },
    CabSpec { modes: M_BLUE, noise: 0.32, lp: 7000.0 },
    CabSpec { modes: M_2X12_GB, noise: 0.34, lp: 5600.0 },
    CabSpec { modes: M_4X12_GB, noise: 0.36, lp: 5200.0 },
    CabSpec { modes: M_V30, noise: 0.35, lp: 5400.0 },
    CabSpec { modes: M_T75, noise: 0.34, lp: 6000.0 },
    CabSpec { modes: M_CREAM, noise: 0.33, lp: 5500.0 },
    CabSpec { modes: M_ALNICO_2X12, noise: 0.31, lp: 6800.0 },
    CabSpec { modes: M_4X10, noise: 0.38, lp: 6500.0 },
    CabSpec { modes: M_1X10, noise: 0.40, lp: 6000.0 },
    CabSpec { modes: M_1X15, noise: 0.30, lp: 4200.0 },
    CabSpec { modes: M_2X12_OPEN, noise: 0.33, lp: 6000.0 },
];

/// Look up a cabinet description by index (wraps).
pub fn cab_spec(model: usize) -> &'static CabSpec {
    &SPECS[model % SPECS.len()]
}

/// Apply a microphone's transfer function to an IR.
///
/// `l` is a mono IR; the caller builds the second channel with a slightly
/// different position for width.
pub fn apply_mic(mic: usize, ir: &mut [f32], sr: f32) {
    // Every mic gets the cab's own cone roll-off first.
    let spec_lp = 6000.0;
    let mut b = Biquad::new();
    b.set(biquad::lowpass(sr, spec_lp, 0.7));
    for v in ir.iter_mut() {
        *v = b.process(*v);
    }

    let (hp, peak_f, peak_db, air_db, lp) = match mic % 8 {
        0 => (75.0, 5000.0, 4.5, -1.0, 9500.0),   // SM57
        1 => (85.0, 4000.0, 3.0, -2.0, 8500.0),   // SM58
        2 => (62.0, 4500.0, 3.5, 0.0, 11000.0),   // e906
        3 => (48.0, 3000.0, 2.0, 0.5, 10000.0),   // MD421
        4 => (40.0, 2500.0, 1.0, -3.5, 6000.0),   // R121 ribbon
        5 => (28.0, 8000.0, 1.5, 1.0, 16000.0),   // U87 condenser
        6 => (38.0, 2200.0, 0.5, -4.5, 5200.0),   // Coles 4038
        _ => (48.0, 4200.0, 1.0, -1.5, 8200.0),   // M160
    };

    b.set(biquad::highpass(sr, hp, 0.7));
    for v in ir.iter_mut() {
        *v = b.process(*v);
    }
    b.set(biquad::peaking(sr, peak_f, 1.1, peak_db));
    for v in ir.iter_mut() {
        *v = b.process(*v);
    }
    b.set(biquad::highshelf(sr, 7000.0, 0.7, air_db));
    for v in ir.iter_mut() {
        *v = b.process(*v);
    }
    b.set(biquad::lowpass(sr, lp, 0.75));
    for v in ir.iter_mut() {
        *v = b.process(*v);
    }
    tilt(ir, sr, 0.0);
    let _ = db_to_gain(0.0);
}

/// Microphone proximity boost in dB at `dist_cm` (used by the cab UI hints).
pub fn proximity_db(dist_cm: f32) -> f32 {
    let d = dist_cm.max(1.0);
    12.0 / d
}

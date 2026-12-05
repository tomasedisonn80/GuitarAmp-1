//! Speaker, cabinet and microphone data.
//!
//! Each cabinet is described by its mechanical resonances — box tuning, cone
//! fundamental, surround, cone-breakup modes, dust cap — plus how its top end
//! rolls off and how its stereo pair spreads. The microphone section adds the
//! colouration a real mic brings: proximity lift, presence peak, off-axis
//! darkening and a diaphragm roll-off. All of it is data, so the response is
//! synthesised at run time and no impulse-response files ship with the plug-in.
//!
//! ## Owner
//! Owned by the **Cabs** work stream.

use super::biquad::{self, Biquad};
use super::ir::{self, Mode};
use super::math::{db_to_gain, lerp, map_range};

/// Static description of a cabinet.
pub struct CabSpec {
    /// Mechanical resonances of the cab/speaker, low to high.
    pub modes: &'static [Mode],
    /// Amount of noise excitation (`0..1`): the cone's air.
    pub noise: f32,
    /// Cone/beam roll-off on axis at the centre of the cone, Hz.
    pub lp: f32,
    /// Roll-off at the edge of the cone, Hz (off-axis is always darker).
    pub edge_lp: f32,
    /// Open back: adds out-of-phase rear reflections.
    pub open_back: bool,
    /// Arrival difference between the stereo pair, ms.
    pub pair_ms: f32,
    /// Level difference between the stereo pair, dB.
    pub spread_db: f32,
    /// Overall voicing tilt, dB (positive = brighter).
    pub character_db: f32,
}

const M_DELUXE: &[Mode] = &[
    Mode::new(98.0, 1.25, 4.5, 85.0),
    Mode::new(192.0, 1.05, 0.5, 62.0),
    Mode::new(430.0, 1.45, -4.0, 44.0),
    Mode::new(910.0, 1.9, 0.5, 32.0),
    Mode::new(1720.0, 2.2, 2.5, 22.0),
    Mode::new(2900.0, 1.7, -2.0, 15.0),
    Mode::new(4300.0, 1.25, -7.5, 9.0),
];

const M_BLUE: &[Mode] = &[
    Mode::new(92.0, 1.35, 3.0, 80.0),
    Mode::new(205.0, 1.1, -0.5, 58.0),
    Mode::new(520.0, 1.5, -3.5, 42.0),
    Mode::new(1180.0, 2.0, 1.0, 30.0),
    Mode::new(2150.0, 2.3, 3.0, 21.0),
    Mode::new(3350.0, 1.8, -0.5, 14.0),
    Mode::new(4900.0, 1.35, -6.0, 8.0),
];

const M_2X12_GB: &[Mode] = &[
    Mode::new(84.0, 1.2, 3.5, 90.0),
    Mode::new(168.0, 1.05, 0.0, 66.0),
    Mode::new(380.0, 1.5, -4.5, 48.0),
    Mode::new(770.0, 2.0, 1.0, 35.0),
    Mode::new(1450.0, 2.35, 2.0, 24.0),
    Mode::new(2450.0, 1.9, -2.0, 16.0),
    Mode::new(3900.0, 1.3, -8.0, 10.0),
];

const M_4X12_GB: &[Mode] = &[
    Mode::new(78.0, 1.1, 5.0, 100.0),
    Mode::new(156.0, 1.0, 1.0, 74.0),
    Mode::new(360.0, 1.4, -3.0, 54.0),
    Mode::new(730.0, 1.85, 1.5, 40.0),
    Mode::new(1390.0, 2.2, 1.5, 28.0),
    Mode::new(2400.0, 1.8, -2.5, 18.0),
    Mode::new(3750.0, 1.25, -8.5, 11.0),
];

const M_V30: &[Mode] = &[
    Mode::new(86.0, 1.2, 4.0, 92.0),
    Mode::new(172.0, 1.05, 0.5, 70.0),
    Mode::new(405.0, 1.45, -2.5, 52.0),
    Mode::new(890.0, 2.0, 3.5, 38.0),
    Mode::new(1640.0, 2.3, 3.0, 27.0),
    Mode::new(2750.0, 1.85, -1.5, 18.0),
    Mode::new(4150.0, 1.3, -7.0, 10.0),
];

const M_T75: &[Mode] = &[
    Mode::new(76.0, 1.25, 5.0, 104.0),
    Mode::new(158.0, 1.05, 1.0, 72.0),
    Mode::new(335.0, 1.45, -2.0, 52.0),
    Mode::new(700.0, 1.95, -1.0, 38.0),
    Mode::new(1520.0, 2.45, 3.0, 26.0),
    Mode::new(2650.0, 1.95, -0.5, 18.0),
    Mode::new(4500.0, 1.35, -6.0, 10.0),
];

const M_CREAM: &[Mode] = &[
    Mode::new(82.0, 1.15, 4.5, 96.0),
    Mode::new(168.0, 1.0, 0.5, 70.0),
    Mode::new(390.0, 1.4, -3.0, 50.0),
    Mode::new(810.0, 1.9, 1.5, 36.0),
    Mode::new(1550.0, 2.25, 2.5, 25.0),
    Mode::new(2550.0, 1.8, -1.5, 17.0),
    Mode::new(4000.0, 1.25, -7.5, 10.0),
];

const M_ALNICO_2X12: &[Mode] = &[
    Mode::new(90.0, 1.3, 2.5, 82.0),
    Mode::new(200.0, 1.0, 0.0, 60.0),
    Mode::new(470.0, 1.4, -3.5, 44.0),
    Mode::new(1070.0, 1.85, 0.5, 32.0),
    Mode::new(1980.0, 2.15, 2.5, 22.0),
    Mode::new(3150.0, 1.75, -1.5, 15.0),
    Mode::new(4750.0, 1.3, -6.5, 9.0),
];

const M_4X10: &[Mode] = &[
    Mode::new(112.0, 1.45, 2.5, 66.0),
    Mode::new(238.0, 1.1, -0.5, 48.0),
    Mode::new(530.0, 1.45, -3.0, 36.0),
    Mode::new(1180.0, 1.95, 1.0, 26.0),
    Mode::new(2250.0, 2.3, 2.5, 18.0),
    Mode::new(3450.0, 1.8, -1.5, 12.0),
    Mode::new(5300.0, 1.35, -5.5, 8.0),
];

const M_1X10: &[Mode] = &[
    Mode::new(126.0, 1.5, 2.0, 58.0),
    Mode::new(265.0, 1.15, 0.0, 44.0),
    Mode::new(565.0, 1.5, -3.0, 33.0),
    Mode::new(1220.0, 2.0, 1.5, 24.0),
    Mode::new(2350.0, 2.2, 2.0, 16.0),
    Mode::new(3650.0, 1.7, -2.5, 11.0),
    Mode::new(5400.0, 1.3, -6.0, 7.0),
];

const M_1X15: &[Mode] = &[
    Mode::new(56.0, 1.15, 5.0, 130.0),
    Mode::new(115.0, 1.0, 1.5, 96.0),
    Mode::new(275.0, 1.35, -2.5, 68.0),
    Mode::new(610.0, 1.8, -2.0, 46.0),
    Mode::new(1260.0, 2.05, -1.0, 31.0),
    Mode::new(2200.0, 1.8, -3.0, 20.0),
    Mode::new(3400.0, 1.3, -9.5, 12.0),
];

const M_2X12_OPEN: &[Mode] = &[
    Mode::new(88.0, 1.25, 3.0, 84.0),
    Mode::new(178.0, 1.05, 0.0, 62.0),
    Mode::new(395.0, 1.45, -3.5, 46.0),
    Mode::new(830.0, 1.9, 1.0, 34.0),
    Mode::new(1620.0, 2.2, 2.0, 24.0),
    Mode::new(2680.0, 1.8, -2.0, 16.0),
    Mode::new(4100.0, 1.3, -7.0, 10.0),
];

const SPECS: [CabSpec; 12] = [
    // 1x12 Deluxe: small open combo, warm and loose.
    CabSpec { modes: M_DELUXE, noise: 0.30, lp: 5800.0, edge_lp: 3600.0, open_back: true, pair_ms: 0.35, spread_db: 1.2, character_db: -0.5 },
    // 1x12 Blue Alnico: chimey top, soft bottom.
    CabSpec { modes: M_BLUE, noise: 0.28, lp: 7400.0, edge_lp: 4400.0, open_back: true, pair_ms: 0.40, spread_db: 1.4, character_db: 1.0 },
    // 2x12 Greenback: woody midrange, controlled top.
    CabSpec { modes: M_2X12_GB, noise: 0.34, lp: 5400.0, edge_lp: 3200.0, open_back: false, pair_ms: 0.45, spread_db: 1.6, character_db: 0.0 },
    // 4x12 Greenback: the classic wall, big low mid.
    CabSpec { modes: M_4X12_GB, noise: 0.36, lp: 5000.0, edge_lp: 3000.0, open_back: false, pair_ms: 0.50, spread_db: 1.8, character_db: 0.5 },
    // 4x12 Vintage 30: aggressive upper mids, tight bottom.
    CabSpec { modes: M_V30, noise: 0.35, lp: 5200.0, edge_lp: 3100.0, open_back: false, pair_ms: 0.45, spread_db: 1.7, character_db: 1.5 },
    // 4x12 G12T-75: scooped mids, sizzling top.
    CabSpec { modes: M_T75, noise: 0.33, lp: 6200.0, edge_lp: 3800.0, open_back: false, pair_ms: 0.55, spread_db: 2.0, character_db: 2.0 },
    // 4x12 Creamback: rounder top than the T75, fat mids.
    CabSpec { modes: M_CREAM, noise: 0.34, lp: 5600.0, edge_lp: 3400.0, open_back: false, pair_ms: 0.48, spread_db: 1.7, character_db: 0.8 },
    // 2x12 Alnico: open, vocal, early breakup.
    CabSpec { modes: M_ALNICO_2X12, noise: 0.30, lp: 6800.0, edge_lp: 4200.0, open_back: true, pair_ms: 0.42, spread_db: 1.5, character_db: 0.6 },
    // 4x10 Tweed: punchy, papery, bright.
    CabSpec { modes: M_4X10, noise: 0.38, lp: 6600.0, edge_lp: 4000.0, open_back: true, pair_ms: 0.38, spread_db: 1.4, character_db: 1.2 },
    // 1x10 Champ: boxy, mid-forward, limited bottom.
    CabSpec { modes: M_1X10, noise: 0.40, lp: 6000.0, edge_lp: 3500.0, open_back: true, pair_ms: 0.30, spread_db: 1.0, character_db: 0.2 },
    // 1x15 Bass: deep, slow, dark.
    CabSpec { modes: M_1X15, noise: 0.26, lp: 4000.0, edge_lp: 2400.0, open_back: true, pair_ms: 0.60, spread_db: 1.2, character_db: -2.0 },
    // 2x12 Open Back: airy, wide, less low-end pressure.
    CabSpec { modes: M_2X12_OPEN, noise: 0.33, lp: 6000.0, edge_lp: 3700.0, open_back: true, pair_ms: 0.65, spread_db: 2.2, character_db: 0.4 },
];

/// Look up a cabinet description by index (wraps).
pub fn cab_spec(model: usize) -> &'static CabSpec {
    &SPECS[model % SPECS.len()]
}

/// One microphone's transfer function and behaviour.
pub struct MicSpec {
    /// Low-cut corner, Hz (the mic's own roll-off).
    pub hp: f32,
    /// Proximity lift at the grille, dB.
    pub prox_db: f32,
    /// Body resonance: low-mid colour.
    pub body_hz: f32,
    /// Body lift, dB.
    pub body_db: f32,
    /// Presence peak.
    pub pres_hz: f32,
    /// Presence lift, dB.
    pub pres_db: f32,
    /// Presence Q.
    pub pres_q: f32,
    /// Mid dip (the "cardioid dip").
    pub dip_hz: f32,
    /// Mid dip, dB.
    pub dip_db: f32,
    /// Air shelf corner, Hz.
    pub air_hz: f32,
    /// Air shelf, dB.
    pub air_db: f32,
    /// Diaphragm roll-off, Hz.
    pub lp: f32,
    /// Off-axis darkening, dB per distance unit.
    pub off_axis: f32,
    /// Sensitivity, dB.
    pub level_db: f32,
}

const MICS: [MicSpec; 8] = [
    // SM57: mid-forward, presence bite, tight bottom.
    MicSpec { hp: 80.0, prox_db: 3.5, body_hz: 220.0, body_db: -1.5, pres_hz: 4800.0, pres_db: 5.0, pres_q: 1.1, dip_hz: 700.0, dip_db: -2.5, air_hz: 9000.0, air_db: -0.5, lp: 10500.0, off_axis: 1.2, level_db: 0.0 },
    // SM58: same family, rounder and darker.
    MicSpec { hp: 95.0, prox_db: 4.5, body_hz: 240.0, body_db: -1.0, pres_hz: 4200.0, pres_db: 4.5, pres_q: 1.0, dip_hz: 800.0, dip_db: -2.0, air_hz: 8500.0, air_db: -1.5, lp: 9500.0, off_axis: 1.3, level_db: -0.8 },
    // e906: bright, flat bottom, modern.
    MicSpec { hp: 70.0, prox_db: 2.5, body_hz: 200.0, body_db: -0.5, pres_hz: 5200.0, pres_db: 4.0, pres_q: 1.2, dip_hz: 600.0, dip_db: -1.5, air_hz: 9500.0, air_db: 0.5, lp: 12000.0, off_axis: 1.0, level_db: -1.0 },
    // MD421: big presence, tight lows, slight boxiness.
    MicSpec { hp: 55.0, prox_db: 3.0, body_hz: 190.0, body_db: 1.0, pres_hz: 3600.0, pres_db: 4.0, pres_q: 0.9, dip_hz: 220.0, dip_db: -2.5, air_hz: 9500.0, air_db: 0.5, lp: 11500.0, off_axis: 1.1, level_db: 0.5 },
    // R121 ribbon: dark, thick proximity, silky top.
    MicSpec { hp: 45.0, prox_db: 6.0, body_hz: 170.0, body_db: 1.5, pres_hz: 2600.0, pres_db: 1.5, pres_q: 0.8, dip_hz: 520.0, dip_db: -1.5, air_hz: 6000.0, air_db: -3.5, lp: 6500.0, off_axis: 2.0, level_db: -3.0 },
    // U87 condenser: open, extended, airy.
    MicSpec { hp: 35.0, prox_db: 2.0, body_hz: 160.0, body_db: -0.5, pres_hz: 7000.0, pres_db: 2.5, pres_q: 0.8, dip_hz: 420.0, dip_db: -1.0, air_hz: 10500.0, air_db: 1.5, lp: 17000.0, off_axis: 0.8, level_db: -1.5 },
    // Coles 4038: very dark, enormous bottom.
    MicSpec { hp: 40.0, prox_db: 6.5, body_hz: 150.0, body_db: 2.0, pres_hz: 2200.0, pres_db: 0.5, pres_q: 0.7, dip_hz: 700.0, dip_db: -1.0, air_hz: 5500.0, air_db: -4.5, lp: 5600.0, off_axis: 2.2, level_db: -3.5 },
    // M160: hypercardioid, dark but tight.
    MicSpec { hp: 50.0, prox_db: 4.0, body_hz: 180.0, body_db: 0.5, pres_hz: 3800.0, pres_db: 2.0, pres_q: 1.0, dip_hz: 900.0, dip_db: -2.0, air_hz: 7500.0, air_db: -1.5, lp: 8500.0, off_axis: 1.4, level_db: -1.8 },
];

/// Microphone description by index (wraps).
pub fn mic_spec(mic: usize) -> &'static MicSpec {
    &MICS[mic % MICS.len()]
}

/// Apply a microphone's colour only (cone roll-off 6 kHz, middle of the cone,
/// 1.5 cm away).
pub fn apply_mic(mic: usize, ir: &mut [f32], sr: f32) {
    apply_mic_full(mic, ir, sr, 6000.0, 5.0, 1.5);
}

/// Apply the full cab + mic model to a mono IR.
///
/// * `cab_lp` — cone/beam roll-off of the cabinet on axis.
/// * `pos` — 0 = cone centre, 10 = cone edge (darkens, loses presence).
/// * `dist` — 0 = against the grille, 10 = a metre away (air, off-axis,
///   proximity loss).
pub fn apply_mic_full(mic: usize, ir: &mut [f32], sr: f32, cab_lp: f32, pos: f32, dist: f32) {
    let m = mic_spec(mic);
    let centre = (1.0 - pos / 10.0).clamp(0.0, 1.0); // 1 at the dust cap
    let d = (dist.clamp(0.0, 10.0) / 10.0).max(0.0); // 0..1

    // 1. The cone's beam narrows off-centre: on the dust cap the response
    //    reaches the cabinet's top end, at the surround it is much darker.
    let on_axis_lp = lerp(cab_lp * 0.55, cab_lp, centre);
    ir::lowpass_fir(ir, on_axis_lp, sr, 47);

    // 2. Distance: air absorbs the top first and the mic sees more off-axis
    //    energy the further back it is.
    let air_lp = (on_axis_lp * (-d * 1.35).exp()).clamp(900.0, sr * 0.45);
    ir::lowpass_fir(ir, air_lp, sr, 31);
    ir::tilt(ir, sr, -d * m.off_axis * 3.0);

    // 3. Proximity: cardioids lift the bottom as they get close.
    let prox = m.prox_db * (1.0 / (1.0 + dist * 0.55));
    let mut b = Biquad::new();
    if prox.abs() > 0.05 {
        b.set(biquad::lowshelf(sr, 140.0, 0.65, prox));
        ir.iter_mut().for_each(|v| *v = b.process(*v));
    }

    // 4. Diaphragm and body.
    b.set(biquad::highpass(sr, m.hp.min(sr * 0.4), 0.72));
    ir.iter_mut().for_each(|v| *v = b.process(*v));
    b.set(biquad::peaking(sr, m.body_hz, 0.9, m.body_db));
    ir.iter_mut().for_each(|v| *v = b.process(*v));
    b.set(biquad::peaking(sr, m.dip_hz, 0.85, m.dip_db));
    ir.iter_mut().for_each(|v| *v = b.process(*v));

    // 5. Presence is strongest on the dust cap.
    let pres = m.pres_db * (0.35 + 0.65 * centre);
    b.set(biquad::peaking(sr, m.pres_hz, m.pres_q, pres));
    ir.iter_mut().for_each(|v| *v = b.process(*v));

    // 6. Air shelf and diaphragm roll-off.
    b.set(biquad::highshelf(sr, m.air_hz, 0.7, m.air_db * (0.4 + 0.6 * centre)));
    ir.iter_mut().for_each(|v| *v = b.process(*v));
    let lp = (m.lp * (-d * 0.5).exp()).clamp(1200.0, sr * 0.45);
    ir::lowpass_fir(ir, lp, sr, 31);

    // 7. Mic sensitivity.
    let g = db_to_gain(m.level_db);
    if (g - 1.0).abs() > 1e-4 {
        ir.iter_mut().for_each(|v| *v *= g);
    }

    // 8. A hair of position-dependent tilt on top of the filters.
    ir::tilt(ir, sr, map_range(pos, 0.0, 10.0, 2.0, -2.5));
}

/// Microphone proximity boost in dB at `dist_cm`.
pub fn proximity_db(dist_cm: f32) -> f32 {
    let d = dist_cm.max(1.0);
    12.0 / d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cabinet_has_a_usable_spec() {
        for i in 0..12 {
            let s = cab_spec(i);
            assert!(!s.modes.is_empty(), "cab {i} has no modes");
            assert!(s.lp > s.edge_lp, "cab {i}: centre brighter than edge");
            assert!(s.noise > 0.0 && s.noise < 1.0);
            assert!(s.pair_ms >= 0.0 && s.pair_ms < 2.0);
        }
    }

    #[test]
    fn every_microphone_has_a_usable_spec() {
        for i in 0..8 {
            let m = mic_spec(i);
            assert!(m.hp > 0.0 && m.hp < 500.0);
            assert!(m.lp > 2000.0);
            assert!(m.pres_hz > 1000.0);
        }
        assert!(mic_spec(4).lp < mic_spec(5).lp, "ribbon darker than condenser");
        assert!(mic_spec(6).lp < mic_spec(0).lp);
    }

    #[test]
    fn proximity_rises_as_the_mic_gets_closer() {
        assert!(proximity_db(1.0) > proximity_db(10.0));
    }
}

//! Clean presets.
//!
//! ## Owner
//! Owned by the **Presets: Clean & Crunch** work stream.

use super::{c, n, Preset};

/// Clean / low-gain presets.
pub static BANK: &[Preset] = &[
    preset!(
        "Twin Clean",
        Clean,
        "Blackface sparkle with a wide, open top end — the reference clean tone.",
        [
            ("Amp A Model", c("Twin Reverb")),
            ("Amp A Channel", c("Clean")),
            ("Amp A Valves", c("6L6")),
            ("Amp A Gain", n(3.2)),
            ("Amp A Bass", n(5.4)),
            ("Amp A Middle", n(4.2)),
            ("Amp A Treble", n(6.4)),
            ("Amp A Presence", n(6.0)),
            ("Amp A Depth", n(3.0)),
            ("Amp A Master", n(6.0)),
            ("Amp A Bright", n(1.0)),
            ("Amp A Sag", n(3.0)),
            ("Cab A Model", c("2x12 Open Back")),
            ("Cab A Mic", c("U87")),
            ("Cab A Mic Position", n(6.0)),
            ("Cab A Room", n(18.0)),
            ("Reverb", n(1.0)),
            ("Reverb Model", c("Spring")),
            ("Reverb Mix", n(16.0)),
            ("Output Level", n(-3.0)),
        ]
    ),
    preset!(
        "Jazz Chorus",
        Clean,
        "Ultra-wide solid-state clean with a silky chorus and no grit at all.",
        [
            ("Amp A Model", c("Jazz Chorus")),
            ("Amp A Channel", c("Clean")),
            ("Amp A Gain", n(2.4)),
            ("Amp A Bass", n(5.0)),
            ("Amp A Middle", n(3.6)),
            ("Amp A Treble", n(5.6)),
            ("Amp A Presence", n(4.0)),
            ("Amp A Master", n(5.5)),
            ("Cab A Model", c("2x12 Alnico")),
            ("Cab A Mic", c("R121")),
            ("Modulation", n(1.0)),
            ("Mod Model", c("Chorus")),
            ("Mod Rate", n(0.35)),
            ("Mod Depth", n(55.0)),
            ("Mod Mix", n(45.0)),
            ("Reverb", n(1.0)),
            ("Reverb Model", c("Room")),
            ("Reverb Mix", n(12.0)),
            ("Compressor", n(1.0)),
            ("Comp Threshold", n(-24.0)),
            ("Comp Ratio", n(2.0)),
            ("Comp Mix", n(70.0)),
        ]
    ),
    preset!(
        "Edge Of Clean",
        Clean,
        "Just on the edge: pick softly for clean, dig in for a little hair.",
        [
            ("Amp A Model", c("Deluxe Reverb")),
            ("Amp A Channel", c("Clean")),
            ("Amp A Valves", c("6V6")),
            ("Amp A Gain", n(5.4)),
            ("Amp A Bass", n(5.0)),
            ("Amp A Middle", n(6.0)),
            ("Amp A Treble", n(5.6)),
            ("Amp A Presence", n(5.0)),
            ("Amp A Master", n(5.0)),
            ("Amp A Bright", n(1.0)),
            ("Cab A Model", c("1x12 Deluxe")),
            ("Cab A Mic", c("SM57")),
            ("Cab A Mic Position", n(5.5)),
            ("Output Level", n(-2.0)),
        ]
    ),
    preset!(
        "Pedal Platform",
        Clean,
        "Neutral, dynamic clean designed to take pedals without fighting them.",
        [
            ("Amp A Model", c("Hiwatt DR103")),
            ("Amp A Channel", c("Clean")),
            ("Amp A Valves", c("KT88")),
            ("Amp A Gain", n(3.0)),
            ("Amp A Bass", n(4.4)),
            ("Amp A Middle", n(4.6)),
            ("Amp A Treble", n(5.2)),
            ("Amp A Presence", n(4.5)),
            ("Amp A Master", n(6.5)),
            ("Amp A Tight", n(2.0)),
            ("Cab A Model", c("4x12 Creamback")),
            ("Cab A Mic", c("e906")),
            ("Cab A Low Cut", n(80.0)),
            ("Reverb", n(1.0)),
            ("Reverb Model", c("Plate")),
            ("Reverb Mix", n(8.0)),
        ]
    ),
];

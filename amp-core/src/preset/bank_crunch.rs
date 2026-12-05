//! Crunch presets.
//!
//! ## Owner
//! Owned by the **Presets: Clean & Crunch** work stream.

use super::{c, n, Preset};

/// Edge-of-breakup and classic crunch.
pub static BANK: &[Preset] = &[
    preset!(
        "Plexi Crunch",
        Crunch,
        "A 100-watt stack turned up past the point of politeness.",
        [
            ("Amp A Model", c("Plexi 100")),
            ("Amp A Channel", c("Crunch")),
            ("Amp A Valves", c("EL34")),
            ("Amp A Gain", n(6.4)),
            ("Amp A Bass", n(5.8)),
            ("Amp A Middle", n(6.2)),
            ("Amp A Treble", n(6.6)),
            ("Amp A Presence", n(6.0)),
            ("Amp A Depth", n(4.0)),
            ("Amp A Master", n(6.0)),
            ("Amp A Sag", n(6.0)),
            ("Amp A Bright", n(1.0)),
            ("Cab A Model", c("4x12 Greenback")),
            ("Cab A Mic", c("SM57")),
            ("Cab A Mic Position", n(6.5)),
            ("Cab A Room", n(10.0)),
            ("Output Level", n(-3.0)),
        ]
    ),
    preset!(
        "AC30 Chime",
        Crunch,
        "Top-boost jangle with the midrange bark of a hot AC30.",
        [
            ("Amp A Model", c("AC30 Top Boost")),
            ("Amp A Channel", c("Crunch")),
            ("Amp A Valves", c("EL84")),
            ("Amp A Gain", n(6.0)),
            ("Amp A Bass", n(3.6)),
            ("Amp A Middle", n(5.4)),
            ("Amp A Treble", n(7.2)),
            ("Amp A Presence", n(6.5)),
            ("Amp A Master", n(5.6)),
            ("Amp A Bright", n(1.0)),
            ("Cab A Model", c("1x12 Blue Alnico")),
            ("Cab A Mic", c("R121")),
            ("Cab A Mic Position", n(5.0)),
            ("Modulation", n(1.0)),
            ("Mod Model", c("Tremolo")),
            ("Mod Rate", n(3.2)),
            ("Mod Depth", n(30.0)),
            ("Mod Mix", n(100.0)),
            ("Reverb", n(1.0)),
            ("Reverb Model", c("Spring")),
            ("Reverb Mix", n(20.0)),
        ]
    ),
    preset!(
        "Bluesbreaker",
        Crunch,
        "The Beano sound: guitar, cable, amp, and nothing else.",
        [
            ("Amp A Model", c("JTM 45")),
            ("Amp A Channel", c("Crunch")),
            ("Amp A Gain", n(6.8)),
            ("Amp A Bass", n(5.2)),
            ("Amp A Middle", n(6.8)),
            ("Amp A Treble", n(6.0)),
            ("Amp A Presence", n(5.4)),
            ("Amp A Master", n(6.4)),
            ("Amp A Sag", n(7.0)),
            ("Cab A Model", c("4x12 Creamback")),
            ("Cab A Mic", c("SM57")),
            ("Cab A Mic Distance", n(2.5)),
            ("Output Level", n(-4.0)),
        ]
    ),
    preset!(
        "Tweed Breakup",
        Crunch,
        "Fifty watts of tweed protest — loose lows, gritty mids, honest",
        [
            ("Amp A Model", c("Tweed Bassman")),
            ("Amp A Channel", c("Crunch")),
            ("Amp A Valves", c("6L6")),
            ("Amp A Gain", n(7.2)),
            ("Amp A Bass", n(6.4)),
            ("Amp A Middle", n(7.0)),
            ("Amp A Treble", n(5.2)),
            ("Amp A Presence", n(4.6)),
            ("Amp A Master", n(5.2)),
            ("Amp A Sag", n(8.0)),
            ("Amp A Bias", n(6.0)),
            ("Cab A Model", c("4x10 Tweed")),
            ("Cab A Mic", c("MD421")),
            ("Reverb", n(1.0)),
            ("Reverb Model", c("Spring")),
            ("Reverb Mix", n(14.0)),
        ]
    ),
    preset!(
        "Screamer Into Plexi",
        Crunch,
        "Green pedal, hot amp: the sound of every rock record since 1979.",
        [
            ("Drive A", n(1.0)),
            ("Drive A Model", c("Tube Screamer")),
            ("Drive A Amount", n(4.2)),
            ("Drive A Tone", n(6.0)),
            ("Drive A Level", n(5.6)),
            ("Amp A Model", c("Plexi 100")),
            ("Amp A Channel", c("Crunch")),
            ("Amp A Gain", n(5.6)),
            ("Amp A Bass", n(5.4)),
            ("Amp A Middle", n(6.4)),
            ("Amp A Treble", n(6.2)),
            ("Amp A Master", n(6.2)),
            ("Cab A Model", c("4x12 Greenback")),
            ("Cab A Mic", c("SM57")),
            ("Output Level", n(-5.0)),
        ]
    ),
];

//! The complete, host-visible parameter set.
//!
//! Every control in AmpForge is declared exactly once, here. This table is the
//! single source of truth used by the DSP chain, the VST3 controller, the preset
//! library and the offline CLI. Ids are stable and must never be reordered:
//! hosts persist automation lanes by id.
//!
//! Adding a parameter: append at the end with the next free id, then extend the
//! matching DSP module. Never renumber existing ids.

use core::fmt::Write as _;

/// Stable host parameter identifier.
pub type ParamId = u32;

/// Model / option lists shared by the UI, presets and the DSP modules.
///
/// The order of these slices is part of the file format: presets store the index.
pub mod lists {
    /// Amplifier voicings.
    pub const AMP_MODELS: &[&str] = &[
        "Twin Reverb",
        "Deluxe Reverb",
        "Tweed Bassman",
        "Plexi 100",
        "JCM 800",
        "JVM 410",
        "AC30 Top Boost",
        "AC15",
        "Dual Rectifier",
        "Mark V",
        "5150",
        "Rockerverb",
        "Soldano SLO",
        "Dumble ODS",
        "Hiwatt DR103",
        "Bogner XTC",
        "Diezel VH4",
        "Friedman BE",
        "Matchless DC30",
        "Jazz Chorus",
        "JTM 45",
    ];
    /// Amplifier channels.
    pub const CHANNELS: &[&str] = &["Clean", "Crunch", "Lead", "Ultra"];
    /// Power valve families.
    pub const TUBES: &[&str] = &["6L6", "EL34", "EL84", "KT88", "6V6"];
    /// Cabinet models (procedurally synthesised impulse responses).
    pub const CAB_MODELS: &[&str] = &[
        "1x12 Deluxe",
        "1x12 Blue Alnico",
        "2x12 Greenback",
        "4x12 Greenback",
        "4x12 Vintage 30",
        "4x12 G12T-75",
        "4x12 Creamback",
        "2x12 Alnico",
        "4x10 Tweed",
        "1x10 Champ",
        "1x15 Bass",
        "2x12 Open Back",
    ];
    /// Microphone models used by the cabinet section.
    pub const MIC_MODELS: &[&str] = &[
        "SM57", "SM58", "e906", "MD421", "R121", "U87", "Coles 4038", "M160",
    ];
    /// Pedal drive models.
    pub const DRIVE_MODELS: &[&str] = &[
        "Tube Screamer",
        "SD-1",
        "Klon Centaur",
        "RAT",
        "DS-1",
        "OCD",
        "Tube Driver",
        "Fuzz Face",
        "Big Muff",
        "Tone Bender",
        "Super Fuzz",
        "Octavia",
        "HM-2",
        "Metal Zone",
        "Treble Booster",
        "Clean Boost",
        "Germanium Fuzz",
        "Timmy",
    ];
    /// Modulation models.
    pub const MOD_MODELS: &[&str] = &[
        "Chorus",
        "Flanger",
        "Phaser",
        "Tremolo",
        "Rotary",
        "Vibrato",
        "Dimension",
        "Uni-Vibe",
        "Ring Mod",
        "Auto-Pan",
    ];
    /// LFO shapes.
    pub const SHAPES: &[&str] = &["Sine", "Triangle", "Square", "Random"];
    /// Delay engines.
    pub const DLY_MODELS: &[&str] = &["Digital", "Analog", "Tape", "Ping-Pong", "Dual", "Filtered"];
    /// Reverb engines.
    pub const REV_MODELS: &[&str] = &["Plate", "Spring", "Hall", "Room", "Chamber", "Shimmer"];
    /// Wah models.
    pub const WAH_MODELS: &[&str] = &["Cry Baby", "Vox V847", "Fuzz Wah", "Bass Wah"];
    /// Compressor topologies.
    pub const COMP_MODELS: &[&str] = &["VCA", "FET", "Opto", "Tube"];
    /// Amp routing layouts.
    pub const LAYOUTS: &[&str] = &["Single A", "Single B", "Series A>B", "Parallel A/B"];
    /// Tempo-sync note values.
    pub const NOTE_DIVS: &[&str] = &[
        "1/32", "1/16T", "1/16", "1/8T", "1/16D", "1/8", "1/4T", "1/8D", "1/4", "1/2", "1/1",
    ];
    /// Oversampling quality.
    pub const OS_QUALITY: &[&str] = &["Eco (1x)", "Standard (2x)", "High (4x)", "Ultra (8x)"];
    /// Input channel handling.
    pub const INPUT_MODES: &[&str] = &["Stereo", "Mono L", "Mono Sum"];
    /// Envelope-filter response shapes.
    pub const AW_MODES: &[&str] = &["Lowpass", "Bandpass", "Highpass"];
}

/// How a parameter maps between its plain range and the 0..1 host range.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Curve {
    /// Linear mapping (the default).
    Lin,
    /// Logarithmic mapping; `min` must be > 0.
    Log,
    /// A switch with exactly two states.
    Bool,
    /// An ordered list of named options; the plain value is the index.
    Choice(&'static [&'static str]),
}

/// Display formatting for a parameter's plain value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fmt {
    /// Integer.
    Int,
    /// One decimal.
    One,
    /// Two decimals.
    Two,
    /// Decibels.
    Db,
    /// Hertz (auto kHz above 1000).
    Hz,
    /// Milliseconds.
    Ms,
    /// Percent.
    Pct,
    /// Compression ratio `n:1`.
    Ratio,
}

/// Static description of one parameter.
#[derive(Clone, Copy, Debug)]
pub struct ParamInfo {
    /// Stable id (== index in the table).
    pub id: ParamId,
    /// Human readable name, also the preset key.
    pub name: &'static str,
    /// Grouping shown by the host / editor.
    pub group: &'static str,
    /// Plain minimum.
    pub min: f32,
    /// Plain maximum.
    pub max: f32,
    /// Plain default.
    pub default: f32,
    /// Value curve.
    pub curve: Curve,
    /// Display formatting.
    pub fmt: Fmt,
}

macro_rules! params {
    ( $( $id:expr, $ident:ident, $name:literal, $min:expr, $max:expr, $def:expr,
         $group:literal, $curve:expr, $fmt:expr );* $(;)? ) => {
        $( #[doc = concat!("`", $name, "`")] pub const $ident: ParamId = $id; )*

        /// Every parameter, in id order.
        pub static PARAM_INFO: [ParamInfo; 173] = [
            $( ParamInfo {
                id: $id, name: $name, group: $group,
                min: $min, max: $max, default: $def,
                curve: $curve, fmt: $fmt,
            }, )*
        ];
    };
}

// ---------------------------------------------------------------------------
// The table. Ids are append-only.
// ---------------------------------------------------------------------------
params! {
    // Input -------------------------------------------------------------
     0, IN_TRIM,       "Input Trim",        -24.0,  24.0,   0.0, "Input", Curve::Lin, Fmt::Db;
     1, IN_HPF,        "Input Low Cut",      20.0, 500.0,  20.0, "Input", Curve::Log, Fmt::Hz;
     2, IN_LPF,        "Input High Cut",   2000.0, 20000.0, 20000.0, "Input", Curve::Log, Fmt::Hz;
     3, IN_PHASE,      "Input Phase",         0.0,   1.0,   0.0, "Input", Curve::Bool, Fmt::Int;

    // Gate --------------------------------------------------------------
     4, GATE_ON,       "Gate",                0.0,   1.0,   0.0, "Gate", Curve::Bool, Fmt::Int;
     5, GATE_THR,      "Gate Threshold",    -90.0,   0.0, -62.0, "Gate", Curve::Lin, Fmt::Db;
     6, GATE_RANGE,    "Gate Range",          0.0,  90.0,  48.0, "Gate", Curve::Lin, Fmt::Db;
     7, GATE_ATTACK,   "Gate Attack",         0.05,  50.0,   1.0, "Gate", Curve::Log, Fmt::Ms;
     8, GATE_HOLD,     "Gate Hold",           0.0,  500.0,  40.0, "Gate", Curve::Lin, Fmt::Ms;
     9, GATE_RELEASE,  "Gate Release",        5.0, 2000.0, 180.0, "Gate", Curve::Log, Fmt::Ms;
    10, GATE_SC_HP,    "Gate Sidechain HP",   20.0, 500.0, 120.0, "Gate", Curve::Log, Fmt::Hz;

    // Wah ---------------------------------------------------------------
    11, WAH_ON,        "Wah",                0.0,   1.0,   0.0, "Wah", Curve::Bool, Fmt::Int;
    12, WAH_MODEL,     "Wah Model",          0.0,   3.0,   0.0, "Wah", Curve::Choice(lists::WAH_MODELS), Fmt::Int;
    13, WAH_MODE,      "Wah Mode",           0.0,   2.0,   0.0, "Wah", Curve::Choice(&["Pedal", "Auto", "Envelope"]), Fmt::Int;
    14, WAH_POS,       "Wah Position",       0.0,  10.0,   5.0, "Wah", Curve::Lin, Fmt::One;
    15, WAH_RES,       "Wah Resonance",      0.0,  10.0,   5.0, "Wah", Curve::Lin, Fmt::One;
    16, WAH_RATE,      "Wah Rate",           0.05, 10.0,   0.8, "Wah", Curve::Log, Fmt::Two;
    17, WAH_DEPTH,     "Wah Depth",          0.0,  10.0,   5.0, "Wah", Curve::Lin, Fmt::One;
    18, WAH_SENS,      "Wah Sensitivity",  -48.0,  12.0, -18.0, "Wah", Curve::Lin, Fmt::Db;

    // Compressor --------------------------------------------------------
    19, COMP_ON,       "Compressor",         0.0,   1.0,   0.0, "Comp", Curve::Bool, Fmt::Int;
    20, COMP_MODEL,    "Comp Model",         0.0,   3.0,   1.0, "Comp", Curve::Choice(lists::COMP_MODELS), Fmt::Int;
    21, COMP_THR,      "Comp Threshold",   -60.0,   0.0, -18.0, "Comp", Curve::Lin, Fmt::Db;
    22, COMP_RATIO,    "Comp Ratio",         1.0,  20.0,   3.0, "Comp", Curve::Log, Fmt::Ratio;
    23, COMP_ATTACK,   "Comp Attack",        0.1, 100.0,   8.0, "Comp", Curve::Log, Fmt::Ms;
    24, COMP_RELEASE,  "Comp Release",      10.0, 1000.0, 160.0, "Comp", Curve::Log, Fmt::Ms;
    25, COMP_MAKEUP,   "Comp Makeup",        0.0,  24.0,   0.0, "Comp", Curve::Lin, Fmt::Db;
    26, COMP_MIX,      "Comp Mix",           0.0, 100.0, 100.0, "Comp", Curve::Lin, Fmt::Pct;
    27, COMP_HP,       "Comp Detector HP",  20.0, 500.0,  90.0, "Comp", Curve::Log, Fmt::Hz;

    // Drive A -----------------------------------------------------------
    28, DRV1_ON,       "Drive A",            0.0,   1.0,   0.0, "Drive A", Curve::Bool, Fmt::Int;
    29, DRV1_MODEL,    "Drive A Model",      0.0,  17.0,   0.0, "Drive A", Curve::Choice(lists::DRIVE_MODELS), Fmt::Int;
    30, DRV1_DRIVE,    "Drive A Amount",     0.0,  10.0,   5.0, "Drive A", Curve::Lin, Fmt::One;
    31, DRV1_TONE,     "Drive A Tone",       0.0,  10.0,   5.0, "Drive A", Curve::Lin, Fmt::One;
    32, DRV1_LEVEL,    "Drive A Level",      0.0,  10.0,   5.0, "Drive A", Curve::Lin, Fmt::One;
    33, DRV1_MIX,      "Drive A Mix",        0.0, 100.0, 100.0, "Drive A", Curve::Lin, Fmt::Pct;
    34, DRV1_CHAR,     "Drive A Character",  0.0,  10.0,   5.0, "Drive A", Curve::Lin, Fmt::One;

    // Drive B -----------------------------------------------------------
    35, DRV2_ON,       "Drive B",            0.0,   1.0,   0.0, "Drive B", Curve::Bool, Fmt::Int;
    36, DRV2_MODEL,    "Drive B Model",      0.0,  17.0,  16.0, "Drive B", Curve::Choice(lists::DRIVE_MODELS), Fmt::Int;
    37, DRV2_DRIVE,    "Drive B Amount",     0.0,  10.0,   5.0, "Drive B", Curve::Lin, Fmt::One;
    38, DRV2_TONE,     "Drive B Tone",       0.0,  10.0,   5.0, "Drive B", Curve::Lin, Fmt::One;
    39, DRV2_LEVEL,    "Drive B Level",      0.0,  10.0,   5.0, "Drive B", Curve::Lin, Fmt::One;
    40, DRV2_MIX,      "Drive B Mix",        0.0, 100.0, 100.0, "Drive B", Curve::Lin, Fmt::Pct;
    41, DRV2_CHAR,     "Drive B Character",  0.0,  10.0,   5.0, "Drive B", Curve::Lin, Fmt::One;

    // Amp A -------------------------------------------------------------
    42, AMP_A_ON,      "Amp A",              0.0,   1.0,   1.0, "Amp A", Curve::Bool, Fmt::Int;
    43, AMP_A_MODEL,   "Amp A Model",        0.0,  20.0,   3.0, "Amp A", Curve::Choice(lists::AMP_MODELS), Fmt::Int;
    44, AMP_A_CHANNEL, "Amp A Channel",      0.0,   3.0,   1.0, "Amp A", Curve::Choice(lists::CHANNELS), Fmt::Int;
    45, AMP_A_GAIN,    "Amp A Gain",         0.0,  10.0,   5.0, "Amp A", Curve::Lin, Fmt::One;
    46, AMP_A_BASS,    "Amp A Bass",         0.0,  10.0,   5.0, "Amp A", Curve::Lin, Fmt::One;
    47, AMP_A_MID,     "Amp A Middle",       0.0,  10.0,   5.0, "Amp A", Curve::Lin, Fmt::One;
    48, AMP_A_TREBLE,  "Amp A Treble",       0.0,  10.0,   5.0, "Amp A", Curve::Lin, Fmt::One;
    49, AMP_A_PRESENCE,"Amp A Presence",     0.0,  10.0,   5.0, "Amp A", Curve::Lin, Fmt::One;
    50, AMP_A_DEPTH,   "Amp A Depth",        0.0,  10.0,   3.0, "Amp A", Curve::Lin, Fmt::One;
    51, AMP_A_MASTER,  "Amp A Master",       0.0,  10.0,   5.0, "Amp A", Curve::Lin, Fmt::One;
    52, AMP_A_BRIGHT,  "Amp A Bright",       0.0,   1.0,   0.0, "Amp A", Curve::Bool, Fmt::Int;
    53, AMP_A_SAG,     "Amp A Sag",          0.0,  10.0,   5.0, "Amp A", Curve::Lin, Fmt::One;
    54, AMP_A_BIAS,    "Amp A Bias",         0.0,  10.0,   5.0, "Amp A", Curve::Lin, Fmt::One;
    55, AMP_A_TIGHT,   "Amp A Tight",        0.0,  10.0,   3.0, "Amp A", Curve::Lin, Fmt::One;
    56, AMP_A_BOOST,   "Amp A Boost",        0.0,  10.0,   0.0, "Amp A", Curve::Lin, Fmt::One;
    57, AMP_A_TUBES,   "Amp A Valves",       0.0,   4.0,   1.0, "Amp A", Curve::Choice(lists::TUBES), Fmt::Int;

    // Amp B -------------------------------------------------------------
    58, AMP_B_ON,      "Amp B",              0.0,   1.0,   0.0, "Amp B", Curve::Bool, Fmt::Int;
    59, AMP_B_MODEL,   "Amp B Model",        0.0,  20.0,   4.0, "Amp B", Curve::Choice(lists::AMP_MODELS), Fmt::Int;
    60, AMP_B_CHANNEL, "Amp B Channel",      0.0,   3.0,   2.0, "Amp B", Curve::Choice(lists::CHANNELS), Fmt::Int;
    61, AMP_B_GAIN,    "Amp B Gain",         0.0,  10.0,   6.0, "Amp B", Curve::Lin, Fmt::One;
    62, AMP_B_BASS,    "Amp B Bass",         0.0,  10.0,   5.0, "Amp B", Curve::Lin, Fmt::One;
    63, AMP_B_MID,     "Amp B Middle",       0.0,  10.0,   5.0, "Amp B", Curve::Lin, Fmt::One;
    64, AMP_B_TREBLE,  "Amp B Treble",       0.0,  10.0,   5.0, "Amp B", Curve::Lin, Fmt::One;
    65, AMP_B_PRESENCE,"Amp B Presence",     0.0,  10.0,   5.0, "Amp B", Curve::Lin, Fmt::One;
    66, AMP_B_DEPTH,   "Amp B Depth",        0.0,  10.0,   3.0, "Amp B", Curve::Lin, Fmt::One;
    67, AMP_B_MASTER,  "Amp B Master",       0.0,  10.0,   5.0, "Amp B", Curve::Lin, Fmt::One;
    68, AMP_B_BRIGHT,  "Amp B Bright",       0.0,   1.0,   0.0, "Amp B", Curve::Bool, Fmt::Int;
    69, AMP_B_SAG,     "Amp B Sag",          0.0,  10.0,   5.0, "Amp B", Curve::Lin, Fmt::One;
    70, AMP_B_BIAS,    "Amp B Bias",         0.0,  10.0,   5.0, "Amp B", Curve::Lin, Fmt::One;
    71, AMP_B_TIGHT,   "Amp B Tight",        0.0,  10.0,   3.0, "Amp B", Curve::Lin, Fmt::One;
    72, AMP_B_BOOST,   "Amp B Boost",        0.0,  10.0,   0.0, "Amp B", Curve::Lin, Fmt::One;
    73, AMP_B_TUBES,   "Amp B Valves",       0.0,   4.0,   1.0, "Amp B", Curve::Choice(lists::TUBES), Fmt::Int;

    // Routing -----------------------------------------------------------
    74, ROUTE_LAYOUT,  "Amp Layout",         0.0,   3.0,   0.0, "Routing", Curve::Choice(lists::LAYOUTS), Fmt::Int;
    75, ROUTE_BLEND,   "Amp A/B Blend",      0.0, 100.0,  50.0, "Routing", Curve::Lin, Fmt::Pct;
    76, ROUTE_B_PHASE, "Amp B Phase",        0.0,   1.0,   0.0, "Routing", Curve::Bool, Fmt::Int;

    // Cab A -------------------------------------------------------------
    77, CAB_A_ON,      "Cab A",              0.0,   1.0,   1.0, "Cab A", Curve::Bool, Fmt::Int;
    78, CAB_A_MODEL,   "Cab A Model",        0.0,  11.0,   3.0, "Cab A", Curve::Choice(lists::CAB_MODELS), Fmt::Int;
    79, CAB_A_MIC,     "Cab A Mic",          0.0,   7.0,   0.0, "Cab A", Curve::Choice(lists::MIC_MODELS), Fmt::Int;
    80, CAB_A_POS,     "Cab A Mic Position", 0.0,  10.0,   5.0, "Cab A", Curve::Lin, Fmt::One;
    81, CAB_A_DIST,    "Cab A Mic Distance", 0.0,  10.0,   1.5, "Cab A", Curve::Lin, Fmt::One;
    82, CAB_A_ROOM,    "Cab A Room",         0.0, 100.0,  12.0, "Cab A", Curve::Lin, Fmt::Pct;
    83, CAB_A_LOWCUT,  "Cab A Low Cut",     20.0, 300.0,  70.0, "Cab A", Curve::Log, Fmt::Hz;
    84, CAB_A_HIGHCUT, "Cab A High Cut",  1000.0, 20000.0, 12000.0, "Cab A", Curve::Log, Fmt::Hz;
    85, CAB_A_LEVEL,   "Cab A Level",      -24.0,  12.0,   0.0, "Cab A", Curve::Lin, Fmt::Db;
    86, CAB_A_PAN,     "Cab A Pan",       -100.0, 100.0,   0.0, "Cab A", Curve::Lin, Fmt::Int;
    87, CAB_A_PHASE,   "Cab A Phase",        0.0,   1.0,   0.0, "Cab A", Curve::Bool, Fmt::Int;

    // Cab B -------------------------------------------------------------
    88, CAB_B_ON,      "Cab B",              0.0,   1.0,   1.0, "Cab B", Curve::Bool, Fmt::Int;
    89, CAB_B_MODEL,   "Cab B Model",        0.0,  11.0,   4.0, "Cab B", Curve::Choice(lists::CAB_MODELS), Fmt::Int;
    90, CAB_B_MIC,     "Cab B Mic",          0.0,   7.0,   4.0, "Cab B", Curve::Choice(lists::MIC_MODELS), Fmt::Int;
    91, CAB_B_POS,     "Cab B Mic Position", 0.0,  10.0,   5.0, "Cab B", Curve::Lin, Fmt::One;
    92, CAB_B_DIST,    "Cab B Mic Distance", 0.0,  10.0,   1.5, "Cab B", Curve::Lin, Fmt::One;
    93, CAB_B_ROOM,    "Cab B Room",         0.0, 100.0,  12.0, "Cab B", Curve::Lin, Fmt::Pct;
    94, CAB_B_LOWCUT,  "Cab B Low Cut",     20.0, 300.0,  70.0, "Cab B", Curve::Log, Fmt::Hz;
    95, CAB_B_HIGHCUT, "Cab B High Cut",  1000.0, 20000.0, 12000.0, "Cab B", Curve::Log, Fmt::Hz;
    96, CAB_B_LEVEL,   "Cab B Level",      -24.0,  12.0,   0.0, "Cab B", Curve::Lin, Fmt::Db;
    97, CAB_B_PAN,     "Cab B Pan",       -100.0, 100.0,   0.0, "Cab B", Curve::Lin, Fmt::Int;
    98, CAB_B_PHASE,   "Cab B Phase",        0.0,   1.0,   0.0, "Cab B", Curve::Bool, Fmt::Int;

    // Modulation --------------------------------------------------------
    99, MOD_ON,        "Modulation",         0.0,   1.0,   0.0, "Modulation", Curve::Bool, Fmt::Int;
    100, MOD_MODEL,    "Mod Model",          0.0,   9.0,   0.0, "Modulation", Curve::Choice(lists::MOD_MODELS), Fmt::Int;
    101, MOD_RATE,     "Mod Rate",           0.05, 12.0,   0.45, "Modulation", Curve::Log, Fmt::Two;
    102, MOD_DEPTH,    "Mod Depth",          0.0, 100.0,  45.0, "Modulation", Curve::Lin, Fmt::Pct;
    103, MOD_MIX,      "Mod Mix",            0.0, 100.0,  50.0, "Modulation", Curve::Lin, Fmt::Pct;
    104, MOD_FEEDBACK, "Mod Feedback",     -95.0,  95.0,  20.0, "Modulation", Curve::Lin, Fmt::Pct;
    105, MOD_SPREAD,   "Mod Stereo Spread",  0.0, 100.0,  70.0, "Modulation", Curve::Lin, Fmt::Pct;
    106, MOD_STAGES,   "Mod Phaser Stages",  2.0,  12.0,   6.0, "Modulation", Curve::Lin, Fmt::Int;
    107, MOD_SHAPE,    "Mod LFO Shape",      0.0,   3.0,   0.0, "Modulation", Curve::Choice(lists::SHAPES), Fmt::Int;
    108, MOD_SYNC,     "Mod Tempo Sync",     0.0,   1.0,   0.0, "Modulation", Curve::Bool, Fmt::Int;

    // Delay -------------------------------------------------------------
    109, DLY_ON,       "Delay",              0.0,   1.0,   0.0, "Delay", Curve::Bool, Fmt::Int;
    110, DLY_MODEL,    "Delay Model",        0.0,   5.0,   1.0, "Delay", Curve::Choice(lists::DLY_MODELS), Fmt::Int;
    111, DLY_TIME,     "Delay Time",        10.0, 2000.0, 380.0, "Delay", Curve::Log, Fmt::Ms;
    112, DLY_SYNC,     "Delay Sync",         0.0,   1.0,   0.0, "Delay", Curve::Bool, Fmt::Int;
    113, DLY_NOTE,     "Delay Note",         0.0,  10.0,   5.0, "Delay", Curve::Choice(lists::NOTE_DIVS), Fmt::Int;
    114, DLY_FB,       "Delay Feedback",     0.0, 110.0,  35.0, "Delay", Curve::Lin, Fmt::Pct;
    115, DLY_TONE,     "Delay Tone",         0.0,  10.0,   6.0, "Delay", Curve::Lin, Fmt::One;
    116, DLY_MOD,      "Delay Modulation",   0.0, 100.0,  18.0, "Delay", Curve::Lin, Fmt::Pct;
    117, DLY_MIX,      "Delay Mix",          0.0, 100.0,  25.0, "Delay", Curve::Lin, Fmt::Pct;
    118, DLY_WIDEN,    "Delay Width",        0.0, 100.0,  60.0, "Delay", Curve::Lin, Fmt::Pct;

    // Reverb ------------------------------------------------------------
    119, REV_ON,       "Reverb",             0.0,   1.0,   0.0, "Reverb", Curve::Bool, Fmt::Int;
    120, REV_MODEL,    "Reverb Model",       0.0,   5.0,   0.0, "Reverb", Curve::Choice(lists::REV_MODELS), Fmt::Int;
    121, REV_SIZE,     "Reverb Size",        0.0, 100.0,  50.0, "Reverb", Curve::Lin, Fmt::Pct;
    122, REV_DECAY,    "Reverb Decay",       0.0, 100.0,  45.0, "Reverb", Curve::Lin, Fmt::Pct;
    123, REV_DAMP,     "Reverb Damping",     0.0, 100.0,  45.0, "Reverb", Curve::Lin, Fmt::Pct;
    124, REV_PREDELAY, "Reverb Pre-Delay",   0.0, 200.0,  20.0, "Reverb", Curve::Lin, Fmt::Ms;
    125, REV_DIFF,     "Reverb Diffusion",   0.0, 100.0,  70.0, "Reverb", Curve::Lin, Fmt::Pct;
    126, REV_WIDTH,    "Reverb Width",       0.0, 100.0, 100.0, "Reverb", Curve::Lin, Fmt::Pct;
    127, REV_MIX,      "Reverb Mix",         0.0, 100.0,  22.0, "Reverb", Curve::Lin, Fmt::Pct;
    128, REV_MOD,      "Reverb Modulation",  0.0, 100.0,  30.0, "Reverb", Curve::Lin, Fmt::Pct;

    // EQ ----------------------------------------------------------------
    129, EQ_ON,        "EQ",                 0.0,   1.0,   0.0, "EQ", Curve::Bool, Fmt::Int;
    130, EQ_LO_GAIN,   "EQ Low Gain",      -15.0,  15.0,   0.0, "EQ", Curve::Lin, Fmt::Db;
    131, EQ_LO_FREQ,   "EQ Low Freq",       40.0, 400.0, 110.0, "EQ", Curve::Log, Fmt::Hz;
    132, EQ_MID_GAIN,  "EQ Mid Gain",      -15.0,  15.0,   0.0, "EQ", Curve::Lin, Fmt::Db;
    133, EQ_MID_FREQ,  "EQ Mid Freq",      200.0, 5000.0, 850.0, "EQ", Curve::Log, Fmt::Hz;
    134, EQ_MID_Q,     "EQ Mid Q",           0.20,  4.0,   0.9, "EQ", Curve::Log, Fmt::Two;
    135, EQ_HI_GAIN,   "EQ High Gain",     -15.0,  15.0,   0.0, "EQ", Curve::Lin, Fmt::Db;
    136, EQ_HI_FREQ,   "EQ High Freq",    1500.0, 12000.0, 3200.0, "EQ", Curve::Log, Fmt::Hz;
    137, EQ_HP,        "EQ High Pass",      20.0, 300.0,  30.0, "EQ", Curve::Log, Fmt::Hz;
    138, EQ_LP,        "EQ Low Pass",     3000.0, 20000.0, 18000.0, "EQ", Curve::Log, Fmt::Hz;

    // Tape / output -----------------------------------------------------
    139, TAPE_ON,      "Tape",               0.0,   1.0,   0.0, "Tape", Curve::Bool, Fmt::Int;
    140, TAPE_DRIVE,   "Tape Drive",         0.0,  10.0,   4.0, "Tape", Curve::Lin, Fmt::One;
    141, TAPE_TONE,    "Tape Tone",          0.0,  10.0,   5.5, "Tape", Curve::Lin, Fmt::One;
    142, TAPE_MIX,     "Tape Mix",           0.0, 100.0, 100.0, "Tape", Curve::Lin, Fmt::Pct;
    143, OUT_GAIN,     "Output Level",     -24.0,  12.0,   0.0, "Output", Curve::Lin, Fmt::Db;
    144, OUT_LIMITER,  "Output Limiter",     0.0,   1.0,   1.0, "Output", Curve::Bool, Fmt::Int;
    145, OUT_LIMIT_THR,"Limiter Threshold", -12.0,   0.0,  -1.0, "Output", Curve::Lin, Fmt::Db;
    146, OUT_WIDTH,    "Stereo Width",       0.0, 200.0, 100.0, "Output", Curve::Lin, Fmt::Pct;
    147, OUT_DRY_WET,  "Output Mix",         0.0, 100.0, 100.0, "Output", Curve::Lin, Fmt::Pct;

    // Engine ------------------------------------------------------------
    148, ENG_OS,       "Oversampling",       0.0,   3.0,   2.0, "Engine", Curve::Choice(lists::OS_QUALITY), Fmt::Int;
    149, ENG_INPUT,    "Input Mode",         0.0,   2.0,   0.0, "Engine", Curve::Choice(lists::INPUT_MODES), Fmt::Int;
    150, ENG_MONO_BASS,"Mono Below",        20.0, 500.0, 120.0, "Engine", Curve::Log, Fmt::Hz;

    // MIDI --------------------------------------------------------------
    151, MIDI_EXP_CC,  "Expression CC",      0.0, 127.0,  11.0, "MIDI", Curve::Lin, Fmt::Int;
    152, MIDI_WAH_CC,  "Wah Pedal CC",       0.0, 127.0,   4.0, "MIDI", Curve::Lin, Fmt::Int;

    // Creative ----------------------------------------------------------
    153, PITCH_ON,     "Pitch",               0.0,   1.0,   0.0, "Pitch", Curve::Bool, Fmt::Int;
    154, PITCH_SHIFT,  "Pitch Shift",       -24.0,  24.0,   0.0, "Pitch", Curve::Lin, Fmt::One;
    155, PITCH_OCT_DOWN,"Pitch Octave Down",  0.0, 100.0,   0.0, "Pitch", Curve::Lin, Fmt::Pct;
    156, PITCH_OCT_UP,"Pitch Octave Up",     0.0, 100.0,   0.0, "Pitch", Curve::Lin, Fmt::Pct;
    157, PITCH_DETUNE, "Pitch Detune",      -25.0,  25.0,   0.0, "Pitch", Curve::Lin, Fmt::One;
    158, PITCH_GRAIN,  "Pitch Grain",       10.0, 120.0,  40.0, "Pitch", Curve::Log, Fmt::Ms;
    159, PITCH_MIX,    "Pitch Mix",          0.0, 100.0, 100.0, "Pitch", Curve::Lin, Fmt::Pct;
    160, LOFI_ON,      "LoFi",                0.0,   1.0,   0.0, "LoFi", Curve::Bool, Fmt::Int;
    161, LOFI_BITS,    "LoFi Bits",           1.0,  16.0,  14.0, "LoFi", Curve::Lin, Fmt::Int;
    162, LOFI_DIV,     "LoFi Downsample",     1.0,  32.0,   1.0, "LoFi", Curve::Lin, Fmt::Int;
    163, LOFI_JITTER,  "LoFi Jitter",         0.0, 100.0,   0.0, "LoFi", Curve::Lin, Fmt::Pct;
    164, LOFI_TONE,    "LoFi Tone",         500.0,16000.0,12000.0, "LoFi", Curve::Log, Fmt::Hz;
    165, LOFI_MIX,     "LoFi Mix",            0.0, 100.0, 100.0, "LoFi", Curve::Lin, Fmt::Pct;
    166, AW_ON,        "Auto Wah",            0.0,   1.0,   0.0, "Auto Wah", Curve::Bool, Fmt::Int;
    167, AW_SENS,      "Auto Wah Sensitivity",0.0,  10.0,   5.0, "Auto Wah", Curve::Lin, Fmt::One;
    168, AW_ATTACK,    "Auto Wah Attack",     1.0, 200.0,   8.0, "Auto Wah", Curve::Log, Fmt::Ms;
    169, AW_RELEASE,   "Auto Wah Release",   20.0,1000.0, 180.0, "Auto Wah", Curve::Log, Fmt::Ms;
    170, AW_RES,       "Auto Wah Resonance",  0.5,  12.0,   3.5, "Auto Wah", Curve::Log, Fmt::Two;
    171, AW_MODE,      "Auto Wah Mode",       0.0,   2.0,   1.0, "Auto Wah", Curve::Choice(lists::AW_MODES), Fmt::Int;
    172, AW_MIX,       "Auto Wah Mix",        0.0, 100.0, 100.0, "Auto Wah", Curve::Lin, Fmt::Pct;
}

/// Number of host parameters.
/// Number of parameters. Kept as a literal so the constant works on the
/// declared MSRV; a test keeps it in sync with `PARAM_INFO`.
pub const PARAM_COUNT: usize = 173;

/// Groups in editor order.
pub const GROUPS: &[&str] = &[
    "Input", "Pitch", "Gate", "Wah", "Auto Wah", "Comp", "Drive A", "Drive B", "Amp A",
    "Amp B", "Routing", "Cab A", "Cab B", "LoFi", "Modulation", "Delay", "Reverb", "EQ",
    "Tape", "Output", "Engine", "MIDI",
];

/// Look up a parameter's static info. Panics only on an invalid id (a programming error).
#[inline]
pub fn info(id: ParamId) -> &'static ParamInfo {
    &PARAM_INFO[id as usize]
}

/// Look up a parameter id by its display name.
pub fn by_name(name: &str) -> Option<ParamId> {
    PARAM_INFO.iter().find(|p| p.name == name).map(|p| p.id)
}

/// Number of discrete steps, `0` for a continuous parameter.
pub fn step_count(id: ParamId) -> i32 {
    match info(id).curve {
        Curve::Bool => 1,
        Curve::Choice(list) => list.len().saturating_sub(1) as i32,
        _ => 0,
    }
}

/// Map a plain value to the 0..1 host range.
pub fn to_normalized(id: ParamId, plain: f32) -> f32 {
    let p = info(id);
    let n = match p.curve {
        Curve::Log if p.min > 0.0 => {
            let lo = p.min as f64;
            ((plain.max(p.min) as f64 / lo).ln() / (p.max as f64 / lo).ln()) as f32
        }
        _ => {
            let span = p.max - p.min;
            if span > 0.0 {
                (plain - p.min) / span
            } else {
                0.0
            }
        }
    };
    n.clamp(0.0, 1.0)
}

/// Map a 0..1 host value back to a plain value.
pub fn to_plain(id: ParamId, normalized: f32) -> f32 {
    let p = info(id);
    let n = normalized.clamp(0.0, 1.0) as f64;
    let v = match p.curve {
        Curve::Log if p.min > 0.0 => {
            let lo = p.min as f64;
            (lo * (p.max as f64 / lo).powf(n)) as f32
        }
        _ => p.min + (p.max - p.min) * n as f32,
    };
    snap(id, v)
}

/// Quantise a plain value to the parameter's grid.
pub fn snap(id: ParamId, plain: f32) -> f32 {
    let p = info(id);
    let v = plain.clamp(p.min, p.max);
    match p.curve {
        Curve::Bool => {
            if v >= 0.5 {
                1.0
            } else {
                0.0
            }
        }
        Curve::Choice(_) => v.round().clamp(p.min, p.max),
        _ => v,
    }
}

/// Plain unit suffix.
pub fn unit(id: ParamId) -> &'static str {
    let p = info(id);
    match p.curve {
        Curve::Bool => "",
        _ => match p.fmt {
            Fmt::Db => " dB",
            Fmt::Hz => " Hz",
            Fmt::Ms => " ms",
            Fmt::Pct => " %",
            Fmt::Ratio => ":1",
            _ => "",
        },
    }
}

/// Render a plain value as host-facing text.
pub fn format(id: ParamId, plain: f32) -> String {
    let p = info(id);
    let mut s = String::new();
    match p.curve {
        Curve::Bool => s.push_str(if plain >= 0.5 { "On" } else { "Off" }),
        Curve::Choice(list) => {
            let i = (plain.round().max(0.0) as usize).min(list.len().saturating_sub(1));
            s.push_str(list.get(i).copied().unwrap_or("?"));
        }
        _ => match p.fmt {
            Fmt::Db => {
                let _ = write!(s, "{:+.1} dB", plain);
            }
            Fmt::Hz => {
                if plain >= 1000.0 {
                    let _ = write!(s, "{:.2} kHz", plain / 1000.0);
                } else {
                    let _ = write!(s, "{:.0} Hz", plain);
                }
            }
            Fmt::Ms => {
                if plain >= 1000.0 {
                    let _ = write!(s, "{:.2} s", plain / 1000.0);
                } else {
                    let _ = write!(s, "{:.1} ms", plain);
                }
            }
            Fmt::Pct => {
                let _ = write!(s, "{:.0} %", plain);
            }
            Fmt::Ratio => {
                let _ = write!(s, "{:.1}:1", plain);
            }
            Fmt::Int => {
                let _ = write!(s, "{:.0}", plain);
            }
            Fmt::Two => {
                let _ = write!(s, "{:.2}", plain);
            }
            Fmt::One => {
                let _ = write!(s, "{:.1}", plain);
            }
        },
    }
    s
}

/// Parse host-facing text back into a plain value. Accepts a bare number, an
/// optional unit suffix and, for choice parameters, the option name.
pub fn parse(id: ParamId, text: &str) -> Option<f32> {
    let p = info(id);
    let t = text.trim();
    if let Curve::Choice(list) = p.curve {
        if let Some(i) = list.iter().position(|n| n.eq_ignore_ascii_case(t)) {
            return Some(i as f32);
        }
    }
    if let Curve::Bool = p.curve {
        if t.eq_ignore_ascii_case("on") || t.eq_ignore_ascii_case("true") {
            return Some(1.0);
        }
        if t.eq_ignore_ascii_case("off") || t.eq_ignore_ascii_case("false") {
            return Some(0.0);
        }
    }
    let cleaned: String = t
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))
        .collect();
    let mut v: f32 = cleaned.parse().ok()?;
    let lower = t.to_ascii_lowercase();
    if lower.ends_with("khz") {
        v *= 1000.0;
    } else if lower.ends_with(" ms") || lower.ends_with("ms") {
        // milliseconds are already the plain unit
    }
    Some(snap(id, v))
}

/// One full parameter snapshot. `Copy`, allocation free, real-time safe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Plain (not normalised) values indexed by id.
    pub v: [f32; PARAM_COUNT],
}

impl Default for Params {
    fn default() -> Self {
        Self::new()
    }
}

impl Params {
    /// All parameters at their factory defaults.
    pub fn new() -> Self {
        let mut v = [0.0f32; PARAM_COUNT];
        for (i, p) in PARAM_INFO.iter().enumerate() {
            v[i] = p.default;
        }
        Self { v }
    }

    /// Plain value of `id`.
    #[inline]
    pub fn get(&self, id: ParamId) -> f32 {
        self.v[id as usize]
    }

    /// Set a plain value (clamped and snapped).
    pub fn set(&mut self, id: ParamId, plain: f32) {
        self.v[id as usize] = snap(id, plain);
    }

    /// Normalised (0..1) value of `id`.
    #[inline]
    pub fn get_norm(&self, id: ParamId) -> f32 {
        to_normalized(id, self.v[id as usize])
    }

    /// Set from a normalised (0..1) value.
    pub fn set_norm(&mut self, id: ParamId, n: f32) {
        self.v[id as usize] = to_plain(id, n);
    }

    /// `true` when the parameter is switched on (non-zero for bools).
    #[inline]
    pub fn on(&self, id: ParamId) -> bool {
        self.v[id as usize] >= 0.5
    }

    /// Choice index of a list parameter.
    #[inline]
    pub fn choice(&self, id: ParamId) -> usize {
        self.v[id as usize].round().max(0.0) as usize
    }

    /// Set by parameter name; returns `false` for an unknown name.
    pub fn set_by_name(&mut self, name: &str, plain: f32) -> bool {
        match by_name(name) {
            Some(id) => {
                self.set(id, plain);
                true
            }
            None => false,
        }
    }

    /// Reset every value to the factory default.
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_matches_the_table() {
        assert_eq!(PARAM_INFO.len(), PARAM_COUNT);
    }

    #[test]
    fn ids_are_sequential_and_unique() {
        for (i, p) in PARAM_INFO.iter().enumerate() {
            assert_eq!(p.id as usize, i, "parameter {} ({}) has a bad id", i, p.name);
        }
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<&str> = PARAM_INFO.iter().map(|p| p.name).collect();
        let n = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(n, names.len(), "duplicate parameter name");
    }

    #[test]
    fn defaults_round_trip_normalisation() {
        for p in PARAM_INFO.iter() {
            let n = to_normalized(p.id, p.default);
            assert!((0.0..=1.0).contains(&n), "{} default normalises to {}", p.name, n);
            let back = to_plain(p.id, n);
            let tol = ((p.max - p.min) * 1e-3).max(1e-3);
            assert!(
                (back - p.default).abs() <= tol,
                "{} round-trip {} -> {} -> {}",
                p.name,
                p.default,
                n,
                back
            );
        }
    }

    #[test]
    fn every_group_is_used() {
        for g in GROUPS {
            assert!(PARAM_INFO.iter().any(|p| p.group == *g), "unused group {g}");
        }
    }

    #[test]
    fn formatting_and_parsing() {
        assert_eq!(format(IN_TRIM, -6.0), "-6.0 dB");
        assert_eq!(format(AMP_A_MODEL, 4.0), "JCM 800");
        assert_eq!(format(CAB_A_ON, 1.0), "On");
        assert_eq!(parse(IN_TRIM, "-6 dB"), Some(-6.0));
        assert_eq!(parse(AMP_A_MODEL, "AC30 Top Boost"), Some(6.0));
    }
}

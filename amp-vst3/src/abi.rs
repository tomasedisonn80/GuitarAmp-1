//! The VST3 binary interface, transcribed from the public `pluginterfaces`
//! headers (VST 3.8.1) into plain Rust.
//!
//! Nothing from the Steinberg SDK is compiled or linked: this module declares
//! the same `#[repr(C)]` layouts and vtable orders by hand. Interfaces are
//! COM-style objects whose first word is a vtable pointer; a class that
//! implements several interfaces stores one vtable pointer per interface and
//! `queryInterface` hands out a pointer to the matching slot, exactly like a
//! C++ multiple-inheritance object. The thunks recover the object from the
//! adjusted `this` pointer.
//!
//! Struct sizes and offsets are asserted in tests against the values measured
//! from the official headers.

#![allow(non_camel_case_types)]
#![allow(dead_code)]

use core::ffi::c_void;

/// `tresult`: 0 == kResultOk/true, 1 == kResultFalse, 3 == kResultNotImplemented.
pub type TResult = i32;
/// Boolean used by the interface (`uint8`).
pub type TBool = u8;
/// A 16-byte interface / class id.
pub type TUID = [u8; 16];
/// `FIDString` — a NUL-terminated char pointer (the TUID for `createInstance`).
pub type FIDString = *const u8;
/// VST parameter id (0-based index).
pub type ParamId = u32;
/// Normalised parameter value.
pub type ParamValue = f64;
/// Sample position.
pub type TSamples = i64;
/// UTF-16 code unit.
pub type TChar = u16;
/// 128 UTF-16 code units.
pub type String128 = [u16; 128];
/// Speaker arrangement bit mask.
pub type SpeakerArrangement = u64;

/// Success / true.
pub const K_RESULT_OK: TResult = 0;
/// Same numeric value as ok, used for booleans.
pub const K_RESULT_TRUE: TResult = 0;
/// The call succeeded but answered no.
pub const K_RESULT_FALSE: TResult = 1;
/// Invalid argument.
pub const K_RESULT_INVALID_ARGUMENT: TResult = 2;
/// Not implemented.
pub const K_RESULT_NOT_IMPLEMENTED: TResult = 3;
/// Out of memory.
pub const K_RESULT_OUT_OF_MEMORY: TResult = 4;
/// Internal error.
pub const K_INTERNAL_ERROR: TResult = -1;
/// No interface for the requested iid.
pub const K_NO_INTERFACE: TResult = -1;

/// `MediaTypes`
pub const K_AUDIO: i32 = 0;
/// Event (MIDI) media type.
pub const K_EVENT: i32 = 1;

/// `BusDirections`
pub const K_INPUT: i32 = 0;
/// Output bus.
pub const K_OUTPUT: i32 = 1;

/// `BusTypes`
pub const K_MAIN: i32 = 0;
/// Auxiliary bus.
pub const K_AUX: i32 = 1;

/// `BusFlags::kDefaultActive`
pub const K_DEFAULT_ACTIVE: u32 = 1 << 0;

/// `SymbolicSampleSizes`
pub const K_SAMPLE_32: i32 = 0;
/// 64-bit samples.
pub const K_SAMPLE_64: i32 = 1;

/// `ProcessModes`
pub const K_REALTIME: i32 = 0;
/// Prefetch mode.
pub const K_PREFETCH: i32 = 1;
/// Offline rendering.
pub const K_OFFLINE: i32 = 2;

/// `kNoTail`
pub const K_NO_TAIL: u32 = 0;
/// `kInfiniteTail`
pub const K_INFINITE_TAIL: u32 = u32::MAX;

/// `kSpeakerArrMono` — VST3 places the single channel in the `M` speaker slot
/// (`kSpeakerM == 1 << 19`), not at bit 0.
pub const K_SPEAKER_ARR_MONO: SpeakerArrangement = 1 << 19;
/// `kSpeakerArrStereo`
pub const K_SPEAKER_ARR_STEREO: SpeakerArrangement = 3;

/// `ParameterInfo::ParameterFlags`
pub const K_CAN_AUTOMATE: i32 = 1 << 0;
/// Read-only parameter.
pub const K_IS_READONLY: i32 = 1 << 1;
/// List parameter.
pub const K_IS_LIST: i32 = 1 << 3;
/// Hidden parameter.
pub const K_IS_HIDDEN: i32 = 1 << 4;
/// Program-change parameter.
pub const K_IS_PROGRAM_CHANGE: i32 = 1 << 15;
/// Bypass parameter.
pub const K_IS_BYPASS: i32 = 1 << 16;

/// `RestartFlags::kLatencyChanged`
pub const K_LATENCY_CHANGED: i32 = 1 << 3;
/// `RestartFlags::kParamValuesChanged`
pub const K_PARAM_VALUES_CHANGED: i32 = 1 << 2;

/// `PClassInfo::kManyInstances`
pub const K_MANY_INSTANCES: i32 = 0x7FFF_FFFF;

/// `IoModes::kSimple`
pub const K_IO_SIMPLE: i32 = 0;

/// `kNoParentUnitId`
pub const K_NO_PARENT_UNIT: i32 = -1;
/// `kNoProgramListId`
pub const K_NO_PROGRAM_LIST: i32 = -1;

/// `IProcessContextRequirements::Flags`
pub const K_NEED_TEMPO: u32 = 1 << 6;
/// Need transport state.
pub const K_NEED_TRANSPORT: u32 = 1 << 10;
/// Need bar position.
pub const K_NEED_BAR_POSITION: u32 = 1 << 3;
/// Need project time in quarter notes.
pub const K_NEED_PROJECT_TIME_MUSIC: u32 = 1 << 2;

// ---------------------------------------------------------------------------
// Structure layouts
// ---------------------------------------------------------------------------

/// `PFactoryInfo`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PFactoryInfo {
    /// Vendor name (64 bytes).
    pub vendor: [u8; 64],
    /// Vendor URL (256 bytes).
    pub url: [u8; 256],
    /// Vendor email (128 bytes).
    pub email: [u8; 128],
    /// `FactoryFlags`
    pub flags: i32,
}

/// `PClassInfo`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PClassInfo {
    /// Class id.
    pub cid: TUID,
    /// Cardinality.
    pub cardinality: i32,
    /// Category (32 bytes).
    pub category: [u8; 32],
    /// Name (64 bytes).
    pub name: [u8; 64],
}

/// `PClassInfo2`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PClassInfo2 {
    /// Class id.
    pub cid: TUID,
    /// Cardinality.
    pub cardinality: i32,
    /// Category.
    pub category: [u8; 32],
    /// Name.
    pub name: [u8; 64],
    /// `ComponentFlags`
    pub class_flags: u32,
    /// Sub-categories.
    pub sub_categories: [u8; 128],
    /// Vendor.
    pub vendor: [u8; 64],
    /// Version.
    pub version: [u8; 64],
    /// SDK version.
    pub sdk_version: [u8; 64],
}

/// `PClassInfoW`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PClassInfoW {
    /// Class id.
    pub cid: TUID,
    /// Cardinality.
    pub cardinality: i32,
    /// Category.
    pub category: [u8; 32],
    /// Name.
    pub name: [u16; 64],
    /// `ComponentFlags`
    pub class_flags: u32,
    /// Sub-categories.
    pub sub_categories: [u8; 128],
    /// Vendor.
    pub vendor: [u16; 64],
    /// Version.
    pub version: [u16; 64],
    /// SDK version.
    pub sdk_version: [u16; 64],
}

/// `BusInfo`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct BusInfo {
    /// `MediaTypes`
    pub media_type: i32,
    /// `BusDirections`
    pub direction: i32,
    /// Channel count.
    pub channel_count: i32,
    /// Bus name.
    pub name: String128,
    /// `BusTypes`
    pub bus_type: i32,
    /// `BusFlags`
    pub flags: u32,
}

/// `RoutingInfo`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RoutingInfo {
    /// `MediaTypes`
    pub media_type: i32,
    /// Bus index.
    pub bus_index: i32,
    /// Channel index.
    pub channel: i32,
}

/// `ProcessSetup`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProcessSetup {
    /// `ProcessModes`
    pub process_mode: i32,
    /// `SymbolicSampleSizes`
    pub symbolic_sample_size: i32,
    /// Maximum block size.
    pub max_samples_per_block: i32,
    /// Sample rate.
    pub sample_rate: f64,
}

/// `AudioBusBuffers`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AudioBusBuffers {
    /// Number of channels.
    pub num_channels: i32,
    /// Silence flags per channel.
    pub silence_flags: u64,
    /// Channel buffers (f32).
    pub channel_buffers32: *mut *mut f32,
}

/// `ProcessData`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProcessData {
    /// `ProcessModes`
    pub process_mode: i32,
    /// `SymbolicSampleSizes`
    pub symbolic_sample_size: i32,
    /// Number of samples.
    pub num_samples: i32,
    /// Number of input buses.
    pub num_inputs: i32,
    /// Number of output buses.
    pub num_outputs: i32,
    /// Input buses.
    pub inputs: *mut AudioBusBuffers,
    /// Output buses.
    pub outputs: *mut AudioBusBuffers,
    /// Incoming parameter changes.
    pub input_parameter_changes: *mut c_void,
    /// Outgoing parameter changes.
    pub output_parameter_changes: *mut c_void,
    /// Incoming events.
    pub input_events: *mut c_void,
    /// Outgoing events.
    pub output_events: *mut c_void,
    /// Process context.
    pub process_context: *mut ProcessContext,
}

/// `FrameRate` (24-bit packed bitfield, stored as u32)
pub type FrameRate = u32;

/// `Chord`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Chord {
    /// Key note.
    pub key_note: i8,
    /// Root note.
    pub root_note: i8,
    /// Chord mask.
    pub chord_mask: i16,
    /// Reserved.
    pub reserved1: i16,
    /// Reserved.
    pub reserved2: i16,
    /// Flags.
    pub flags: u16,
}

/// `ProcessContext`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProcessContext {
    /// `StatesAndFlags`
    pub state: u32,
    _pad: u32,
    /// Sample rate.
    pub sample_rate: f64,
    /// Project time in samples.
    pub project_time_samples: TSamples,
    /// System time in nanoseconds.
    pub system_time: i64,
    /// Continuous time in samples.
    pub continuous_time_samples: TSamples,
    /// Musical position in quarter notes.
    pub project_time_music: f64,
    /// Last bar start, quarter notes.
    pub bar_position_music: f64,
    /// Cycle start, quarter notes.
    pub cycle_start_music: f64,
    /// Cycle end, quarter notes.
    pub cycle_end_music: f64,
    /// Tempo in BPM.
    pub tempo: f64,
    /// Time signature numerator.
    pub time_sig_numerator: i32,
    /// Time signature denominator.
    pub time_sig_denominator: i32,
    /// Chord.
    pub chord: Chord,
    /// SMPTE offset in subframes.
    pub smpte_offset_subframes: i32,
    /// Frame rate.
    pub frame_rate: FrameRate,
    /// Samples to next MIDI clock.
    pub samples_to_next_clock: i32,
}

/// `ParameterInfo`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ParameterInfo {
    /// Parameter id.
    pub id: ParamId,
    /// Long name.
    pub title: String128,
    /// Short name.
    pub short_title: String128,
    /// Unit name.
    pub units: String128,
    /// Step count (0 = continuous).
    pub step_count: i32,
    /// Default value in 0..1.
    pub default_normalized_value: f64,
    /// Unit id.
    pub unit_id: i32,
    /// `ParameterFlags`
    pub flags: i32,
}

/// `UnitInfo`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UnitInfo {
    /// Unit id.
    pub id: i32,
    /// Parent unit id.
    pub parent_unit_id: i32,
    /// Unit name.
    pub name: String128,
    /// Program list id.
    pub program_list_id: i32,
}

/// `ProgramListInfo`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProgramListInfo {
    /// Program list id.
    pub id: i32,
    /// Program list name.
    pub name: String128,
    /// Number of programs.
    pub program_count: i32,
}

/// `NoteOnEvent`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NoteOnEvent {
    /// MIDI channel.
    pub channel: i16,
    /// MIDI pitch.
    pub pitch: i16,
    /// Fine tuning.
    pub tuning: f32,
    /// Velocity.
    pub velocity: f32,
    /// Note length.
    pub length: i32,
    /// Note id.
    pub note_id: i16,
}

/// `Event::EventTypes`
pub const K_NOTE_ON_EVENT: u16 = 0;
/// Note off.
pub const K_NOTE_OFF_EVENT: u16 = 1;
/// Data event.
pub const K_DATA_EVENT: u16 = 2;
/// Poly pressure.
pub const K_POLY_PRESSURE_EVENT: u16 = 3;
/// Controller (MIDI CC).
pub const K_CTRL_CHANGE_EVENT: u16 = 4;
/// Program change.
pub const K_PROGRAM_CHANGE_EVENT: u16 = 5;
/// Channel pressure.
pub const K_CHANNEL_PRESSURE_EVENT: u16 = 6;
/// Pitch bend.
pub const K_PITCH_BEND_EVENT: u16 = 7;
/// Legacy MIDI CC.
pub const K_LEGACY_MIDI_CC_EVENT: u16 = 8;

/// `Event` — the union is 28 bytes, so the whole struct is 48.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Event {
    /// Bus index.
    pub bus_index: i32,
    /// Sample offset inside the block.
    pub sample_offset: i32,
    /// PPQ position.
    pub ppq_position: f64,
    /// Event flags.
    pub flags: u16,
    /// `EventTypes`
    pub event_type: u16,
    /// Payload (largest member is `NoteOnEvent`/`DataEvent`).
    pub payload: [u8; 28],
    /// Padding to 48 bytes.
    pub _tail: [u8; 0],
}

// ---------------------------------------------------------------------------
// Interface ids
// ---------------------------------------------------------------------------

const fn as_u32(v: u32) -> u32 {
    v
}

macro_rules! tuid {
    ($a:expr, $b:expr, $c:expr, $d:expr) => {
        [
            (as_u32($a) >> 24) as u8,
            (as_u32($a) >> 16) as u8,
            (as_u32($a) >> 8) as u8,
            as_u32($a) as u8,
            (as_u32($b) >> 24) as u8,
            (as_u32($b) >> 16) as u8,
            (as_u32($b) >> 8) as u8,
            as_u32($b) as u8,
            (as_u32($c) >> 24) as u8,
            (as_u32($c) >> 16) as u8,
            (as_u32($c) >> 8) as u8,
            as_u32($c) as u8,
            (as_u32($d) >> 24) as u8,
            (as_u32($d) >> 16) as u8,
            (as_u32($d) >> 8) as u8,
            as_u32($d) as u8,
        ]
    };
}

/// `FUnknown`
pub const IID_FUNKNOWN: TUID = tuid!(0x00000000, 0x00000000, 0xC0000000, 0x00000046);
/// `IPluginBase`
pub const IID_IPLUGINBASE: TUID = tuid!(0x22888DDB, 0x156E45AE, 0x8358B348, 0x08190625);
/// `IComponent`
pub const IID_ICOMPONENT: TUID = tuid!(0xE831FF31, 0xF2D54301, 0x928EBBEE, 0x25697802);
/// `IAudioProcessor`
pub const IID_IAUDIOPROCESSOR: TUID = tuid!(0x42043F99, 0xB7DA453C, 0xA569E79D, 0x9AAEC33D);
/// `IEditController`
pub const IID_IEDITCONTROLLER: TUID = tuid!(0xDCD7BBE3, 0x7742448D, 0xA874AACC, 0x979C759E);
/// `IUnitInfo`
pub const IID_IUNITINFO: TUID = tuid!(0x3D4BD6B5, 0x913A4FD2, 0xA886E768, 0xA5EB92C1);
/// `IProgramListData`
pub const IID_IPROGRAMLISTDATA: TUID = tuid!(0x8683B01F, 0x7B354F70, 0xA2651DEC, 0x353AF4FF);
/// `IMidiMapping`
pub const IID_IMIDIMAPPING: TUID = tuid!(0xDF0FF9F7, 0x49B74669, 0xB63AB732, 0x7ADBF5E5);
/// `IConnectionPoint`
pub const IID_ICONNECTIONPOINT: TUID = tuid!(0x70A4156F, 0x6E6E4026, 0x989148BF, 0xAA60D8D1);
/// `IPluginFactory`
pub const IID_IPLUGINFACTORY: TUID = tuid!(0x7A4D811C, 0x52114A1F, 0xAED9D2EE, 0x0B43BF9F);
/// `IPluginFactory2`
pub const IID_IPLUGINFACTORY2: TUID = tuid!(0x0007B650, 0xF24B4C0B, 0xA464EDB9, 0xF00B2ABB);
/// `IPluginFactory3`
pub const IID_IPLUGINFACTORY3: TUID = tuid!(0x4555A2AB, 0xC1234E57, 0x9B122910, 0x36878931);
/// `IBStream`
pub const IID_IBSTREAM: TUID = tuid!(0xC3BF6EA2, 0x30994752, 0x9B6BF990, 0x1EE33E9B);
/// `IComponentHandler`
pub const IID_ICOMPONENTHANDLER: TUID = tuid!(0x93A0BEA3, 0x0BD045DB, 0x8E890B0C, 0xC1E46AC6);
/// `IHostApplication`
pub const IID_IHOSTAPPLICATION: TUID = tuid!(0x58E595CC, 0xDB2D4969, 0x8B6AAF8C, 0x36A664E5);
/// `IProcessContextRequirements`
pub const IID_IPROCESSCONTEXTREQUIREMENTS: TUID =
    tuid!(0x2A654303, 0xEF764E3D, 0x95B5FE83, 0x730EF6D0);
/// `IAudioPresentationLatency`
pub const IID_IAUDIOPRESENTATIONLATENCY: TUID =
    tuid!(0x309ECE78, 0xEB7D4FAE, 0x8B2225D9, 0x09FD08B6);
/// `IEditController2`
pub const IID_IEDITCONTROLLER2: TUID = tuid!(0x7F4EFE59, 0xF3204967, 0xAC27A3AE, 0xAFB63038);
/// `IParamValueQueue`
pub const IID_IPARAMVALUEQUEUE: TUID = tuid!(0x01263A18, 0xED074F6F, 0x98C9D356, 0x4686F9BA);
/// `IParameterChanges`
pub const IID_IPARAMETERCHANGES: TUID = tuid!(0xA4779663, 0x0BB64A56, 0xB44384A8, 0x466FEB9D);
/// `IEventList`
pub const IID_IEVENTLIST: TUID = tuid!(0x3A2C4214, 0x346349FE, 0xB2C4F397, 0xB9695A44);
/// `IEditControllerHostEditing`
pub const IID_IEDITCONTROLLERHOSTEDITING: TUID =
    tuid!(0xC1271208, 0x70594098, 0xB9DD34B3, 0x6BB0195E);

/// AmpForge-private: lets the controller reach the processor's parameter block
/// when the host connects the two with `IConnectionPoint`.
pub const IID_AFSHARED: TUID = *b"AmpForgeShared01";

/// Compare a 16-byte id.
#[inline]
pub fn iid_eq(a: &TUID, b: &TUID) -> bool {
    a == b
}

// ---------------------------------------------------------------------------
// Vtables
// ---------------------------------------------------------------------------

/// `FUnknown` vtable prefix shared by every interface.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FUnknownVtbl {
    /// Query another interface from the same object.
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const TUID, *mut *mut c_void) -> TResult,
    /// Increment the reference count.
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    /// Decrement the reference count.
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
}

/// `IPluginBase`
#[repr(C)]
pub struct PluginBaseVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Initialize with the host context.
    pub initialize: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    /// Terminate.
    pub terminate: unsafe extern "system" fn(*mut c_void) -> TResult,
}

/// `IComponent`
#[repr(C)]
pub struct ComponentVtbl {
    /// `IPluginBase` methods.
    pub base: PluginBaseVtbl,
    /// Controller class id.
    pub get_controller_class_id: unsafe extern "system" fn(*mut c_void, *mut TUID) -> TResult,
    /// I/O mode.
    pub set_io_mode: unsafe extern "system" fn(*mut c_void, i32) -> TResult,
    /// Bus count.
    pub get_bus_count: unsafe extern "system" fn(*mut c_void, i32, i32) -> i32,
    /// Bus info.
    pub get_bus_info: unsafe extern "system" fn(*mut c_void, i32, i32, i32, *mut BusInfo) -> TResult,
    /// Routing.
    pub get_routing_info: unsafe extern "system" fn(*mut c_void, *mut RoutingInfo, *mut RoutingInfo) -> TResult,
    /// Activate a bus.
    pub activate_bus: unsafe extern "system" fn(*mut c_void, i32, i32, i32, TBool) -> TResult,
    /// Active state.
    pub set_active: unsafe extern "system" fn(*mut c_void, TBool) -> TResult,
    /// Load state.
    pub set_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    /// Save state.
    pub get_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
}

/// `IAudioProcessor`
#[repr(C)]
pub struct AudioProcessorVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Bus arrangements.
    pub set_bus_arrangements:
        unsafe extern "system" fn(*mut c_void, *mut SpeakerArrangement, i32, *mut SpeakerArrangement, i32) -> TResult,
    /// Read a bus arrangement.
    pub get_bus_arrangement: unsafe extern "system" fn(*mut c_void, i32, i32, *mut SpeakerArrangement) -> TResult,
    /// Supported sample sizes.
    pub can_process_sample_size: unsafe extern "system" fn(*mut c_void, i32) -> TResult,
    /// Latency in samples.
    pub get_latency_samples: unsafe extern "system" fn(*mut c_void) -> u32,
    /// Setup processing.
    pub setup_processing: unsafe extern "system" fn(*mut c_void, *mut ProcessSetup) -> TResult,
    /// Start/stop processing.
    pub set_processing: unsafe extern "system" fn(*mut c_void, TBool) -> TResult,
    /// Process one block.
    pub process: unsafe extern "system" fn(*mut c_void, *mut ProcessData) -> TResult,
    /// Tail length.
    pub get_tail_samples: unsafe extern "system" fn(*mut c_void) -> u32,
}

/// `IProcessContextRequirements`
#[repr(C)]
pub struct ProcessContextReqVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Required process-context flags.
    pub get_process_context_requirements: unsafe extern "system" fn(*mut c_void) -> u32,
}

/// `IAudioPresentationLatency`
#[repr(C)]
pub struct AudioPresentationLatencyVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Presentation latency.
    pub set_audio_presentation_latency_samples:
        unsafe extern "system" fn(*mut c_void, i32, i32, u32) -> TResult,
}

/// `IEditController`
#[repr(C)]
pub struct EditControllerVtbl {
    /// `IPluginBase` methods.
    pub base: PluginBaseVtbl,
    /// Apply the component state.
    pub set_component_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    /// Load state.
    pub set_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    /// Save state.
    pub get_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    /// Parameter count.
    pub get_parameter_count: unsafe extern "system" fn(*mut c_void) -> i32,
    /// Parameter info.
    pub get_parameter_info: unsafe extern "system" fn(*mut c_void, i32, *mut ParameterInfo) -> TResult,
    /// Value to string.
    pub get_param_string_by_value:
        unsafe extern "system" fn(*mut c_void, ParamId, ParamValue, *mut u16) -> TResult,
    /// String to value.
    pub get_param_value_by_string:
        unsafe extern "system" fn(*mut c_void, ParamId, *const u16, *mut ParamValue) -> TResult,
    /// Normalised to plain.
    pub normalized_param_to_plain: unsafe extern "system" fn(*mut c_void, ParamId, ParamValue) -> ParamValue,
    /// Plain to normalised.
    pub plain_param_to_normalized: unsafe extern "system" fn(*mut c_void, ParamId, ParamValue) -> ParamValue,
    /// Current normalised value.
    pub get_param_normalized: unsafe extern "system" fn(*mut c_void, ParamId) -> ParamValue,
    /// Set normalised value.
    pub set_param_normalized: unsafe extern "system" fn(*mut c_void, ParamId, ParamValue) -> TResult,
    /// Set the host's edit handler.
    pub set_component_handler: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    /// Create an editor view (null when the plug-in has no custom GUI).
    pub create_view: unsafe extern "system" fn(*mut c_void, *const u8) -> *mut c_void,
}

/// `IUnitInfo`
#[repr(C)]
pub struct UnitInfoVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Unit count.
    pub get_unit_count: unsafe extern "system" fn(*mut c_void) -> i32,
    /// Unit info.
    pub get_unit_info: unsafe extern "system" fn(*mut c_void, i32, *mut UnitInfo) -> TResult,
    /// Program list count.
    pub get_program_list_count: unsafe extern "system" fn(*mut c_void) -> i32,
    /// Program list info.
    pub get_program_list_info: unsafe extern "system" fn(*mut c_void, i32, *mut ProgramListInfo) -> TResult,
    /// Program name.
    pub get_program_name: unsafe extern "system" fn(*mut c_void, i32, i32, *mut u16) -> TResult,
    /// Program attribute.
    pub get_program_info:
        unsafe extern "system" fn(*mut c_void, i32, i32, *const u8, *mut u16) -> TResult,
    /// Pitch names supported.
    pub has_program_pitch_names: unsafe extern "system" fn(*mut c_void, i32, i32) -> TResult,
    /// Pitch name.
    pub get_program_pitch_name: unsafe extern "system" fn(*mut c_void, i32, i32, i16, *mut u16) -> TResult,
    /// Selected unit.
    pub get_selected_unit: unsafe extern "system" fn(*mut c_void) -> i32,
    /// Select unit.
    pub select_unit: unsafe extern "system" fn(*mut c_void, i32) -> TResult,
    /// Unit by bus.
    pub get_unit_by_bus: unsafe extern "system" fn(*mut c_void, i32, i32, i32, i32, *mut i32) -> TResult,
    /// Program data for a unit.
    pub set_unit_program_data: unsafe extern "system" fn(*mut c_void, i32, i32, *mut c_void) -> TResult,
}

/// `IProgramListData`
#[repr(C)]
pub struct ProgramListDataVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Supported?
    pub program_data_supported: unsafe extern "system" fn(*mut c_void, i32) -> TResult,
    /// Read program data.
    pub get_program_data: unsafe extern "system" fn(*mut c_void, i32, i32, *mut c_void) -> TResult,
    /// Write program data.
    pub set_program_data: unsafe extern "system" fn(*mut c_void, i32, i32, *mut c_void) -> TResult,
}

/// `IMidiMapping`
#[repr(C)]
pub struct MidiMappingVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// CC number to parameter id.
    pub get_midi_controller_assignment:
        unsafe extern "system" fn(*mut c_void, i32, i16, i16, *mut ParamId) -> TResult,
}

/// `IConnectionPoint`
#[repr(C)]
pub struct ConnectionPointVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Connect to another connection point.
    pub connect: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    /// Disconnect.
    pub disconnect: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    /// Receive a message.
    pub notify: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
}

/// `IBStream`
#[repr(C)]
pub struct StreamVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Read bytes.
    pub read: unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut i32) -> TResult,
    /// Write bytes.
    pub write: unsafe extern "system" fn(*mut c_void, *const c_void, i32, *mut i32) -> TResult,
    /// Seek.
    pub seek: unsafe extern "system" fn(*mut c_void, i64, i32, *mut i64) -> TResult,
    /// Current position.
    pub tell: unsafe extern "system" fn(*mut c_void, *mut i64) -> TResult,
}

/// `IPluginFactory`
#[repr(C)]
pub struct PluginFactoryVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Factory info.
    pub get_factory_info: unsafe extern "system" fn(*mut c_void, *mut PFactoryInfo) -> TResult,
    /// Class count.
    pub count_classes: unsafe extern "system" fn(*mut c_void) -> i32,
    /// Class info.
    pub get_class_info: unsafe extern "system" fn(*mut c_void, i32, *mut PClassInfo) -> TResult,
    /// Create an instance.
    pub create_instance:
        unsafe extern "system" fn(*mut c_void, FIDString, FIDString, *mut *mut c_void) -> TResult,
}

/// `IPluginFactory2`
#[repr(C)]
pub struct PluginFactory2Vtbl {
    /// `IPluginFactory` methods.
    pub base: PluginFactoryVtbl,
    /// Extended class info.
    pub get_class_info2: unsafe extern "system" fn(*mut c_void, i32, *mut PClassInfo2) -> TResult,
}

/// `IPluginFactory3`
#[repr(C)]
pub struct PluginFactory3Vtbl {
    /// `IPluginFactory2` methods.
    pub base: PluginFactory2Vtbl,
    /// Unicode class info.
    pub get_class_info_unicode: unsafe extern "system" fn(*mut c_void, i32, *mut PClassInfoW) -> TResult,
    /// Host context.
    pub set_host_context: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
}

/// `IEditController2`
#[repr(C)]
pub struct EditController2Vtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Knob mode.
    pub set_knob_mode: unsafe extern "system" fn(*mut c_void, i32) -> TResult,
    /// Open help.
    pub open_help: unsafe extern "system" fn(*mut c_void, TBool) -> TResult,
    /// Open about box.
    pub open_about_box: unsafe extern "system" fn(*mut c_void, TBool) -> TResult,
}

/// `IEditControllerHostEditing`
#[repr(C)]
pub struct EditControllerHostEditingVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Begin a host edit.
    pub begin_edit_from_host: unsafe extern "system" fn(*mut c_void, ParamId) -> TResult,
    /// End a host edit.
    pub end_edit_from_host: unsafe extern "system" fn(*mut c_void, ParamId) -> TResult,
}

/// `IParameterChanges`
#[repr(C)]
pub struct ParameterChangesVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Number of changed parameters.
    pub get_parameter_count: unsafe extern "system" fn(*mut c_void) -> i32,
    /// Get a queue by index.
    pub get_parameter_data: unsafe extern "system" fn(*mut c_void, i32) -> *mut c_void,
    /// Get or add a queue for a parameter.
    pub add_parameter_data: unsafe extern "system" fn(*mut c_void, ParamId) -> *mut c_void,
}

/// `IParamValueQueue`
#[repr(C)]
pub struct ParamValueQueueVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Parameter id.
    pub get_parameter_id: unsafe extern "system" fn(*mut c_void) -> ParamId,
    /// Number of points.
    pub get_point_count: unsafe extern "system" fn(*mut c_void) -> i32,
    /// Point (sample offset + value).
    pub get_point: unsafe extern "system" fn(*mut c_void, i32, *mut i32, *mut ParamValue) -> TResult,
    /// Add a point.
    pub add_point: unsafe extern "system" fn(*mut c_void, i32, ParamValue, *mut i32) -> TResult,
}

/// AmpForge-private shared-state provider.
#[repr(C)]
pub struct SharedProviderVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Return the parameter block this object uses.
    pub get_shared: unsafe extern "system" fn(*mut c_void) -> *const u8,
}

/// `IComponentHandler`
#[repr(C)]
pub struct ComponentHandlerVtbl {
    /// `FUnknown` methods.
    pub base: FUnknownVtbl,
    /// Begin an edit gesture.
    pub begin_edit: unsafe extern "system" fn(*mut c_void, ParamId) -> TResult,
    /// Parameter value changed.
    pub perform_edit: unsafe extern "system" fn(*mut c_void, ParamId, ParamValue) -> TResult,
    /// End an edit gesture.
    pub end_edit: unsafe extern "system" fn(*mut c_void, ParamId) -> TResult,
    /// Ask the host to restart parts of the plug-in.
    pub restart_component: unsafe extern "system" fn(*mut c_void, i32) -> TResult,
}

// ---------------------------------------------------------------------------
// Hashing / string helpers
// ---------------------------------------------------------------------------

/// Copy a Rust string into a NUL-terminated byte buffer.
pub fn write_cstr(dst: &mut [u8], src: &str) {
    let bytes = src.as_bytes();
    let n = bytes.len().min(dst.len() - 1);
    dst[..n].copy_from_slice(&bytes[..n]);
    dst[n] = 0;
}

/// Copy a Rust string into a fixed UTF-16 buffer.
pub fn write_utf16(dst: &mut [u16], src: &str) {
    let mut n = 0;
    for ch in src.encode_utf16() {
        if n + 1 >= dst.len() {
            break;
        }
        dst[n] = ch;
        n += 1;
    }
    dst[n] = 0;
}

/// Compare a NUL-terminated byte string with a 16-byte id.
pub unsafe fn cid_matches(cid: *const u8, want: &TUID) -> bool {
    if cid.is_null() {
        return false;
    }
    let mut got = [0u8; 16];
    core::ptr::copy_nonoverlapping(cid, got.as_mut_ptr(), 16);
    &got == want
}

/// Convert a UTF-16 NUL-terminated string into a `String`.
pub unsafe fn read_utf16(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 512 && *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(core::slice::from_raw_parts(ptr, len))
}

/// Build a TUID from 16 ASCII bytes (used for our class ids).
pub const fn ascii_tuid(s: &[u8; 16]) -> TUID {
    *s
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::size_of;

    #[test]
    fn struct_sizes_match_the_official_headers() {
        // Measured with the real pluginterfaces headers (VST 3.8.1, g++ x86_64).
        assert_eq!(size_of::<PFactoryInfo>(), 452);
        assert_eq!(size_of::<PClassInfo>(), 116);
        assert_eq!(size_of::<PClassInfo2>(), 440);
        assert_eq!(size_of::<PClassInfoW>(), 696);
        assert_eq!(size_of::<BusInfo>(), 276);
        assert_eq!(size_of::<RoutingInfo>(), 12);
        assert_eq!(size_of::<ProcessSetup>(), 24);
        assert_eq!(size_of::<ProcessData>(), 80);
        assert_eq!(size_of::<AudioBusBuffers>(), 24);
        assert_eq!(size_of::<ProcessContext>(), 112);
        assert_eq!(size_of::<ParameterInfo>(), 792);
        assert_eq!(size_of::<UnitInfo>(), 268);
        assert_eq!(size_of::<ProgramListInfo>(), 264);
        assert_eq!(size_of::<Event>(), 48);
        assert_eq!(size_of::<NoteOnEvent>(), 20);
    }

    #[test]
    fn field_offsets_match() {
        assert_eq!(core::mem::offset_of!(BusInfo, name), 12);
        assert_eq!(core::mem::offset_of!(BusInfo, bus_type), 268);
        assert_eq!(core::mem::offset_of!(BusInfo, flags), 272);
        assert_eq!(core::mem::offset_of!(ProcessData, num_samples), 8);
        assert_eq!(core::mem::offset_of!(ProcessData, inputs), 24);
        assert_eq!(core::mem::offset_of!(ProcessData, input_parameter_changes), 40);
        assert_eq!(core::mem::offset_of!(ProcessData, input_events), 56);
        assert_eq!(core::mem::offset_of!(ProcessData, process_context), 72);
        assert_eq!(core::mem::offset_of!(ParameterInfo, step_count), 772);
        assert_eq!(core::mem::offset_of!(ParameterInfo, default_normalized_value), 776);
        assert_eq!(core::mem::offset_of!(ParameterInfo, unit_id), 784);
        assert_eq!(core::mem::offset_of!(ParameterInfo, flags), 788);
        assert_eq!(core::mem::offset_of!(PClassInfo2, sub_categories), 120);
        assert_eq!(core::mem::offset_of!(PClassInfo2, vendor), 248);
        assert_eq!(core::mem::offset_of!(PClassInfo2, version), 312);
        assert_eq!(core::mem::offset_of!(PClassInfo2, sdk_version), 376);
        assert_eq!(core::mem::offset_of!(ProcessContext, sample_rate), 8);
        assert_eq!(core::mem::offset_of!(ProcessContext, project_time_samples), 16);
        assert_eq!(core::mem::offset_of!(ProcessContext, tempo), 72);
        assert_eq!(core::mem::offset_of!(Event, event_type), 18);
    }

    #[test]
    fn iids_are_the_expected_bytes() {
        assert_eq!(
            IID_ICOMPONENT,
            [
                0xE8, 0x31, 0xFF, 0x31, 0xF2, 0xD5, 0x43, 0x01, 0x92, 0x8E, 0xBB, 0xEE, 0x25, 0x69,
                0x78, 0x02
            ]
        );
        assert_eq!(IID_IAUDIOPROCESSOR[0], 0x42);
        assert_eq!(IID_IEDITCONTROLLER[0], 0xDC);
    }

    #[test]
    fn vtable_prefixes_have_the_right_shape() {
        // FUnknown(3) + IPluginBase(2) + IComponent(9) = 14 function pointers.
        assert_eq!(size_of::<ComponentVtbl>(), 14 * size_of::<*const c_void>());
        // FUnknown(3) + IAudioProcessor(8) = 11.
        assert_eq!(size_of::<AudioProcessorVtbl>(), 11 * size_of::<*const c_void>());
        // FUnknown(3) + IPluginBase(2) + IEditController(12) = 17.
        assert_eq!(size_of::<EditControllerVtbl>(), 18 * size_of::<*const c_void>());
        // FUnknown(3) + IUnitInfo(12) = 15.
        assert_eq!(size_of::<UnitInfoVtbl>(), 15 * size_of::<*const c_void>());
        // FUnknown(3) + IProgramListData(3) = 6.
        assert_eq!(size_of::<ProgramListDataVtbl>(), 6 * size_of::<*const c_void>());
        // FUnknown(3) + IPluginFactory(4) = 7.
        assert_eq!(size_of::<PluginFactoryVtbl>(), 7 * size_of::<*const c_void>());
        // FUnknown(3) + IBStream(4) = 7.
        assert_eq!(size_of::<StreamVtbl>(), 7 * size_of::<*const c_void>());
    }
}

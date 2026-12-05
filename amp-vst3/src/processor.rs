//! The audio processor: `IComponent` + `IAudioProcessor` (+ unit info, MIDI
//! mapping, connection point, process-context requirements).
//!
//! All of these interfaces live in one COM object. Each interface slot holds a
//! vtable pointer, and `queryInterface` returns the address of that slot, so the
//! object behaves like a C++ multiply-inheriting class. The shared thunks
//! recover the object start by comparing the vtable pointer they were called
//! through against the known static vtables.

use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::Arc;

use amp_core::chain::{Engine, PrepareCtx};
use amp_core::params::{self, Params};

use crate::abi::*;
use crate::programs;
use crate::shared::{self, Shared};
use crate::stream;

/// Maximum block we hand to the engine at once (it chunks larger blocks).
const MAX_CHUNK: usize = 4096;
/// `ProcessContext::StatesAndFlags::kTempoValid`
const K_TEMPO_VALID: u32 = 1 << 10;

/// Everything the processor owns beyond its vtable slots.
pub struct ProcInner {
    /// Parameters shared with the edit controller.
    pub shared: Arc<Shared>,
    /// The DSP engine.
    pub engine: Engine,
    /// Local parameter cache handed to the engine.
    pub params: Params,
    /// Generation of `shared` the local cache reflects.
    pub generation: u32,
    /// Host sample rate.
    pub sample_rate: f64,
    /// Maximum block size from `setupProcessing`.
    pub max_block: usize,
    /// Host asked us to process.
    pub processing: bool,
    /// Host activated the component.
    pub active: bool,
    /// Current input channel count (1 or 2).
    pub in_channels: usize,
    /// Current output channel count (1 or 2).
    pub out_channels: usize,
    /// Reported latency.
    pub latency: u32,
    /// Tempo in BPM.
    pub tempo: f32,
    /// Connection-point peer, if connected.
    pub peer: AtomicPtr<c_void>,
    /// Host application context.
    pub host: *mut c_void,
    /// Scratch buffers (always 2 channels).
    pub scratch_l: Vec<f32>,
    pub scratch_r: Vec<f32>,
}

impl ProcInner {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            engine: Engine::new(),
            params: Params::new(),
            generation: 0,
            sample_rate: 48_000.0,
            max_block: 0,
            processing: false,
            active: false,
            in_channels: 2,
            out_channels: 2,
            latency: 0,
            tempo: 120.0,
            peer: AtomicPtr::new(ptr::null_mut()),
            host: ptr::null_mut(),
            scratch_l: vec![0.0; MAX_CHUNK],
            scratch_r: vec![0.0; MAX_CHUNK],
        }
    }
}

/// The component object.
#[repr(C)]
pub struct Processor {
    vtbl_component: *const ComponentVtbl,
    vtbl_audio: *const AudioProcessorVtbl,
    vtbl_context: *const ProcessContextReqVtbl,
    vtbl_presentation: *const AudioPresentationLatencyVtbl,
    vtbl_unit: *const UnitInfoVtbl,
    vtbl_midi: *const MidiMappingVtbl,
    vtbl_conn: *const ConnectionPointVtbl,
    vtbl_provider: *const SharedProviderVtbl,
    refs: AtomicU32,
    inner: *mut ProcInner,
}

impl Processor {
    /// Allocate a processor with its own shared parameter block.
    pub fn new(shared: Arc<Shared>) -> *mut Self {
        let inner = Box::into_raw(Box::new(ProcInner::new(shared)));
        let me = Box::new(Self {
            vtbl_component: &COMPONENT_VTBL,
            vtbl_audio: &AUDIO_VTBL,
            vtbl_context: &CONTEXT_VTBL,
            vtbl_presentation: &PRESENTATION_VTBL,
            vtbl_unit: &UNIT_VTBL,
            vtbl_midi: &MIDI_VTBL,
            vtbl_conn: &CONN_VTBL,
            vtbl_provider: &PROVIDER_VTBL,
            refs: AtomicU32::new(1),
            inner,
        });
        Box::into_raw(me)
    }
}

// ---------------------------------------------------------------------------
// Object recovery
// ---------------------------------------------------------------------------

unsafe fn base_of(this: *mut c_void) -> *mut Processor {
    let vt = *(this as *mut *const c_void);
    let p = this as *mut u8;
    if vt == &COMPONENT_VTBL as *const _ as *const c_void {
        p as *mut Processor
    } else if vt == &AUDIO_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Processor, vtbl_audio)) as *mut Processor
    } else if vt == &CONTEXT_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Processor, vtbl_context)) as *mut Processor
    } else if vt == &PRESENTATION_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Processor, vtbl_presentation)) as *mut Processor
    } else if vt == &UNIT_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Processor, vtbl_unit)) as *mut Processor
    } else if vt == &MIDI_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Processor, vtbl_midi)) as *mut Processor
    } else if vt == &CONN_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Processor, vtbl_conn)) as *mut Processor
    } else if vt == &PROVIDER_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Processor, vtbl_provider)) as *mut Processor
    } else {
        p as *mut Processor
    }
}

#[inline]
unsafe fn inner_of(this: *mut c_void) -> &'static mut ProcInner {
    &mut *(*base_of(this)).inner
}

unsafe fn query_any(this: *mut c_void, iid: *const TUID, out: *mut *mut c_void) -> TResult {
    if out.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    *out = ptr::null_mut();
    if this.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let base = base_of(this);
    let b = &*base;
    let target: *mut c_void = if iid.is_null() {
        this
    } else {
        let id = &*iid;
        if iid_eq(id, &IID_FUNKNOWN) || iid_eq(id, &IID_IPLUGINBASE) || iid_eq(id, &IID_ICOMPONENT) {
            &b.vtbl_component as *const _ as *mut c_void
        } else if iid_eq(id, &IID_IAUDIOPROCESSOR) {
            &b.vtbl_audio as *const _ as *mut c_void
        } else if iid_eq(id, &IID_IPROCESSCONTEXTREQUIREMENTS) {
            &b.vtbl_context as *const _ as *mut c_void
        } else if iid_eq(id, &IID_IAUDIOPRESENTATIONLATENCY) {
            &b.vtbl_presentation as *const _ as *mut c_void
        } else if iid_eq(id, &IID_IUNITINFO) {
            &b.vtbl_unit as *const _ as *mut c_void
        } else if iid_eq(id, &IID_IMIDIMAPPING) {
            &b.vtbl_midi as *const _ as *mut c_void
        } else if iid_eq(id, &IID_ICONNECTIONPOINT) {
            &b.vtbl_conn as *const _ as *mut c_void
        } else if iid_eq(id, &IID_AFSHARED) {
            &b.vtbl_provider as *const _ as *mut c_void
        } else {
            return K_NO_INTERFACE;
        }
    };
    // The address of the vtable slot *is* the interface pointer.
    *out = target;
    (*base).refs.fetch_add(1, Ordering::Relaxed);
    K_RESULT_OK
}

unsafe extern "system" fn obj_query(
    this: *mut c_void,
    iid: *const TUID,
    out: *mut *mut c_void,
) -> TResult {
    query_any(this, iid, out)
}

unsafe extern "system" fn obj_add_ref(this: *mut c_void) -> u32 {
    let base = base_of(this);
    (*base).refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn obj_release(this: *mut c_void) -> u32 {
    let base = base_of(this);
    let n = (*base).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        let boxed = Box::from_raw(base);
        drop(Box::from_raw(boxed.inner));
    }
    n
}

// ---------------------------------------------------------------------------
// IComponent / IPluginBase
// ---------------------------------------------------------------------------

unsafe extern "system" fn c_initialize(this: *mut c_void, context: *mut c_void) -> TResult {
    inner_of(this).host = context;
    K_RESULT_OK
}

unsafe extern "system" fn c_terminate(_this: *mut c_void) -> TResult {
    K_RESULT_OK
}

unsafe extern "system" fn c_get_controller_class_id(
    _this: *mut c_void,
    cid: *mut TUID,
) -> TResult {
    if cid.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    *cid = crate::factory::CONTROLLER_CID;
    K_RESULT_OK
}

unsafe extern "system" fn c_set_io_mode(_this: *mut c_void, mode: i32) -> TResult {
    // Simple mode is the default a host asks for; only advanced/offline modes
    // are optional and may be refused.
    if mode == K_IO_SIMPLE {
        K_RESULT_OK
    } else {
        K_RESULT_NOT_IMPLEMENTED
    }
}

unsafe extern "system" fn c_get_bus_count(_this: *mut c_void, media: i32, dir: i32) -> i32 {
    if media == K_AUDIO && (dir == K_INPUT || dir == K_OUTPUT) {
        1
    } else {
        0
    }
}

unsafe extern "system" fn c_get_bus_info(
    this: *mut c_void,
    media: i32,
    dir: i32,
    index: i32,
    info: *mut BusInfo,
) -> TResult {
    if info.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    if media != K_AUDIO || index != 0 || (dir != K_INPUT && dir != K_OUTPUT) {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let inner = inner_of(this);
    let b = &mut *info;
    b.media_type = K_AUDIO;
    b.direction = dir;
    b.channel_count = if dir == K_INPUT {
        inner.in_channels as i32
    } else {
        inner.out_channels as i32
    };
    write_utf16(&mut b.name, if dir == K_INPUT { "Input" } else { "Output" });
    b.bus_type = K_MAIN;
    b.flags = K_DEFAULT_ACTIVE;
    K_RESULT_OK
}

unsafe extern "system" fn c_get_routing_info(
    this: *mut c_void,
    in_info: *mut RoutingInfo,
    out_info: *mut RoutingInfo,
) -> TResult {
    let out_channels = inner_of(this).out_channels as i32;
    let mut channel = 0i32;
    if !in_info.is_null() {
        let r = &mut *in_info;
        r.media_type = K_AUDIO;
        r.bus_index = 0;
        channel = r.channel;
    }
    if !out_info.is_null() {
        let r = &mut *out_info;
        r.media_type = K_AUDIO;
        r.bus_index = 0;
        // A stereo effect maps input channel n to output channel n; -1 (all
        // channels) stays -1, and a channel beyond the output width folds to
        // the last one.
        r.channel = if channel < 0 {
            -1
        } else {
            channel.min(out_channels.saturating_sub(1))
        };
    }
    K_RESULT_OK
}

unsafe extern "system" fn c_activate_bus(
    _this: *mut c_void,
    media: i32,
    dir: i32,
    index: i32,
    _state: TBool,
) -> TResult {
    if media == K_AUDIO && index == 0 && (dir == K_INPUT || dir == K_OUTPUT) {
        K_RESULT_OK
    } else {
        K_RESULT_INVALID_ARGUMENT
    }
}

unsafe extern "system" fn c_set_active(this: *mut c_void, state: TBool) -> TResult {
    let inner = inner_of(this);
    let active = state != 0;
    if active && !inner.active {
        inner.engine.reset();
    }
    inner.active = active;
    K_RESULT_OK
}

unsafe extern "system" fn c_set_state(this: *mut c_void, stream: *mut c_void) -> TResult {
    let inner = inner_of(this);
    if stream.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    if shared::load_state(&inner.shared, stream) {
        inner.generation = 0;
        // Old delay/reverb tails must not leak into the newly loaded preset.
        inner.engine.reset();
        K_RESULT_OK
    } else {
        K_RESULT_FALSE
    }
}

unsafe extern "system" fn c_get_state(this: *mut c_void, stream: *mut c_void) -> TResult {
    let inner = inner_of(this);
    if stream.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    if shared::save_state(&inner.shared, stream) {
        K_RESULT_OK
    } else {
        K_RESULT_FALSE
    }
}

// ---------------------------------------------------------------------------
// IAudioProcessor
// ---------------------------------------------------------------------------

unsafe extern "system" fn a_set_bus_arrangements(
    this: *mut c_void,
    inputs: *mut SpeakerArrangement,
    num_ins: i32,
    outputs: *mut SpeakerArrangement,
    num_outs: i32,
) -> TResult {
    if num_ins != 1 || num_outs != 1 || inputs.is_null() || outputs.is_null() {
        return K_RESULT_FALSE;
    }
    let i = *inputs;
    let o = *outputs;
    let (cin, cout) = match (i, o) {
        (K_SPEAKER_ARR_MONO, K_SPEAKER_ARR_MONO) => (1, 1),
        (K_SPEAKER_ARR_MONO, K_SPEAKER_ARR_STEREO) => (1, 2),
        (K_SPEAKER_ARR_STEREO, K_SPEAKER_ARR_STEREO) => (2, 2),
        (K_SPEAKER_ARR_STEREO, K_SPEAKER_ARR_MONO) => (2, 1),
        _ => return K_RESULT_FALSE,
    };
    let inner = inner_of(this);
    inner.in_channels = cin;
    inner.out_channels = cout;
    K_RESULT_OK
}

unsafe extern "system" fn a_get_bus_arrangement(
    this: *mut c_void,
    dir: i32,
    index: i32,
    arr: *mut SpeakerArrangement,
) -> TResult {
    if arr.is_null() || index != 0 || (dir != K_INPUT && dir != K_OUTPUT) {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let inner = inner_of(this);
    let ch = if dir == K_INPUT {
        inner.in_channels
    } else {
        inner.out_channels
    };
    *arr = if ch == 1 {
        K_SPEAKER_ARR_MONO
    } else {
        K_SPEAKER_ARR_STEREO
    };
    K_RESULT_OK
}

unsafe extern "system" fn a_can_process_sample_size(_this: *mut c_void, size: i32) -> TResult {
    if size == K_SAMPLE_32 {
        K_RESULT_TRUE
    } else {
        K_RESULT_FALSE
    }
}

unsafe extern "system" fn a_get_latency_samples(this: *mut c_void) -> u32 {
    // Pure read: latency depends only on the oversampling choice. Never touch
    // the engine here — this may be called from the UI thread while audio runs.
    let inner = inner_of(this);
    let choice = inner.shared.get(params::ENG_OS) as usize;
    inner
        .shared
        .reported_latency
        .store(Engine::latency_for_os_choice(choice), Ordering::Relaxed);
    Engine::latency_for_os_choice(choice)
}

unsafe extern "system" fn a_setup_processing(
    this: *mut c_void,
    setup: *mut ProcessSetup,
) -> TResult {
    if setup.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let s = &*setup;
    if s.symbolic_sample_size != K_SAMPLE_32
        || s.sample_rate < 1000.0
        || s.sample_rate > 768_000.0
        || s.max_samples_per_block <= 0
    {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let inner = inner_of(this);
    inner.sample_rate = s.sample_rate;
    inner.max_block = (s.max_samples_per_block as usize).clamp(1, MAX_CHUNK);
    inner.engine.prepare(&PrepareCtx {
        sample_rate: s.sample_rate as f32,
        max_block: inner.max_block,
    });
    // A host may restore session state before calling setupProcessing. Apply
    // that snapshot to the freshly prepared engine; otherwise the first block
    // would run factory defaults and silently lose the saved sound.
    inner.shared.snapshot(&mut inner.params);
    inner.engine.set_params(&inner.params);
    inner.generation = inner.shared.generation();
    inner.latency = inner.engine.latency();
    inner
        .shared
        .sample_rate
        .store((s.sample_rate as f32).to_bits(), Ordering::Relaxed);
    inner
        .shared
        .reported_latency
        .store(inner.latency, Ordering::Relaxed);
    K_RESULT_OK
}

unsafe extern "system" fn a_set_processing(this: *mut c_void, state: TBool) -> TResult {
    let inner = inner_of(this);
    inner.processing = state != 0;
    if !inner.processing {
        inner.engine.reset();
    }
    K_RESULT_OK
}

unsafe extern "system" fn a_get_tail_samples(_this: *mut c_void) -> u32 {
    K_INFINITE_TAIL
}

/// Apply every parameter-change queue's last point (hosts send the points that
/// fall inside this block).
unsafe fn apply_param_queues(changes: *mut c_void, shared: &Shared) {
    let vtbl = *(changes as *mut *const ParameterChangesVtbl);
    let count = ((*vtbl).get_parameter_count)(changes);
    for i in 0..count {
        let q = ((*vtbl).get_parameter_data)(changes, i);
        if q.is_null() {
            continue;
        }
        let qvtbl = *(q as *mut *const ParamValueQueueVtbl);
        let id = ((*qvtbl).get_parameter_id)(q);
        if id as usize >= params::PARAM_COUNT {
            continue;
        }
        let points = ((*qvtbl).get_point_count)(q);
        if points <= 0 {
            continue;
        }
        let mut sample_offset = 0i32;
        let mut value = 0f64;
        if ((*qvtbl).get_point)(q, points - 1, &mut sample_offset, &mut value) == K_RESULT_OK
            && value.is_finite()
        {
            shared.set_norm(id, value as f32);
        }
    }
}

unsafe extern "system" fn a_process(this: *mut c_void, data: *mut ProcessData) -> TResult {
    if data.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let inner = inner_of(this);
    if !inner.processing {
        return K_RESULT_OK;
    }
    let d = &*data;
    let n_total = d.num_samples.max(0) as usize;
    if n_total == 0 {
        return K_RESULT_OK;
    }

    // 1. Automation and tempo.
    if !d.input_parameter_changes.is_null() {
        apply_param_queues(d.input_parameter_changes, &inner.shared);
    }
    if !d.process_context.is_null() {
        let ctx = &*d.process_context;
        // Only trust the tempo field when the host marks it valid.
        let tempo = ctx.tempo as f32;
        if ctx.state & K_TEMPO_VALID != 0
            && tempo > 10.0
            && tempo < 1000.0
            && (tempo - inner.tempo).abs() > 1e-3
        {
            inner.tempo = tempo;
            inner.shared.tempo.store(tempo.to_bits(), Ordering::Relaxed);
            inner.engine.set_tempo(tempo);
        }
    }

    // 2. Pull parameters if anything changed since the last block.
    let gen = inner.shared.generation();
    if gen != inner.generation {
        inner.shared.snapshot(&mut inner.params);
        inner.engine.set_params(&inner.params);
        inner.generation = gen;
        let lat = inner.engine.latency();
        if lat != inner.latency {
            inner.latency = lat;
            inner
                .shared
                .reported_latency
                .store(lat, Ordering::Relaxed);
        }
    }

    // 3. Channel pointers.
    let mut in_l: *const f32 = ptr::null();
    let mut in_r: *const f32 = ptr::null();
    if d.num_inputs > 0 && !d.inputs.is_null() {
        let bus = &*d.inputs;
        if !bus.channel_buffers32.is_null() && bus.num_channels > 0 {
            // The host is allowed to leave the buffer contents undefined when
            // a channel is flagged silent. Treat those channels as zeros
            // instead of amplifying whatever happens to be in memory.
            let all_silent = bus.silence_flags == u64::MAX;
            if !all_silent && (bus.silence_flags & 1) == 0 {
                in_l = *bus.channel_buffers32 as *const f32;
            }
            if bus.num_channels > 1 && !all_silent && (bus.silence_flags & 2) == 0 {
                in_r = *bus.channel_buffers32.add(1) as *const f32;
            }
        }
    }
    let mut out_l: *mut f32 = ptr::null_mut();
    let mut out_r: *mut f32 = ptr::null_mut();
    let mut out_channels = 0i32;
    let mut out_cb: *mut *mut f32 = ptr::null_mut();
    if d.num_outputs > 0 && !d.outputs.is_null() {
        let bus = &*d.outputs;
        out_channels = bus.num_channels;
        out_cb = bus.channel_buffers32;
        if !out_cb.is_null() && out_channels > 0 {
            out_l = *out_cb;
            if out_channels > 1 {
                out_r = *out_cb.add(1);
            }
        }
    }

    // 4. Process in chunks the engine's internal buffers can hold.
    let mut off = 0usize;
    while off < n_total {
        let step = (n_total - off).min(inner.max_block.max(1)).min(MAX_CHUNK);
        let sl = &mut inner.scratch_l[..step];
        let sr = &mut inner.scratch_r[..step];
        if in_l.is_null() {
            sl.fill(0.0);
        } else {
            ptr::copy_nonoverlapping(in_l.add(off), sl.as_mut_ptr(), step);
        }
        if in_r.is_null() {
            sr.copy_from_slice(sl);
        } else {
            ptr::copy_nonoverlapping(in_r.add(off), sr.as_mut_ptr(), step);
        }
        inner.engine.process(sl, sr);
        if !out_l.is_null() {
            ptr::copy_nonoverlapping(sl.as_ptr(), out_l.add(off), step);
            if !out_r.is_null() {
                ptr::copy_nonoverlapping(sr.as_ptr(), out_r.add(off), step);
            } else if out_channels == 1 {
                // Fold to mono for a mono output bus.
                for i in 0..step {
                    *out_l.add(off + i) = 0.5 * (sl[i] + sr[i]);
                }
            }
        }
        // Any extra surround channels stay silent.
        if !out_cb.is_null() {
            for ch in 2..out_channels {
                let p = *out_cb.add(ch as usize);
                if !p.is_null() {
                    ptr::write_bytes(p.add(off), 0, step);
                }
            }
        }
        off += step;
    }

    K_RESULT_OK
}

// ---------------------------------------------------------------------------
// IProcessContextRequirements / IAudioPresentationLatency
// ---------------------------------------------------------------------------

unsafe extern "system" fn pc_requirements(_this: *mut c_void) -> u32 {
    // Only tempo is used (delay/reverb sync). Asking for transport and bar
    // position as well makes some hosts do needless work every block.
    K_NEED_TEMPO
}

unsafe extern "system" fn pl_set_latency(
    _this: *mut c_void,
    _dir: i32,
    _bus: i32,
    _samples: u32,
) -> TResult {
    K_RESULT_OK
}

// ---------------------------------------------------------------------------
// IUnitInfo
// ---------------------------------------------------------------------------

unsafe extern "system" fn u_get_unit_count(_this: *mut c_void) -> i32 {
    1
}

unsafe extern "system" fn u_get_unit_info(
    _this: *mut c_void,
    index: i32,
    info: *mut UnitInfo,
) -> TResult {
    if index != 0 || info.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    programs::fill_unit(info);
    K_RESULT_OK
}

unsafe extern "system" fn u_get_program_list_count(_this: *mut c_void) -> i32 {
    1
}

unsafe extern "system" fn u_get_program_list_info(
    _this: *mut c_void,
    index: i32,
    info: *mut ProgramListInfo,
) -> TResult {
    if index != 0 || info.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    programs::fill_list(info);
    K_RESULT_OK
}

unsafe extern "system" fn u_get_program_name(
    _this: *mut c_void,
    list: i32,
    index: i32,
    name: *mut u16,
) -> TResult {
    if list != programs::PROGRAM_LIST_ID || name.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    match programs::name(index) {
        Some(n) => {
            let dst = core::slice::from_raw_parts_mut(name, 128);
            write_utf16(dst, n);
            K_RESULT_OK
        }
        None => K_RESULT_INVALID_ARGUMENT,
    }
}

unsafe extern "system" fn u_get_program_info(
    _this: *mut c_void,
    list: i32,
    index: i32,
    attribute: *const u8,
    value: *mut u16,
) -> TResult {
    if list != programs::PROGRAM_LIST_ID || attribute.is_null() || value.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let key = unsafe { core::ffi::CStr::from_ptr(attribute as *const core::ffi::c_char) }
        .to_string_lossy()
        .to_string();
    let text = match key.as_str() {
        "Category" | "CategoryName" => programs::category(index),
        "Comment" | "Description" => programs::description(index),
        _ => None,
    };
    match text {
        Some(t) => {
            let dst = core::slice::from_raw_parts_mut(value, 128);
            write_utf16(dst, t);
            K_RESULT_OK
        }
        None => K_RESULT_INVALID_ARGUMENT,
    }
}

unsafe extern "system" fn u_has_pitch_names(_this: *mut c_void, _l: i32, _i: i32) -> TResult {
    K_RESULT_FALSE
}

unsafe extern "system" fn u_get_pitch_name(
    _this: *mut c_void,
    _l: i32,
    _i: i32,
    _p: i16,
    _n: *mut u16,
) -> TResult {
    K_RESULT_FALSE
}

unsafe extern "system" fn u_get_selected_unit(_this: *mut c_void) -> i32 {
    programs::UNIT_ID
}

unsafe extern "system" fn u_select_unit(_this: *mut c_void, unit: i32) -> TResult {
    if unit == programs::UNIT_ID {
        K_RESULT_OK
    } else {
        K_RESULT_FALSE
    }
}

unsafe extern "system" fn u_get_unit_by_bus(
    _this: *mut c_void,
    _type: i32,
    _dir: i32,
    _bus: i32,
    _channel: i32,
    unit: *mut i32,
) -> TResult {
    if unit.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    *unit = programs::UNIT_ID;
    K_RESULT_OK
}

unsafe extern "system" fn u_set_unit_program_data(
    this: *mut c_void,
    list: i32,
    index: i32,
    stream_ptr: *mut c_void,
) -> TResult {
    if list != programs::PROGRAM_LIST_ID {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let inner = inner_of(this);
    if stream_ptr.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    // Host may send a preset blob or a full state blob. The stream position is
    // wherever the host left it, so rewind before parsing.
    if !stream::seek(stream_ptr, 0, stream::K_SEEK_SET) {
        return K_RESULT_FALSE;
    }
    let bytes = stream::read_to_end(stream_ptr, 64 * 1024);
    if let Some((_name, p)) = shared::parse_preset_text(&bytes) {
        inner.shared.store_all(&p);
        inner.shared.program.store(index, Ordering::Relaxed);
        inner.generation = 0;
        return K_RESULT_OK;
    }
    if stream::seek(stream_ptr, 0, stream::K_SEEK_SET)
        && shared::load_state(&inner.shared, stream_ptr)
    {
        inner.generation = 0;
        return K_RESULT_OK;
    }
    K_RESULT_FALSE
}

// ---------------------------------------------------------------------------
// IMidiMapping
// ---------------------------------------------------------------------------

unsafe extern "system" fn m_map_cc(
    this: *mut c_void,
    bus: i32,
    channel: i16,
    cc: i16,
    id: *mut ParamId,
) -> TResult {
    let _ = (bus, channel);
    if id.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    // Expression and wah pedals are user-assignable; the remaining CCs keep
    // their conventional assignments. Mapping is a pure read of the shared
    // parameter block, so it is safe from the host's MIDI thread.
    let shared = &inner_of(this).shared;
    let exp_cc = shared.get(params::MIDI_EXP_CC).round() as i16;
    let wah_cc = shared.get(params::MIDI_WAH_CC).round() as i16;
    let mapped = if cc == exp_cc {
        Some(params::OUT_GAIN)
    } else if cc == wah_cc {
        Some(params::WAH_POS)
    } else {
        match cc {
            7 => Some(params::AMP_A_GAIN),
            74 => Some(params::AMP_A_TREBLE),
            _ => None,
        }
    };
    match mapped {
        Some(p) => {
            *id = p;
            K_RESULT_OK
        }
        None => K_RESULT_FALSE,
    }
}

// ---------------------------------------------------------------------------
// IConnectionPoint / shared-provider
// ---------------------------------------------------------------------------

unsafe extern "system" fn cp_connect(this: *mut c_void, other: *mut c_void) -> TResult {
    inner_of(this).peer.store(other, Ordering::Release);
    K_RESULT_OK
}

unsafe extern "system" fn cp_disconnect(this: *mut c_void, _other: *mut c_void) -> TResult {
    inner_of(this).peer.store(ptr::null_mut(), Ordering::Release);
    K_RESULT_OK
}

unsafe extern "system" fn cp_notify(_this: *mut c_void, _message: *mut c_void) -> TResult {
    K_RESULT_OK
}

unsafe extern "system" fn sp_get_shared(this: *mut c_void) -> *const u8 {
    Arc::as_ptr(&inner_of(this).shared) as *const u8
}

// ---------------------------------------------------------------------------
// Vtables
// ---------------------------------------------------------------------------

static COMPONENT_VTBL: ComponentVtbl = ComponentVtbl {
    base: PluginBaseVtbl {
        base: FUnknownVtbl {
            query_interface: obj_query,
            add_ref: obj_add_ref,
            release: obj_release,
        },
        initialize: c_initialize,
        terminate: c_terminate,
    },
    get_controller_class_id: c_get_controller_class_id,
    set_io_mode: c_set_io_mode,
    get_bus_count: c_get_bus_count,
    get_bus_info: c_get_bus_info,
    get_routing_info: c_get_routing_info,
    activate_bus: c_activate_bus,
    set_active: c_set_active,
    set_state: c_set_state,
    get_state: c_get_state,
};

static AUDIO_VTBL: AudioProcessorVtbl = AudioProcessorVtbl {
    base: FUnknownVtbl {
        query_interface: obj_query,
        add_ref: obj_add_ref,
        release: obj_release,
    },
    set_bus_arrangements: a_set_bus_arrangements,
    get_bus_arrangement: a_get_bus_arrangement,
    can_process_sample_size: a_can_process_sample_size,
    get_latency_samples: a_get_latency_samples,
    setup_processing: a_setup_processing,
    set_processing: a_set_processing,
    process: a_process,
    get_tail_samples: a_get_tail_samples,
};

static CONTEXT_VTBL: ProcessContextReqVtbl = ProcessContextReqVtbl {
    base: FUnknownVtbl {
        query_interface: obj_query,
        add_ref: obj_add_ref,
        release: obj_release,
    },
    get_process_context_requirements: pc_requirements,
};

static PRESENTATION_VTBL: AudioPresentationLatencyVtbl = AudioPresentationLatencyVtbl {
    base: FUnknownVtbl {
        query_interface: obj_query,
        add_ref: obj_add_ref,
        release: obj_release,
    },
    set_audio_presentation_latency_samples: pl_set_latency,
};

static UNIT_VTBL: UnitInfoVtbl = UnitInfoVtbl {
    base: FUnknownVtbl {
        query_interface: obj_query,
        add_ref: obj_add_ref,
        release: obj_release,
    },
    get_unit_count: u_get_unit_count,
    get_unit_info: u_get_unit_info,
    get_program_list_count: u_get_program_list_count,
    get_program_list_info: u_get_program_list_info,
    get_program_name: u_get_program_name,
    get_program_info: u_get_program_info,
    has_program_pitch_names: u_has_pitch_names,
    get_program_pitch_name: u_get_pitch_name,
    get_selected_unit: u_get_selected_unit,
    select_unit: u_select_unit,
    get_unit_by_bus: u_get_unit_by_bus,
    set_unit_program_data: u_set_unit_program_data,
};

static MIDI_VTBL: MidiMappingVtbl = MidiMappingVtbl {
    base: FUnknownVtbl {
        query_interface: obj_query,
        add_ref: obj_add_ref,
        release: obj_release,
    },
    get_midi_controller_assignment: m_map_cc,
};

static CONN_VTBL: ConnectionPointVtbl = ConnectionPointVtbl {
    base: FUnknownVtbl {
        query_interface: obj_query,
        add_ref: obj_add_ref,
        release: obj_release,
    },
    connect: cp_connect,
    disconnect: cp_disconnect,
    notify: cp_notify,
};

static PROVIDER_VTBL: SharedProviderVtbl = SharedProviderVtbl {
    base: FUnknownVtbl {
        query_interface: obj_query,
        add_ref: obj_add_ref,
        release: obj_release,
    },
    get_shared: sp_get_shared,
};

/// Query an interface on a processor object (test/CLI helper).
///
/// # Safety
/// `this` must be a live processor pointer.
pub unsafe fn query_for_test(
    this: *mut c_void,
    iid: &TUID,
    out: *mut *mut c_void,
) -> TResult {
    obj_query(this, iid as *const TUID, out)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::MemoryStream;

    #[test]
    fn state_loaded_before_setup_reaches_the_engine() {
        // Hosts commonly restore a session before calling setupProcessing.
        let src = Shared::new();
        src.set(params::OUT_GAIN, -18.0);
        src.set(params::AMP_A_MODEL, 5.0);
        let mut s = MemoryStream::new();
        unsafe {
            assert!(crate::shared::save_state(&src, s.as_ptr()));
            assert!(stream::seek(s.as_ptr(), 0, stream::K_SEEK_SET));
        }

        let p = Processor::new(Arc::new(Shared::new()));
        unsafe {
            assert_eq!(c_set_state(p as *mut c_void, s.as_ptr()), K_RESULT_OK);
            let mut setup = ProcessSetup {
                process_mode: K_REALTIME,
                symbolic_sample_size: K_SAMPLE_32,
                max_samples_per_block: 256,
                sample_rate: 48_000.0,
            };
            assert_eq!(a_setup_processing(p as *mut c_void, &mut setup), K_RESULT_OK);

            let inner = &*(*p).inner;
            assert!((inner.params.get(params::OUT_GAIN) + 18.0).abs() < 1e-4);
            assert_eq!(inner.params.choice(params::AMP_A_MODEL), 5);
            drop(Box::from_raw(p));
        }
    }

    #[test]
    fn midi_map_follows_assignment_parameters() {
        let shared = Arc::new(Shared::new());
        let p = Processor::new(shared.clone());
        unsafe {
            let this = &*p as *const Processor as *mut c_void;
            let mut id = 0u32;
            assert_eq!(m_map_cc(this, 0, 0, 11, &mut id), K_RESULT_OK);
            assert_eq!(id, params::OUT_GAIN);
            assert_eq!(m_map_cc(this, 0, 0, 4, &mut id), K_RESULT_OK);
            assert_eq!(id, params::WAH_POS);
            assert_eq!(m_map_cc(this, 0, 0, 7, &mut id), K_RESULT_OK);
            assert_eq!(id, params::AMP_A_GAIN);

            shared.set(params::MIDI_EXP_CC, 20.0);
            assert_eq!(m_map_cc(this, 0, 0, 11, &mut id), K_RESULT_FALSE);
            assert_eq!(m_map_cc(this, 0, 0, 20, &mut id), K_RESULT_OK);
            assert_eq!(id, params::OUT_GAIN);
        }
    }

    #[test]
    fn processor_round_trips_audio() {
        let shared = Arc::new(Shared::new());
        let p = Processor::new(shared.clone());
        unsafe {
            // The component vtable lives at offset 0, so the object pointer is
            // also the IComponent pointer.
            let this = p as *mut c_void;
            let mut cid = [0u8; 16];
            assert_eq!(c_get_controller_class_id(this, &mut cid), K_RESULT_OK);
            assert_eq!(cid, crate::factory::CONTROLLER_CID);

            let mut setup = ProcessSetup {
                process_mode: K_REALTIME,
                symbolic_sample_size: K_SAMPLE_32,
                max_samples_per_block: 512,
                sample_rate: 48_000.0,
            };
            let mut audio: *mut c_void = ptr::null_mut();
            assert_eq!(
                obj_query(this, &IID_IAUDIOPROCESSOR as *const TUID, &mut audio),
                K_RESULT_OK
            );
            let avtbl = *(audio as *mut *const AudioProcessorVtbl);
            assert_eq!(((*avtbl).setup_processing)(audio, &mut setup), K_RESULT_OK);
            assert_eq!(((*avtbl).set_processing)(audio, 1), K_RESULT_OK);

            // Silence in, silence out (no clicks at start-up).
            let mut inl = vec![0.0f32; 128];
            let mut inr = vec![0.0f32; 128];
            let mut outl = vec![0.0f32; 128];
            let mut outr = vec![0.0f32; 128];
            let mut in_ptrs = [inl.as_mut_ptr(), inr.as_mut_ptr()];
            let mut out_ptrs = [outl.as_mut_ptr(), outr.as_mut_ptr()];
            let mut in_bus = AudioBusBuffers {
                num_channels: 2,
                silence_flags: 3,
                channel_buffers32: in_ptrs.as_mut_ptr(),
            };
            let mut out_bus = AudioBusBuffers {
                num_channels: 2,
                silence_flags: 0,
                channel_buffers32: out_ptrs.as_mut_ptr(),
            };
            let mut data = ProcessData {
                process_mode: K_REALTIME,
                symbolic_sample_size: K_SAMPLE_32,
                num_samples: 128,
                num_inputs: 1,
                num_outputs: 1,
                inputs: &mut in_bus,
                outputs: &mut out_bus,
                input_parameter_changes: ptr::null_mut(),
                output_parameter_changes: ptr::null_mut(),
                input_events: ptr::null_mut(),
                output_events: ptr::null_mut(),
                process_context: ptr::null_mut(),
            };
            assert_eq!(((*avtbl).process)(audio, &mut data), K_RESULT_OK);
            assert!(outl.iter().all(|v| v.is_finite()));
            assert!(outl.iter().all(|v| v.abs() < 1e-6), "start-up click: {:?}", &outl[..4]);

            // A guitar-ish input must produce a finite, audible signal.
            (*data.inputs).silence_flags = 0; // the buffer is real audio now
            for i in 0..128 {
                inl[i] = (i as f32 * 0.2).sin() * 0.3;
                inr[i] = inl[i];
                outl[i] = 0.0;
                outr[i] = 0.0;
            }
            assert_eq!(((*avtbl).process)(audio, &mut data), K_RESULT_OK);
            let peak = outl.iter().fold(0.0f32, |a, b| a.max(b.abs()));
            assert!(peak > 0.001, "no output: {peak}");
            assert!(outl.iter().all(|v| v.is_finite()));
            assert_eq!(((*avtbl).get_tail_samples)(audio), K_INFINITE_TAIL);

            // Latency is reported and matches the engine.
            let lat = ((*avtbl).get_latency_samples)(audio);
            assert_eq!(lat, inner_of(this).engine.latency());

            drop(Box::from_raw(p));
        }
    }

    #[test]
    fn full_blocks_above_512_are_processed() {
        // DAWs often run 1024 or 2048-sample buffers. Every sample in the
        // block must reach the engine; fixed 512-sample scratch buffers used
        // to truncate the tail of each block to silence.
        let p = Processor::new(Arc::new(Shared::new()));
        unsafe {
            let this = p as *mut c_void;
            let n = 2048usize;
            let mut setup = ProcessSetup {
                process_mode: K_REALTIME,
                symbolic_sample_size: K_SAMPLE_32,
                max_samples_per_block: n as i32,
                sample_rate: 48_000.0,
            };
            assert_eq!(a_setup_processing(this, &mut setup), K_RESULT_OK);
            assert_eq!(a_set_processing(this, 1), K_RESULT_OK);

            let mut inl = vec![0.0f32; n];
            let mut inr = vec![0.0f32; n];
            let mut outl = vec![0.0f32; n];
            let mut outr = vec![0.0f32; n];
            let mut in_ptrs = [inl.as_mut_ptr(), inr.as_mut_ptr()];
            let mut out_ptrs = [outl.as_mut_ptr(), outr.as_mut_ptr()];
            let mut in_bus = AudioBusBuffers {
                num_channels: 2,
                silence_flags: 0,
                channel_buffers32: in_ptrs.as_mut_ptr(),
            };
            let mut out_bus = AudioBusBuffers {
                num_channels: 2,
                silence_flags: 0,
                channel_buffers32: out_ptrs.as_mut_ptr(),
            };
            let mut data = ProcessData {
                process_mode: K_REALTIME,
                symbolic_sample_size: K_SAMPLE_32,
                num_samples: n as i32,
                num_inputs: 1,
                num_outputs: 1,
                inputs: &mut in_bus,
                outputs: &mut out_bus,
                input_parameter_changes: ptr::null_mut(),
                output_parameter_changes: ptr::null_mut(),
                input_events: ptr::null_mut(),
                output_events: ptr::null_mut(),
                process_context: ptr::null_mut(),
            };
            for block in 0..6 {
                for i in 0..n {
                    let t = (block * n + i) as f32 / 48_000.0;
                    inl[i] = 0.25 * (t * 2.0 * core::f32::consts::PI * 196.0).sin();
                    inr[i] = inl[i];
                    outl[i] = 0.0;
                    outr[i] = 0.0;
                }
                assert_eq!(a_process(this, &mut data), K_RESULT_OK);
            }
            assert!(outl.iter().all(|v| v.is_finite()));
            let tail = &outl[n / 2..];
            let rms = (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt();
            assert!(rms > 0.001, "second half of a 2048 block is silent: rms {rms}");
            drop(Box::from_raw(p));
        }
    }

    #[test]
    fn silent_input_flags_are_honoured() {
        let shared = Arc::new(Shared::new());
        let p = Processor::new(shared);
        unsafe {
            let this = p as *mut c_void;
            let mut setup = ProcessSetup {
                process_mode: K_REALTIME,
                symbolic_sample_size: K_SAMPLE_32,
                max_samples_per_block: 512,
                sample_rate: 48_000.0,
            };
            assert_eq!(a_setup_processing(this, &mut setup), K_RESULT_OK);
            assert_eq!(a_set_processing(this, 1), K_RESULT_OK);

            // Garbage that must not be amplified: the bus claims silence.
            let mut inl = vec![0.7f32; 256];
            let mut inr = vec![-0.7f32; 256];
            let mut outl = vec![0.0f32; 256];
            let mut outr = vec![0.0f32; 256];
            let mut in_ptrs = [inl.as_mut_ptr(), inr.as_mut_ptr()];
            let mut out_ptrs = [outl.as_mut_ptr(), outr.as_mut_ptr()];
            let mut in_bus = AudioBusBuffers {
                num_channels: 2,
                silence_flags: u64::MAX,
                channel_buffers32: in_ptrs.as_mut_ptr(),
            };
            let mut out_bus = AudioBusBuffers {
                num_channels: 2,
                silence_flags: 0,
                channel_buffers32: out_ptrs.as_mut_ptr(),
            };
            let mut data = ProcessData {
                process_mode: K_REALTIME,
                symbolic_sample_size: K_SAMPLE_32,
                num_samples: 256,
                num_inputs: 1,
                num_outputs: 1,
                inputs: &mut in_bus,
                outputs: &mut out_bus,
                input_parameter_changes: ptr::null_mut(),
                output_parameter_changes: ptr::null_mut(),
                input_events: ptr::null_mut(),
                output_events: ptr::null_mut(),
                process_context: ptr::null_mut(),
            };
            assert_eq!(a_process(this, &mut data), K_RESULT_OK);
            let peak = outl
                .iter()
                .chain(outr.iter())
                .fold(0.0f32, |a, b| a.max(b.abs()));
            assert!(peak < 1e-6, "silent input leaked {peak}");
            drop(Box::from_raw(p));
        }
    }

    #[test]
    fn setup_rejects_unsupported_sample_formats() {
        let p = Processor::new(Arc::new(Shared::new()));
        unsafe {
            let this = p as *mut c_void;
            let mut setup = ProcessSetup {
                process_mode: K_REALTIME,
                symbolic_sample_size: K_SAMPLE_32,
                max_samples_per_block: 512,
                sample_rate: 48_000.0,
            };
            assert_eq!(a_setup_processing(this, &mut setup), K_RESULT_OK);
            setup.symbolic_sample_size = 1; // kSample64
            assert_eq!(a_setup_processing(this, &mut setup), K_RESULT_INVALID_ARGUMENT);
            drop(Box::from_raw(p));
        }
    }

    #[test]
    fn simple_io_mode_is_accepted() {
        let p = Processor::new(Arc::new(Shared::new()));
        unsafe {
            let this = p as *mut c_void;
            assert_eq!(c_set_io_mode(this, K_IO_SIMPLE), K_RESULT_OK);
            assert_eq!(c_set_io_mode(this, 1), K_RESULT_NOT_IMPLEMENTED);
            drop(Box::from_raw(p));
        }
    }

    #[test]
    fn mono_and_stereo_arrangements_are_reported_per_direction() {
        let shared = Arc::new(Shared::new());
        let p = Processor::new(shared);
        unsafe {
            let this = p as *mut c_void;
            let mut audio: *mut c_void = ptr::null_mut();
            assert_eq!(
                obj_query(this, &IID_IAUDIOPROCESSOR as *const TUID, &mut audio),
                K_RESULT_OK
            );
            let avtbl = *(audio as *mut *const AudioProcessorVtbl);

            let mut ins = [K_SPEAKER_ARR_MONO];
            let mut outs = [K_SPEAKER_ARR_STEREO];
            assert_eq!(
                ((*avtbl).set_bus_arrangements)(audio, ins.as_mut_ptr(), 1, outs.as_mut_ptr(), 1),
                K_RESULT_OK
            );

            let mut in_arr = 0u64;
            let mut out_arr = 0u64;
            assert_eq!(((*avtbl).get_bus_arrangement)(audio, K_INPUT, 0, &mut in_arr), K_RESULT_OK);
            assert_eq!(
                ((*avtbl).get_bus_arrangement)(audio, K_OUTPUT, 0, &mut out_arr),
                K_RESULT_OK
            );
            assert_eq!(in_arr, K_SPEAKER_ARR_MONO);
            assert_eq!(out_arr, K_SPEAKER_ARR_STEREO);

            let mut bi = core::mem::zeroed::<BusInfo>();
            assert_eq!(c_get_bus_info(this, K_AUDIO, K_INPUT, 0, &mut bi), K_RESULT_OK);
            assert_eq!(bi.channel_count, 1, "mono input bus reported stereo");
            let mut bo = core::mem::zeroed::<BusInfo>();
            assert_eq!(c_get_bus_info(this, K_AUDIO, K_OUTPUT, 0, &mut bo), K_RESULT_OK);
            assert_eq!(bo.channel_count, 2, "stereo output bus reported mono");

            // Routing follows the channel, not always channel 0.
            let mut ri = RoutingInfo {
                media_type: K_AUDIO,
                bus_index: 0,
                channel: 1,
            };
            let mut ro = core::mem::zeroed::<RoutingInfo>();
            assert_eq!(c_get_routing_info(this, &mut ri, &mut ro), K_RESULT_OK);
            assert_eq!(ro.channel, 1);
            assert_eq!(ro.bus_index, 0);

            // Stereo in / mono out is accepted and reported consistently.
            let mut st = [K_SPEAKER_ARR_STEREO];
            let mut mo = [K_SPEAKER_ARR_MONO];
            assert_eq!(
                ((*avtbl).set_bus_arrangements)(audio, st.as_mut_ptr(), 1, mo.as_mut_ptr(), 1),
                K_RESULT_OK
            );
            assert_eq!(
                ((*avtbl).get_bus_arrangement)(audio, K_OUTPUT, 0, &mut out_arr),
                K_RESULT_OK
            );
            assert_eq!(out_arr, K_SPEAKER_ARR_MONO);

            // Quad is still refused.
            let mut quad = [0x0Fu64];
            assert_eq!(
                ((*avtbl).set_bus_arrangements)(
                    audio,
                    quad.as_mut_ptr(),
                    1,
                    outs.as_mut_ptr(),
                    1
                ),
                K_RESULT_FALSE
            );

            drop(Box::from_raw(p));
        }
    }

    #[test]
    fn bus_and_arrangement_queries() {
        let shared = Arc::new(Shared::new());
        let p = Processor::new(shared);
        unsafe {
            let this = p as *mut c_void;
            assert_eq!(c_get_bus_count(this, K_AUDIO, K_INPUT), 1);
            assert_eq!(c_get_bus_count(this, K_EVENT, K_INPUT), 0);
            let mut info = core::mem::zeroed::<BusInfo>();
            assert_eq!(
                c_get_bus_info(this, K_AUDIO, K_INPUT, 0, &mut info),
                K_RESULT_OK
            );
            assert_eq!(info.channel_count, 2);
            assert_eq!(info.bus_type, K_MAIN);

            let mut audio: *mut c_void = ptr::null_mut();
            assert_eq!(
                obj_query(this, &IID_IAUDIOPROCESSOR as *const TUID, &mut audio),
                K_RESULT_OK
            );
            let avtbl = *(audio as *mut *const AudioProcessorVtbl);
            let mut arr = 0u64;
            assert_eq!(((*avtbl).get_bus_arrangement)(audio, K_INPUT, 0, &mut arr), K_RESULT_OK);
            assert_eq!(arr, K_SPEAKER_ARR_STEREO);
            let mut ins = [K_SPEAKER_ARR_MONO];
            let mut outs = [K_SPEAKER_ARR_MONO];
            assert_eq!(
                ((*avtbl).set_bus_arrangements)(audio, ins.as_mut_ptr(), 1, outs.as_mut_ptr(), 1),
                K_RESULT_OK
            );
            drop(Box::from_raw(p));
        }
    }
}

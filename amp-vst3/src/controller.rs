//! The edit controller: `IEditController` + unit info + program list data +
//! MIDI mapping + connection point.
//!
//! Live edits reach the audio processor through the connection point: when the
//! host connects the two halves, the controller asks the processor for its
//! parameter block over a private interface and writes straight into it. The
//! plug-in ships no custom editor, so every edit originates in the host; the
//! controller therefore never echoes `setParamNormalized` back through
//! `IComponentHandler::performEdit` (the VST3 spec forbids it, and hosts that
//! mirror automation would loop). A host that wants our controls uses its own
//! generic editor, which talks to this controller directly.

use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicI32, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use amp_core::params::{self, Params};

use crate::abi::*;
use crate::programs;
use crate::shared::{self, Shared};
use crate::stream;

/// Controller side state.
pub struct CtrlInner {
    /// Our own parameter mirror (also used when nothing is connected).
    pub shared: Arc<Shared>,
    /// The processor's block once connected.
    pub peer_shared: AtomicPtr<Shared>,
    /// Strong reference that keeps `peer_shared` alive even if the host
    /// releases the processor before the controller.
    pub peer_hold: Mutex<Option<Arc<Shared>>>,
    /// Blocks adopted earlier. A concurrent reader may still hold a raw
    /// pointer to one of them, so they are kept alive for the controller's
    /// lifetime instead of being dropped on disconnect.
    retired_peer_holds: Mutex<Vec<Arc<Shared>>>,
    /// The processor's `IConnectionPoint`.
    pub peer: AtomicPtr<c_void>,
    /// The host's `IComponentHandler`.
    pub handler: AtomicPtr<c_void>,
    /// Host application context.
    pub host: *mut c_void,
    /// Knob mode from `IEditController2`.
    pub knob_mode: AtomicI32,
}

impl CtrlInner {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            peer_shared: AtomicPtr::new(ptr::null_mut()),
            peer_hold: Mutex::new(None),
            retired_peer_holds: Mutex::new(Vec::new()),
            peer: AtomicPtr::new(ptr::null_mut()),
            handler: AtomicPtr::new(ptr::null_mut()),
            host: ptr::null_mut(),
            knob_mode: AtomicI32::new(0),
        }
    }

    /// The parameter block edits should go to.
    #[inline]
    fn shared(&self) -> &Shared {
        let p = self.peer_shared.load(Ordering::Acquire);
        if p.is_null() {
            &self.shared
        } else {
            unsafe { &*p }
        }
    }

    /// Copy the live processor block into the local mirror. The peer pointer
    /// is safe to dereference because every adopted block is kept alive in
    /// `retired_peer_holds` until the controller is destroyed.
    fn sync_mirror_from_peer(&self) {
        let p = self.peer_shared.load(Ordering::Acquire);
        if p.is_null() {
            return;
        }
        unsafe {
            let peer = &*p;
            let mut snap = Params::new();
            peer.snapshot(&mut snap);
            self.shared.store_all(&snap);
            self.shared
                .program
                .store(peer.program.load(Ordering::Relaxed), Ordering::Relaxed);
            self.shared
                .tempo
                .store(peer.tempo.load(Ordering::Relaxed), Ordering::Relaxed);
        }
    }

    /// Write a plain value to the live block (and to our mirror).
    fn write_plain(&self, id: u32, plain: f32) {
        let p = self.peer_shared.load(Ordering::Acquire);
        if !p.is_null() {
            unsafe { (*p).set(id, plain) };
            self.shared.set(id, plain);
        } else {
            self.shared.set(id, plain);
        }
    }

    /// Write a normalised value.
    fn write_norm(&self, id: u32, n: f32) {
        let plain = params::to_plain(id, n.clamp(0.0, 1.0));
        self.write_plain(id, plain);
    }

    /// Ask the host to refresh parameter values / latency.
    fn restart(&self, flags: i32) {
        let h = self.handler.load(Ordering::Acquire);
        if !h.is_null() {
            unsafe {
                let vt = *(h as *mut *const ComponentHandlerVtbl);
                let _ = ((*vt).restart_component)(h, flags);
            }
        }
    }
}

/// The controller object.
#[repr(C)]
pub struct Controller {
    vtbl_edit: *const EditControllerVtbl,
    vtbl_unit: *const UnitInfoVtbl,
    vtbl_midi: *const MidiMappingVtbl,
    vtbl_conn: *const ConnectionPointVtbl,
    vtbl_proglist: *const ProgramListDataVtbl,
    vtbl_provider: *const SharedProviderVtbl,
    vtbl_edit2: *const EditController2Vtbl,
    refs: AtomicU32,
    inner: *mut CtrlInner,
}

impl Controller {
    /// Allocate a controller with its own parameter mirror.
    pub fn new(shared: Arc<Shared>) -> *mut Self {
        let inner = Box::into_raw(Box::new(CtrlInner::new(shared)));
        let me = Box::new(Self {
            vtbl_edit: &CTRL_VTBL,
            vtbl_unit: &CTRL_UNIT_VTBL,
            vtbl_midi: &CTRL_MIDI_VTBL,
            vtbl_conn: &CTRL_CONN_VTBL,
            vtbl_proglist: &CTRL_PROGLIST_VTBL,
            vtbl_provider: &CTRL_PROVIDER_VTBL,
            vtbl_edit2: &CTRL_EDIT2_VTBL,
            refs: AtomicU32::new(1),
            inner,
        });
        Box::into_raw(me)
    }
}

unsafe fn base_of(this: *mut c_void) -> *mut Controller {
    let vt = *(this as *mut *const c_void);
    let p = this as *mut u8;
    if vt == &CTRL_VTBL as *const _ as *const c_void {
        p as *mut Controller
    } else if vt == &CTRL_UNIT_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Controller, vtbl_unit)) as *mut Controller
    } else if vt == &CTRL_MIDI_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Controller, vtbl_midi)) as *mut Controller
    } else if vt == &CTRL_CONN_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Controller, vtbl_conn)) as *mut Controller
    } else if vt == &CTRL_PROGLIST_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Controller, vtbl_proglist)) as *mut Controller
    } else if vt == &CTRL_PROVIDER_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Controller, vtbl_provider)) as *mut Controller
    } else if vt == &CTRL_EDIT2_VTBL as *const _ as *const c_void {
        p.sub(core::mem::offset_of!(Controller, vtbl_edit2)) as *mut Controller
    } else {
        p as *mut Controller
    }
}

#[inline]
unsafe fn inner_of(this: *mut c_void) -> &'static mut CtrlInner {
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
        if iid_eq(id, &IID_FUNKNOWN)
            || iid_eq(id, &IID_IPLUGINBASE)
            || iid_eq(id, &IID_IEDITCONTROLLER)
        {
            &b.vtbl_edit as *const _ as *mut c_void
        } else if iid_eq(id, &IID_IUNITINFO) {
            &b.vtbl_unit as *const _ as *mut c_void
        } else if iid_eq(id, &IID_IMIDIMAPPING) {
            &b.vtbl_midi as *const _ as *mut c_void
        } else if iid_eq(id, &IID_ICONNECTIONPOINT) {
            &b.vtbl_conn as *const _ as *mut c_void
        } else if iid_eq(id, &IID_IPROGRAMLISTDATA) {
            &b.vtbl_proglist as *const _ as *mut c_void
        } else if iid_eq(id, &IID_AFSHARED) {
            &b.vtbl_provider as *const _ as *mut c_void
        } else if iid_eq(id, &IID_IEDITCONTROLLER2) {
            &b.vtbl_edit2 as *const _ as *mut c_void
        } else {
            return K_NO_INTERFACE;
        }
    };
    *out = target;
    (*base).refs.fetch_add(1, Ordering::Relaxed);
    K_RESULT_OK
}

unsafe extern "system" fn ctl_query(
    this: *mut c_void,
    iid: *const TUID,
    out: *mut *mut c_void,
) -> TResult {
    query_any(this, iid, out)
}

unsafe extern "system" fn ctl_add_ref(this: *mut c_void) -> u32 {
    let base = base_of(this);
    (*base).refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn ctl_release(this: *mut c_void) -> u32 {
    let base = base_of(this);
    let n = (*base).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        let boxed = Box::from_raw(base);
        drop(Box::from_raw(boxed.inner));
    }
    n
}

// ---------------------------------------------------------------------------
// IPluginBase / IEditController
// ---------------------------------------------------------------------------

unsafe extern "system" fn e_initialize(this: *mut c_void, context: *mut c_void) -> TResult {
    inner_of(this).host = context;
    K_RESULT_OK
}

unsafe extern "system" fn e_terminate(_this: *mut c_void) -> TResult {
    K_RESULT_OK
}

/// Load a state blob into the live processor block and the local mirror.
///
/// Hosts may call `setState`/`setComponentState` before or after connecting
/// the two halves, so both must end up with the same values, program index and
/// tempo. The stream is rewound before the mirror parse because the first
/// parse consumes it.
unsafe fn load_state_into_both(inner: &CtrlInner, stream_ptr: *mut c_void) -> bool {
    let peer = inner.peer_shared.load(Ordering::Acquire);
    if peer.is_null() {
        return shared::load_state(&inner.shared, stream_ptr);
    }
    if !shared::load_state(&*peer, stream_ptr) {
        return false;
    }
    inner.sync_mirror_from_peer();
    true
}

unsafe extern "system" fn e_set_component_state(
    this: *mut c_void,
    stream: *mut c_void,
) -> TResult {
    let inner = inner_of(this);
    if stream.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    if load_state_into_both(inner, stream) {
        K_RESULT_OK
    } else {
        K_RESULT_FALSE
    }
}

unsafe extern "system" fn e_set_state(this: *mut c_void, stream: *mut c_void) -> TResult {
    let inner = inner_of(this);
    if stream.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    if load_state_into_both(inner, stream) {
        K_RESULT_OK
    } else {
        K_RESULT_FALSE
    }
}

unsafe extern "system" fn e_get_state(this: *mut c_void, stream: *mut c_void) -> TResult {
    let inner = inner_of(this);
    if stream.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    if shared::save_state(inner.shared(), stream) {
        K_RESULT_OK
    } else {
        K_RESULT_FALSE
    }
}

unsafe extern "system" fn e_get_parameter_count(_this: *mut c_void) -> i32 {
    params::PARAM_COUNT as i32
}

unsafe extern "system" fn e_get_parameter_info(
    _this: *mut c_void,
    id: i32,
    info: *mut ParameterInfo,
) -> TResult {
    if info.is_null() || id < 0 || id as usize >= params::PARAM_COUNT {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let id = id as u32;
    let meta = params::info(id);
    let p = &mut *info;
    p.id = id;
    write_utf16(&mut p.title, meta.name);
    write_utf16(&mut p.short_title, meta.name);
    write_utf16(&mut p.units, unit_label(id));
    p.step_count = params::step_count(id);
    p.default_normalized_value = params::to_normalized(id, meta.default) as f64;
    p.unit_id = programs::UNIT_ID;
    let mut flags = K_CAN_AUTOMATE;
    if meta.curve != params::Curve::Lin && meta.curve != params::Curve::Log {
        flags |= K_IS_LIST;
    }
    p.flags = flags;
    K_RESULT_OK
}

unsafe extern "system" fn e_get_param_string_by_value(
    _this: *mut c_void,
    id: ParamId,
    value: ParamValue,
    string: *mut u16,
) -> TResult {
    if string.is_null() || id as usize >= params::PARAM_COUNT {
        return K_RESULT_INVALID_ARGUMENT;
    }
    // VST3 hands this function a *normalised* value; format the plain value so
    // the host shows "7.5" rather than "0.648".
    let plain = params::to_plain(id, (value as f32).clamp(0.0, 1.0));
    let text = params::format(id, plain);
    let dst = core::slice::from_raw_parts_mut(string, 128);
    write_utf16(dst, &text);
    K_RESULT_OK
}

unsafe extern "system" fn e_get_param_value_by_string(
    _this: *mut c_void,
    id: ParamId,
    string: *const u16,
    value: *mut ParamValue,
) -> TResult {
    if string.is_null() || value.is_null() || id as usize >= params::PARAM_COUNT {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let text = read_utf16(string);
    match params::parse(id, &text) {
        Some(v) => {
            // ... and expects a normalised value back.
            *value = params::to_normalized(id, v) as ParamValue;
            K_RESULT_OK
        }
        None => K_RESULT_FALSE,
    }
}

unsafe extern "system" fn e_normalized_to_plain(
    _this: *mut c_void,
    id: ParamId,
    n: ParamValue,
) -> ParamValue {
    if id as usize >= params::PARAM_COUNT {
        return n;
    }
    params::to_plain(id, n.clamp(0.0, 1.0) as f32) as ParamValue
}

unsafe extern "system" fn e_plain_to_normalized(
    _this: *mut c_void,
    id: ParamId,
    plain: ParamValue,
) -> ParamValue {
    if id as usize >= params::PARAM_COUNT {
        return plain;
    }
    params::to_normalized(id, plain as f32) as ParamValue
}

unsafe extern "system" fn e_get_param_normalized(this: *mut c_void, id: ParamId) -> ParamValue {
    if id as usize >= params::PARAM_COUNT {
        return 0.0;
    }
    inner_of(this).shared().get_norm(id) as ParamValue
}

unsafe extern "system" fn e_set_param_normalized(
    this: *mut c_void,
    id: ParamId,
    n: ParamValue,
) -> TResult {
    if id as usize >= params::PARAM_COUNT {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let inner = inner_of(this);
    let n = n.clamp(0.0, 1.0) as f32;
    inner.write_norm(id, n);
    // The VST3 spec is explicit: a controller must never echo a
    // setParamNormalized() call back through IComponentHandler::performEdit().
    // The value already reaches the processor through the shared block (or the
    // host's own automation), and echoing would cause feedback loops with hosts
    // that mirror automation back into the controller.
    // Oversampling changes the latency.
    if id == params::ENG_OS {
        inner.restart(K_LATENCY_CHANGED);
    }
    K_RESULT_OK
}

unsafe extern "system" fn e_set_component_handler(
    this: *mut c_void,
    handler: *mut c_void,
) -> TResult {
    inner_of(this).handler.store(handler, Ordering::Release);
    K_RESULT_OK
}

/// No custom GUI: return null so the host falls back to its generic editor.
unsafe extern "system" fn e_create_view(_this: *mut c_void, _name: *const u8) -> *mut c_void {
    ptr::null_mut()
}

// ---------------------------------------------------------------------------
// IEditController2
// ---------------------------------------------------------------------------

unsafe extern "system" fn e2_set_knob_mode(this: *mut c_void, mode: i32) -> TResult {
    inner_of(this).knob_mode.store(mode, Ordering::Relaxed);
    K_RESULT_OK
}

unsafe extern "system" fn e2_open(_this: *mut c_void, _only_about: TBool) -> TResult {
    K_RESULT_FALSE
}

/// VST3 wants a bare unit label ("dB"), while the engine's formatter returns a
/// suffix with a leading space (" dB").
fn unit_label(id: ParamId) -> &'static str {
    match params::info(id).fmt {
        params::Fmt::Db => "dB",
        params::Fmt::Hz => "Hz",
        params::Fmt::Ms => "ms",
        params::Fmt::Pct => "%",
        _ => "",
    }
}

// ---------------------------------------------------------------------------
// IUnitInfo
// ---------------------------------------------------------------------------

unsafe extern "system" fn cu_unit_count(_this: *mut c_void) -> i32 {
    1
}

unsafe extern "system" fn cu_unit_info(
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

unsafe extern "system" fn cu_program_list_count(_this: *mut c_void) -> i32 {
    1
}

unsafe extern "system" fn cu_program_list_info(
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

unsafe extern "system" fn cu_program_name(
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
            write_utf16(core::slice::from_raw_parts_mut(name, 128), n);
            K_RESULT_OK
        }
        None => K_RESULT_INVALID_ARGUMENT,
    }
}

unsafe extern "system" fn cu_program_info(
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
            write_utf16(core::slice::from_raw_parts_mut(value, 128), t);
            K_RESULT_OK
        }
        None => K_RESULT_INVALID_ARGUMENT,
    }
}

unsafe extern "system" fn cu_pitch_names(_this: *mut c_void, _l: i32, _i: i32) -> TResult {
    K_RESULT_FALSE
}

unsafe extern "system" fn cu_pitch_name(
    _this: *mut c_void,
    _l: i32,
    _i: i32,
    _p: i16,
    _n: *mut u16,
) -> TResult {
    K_RESULT_FALSE
}

unsafe extern "system" fn cu_selected_unit(_this: *mut c_void) -> i32 {
    programs::UNIT_ID
}

unsafe extern "system" fn cu_select_unit(_this: *mut c_void, unit: i32) -> TResult {
    if unit == programs::UNIT_ID {
        K_RESULT_OK
    } else {
        K_RESULT_FALSE
    }
}

unsafe extern "system" fn cu_unit_by_bus(
    _this: *mut c_void,
    _t: i32,
    _d: i32,
    _b: i32,
    _c: i32,
    unit: *mut i32,
) -> TResult {
    if unit.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    *unit = programs::UNIT_ID;
    K_RESULT_OK
}

unsafe extern "system" fn cu_set_unit_program_data(
    this: *mut c_void,
    list: i32,
    index: i32,
    stream_ptr: *mut c_void,
) -> TResult {
    if list != programs::PROGRAM_LIST_ID || stream_ptr.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let inner = inner_of(this);
    let bytes = stream::read_to_end(stream_ptr, 64 * 1024);
    if let Some((_name, p)) = shared::parse_preset_text(&bytes) {
        let target = inner.shared();
        target.store_all(&p);
        inner.shared.store_all(&p);
        target.program.store(index, Ordering::Relaxed);
        inner.restart(K_PARAM_VALUES_CHANGED);
        return K_RESULT_OK;
    }
    // Not a preset blob: rewind and try a full component state blob.
    if stream::seek(stream_ptr, 0, stream::K_SEEK_SET) && shared::load_state(inner.shared(), stream_ptr) {
        // When connected, `shared()` is the processor's block; keep the local
        // mirror in sync too (rewinding, because a stream is consumed).
        if !inner.peer_shared.load(Ordering::Acquire).is_null()
            && stream::seek(stream_ptr, 0, stream::K_SEEK_SET)
        {
            shared::load_state(&inner.shared, stream_ptr);
        }
        inner.restart(K_PARAM_VALUES_CHANGED);
        return K_RESULT_OK;
    }
    K_RESULT_FALSE
}

// ---------------------------------------------------------------------------
// IProgramListData
// ---------------------------------------------------------------------------

unsafe extern "system" fn pl_data_supported(_this: *mut c_void, list: i32) -> TResult {
    if list == programs::PROGRAM_LIST_ID {
        K_RESULT_TRUE
    } else {
        K_RESULT_FALSE
    }
}

unsafe extern "system" fn pl_get_program_data(
    _this: *mut c_void,
    list: i32,
    index: i32,
    stream_ptr: *mut c_void,
) -> TResult {
    if list != programs::PROGRAM_LIST_ID || stream_ptr.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let Some(p) = programs::at(index) else {
        return K_RESULT_INVALID_ARGUMENT;
    };
    let text = shared::preset_text(p.name, &p.params());
    if stream::write_all(stream_ptr, &text) {
        K_RESULT_OK
    } else {
        K_RESULT_FALSE
    }
}

unsafe extern "system" fn pl_set_program_data(
    this: *mut c_void,
    list: i32,
    index: i32,
    stream_ptr: *mut c_void,
) -> TResult {
    if list != programs::PROGRAM_LIST_ID || stream_ptr.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let inner = inner_of(this);
    let bytes = stream::read_to_end(stream_ptr, 64 * 1024);
    let Some((_name, p)) = shared::parse_preset_text(&bytes) else {
        return K_RESULT_FALSE;
    };
    let target = inner.shared();
    target.store_all(&p);
    inner.shared.store_all(&p);
    target.program.store(index, Ordering::Relaxed);
    inner.shared.program.store(index, Ordering::Relaxed);
    inner.restart(K_PARAM_VALUES_CHANGED);
    K_RESULT_OK
}

// ---------------------------------------------------------------------------
// IMidiMapping
// ---------------------------------------------------------------------------

unsafe extern "system" fn ctl_map_cc(
    this: *mut c_void,
    br: i32,
    ch: i16,
    cc: i16,
    id: *mut ParamId,
) -> TResult {
    let _ = (br, ch);
    if id.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let shared = inner_of(this).shared();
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
// IConnectionPoint / shared provider
// ---------------------------------------------------------------------------

unsafe extern "system" fn ctl_connect(this: *mut c_void, other: *mut c_void) -> TResult {
    let inner = inner_of(this);
    inner.peer.store(other, Ordering::Release);
    if other.is_null() {
        inner.peer_shared.store(ptr::null_mut(), Ordering::Release);
        *inner.peer_hold.lock().unwrap() = None;
        return K_RESULT_INVALID_ARGUMENT;
    }
    let mut prov: *mut c_void = ptr::null_mut();
    let vt = *(other as *mut *const ConnectionPointVtbl);
    let r = ((*vt).base.query_interface)(other, &IID_AFSHARED, &mut prov);
    if r == K_RESULT_OK && !prov.is_null() {
        let pvt = *(prov as *mut *const SharedProviderVtbl);
        let sp = ((*pvt).get_shared)(prov);
        if sp.is_null() {
            *inner.peer_hold.lock().unwrap() = None;
            inner.peer_shared.store(ptr::null_mut(), Ordering::Release);
        } else {
            // Take a strong reference to the processor's shared block. The
            // controller can outlive the processor in a host; the raw pointer
            // alone would then dangle.
            unsafe {
                Arc::increment_strong_count(sp as *const Shared);
                let held = Arc::from_raw(sp as *const Shared);
                // Keep the previous block alive: a reader may still be using
                // the raw pointer it loaded just before we replace it.
                if let Some(old) = inner.peer_hold.lock().unwrap().replace(held) {
                    inner.retired_peer_holds.lock().unwrap().push(old);
                }
            }
            inner
                .peer_shared
                .store(sp as *mut Shared, Ordering::Release);
            // Adopt the processor's current values into our mirror so the UI
            // shows the truth even before the host sends a state.
            inner.sync_mirror_from_peer();
        }
        ((*pvt).base.release)(prov);
    }
    K_RESULT_OK
}

unsafe extern "system" fn ctl_disconnect(this: *mut c_void, _other: *mut c_void) -> TResult {
    let inner = inner_of(this);
    inner.peer.store(ptr::null_mut(), Ordering::Release);
    // Take a last snapshot so edits continue from the sound the host heard.
    inner.sync_mirror_from_peer();
    inner.peer_shared.store(ptr::null_mut(), Ordering::Release);
    // Do not free the adopted block: a concurrent reader may have loaded the
    // old pointer. Keeping it costs one small block per connection.
    if let Some(old) = inner.peer_hold.lock().unwrap().take() {
        inner.retired_peer_holds.lock().unwrap().push(old);
    }
    K_RESULT_OK
}

unsafe extern "system" fn ctl_notify(_this: *mut c_void, _message: *mut c_void) -> TResult {
    K_RESULT_OK
}

unsafe extern "system" fn ctl_get_shared(this: *mut c_void) -> *const u8 {
    Arc::as_ptr(&inner_of(this).shared) as *const u8
}

// ---------------------------------------------------------------------------
// Vtables
// ---------------------------------------------------------------------------

static CTRL_VTBL: EditControllerVtbl = EditControllerVtbl {
    base: PluginBaseVtbl {
        base: FUnknownVtbl {
            query_interface: ctl_query,
            add_ref: ctl_add_ref,
            release: ctl_release,
        },
        initialize: e_initialize,
        terminate: e_terminate,
    },
    set_component_state: e_set_component_state,
    set_state: e_set_state,
    get_state: e_get_state,
    get_parameter_count: e_get_parameter_count,
    get_parameter_info: e_get_parameter_info,
    get_param_string_by_value: e_get_param_string_by_value,
    get_param_value_by_string: e_get_param_value_by_string,
    normalized_param_to_plain: e_normalized_to_plain,
    plain_param_to_normalized: e_plain_to_normalized,
    get_param_normalized: e_get_param_normalized,
    set_param_normalized: e_set_param_normalized,
    set_component_handler: e_set_component_handler,
    create_view: e_create_view,
};

static CTRL_UNIT_VTBL: UnitInfoVtbl = UnitInfoVtbl {
    base: FUnknownVtbl {
        query_interface: ctl_query,
        add_ref: ctl_add_ref,
        release: ctl_release,
    },
    get_unit_count: cu_unit_count,
    get_unit_info: cu_unit_info,
    get_program_list_count: cu_program_list_count,
    get_program_list_info: cu_program_list_info,
    get_program_name: cu_program_name,
    get_program_info: cu_program_info,
    has_program_pitch_names: cu_pitch_names,
    get_program_pitch_name: cu_pitch_name,
    get_selected_unit: cu_selected_unit,
    select_unit: cu_select_unit,
    get_unit_by_bus: cu_unit_by_bus,
    set_unit_program_data: cu_set_unit_program_data,
};

static CTRL_MIDI_VTBL: MidiMappingVtbl = MidiMappingVtbl {
    base: FUnknownVtbl {
        query_interface: ctl_query,
        add_ref: ctl_add_ref,
        release: ctl_release,
    },
    get_midi_controller_assignment: ctl_map_cc,
};

static CTRL_CONN_VTBL: ConnectionPointVtbl = ConnectionPointVtbl {
    base: FUnknownVtbl {
        query_interface: ctl_query,
        add_ref: ctl_add_ref,
        release: ctl_release,
    },
    connect: ctl_connect,
    disconnect: ctl_disconnect,
    notify: ctl_notify,
};

static CTRL_PROGLIST_VTBL: ProgramListDataVtbl = ProgramListDataVtbl {
    base: FUnknownVtbl {
        query_interface: ctl_query,
        add_ref: ctl_add_ref,
        release: ctl_release,
    },
    program_data_supported: pl_data_supported,
    get_program_data: pl_get_program_data,
    set_program_data: pl_set_program_data,
};

static CTRL_PROVIDER_VTBL: SharedProviderVtbl = SharedProviderVtbl {
    base: FUnknownVtbl {
        query_interface: ctl_query,
        add_ref: ctl_add_ref,
        release: ctl_release,
    },
    get_shared: ctl_get_shared,
};

static CTRL_EDIT2_VTBL: EditController2Vtbl = EditController2Vtbl {
    base: FUnknownVtbl {
        query_interface: ctl_query,
        add_ref: ctl_add_ref,
        release: ctl_release,
    },
    set_knob_mode: e2_set_knob_mode,
    open_help: e2_open,
    open_about_box: e2_open,
};

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processor::Processor;
    use crate::stream::{self, MemoryStream};
    use core::sync::atomic::AtomicU32;

    static HOST_CALLS: AtomicU32 = AtomicU32::new(0);

    #[repr(C)]
    struct MockHost {
        vtbl: *const ComponentHandlerVtbl,
    }

    unsafe extern "system" fn h_query(
        this: *mut c_void,
        _iid: *const TUID,
        out: *mut *mut c_void,
    ) -> TResult {
        if out.is_null() {
            return K_RESULT_INVALID_ARGUMENT;
        }
        *out = this;
        K_RESULT_OK
    }
    unsafe extern "system" fn h_add_ref(_this: *mut c_void) -> u32 {
        1
    }
    unsafe extern "system" fn h_release(_this: *mut c_void) -> u32 {
        1
    }
    unsafe extern "system" fn h_begin(_this: *mut c_void, _id: ParamId) -> TResult {
        HOST_CALLS.fetch_add(1, Ordering::Relaxed);
        K_RESULT_OK
    }
    unsafe extern "system" fn h_perform(
        _this: *mut c_void,
        _id: ParamId,
        _v: ParamValue,
    ) -> TResult {
        HOST_CALLS.fetch_add(1, Ordering::Relaxed);
        K_RESULT_OK
    }
    unsafe extern "system" fn h_end(_this: *mut c_void, _id: ParamId) -> TResult {
        HOST_CALLS.fetch_add(1, Ordering::Relaxed);
        K_RESULT_OK
    }
    unsafe extern "system" fn h_restart(_this: *mut c_void, _flags: i32) -> TResult {
        HOST_CALLS.fetch_add(1, Ordering::Relaxed);
        K_RESULT_OK
    }

    static MOCK_HOST_VTBL: ComponentHandlerVtbl = ComponentHandlerVtbl {
        base: FUnknownVtbl {
            query_interface: h_query,
            add_ref: h_add_ref,
            release: h_release,
        },
        begin_edit: h_begin,
        perform_edit: h_perform,
        end_edit: h_end,
        restart_component: h_restart,
    };

    #[test]
    fn parameter_metadata_is_complete() {
        let shared = Arc::new(Shared::new());
        let c = Controller::new(shared);
        unsafe {
            let this = c as *mut c_void;
            assert_eq!(e_get_parameter_count(this), params::PARAM_COUNT as i32);
            for id in 0..params::PARAM_COUNT as i32 {
                let mut info = core::mem::zeroed::<ParameterInfo>();
                assert_eq!(e_get_parameter_info(this, id, &mut info), K_RESULT_OK);
                assert_eq!(info.id, id as u32);
                assert!(info.title[0] != 0, "param {id} has no title");
                let meta = params::info(id as u32);
                let want = params::to_normalized(id as u32, meta.default);
                assert!(
                    (info.default_normalized_value as f32 - want).abs() < 1e-5,
                    "param {id} default mismatch"
                );
            }
            let mut bad = core::mem::zeroed::<ParameterInfo>();
            assert_eq!(
                e_get_parameter_info(this, params::PARAM_COUNT as i32, &mut bad),
                K_RESULT_INVALID_ARGUMENT
            );
            drop(Box::from_raw(c));
        }
    }

    #[test]
    fn formatting_round_trips() {
        let shared = Arc::new(Shared::new());
        let c = Controller::new(shared);
        unsafe {
            let this = c as *mut c_void;
            // VST3 passes and receives *normalised* values here.
            let plain = 7.0f32;
            let norm = params::to_normalized(params::AMP_A_GAIN, plain) as ParamValue;
            let mut buf = [0u16; 128];
            assert_eq!(
                e_get_param_string_by_value(this, params::AMP_A_GAIN, norm, buf.as_mut_ptr()),
                K_RESULT_OK
            );
            let text = read_utf16(buf.as_ptr());
            assert!(text.contains('7'), "formatted gain: {text}");
            let mut v: ParamValue = 0.0;
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            wide.push(0); // host strings are NUL-terminated
            assert_eq!(
                e_get_param_value_by_string(
                    this,
                    params::AMP_A_GAIN,
                    wide.as_ptr(),
                    &mut v
                ),
                K_RESULT_OK
            );
            assert!(
                (v - norm).abs() < 1e-3,
                "normalised round trip {norm} -> {v} ({text})"
            );

            // A discrete parameter formats as its option name and parses back
            // to the matching normalised index.
            let choice = 3.0f32;
            let cnorm = params::to_normalized(params::CAB_A_MODEL, choice) as ParamValue;
            assert_eq!(
                e_get_param_string_by_value(
                    this,
                    params::CAB_A_MODEL,
                    cnorm,
                    buf.as_mut_ptr()
                ),
                K_RESULT_OK
            );
            let ctext = read_utf16(buf.as_ptr());
            assert!(
                ctext.contains("4x12 Greenback"),
                "choice formatted as {ctext}"
            );
            let mut cwide: Vec<u16> = ctext.encode_utf16().collect();
            cwide.push(0);
            assert_eq!(
                e_get_param_value_by_string(
                    this,
                    params::CAB_A_MODEL,
                    cwide.as_ptr(),
                    &mut v
                ),
                K_RESULT_OK
            );
            assert!(
                (v - cnorm).abs() < 1e-6,
                "choice round trip {cnorm} -> {v} (text [{ctext}], plain {:?})",
                params::parse(params::CAB_A_MODEL, &ctext)
            );

            // Units are a bare label, not the engine's " dB" suffix.
            let mut info = core::mem::zeroed::<ParameterInfo>();
            assert_eq!(
                e_get_parameter_info(this, params::IN_TRIM as i32, &mut info),
                K_RESULT_OK
            );
            assert_eq!(read_utf16(info.units.as_ptr()), "dB");
            let mut cinfo = core::mem::zeroed::<ParameterInfo>();
            assert_eq!(
                e_get_parameter_info(this, params::CAB_A_MODEL as i32, &mut cinfo),
                K_RESULT_OK
            );
            assert!(cinfo.flags & K_IS_LIST != 0, "choice is not marked as a list");
            assert_eq!(
                cinfo.step_count as usize,
                params::lists::CAB_MODELS.len() - 1
            );
            drop(Box::from_raw(c));
        }
    }

    #[test]
    fn connected_controller_writes_reach_the_processor() {
        let processor_shared = Arc::new(Shared::new());
        let p = Processor::new(processor_shared.clone());
        let c = Controller::new(Arc::new(Shared::new()));
        unsafe {
            // Connect the controller to the processor's connection point.
            let mut pconn: *mut c_void = ptr::null_mut();
            assert_eq!(
                crate::processor::query_for_test(
                    p as *mut c_void,
                    &IID_ICONNECTIONPOINT,
                    &mut pconn
                ),
                K_RESULT_OK
            );
            assert_eq!(ctl_connect(c as *mut c_void, pconn), K_RESULT_OK);
            assert_eq!(
                e_set_param_normalized(c as *mut c_void, params::AMP_A_GAIN, 0.75),
                K_RESULT_OK
            );
            let want = params::to_plain(params::AMP_A_GAIN, 0.75);
            assert!(
                (processor_shared.get(params::AMP_A_GAIN) - want).abs() < 1e-4,
                "processor saw {}",
                processor_shared.get(params::AMP_A_GAIN)
            );
            drop(Box::from_raw(c));
            drop(Box::from_raw(p));
        }
    }

    #[test]
    fn editor_slot_exists_and_reports_no_custom_view() {
        let c = Controller::new(Arc::new(Shared::new()));
        unsafe {
            let name = b"editor\0";
            assert!(e_create_view(c as *mut c_void, name.as_ptr()).is_null());
            // Also through the real vtable slot, where a host would call it.
            let vt = *(c as *mut *const EditControllerVtbl);
            assert!(((*vt).create_view)(c as *mut c_void, name.as_ptr()).is_null());
            drop(Box::from_raw(c));
        }
    }

    #[test]
    fn controller_state_after_connect_reaches_the_processor() {
        let shared = Arc::new(Shared::new());
        let p = Processor::new(shared.clone());
        let c = Controller::new(shared.clone());
        unsafe {
            assert_eq!(ctl_connect(c as *mut c_void, p as *mut c_void), K_RESULT_OK);

            let src = Shared::new();
            src.set(params::OUT_GAIN, -9.0);
            src.set(params::AMP_A_MODEL, 7.0);
            src.program.store(4, Ordering::Relaxed);
            let mut s = MemoryStream::new();
            assert!(crate::shared::save_state(&src, s.as_ptr()));
            assert!(stream::seek(s.as_ptr(), 0, stream::K_SEEK_SET));
            assert_eq!(e_set_state(c as *mut c_void, s.as_ptr()), K_RESULT_OK);
            assert!((shared.get(params::OUT_GAIN) + 9.0).abs() < 1e-5);
            assert_eq!(shared.get(params::AMP_A_MODEL), 7.0);
            assert_eq!(shared.program.load(Ordering::Relaxed), 4);

            // getState must save the live processor block, not a stale mirror.
            shared.set(params::OUT_GAIN, -3.0);
            let mut out = MemoryStream::new();
            assert_eq!(e_get_state(c as *mut c_void, out.as_ptr()), K_RESULT_OK);
            let back = Shared::new();
            assert!(stream::seek(out.as_ptr(), 0, stream::K_SEEK_SET));
            assert!(crate::shared::load_state(&back, out.as_ptr()));
            assert!((back.get(params::OUT_GAIN) + 3.0).abs() < 1e-5);

            assert_eq!(ctl_disconnect(c as *mut c_void, p as *mut c_void), K_RESULT_OK);
            // Reads after disconnect must stay safe and reflect the last sound.
            let v = e_get_param_normalized(c as *mut c_void, params::OUT_GAIN);
            assert!(v.is_finite());
            drop(Box::from_raw(p));
            drop(Box::from_raw(c));
        }
    }

    #[test]
    fn controller_outlives_the_processor() {
        // Hosts are allowed to release the processor before the controller.
        let shared = Arc::new(Shared::new());
        let p_this = Processor::new(shared.clone()) as *mut c_void;
        let c_this = Controller::new(shared.clone()) as *mut c_void;
        unsafe {
            assert_eq!(ctl_connect(c_this, p_this), K_RESULT_OK);
            drop(Box::from_raw(p_this as *mut Processor));

            let v = e_get_param_normalized(c_this, params::AMP_A_GAIN);
            assert!(v.is_finite() && (0.0..=1.0).contains(&v));
            assert_eq!(
                e_set_param_normalized(c_this, params::AMP_A_GAIN, 0.25),
                K_RESULT_OK
            );
            assert_eq!(ctl_disconnect(c_this, p_this), K_RESULT_OK);
            drop(Box::from_raw(c_this as *mut Controller));
        }
    }

    #[test]
    fn set_param_normalized_never_echoes_to_the_host() {
        // VST3 forbids passing setParamNormalized back via performEdit; doing so
        // makes hosts that mirror automation loop forever.
        HOST_CALLS.store(0, Ordering::Relaxed);
        let c = Controller::new(Arc::new(Shared::new()));
        let mut host = MockHost {
            vtbl: &MOCK_HOST_VTBL,
        };
        unsafe {
            assert_eq!(
                e_set_component_handler(c as *mut c_void, &mut host as *mut _ as *mut c_void),
                K_RESULT_OK
            );
            assert_eq!(
                e_set_param_normalized(c as *mut c_void, params::AMP_A_GAIN, 0.63),
                K_RESULT_OK
            );
            assert_eq!(
                e_set_param_normalized(c as *mut c_void, params::CAB_A_MODEL, 0.25),
                K_RESULT_OK
            );
            assert_eq!(
                HOST_CALLS.load(Ordering::Relaxed),
                0,
                "controller echoed setParamNormalized to IComponentHandler"
            );
            // The value still lands in the parameter block.
            assert!(
                (e_get_param_normalized(c as *mut c_void, params::AMP_A_GAIN) - 0.63).abs()
                    < 1e-6
            );
            drop(Box::from_raw(c));
        }
    }

    #[test]
    fn program_data_round_trips_through_the_interface() {
        let shared = Arc::new(Shared::new());
        let c = Controller::new(shared.clone());
        unsafe {
            let mut pl: *mut c_void = ptr::null_mut();
            assert_eq!(
                ctl_query(
                    c as *mut c_void,
                    &IID_IPROGRAMLISTDATA as *const TUID,
                    &mut pl
                ),
                K_RESULT_OK
            );
            let vt = *(pl as *mut *const ProgramListDataVtbl);
            assert_eq!(
                ((*vt).program_data_supported)(pl, programs::PROGRAM_LIST_ID),
                K_RESULT_TRUE
            );
            assert_eq!(
                ((*vt).program_data_supported)(pl, 99),
                K_RESULT_FALSE
            );

            let index = 5i32;
            let mut s = MemoryStream::new();
            assert_eq!(
                ((*vt).get_program_data)(pl, programs::PROGRAM_LIST_ID, index, s.as_ptr()),
                K_RESULT_OK
            );
            let bytes = s.bytes().to_vec();
            assert!(bytes.starts_with(b"AFPRESET 1"), "bad preset payload");

            assert!(stream::seek(s.as_ptr(), 0, stream::K_SEEK_SET));
            assert_eq!(
                ((*vt).set_program_data)(pl, programs::PROGRAM_LIST_ID, 0, s.as_ptr()),
                K_RESULT_OK
            );
            let want = programs::at(index).unwrap().params();
            assert_eq!(shared.get(params::AMP_A_MODEL), want.get(params::AMP_A_MODEL));
            assert_eq!(shared.program.load(Ordering::Relaxed), 0);
            drop(Box::from_raw(c));
        }
    }

    #[test]
    fn unit_program_data_accepts_a_state_blob() {
        let src = Shared::new();
        src.set(params::AMP_A_GAIN, 6.25);
        let mut s = MemoryStream::new();
        unsafe {
            assert!(crate::shared::save_state(&src, s.as_ptr()));
            assert!(stream::seek(s.as_ptr(), 0, stream::K_SEEK_SET));
        }

        let shared = Arc::new(Shared::new());
        let c = Controller::new(shared.clone());
        unsafe {
            let mut unit: *mut c_void = ptr::null_mut();
            assert_eq!(
                ctl_query(c as *mut c_void, &IID_IUNITINFO as *const TUID, &mut unit),
                K_RESULT_OK
            );
            let vt = *(unit as *mut *const UnitInfoVtbl);
            // The blob is a state, not preset text; the implementation must
            // rewind before parsing it.
            assert_eq!(
                ((*vt).set_unit_program_data)(
                    unit,
                    programs::PROGRAM_LIST_ID,
                    2,
                    s.as_ptr()
                ),
                K_RESULT_OK
            );
            assert!((shared.get(params::AMP_A_GAIN) - 6.25).abs() < 1e-5);
            drop(Box::from_raw(c));
        }
    }
}

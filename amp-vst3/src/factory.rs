//! The plug-in factory: one class for the audio processor and one for the edit
//! controller, exposed through `IPluginFactory`, `IPluginFactory2` and
//! `IPluginFactory3`.

use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use crate::abi::*;
use crate::controller::Controller;
use crate::processor::Processor;
use crate::shared::Shared;

/// Audio processor class id.
pub const PROCESSOR_CID: TUID = *b"AmpForgeProc0001";
/// Edit controller class id.
pub const CONTROLLER_CID: TUID = *b"AmpForgeCtrl0001";

/// Plug-in name shown by the host.
pub const PLUGIN_NAME: &str = "AmpForge";
/// Vendor name.
pub const VENDOR: &str = "AmpForge Audio";
/// Version string.
pub const VERSION: &str = "1.0.0";
/// SDK version reported to the host.
pub const SDK_VERSION: &str = "VST 3.8.1";
/// URL.
pub const URL: &str = "https://ampforge.audio";
/// Contact address.
pub const EMAIL: &str = "hello@ampforge.audio";
/// Sub-categories for the audio module.
pub const SUB_CATEGORIES: &str = "Fx|Distortion|Guitar|Amplifier";

/// `ComponentFlags::kSimpleModeSupported`
const K_SIMPLE_MODE: u32 = 1 << 1;

static PROCESSOR_CLASS: PClassInfo2 = PClassInfo2 {
    cid: PROCESSOR_CID,
    cardinality: K_MANY_INSTANCES,
    category: str32("Audio Module Class"),
    name: str64(PLUGIN_NAME),
    class_flags: K_SIMPLE_MODE,
    sub_categories: str128(SUB_CATEGORIES),
    vendor: str64(VENDOR),
    version: str64(VERSION),
    sdk_version: str64(SDK_VERSION),
};

static CONTROLLER_CLASS: PClassInfo2 = PClassInfo2 {
    cid: CONTROLLER_CID,
    cardinality: K_MANY_INSTANCES,
    category: str32("Component Controller Class"),
    name: str64(PLUGIN_NAME),
    class_flags: K_SIMPLE_MODE,
    sub_categories: str128(""),
    vendor: str64(VENDOR),
    version: str64(VERSION),
    sdk_version: str64(SDK_VERSION),
};

/// Compile-time NUL-padded byte string of length N.
const fn cstr<const N: usize>(s: &str) -> [u8; N] {
    let mut out = [0u8; N];
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && i < N - 1 {
        out[i] = bytes[i];
        i += 1;
    }
    out
}

const fn str32(s: &str) -> [u8; 32] {
    cstr::<32>(s)
}
const fn str64(s: &str) -> [u8; 64] {
    cstr::<64>(s)
}
const fn str128(s: &str) -> [u8; 128] {
    cstr::<128>(s)
}
const fn str256(s: &str) -> [u8; 256] {
    cstr::<256>(s)
}

/// The factory object.
#[repr(C)]
pub struct Factory {
    vtbl: *const PluginFactory3Vtbl,
    refs: AtomicU32,
    host: *mut c_void,
}

impl Factory {
    /// Allocate the factory (reference count 1).
    pub fn new() -> *mut Self {
        Box::into_raw(Box::new(Self {
            vtbl: &FACTORY_VTBL,
            refs: AtomicU32::new(1),
            host: ptr::null_mut(),
        }))
    }
}

unsafe fn f_add_ref(this: *mut c_void) -> u32 {
    let f = &*(this as *mut Factory);
    f.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe fn f_release(this: *mut c_void) -> u32 {
    let f = &*(this as *mut Factory);
    let n = f.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this as *mut Factory));
    }
    n
}

unsafe extern "system" fn f_query(
    this: *mut c_void,
    iid: *const TUID,
    out: *mut *mut c_void,
) -> TResult {
    if out.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    *out = ptr::null_mut();
    if this.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    if iid.is_null() {
        *out = this;
        f_add_ref(this);
        return K_RESULT_OK;
    }
    let id = &*iid;
    if iid_eq(id, &IID_IPLUGINFACTORY)
        || iid_eq(id, &IID_IPLUGINFACTORY2)
        || iid_eq(id, &IID_IPLUGINFACTORY3)
        || iid_eq(id, &IID_FUNKNOWN)
    {
        *out = this;
        f_add_ref(this);
        K_RESULT_OK
    } else {
        K_NO_INTERFACE
    }
}

unsafe extern "system" fn f_get_factory_info(
    _this: *mut c_void,
    info: *mut PFactoryInfo,
) -> TResult {
    if info.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let f = &mut *info;
    f.vendor = str64(VENDOR);
    f.url = str256(URL);
    f.email = str128(EMAIL);
    f.flags = 0;
    K_RESULT_OK
}

unsafe extern "system" fn f_count_classes(_this: *mut c_void) -> i32 {
    2
}

unsafe extern "system" fn f_get_class_info(
    _this: *mut c_void,
    index: i32,
    info: *mut PClassInfo,
) -> TResult {
    if info.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let src = match index {
        0 => &PROCESSOR_CLASS,
        1 => &CONTROLLER_CLASS,
        _ => return K_RESULT_INVALID_ARGUMENT,
    };
    let dst = &mut *info;
    dst.cid = src.cid;
    dst.cardinality = src.cardinality;
    dst.category = src.category;
    dst.name = src.name;
    K_RESULT_OK
}

unsafe extern "system" fn f_get_class_info2(
    _this: *mut c_void,
    index: i32,
    info: *mut PClassInfo2,
) -> TResult {
    if info.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let src = match index {
        0 => &PROCESSOR_CLASS,
        1 => &CONTROLLER_CLASS,
        _ => return K_RESULT_INVALID_ARGUMENT,
    };
    *info = *src;
    K_RESULT_OK
}

unsafe extern "system" fn f_get_class_info_unicode(
    _this: *mut c_void,
    index: i32,
    info: *mut PClassInfoW,
) -> TResult {
    if info.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let src = match index {
        0 => &PROCESSOR_CLASS,
        1 => &CONTROLLER_CLASS,
        _ => return K_RESULT_INVALID_ARGUMENT,
    };
    let dst = &mut *info;
    dst.cid = src.cid;
    dst.cardinality = src.cardinality;
    dst.category = src.category;
    write_utf16(&mut dst.name, PLUGIN_NAME);
    dst.class_flags = src.class_flags;
    dst.sub_categories = src.sub_categories;
    write_utf16(&mut dst.vendor, VENDOR);
    write_utf16(&mut dst.version, VERSION);
    write_utf16(&mut dst.sdk_version, SDK_VERSION);
    K_RESULT_OK
}

unsafe extern "system" fn f_set_host_context(this: *mut c_void, host: *mut c_void) -> TResult {
    (*(this as *mut Factory)).host = host;
    K_RESULT_OK
}

unsafe extern "system" fn f_create_instance(
    _this: *mut c_void,
    cid: FIDString,
    iid: FIDString,
    out: *mut *mut c_void,
) -> TResult {
    if out.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    *out = ptr::null_mut();
    if cid.is_null() {
        return K_RESULT_INVALID_ARGUMENT;
    }
    let want_processor = cid_matches(cid, &PROCESSOR_CID);
    let want_controller = cid_matches(cid, &CONTROLLER_CID);
    if !want_processor && !want_controller {
        return K_NO_INTERFACE;
    }
    let shared = Arc::new(Shared::new());
    let obj: *mut c_void = if want_processor {
        Processor::new(shared) as *mut c_void
    } else {
        Controller::new(shared) as *mut c_void
    };
    if iid.is_null() {
        *out = obj;
        return K_RESULT_OK;
    }
    // Query the requested interface; the object owns one reference which we
    // release afterwards, leaving the queried reference in `out`.
    let vtbl = *(obj as *mut *const FUnknownVtbl);
    let r = ((*vtbl).query_interface)(obj, iid as *const TUID, out);
    ((*vtbl).release)(obj);
    r
}

static FACTORY_VTBL: PluginFactory3Vtbl = PluginFactory3Vtbl {
    base: PluginFactory2Vtbl {
        base: PluginFactoryVtbl {
            base: FUnknownVtbl {
                query_interface: f_query,
                add_ref: f_query_add_ref,
                release: f_query_release,
            },
            get_factory_info: f_get_factory_info,
            count_classes: f_count_classes,
            get_class_info: f_get_class_info,
            create_instance: f_create_instance,
        },
        get_class_info2: f_get_class_info2,
    },
    get_class_info_unicode: f_get_class_info_unicode,
    set_host_context: f_set_host_context,
};

unsafe extern "system" fn f_query_add_ref(this: *mut c_void) -> u32 {
    f_add_ref(this)
}

unsafe extern "system" fn f_query_release(this: *mut c_void) -> u32 {
    f_release(this)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_reports_two_classes() {
        let f = Factory::new();
        unsafe {
            let this = f as *mut c_void;
            assert_eq!((FACTORY_VTBL.base.base.count_classes)(this), 2);
            let mut info = core::mem::zeroed::<PFactoryInfo>();
            assert_eq!(
                (FACTORY_VTBL.base.base.get_factory_info)(this, &mut info),
                K_RESULT_OK
            );
            assert_eq!(&info.vendor[..16], b"AmpForge Audio\0\0");

            let mut ci = core::mem::zeroed::<PClassInfo2>();
            assert_eq!(
                (FACTORY_VTBL.base.get_class_info2)(this, 0, &mut ci),
                K_RESULT_OK
            );
            assert_eq!(ci.cid, PROCESSOR_CID);
            assert_eq!(ci.category[0], b'A');
            assert_eq!(
                (FACTORY_VTBL.base.get_class_info2)(this, 2, &mut ci),
                K_RESULT_INVALID_ARGUMENT
            );
        }
        unsafe {
            f_release(f as *mut c_void);
        }
    }

    #[test]
    fn create_instance_returns_the_requested_interface() {
        let f = Factory::new();
        unsafe {
            let mut out: *mut c_void = ptr::null_mut();
            let cid = PROCESSOR_CID;
            let r = f_create_instance(
                f as *mut c_void,
                cid.as_ptr(),
                IID_IAUDIOPROCESSOR.as_ptr(),
                &mut out,
            );
            assert_eq!(r, K_RESULT_OK);
            assert!(!out.is_null());
            let vt = *(out as *mut *const AudioProcessorVtbl);
            assert_eq!(((*vt).can_process_sample_size)(out, K_SAMPLE_32), K_RESULT_TRUE);
            ((*vt).base.release)(out);

            let mut bad: *mut c_void = ptr::null_mut();
            let other = *b"NotAClass0000000";
            assert_eq!(
                f_create_instance(
                    f as *mut c_void,
                    other.as_ptr(),
                    IID_ICOMPONENT.as_ptr(),
                    &mut bad
                ),
                K_NO_INTERFACE
            );
            assert!(bad.is_null());
            f_release(f as *mut c_void);
        }
    }
}


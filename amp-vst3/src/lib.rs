//! AmpForge — a hand-written VST3 plug-in in pure Rust.
//!
//! This crate implements the VST3 module ABI from scratch (no C++ SDK, no
//! bindings crate): the entry points below, the factory, the audio processor
//! and the edit controller. The DSP itself lives in `amp-core`.
//!
//! ```text
//! ModuleEntry / ModuleExit / GetPluginFactory   <- host entry points
//!   Factory : IPluginFactory3
//!     Processor : IComponent + IAudioProcessor + IUnitInfo + IMidiMapping
//!                 + IConnectionPoint + IProcessContextRequirements
//!     Controller: IEditController + IUnitInfo + IProgramListData + IMidiMapping
//!                 + IConnectionPoint
//! ```

#![allow(clippy::missing_safety_doc)]

pub mod abi;
pub mod controller;
pub mod factory;
pub mod processor;
pub mod programs;
pub mod shared;
pub mod stream;

use core::ffi::c_void;

pub use factory::{PLUGIN_NAME, PROCESSOR_CID, VENDOR, VERSION};

/// Plug-in bundle name (the `.vst3` directory).
pub const BUNDLE_NAME: &str = "AmpForge.vst3";

/// VST3 module entry point. Called by the host right after `dlopen`.
///
/// # Safety
/// Called by the host; `context` may be null.
#[no_mangle]
pub extern "system" fn ModuleEntry(_context: *mut c_void) -> bool {
    true
}

/// VST3 module exit point, called before `dlclose`.
#[no_mangle]
pub extern "system" fn ModuleExit() -> bool {
    true
}

/// Legacy Linux entry point kept for older hosts.
#[no_mangle]
pub extern "system" fn InitDll() -> bool {
    true
}

/// Legacy Linux exit point.
#[no_mangle]
pub extern "system" fn ExitDll() -> bool {
    true
}

/// macOS bundle entry point. VST3 hosts call this instead of `ModuleEntry`.
#[cfg(target_os = "macos")]
#[no_mangle]
pub extern "C" fn bundleEntry(_context: *mut c_void) -> bool {
    true
}

/// macOS bundle exit point, the counterpart of `bundleEntry`.
#[cfg(target_os = "macos")]
#[no_mangle]
pub extern "C" fn bundleExit() -> bool {
    true
}

/// Return a new `IPluginFactory` (reference count 1, owned by the caller).
#[no_mangle]
pub extern "system" fn GetPluginFactory() -> *mut c_void {
    factory::Factory::new() as *mut c_void
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::*;

    #[test]
    fn module_entry_points_answer() {
        assert!(ModuleEntry(core::ptr::null_mut()));
        assert!(ModuleExit());
    }

    #[test]
    fn host_can_load_the_plugin_end_to_end() {
        unsafe {
            let factory = GetPluginFactory();
            assert!(!factory.is_null());
            let vt = *(factory as *mut *const PluginFactory3Vtbl);
            assert_eq!(((*vt).base.base.count_classes)(factory), 2);

            // Create + initialise the component.
            let mut comp: *mut c_void = core::ptr::null_mut();
            assert_eq!(
                ((*vt).base.base.create_instance)(
                    factory,
                    PROCESSOR_CID.as_ptr(),
                    IID_ICOMPONENT.as_ptr(),
                    &mut comp
                ),
                K_RESULT_OK
            );
            let cvt = *(comp as *mut *const ComponentVtbl);
            assert_eq!(((*cvt).base.initialize)(comp, core::ptr::null_mut()), K_RESULT_OK);

            // It advertises the controller class.
            let mut ctrl_cid = [0u8; 16];
            assert_eq!(
                ((*cvt).get_controller_class_id)(comp, &mut ctrl_cid),
                K_RESULT_OK
            );
            assert_eq!(ctrl_cid, crate::factory::CONTROLLER_CID);

            // And a processor interface.
            let mut proc_iface: *mut c_void = core::ptr::null_mut();
            assert_eq!(
                ((*cvt).base.base.query_interface)(
                    comp,
                    &IID_IAUDIOPROCESSOR,
                    &mut proc_iface
                ),
                K_RESULT_OK
            );
            let pvt = *(proc_iface as *mut *const AudioProcessorVtbl);
            let mut setup = ProcessSetup {
                process_mode: K_REALTIME,
                symbolic_sample_size: K_SAMPLE_32,
                max_samples_per_block: 256,
                sample_rate: 44_100.0,
            };
            assert_eq!(((*pvt).setup_processing)(proc_iface, &mut setup), K_RESULT_OK);
            ((*pvt).base.release)(proc_iface);

            // Controller too.
            let mut ctrl: *mut c_void = core::ptr::null_mut();
            assert_eq!(
                ((*vt).base.base.create_instance)(
                    factory,
                    crate::factory::CONTROLLER_CID.as_ptr(),
                    IID_IEDITCONTROLLER.as_ptr(),
                    &mut ctrl
                ),
                K_RESULT_OK
            );
            let evt = *(ctrl as *mut *const EditControllerVtbl);
            assert_eq!(
                ((*evt).get_parameter_count)(ctrl),
                amp_core::params::PARAM_COUNT as i32
            );
            let mut info = core::mem::zeroed::<ParameterInfo>();
            assert_eq!(((*evt).get_parameter_info)(ctrl, 0, &mut info), K_RESULT_OK);

            ((*evt).base.base.release)(ctrl);
            ((*cvt).base.base.release)(comp);
            ((*vt).base.base.base.release)(factory);
        }
    }
}

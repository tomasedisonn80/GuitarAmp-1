//! Factory program list and `IUnitInfo` helpers shared by the component and the
//! controller.

#![allow(dead_code)]

use core::sync::atomic::Ordering;

use amp_core::params::Params;
use amp_core::preset::{self, Preset};

use crate::abi::{write_utf16, ProgramListInfo, UnitInfo};
use crate::shared::Shared;

/// The single unit that owns every parameter.
pub const UNIT_ID: i32 = 0;
/// The single program list (the factory presets).
pub const PROGRAM_LIST_ID: i32 = 0;
/// Unit name.
pub const UNIT_NAME: &str = "AmpForge";

/// Number of factory programs.
pub fn count() -> i32 {
    preset::presets().len() as i32
}

/// Program at `index`.
pub fn at(index: i32) -> Option<&'static Preset> {
    if index < 0 {
        return None;
    }
    preset::presets().get(index as usize)
}

/// Program name at `index`.
pub fn name(index: i32) -> Option<&'static str> {
    at(index).map(|p| p.name)
}

/// Program category name at `index`.
pub fn category(index: i32) -> Option<&'static str> {
    at(index).map(|p| p.category.name())
}

/// Program description at `index`.
pub fn description(index: i32) -> Option<&'static str> {
    at(index).map(|p| p.description)
}

/// Apply program `index` to the shared parameter block.
pub fn apply(shared: &Shared, index: i32) -> bool {
    let Some(p) = at(index) else {
        return false;
    };
    let mut params = Params::new();
    if p.apply(&mut params).is_err() {
        return false;
    }
    shared.store_all(&params);
    shared.program.store(index, Ordering::Relaxed);
    true
}

/// Apply a full parameter set (used by `setUnitProgramData`).
pub fn apply_params(shared: &Shared, params: &Params, program: i32) {
    shared.store_all(params);
    shared.program.store(program, Ordering::Relaxed);
}

/// Fill a `UnitInfo` for the single unit.
pub unsafe fn fill_unit(info: *mut UnitInfo) {
    if info.is_null() {
        return;
    }
    let u = &mut *info;
    u.id = UNIT_ID;
    u.parent_unit_id = crate::abi::K_NO_PARENT_UNIT;
    write_utf16(&mut u.name, UNIT_NAME);
    u.program_list_id = PROGRAM_LIST_ID;
}

/// Fill a `ProgramListInfo` for the factory list.
pub unsafe fn fill_list(info: *mut ProgramListInfo) {
    if info.is_null() {
        return;
    }
    let l = &mut *info;
    l.id = PROGRAM_LIST_ID;
    write_utf16(&mut l.name, "Factory");
    l.program_count = count();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_list_is_populated() {
        assert!(count() > 0);
        assert!(name(0).is_some());
        assert!(at(count()).is_none());
        assert!(at(-1).is_none());
    }

    #[test]
    fn applying_a_program_updates_shared() {
        let s = Shared::new();
        assert!(apply(&s, 0));
        assert_eq!(s.program.load(Ordering::Relaxed), 0);
        assert_eq!(s.get(amp_core::params::AMP_A_MODEL), at(0).unwrap().params().get(amp_core::params::AMP_A_MODEL));
    }
}

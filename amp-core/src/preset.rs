//! Preset library.
//!
//! A preset is a sparse list of `(parameter name, value)` pairs applied on top
//! of the factory defaults. Names (not ids) are used so presets stay readable
//! and survive parameter additions. Choice parameters accept their option name
//! (preferred) or an index, via [`crate::params::parse`].
//!
//! The shipped library lives in the `bank_*` modules. Each bank is a plain
//! `&[Preset]` so it can be extended without touching any other file.

use crate::params::{self, Params};
use std::sync::OnceLock;

/// Category shown in the preset browser.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PresetCategory {
    /// Sparkling clean.
    Clean,
    /// Edge-of-breakup.
    Crunch,
    /// Classic rock.
    Rock,
    /// High gain.
    Metal,
    /// Blues.
    Blues,
    /// Funk.
    Funk,
    /// Country.
    Country,
    /// Ambient / post-rock.
    Ambient,
    /// Bass guitar.
    Bass,
    /// Lead / solo.
    Lead,
    /// Acoustic / piezo.
    Acoustic,
    /// Sound design.
    Experimental,
}

impl PresetCategory {
    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Clean => "Clean",
            Self::Crunch => "Crunch",
            Self::Rock => "Rock",
            Self::Metal => "Metal",
            Self::Blues => "Blues",
            Self::Funk => "Funk",
            Self::Country => "Country",
            Self::Ambient => "Ambient",
            Self::Bass => "Bass",
            Self::Lead => "Lead",
            Self::Acoustic => "Acoustic",
            Self::Experimental => "Experimental",
        }
    }

    /// Every category, in browser order.
    pub fn all() -> &'static [PresetCategory] {
        &[
            Self::Clean,
            Self::Crunch,
            Self::Rock,
            Self::Metal,
            Self::Blues,
            Self::Funk,
            Self::Country,
            Self::Ambient,
            Self::Bass,
            Self::Lead,
            Self::Acoustic,
            Self::Experimental,
        ]
    }
}

/// A preset value: a plain number or a named option.
#[derive(Clone, Copy, Debug)]
pub enum PVal {
    /// Plain numeric value.
    N(f32),
    /// Named option (choice parameters) or a number written as text.
    C(&'static str),
}

/// Shorthand for a numeric preset value.
pub const fn n(v: f32) -> PVal {
    PVal::N(v)
}

/// Shorthand for a named preset value.
pub const fn c(s: &'static str) -> PVal {
    PVal::C(s)
}

/// Loudness contract of a factory preset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoudnessClass {
    /// Must render inside the library's target window.
    Standard,
    /// Deliberately quieter than the window, with a documented reason.
    Quiet {
        /// Quietest integrated loudness this preset may read.
        min_lufs: f32,
        /// Highest integrated loudness this preset may read.
        max_lufs: f32,
        /// Why this sound is deliberately outside the standard window.
        reason: &'static str,
    },
}

/// Target integrated loudness for the standard part of the library.
pub const LOUDNESS_TARGET_LUFS: f32 = -14.0;
/// Allowed deviation from the target for non-exempt presets.
pub const LOUDNESS_WINDOW_LU: f32 = 1.5;
/// Lower bound of the standard loudness window.
pub const LOUDNESS_MIN_LUFS: f32 = LOUDNESS_TARGET_LUFS - LOUDNESS_WINDOW_LU;
/// Upper bound of the standard loudness window.
pub const LOUDNESS_MAX_LUFS: f32 = LOUDNESS_TARGET_LUFS + LOUDNESS_WINDOW_LU;

/// One factory preset.
#[derive(Clone, Copy, Debug)]
pub struct Preset {
    /// Preset name (unique).
    pub name: &'static str,
    /// Browser category.
    pub category: PresetCategory,
    /// One-line description shown in the browser.
    pub description: &'static str,
    /// Sparse parameter values.
    pub values: &'static [(&'static str, PVal)],
    /// Loudness contract (standard window or a documented quiet exception).
    pub loudness: LoudnessClass,
}

impl Preset {
    /// Apply this preset to a parameter snapshot.
    pub fn apply(&self, p: &mut Params) -> Result<(), String> {
        *p = Params::new();
        for (key, val) in self.values {
            let id = params::by_name(key)
                .ok_or_else(|| format!("preset '{}': unknown parameter '{}'", self.name, key))?;
            match val {
                PVal::N(v) => p.set(id, *v),
                PVal::C(s) => {
                    let v = params::parse(id, s).ok_or_else(|| {
                        format!("preset '{}': cannot parse '{}' for '{}'", self.name, s, key)
                    })?;
                    p.set(id, v);
                }
            }
        }
        Ok(())
    }

    /// Build a parameter snapshot for this preset.
    pub fn params(&self) -> Params {
        let mut p = Params::new();
        let _ = self.apply(&mut p);
        p
    }

    /// Number of explicitly set values.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// `true` when the preset is empty.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Integrated-loudness range this preset must satisfy.
    pub fn loudness_bounds(&self) -> (f32, f32) {
        match self.loudness {
            LoudnessClass::Standard => (LOUDNESS_MIN_LUFS, LOUDNESS_MAX_LUFS),
            LoudnessClass::Quiet {
                min_lufs, max_lufs, ..
            } => (min_lufs, max_lufs),
        }
    }

    /// `true` when this preset is a documented loudness exception.
    pub fn is_loudness_exception(&self) -> bool {
        matches!(self.loudness, LoudnessClass::Quiet { .. })
    }
}

macro_rules! preset {
    ($name:literal, $cat:ident, $desc:literal, [ $( ($k:literal, $v:expr) ),* $(,)? ]) => {
        $crate::preset::Preset {
            name: $name,
            category: $crate::preset::PresetCategory::$cat,
            description: $desc,
            values: &[ $( ($k, $v) ),* ],
            loudness: $crate::preset::LoudnessClass::Standard,
        }
    };
}

/// A preset that is deliberately quieter than the standard window.
///
/// The reason is part of the preset data and is checked against the measured
/// loudness, so an exception cannot silently become an accident.
macro_rules! preset_quiet {
    ($name:literal, $cat:ident, $desc:literal, $min_lufs:literal, $max_lufs:literal, $reason:literal, [ $( ($k:literal, $v:expr) ),* $(,)? ]) => {
        $crate::preset::Preset {
            name: $name,
            category: $crate::preset::PresetCategory::$cat,
            description: $desc,
            values: &[ $( ($k, $v) ),* ],
            loudness: $crate::preset::LoudnessClass::Quiet {
                min_lufs: $min_lufs,
                max_lufs: $max_lufs,
                reason: $reason,
            },
        }
    };
}

pub mod bank_acoustic_bass;
pub mod bank_ambient;
pub mod bank_clean;
pub mod bank_creative;
pub mod bank_crunch;
pub mod bank_metal;
pub mod bank_rock;
pub mod bank_signature;

/// Every factory preset, in browser order.
pub fn presets() -> &'static [Preset] {
    static ALL: OnceLock<Vec<Preset>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v = Vec::new();
        v.extend_from_slice(bank_clean::BANK);
        v.extend_from_slice(bank_crunch::BANK);
        v.extend_from_slice(bank_rock::BANK);
        v.extend_from_slice(bank_metal::BANK);
        v.extend_from_slice(bank_ambient::BANK);
        v.extend_from_slice(bank_acoustic_bass::BANK);
        v.extend_from_slice(bank_creative::BANK);
        v.extend_from_slice(bank_signature::BANK);
        v
    })
}

/// Look up a preset by name (case sensitive).
pub fn find(name: &str) -> Option<&'static Preset> {
    presets().iter().find(|p| p.name == name)
}

/// Presets in one category.
pub fn by_category(cat: PresetCategory) -> impl Iterator<Item = &'static Preset> {
    presets().iter().filter(move |p| p.category == cat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_applies_and_names_are_unique() {
        let all = presets();
        assert!(all.len() >= 12, "preset library too small: {}", all.len());
        let mut names: Vec<&str> = Vec::new();
        for p in all {
            let mut params = Params::new();
            p.apply(&mut params)
                .unwrap_or_else(|e| panic!("preset failed: {e}"));
            assert!(!p.description.is_empty(), "{} has no description", p.name);
            names.push(p.name);
        }
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(count, names.len(), "duplicate preset names");
    }

    #[test]
    fn preset_values_are_in_range() {
        for p in presets() {
            let params = p.params();
            for (key, _) in p.values {
                let id = params::by_name(key).unwrap();
                let info = params::info(id);
                let v = params.get(id);
                assert!(
                    v >= info.min - 1e-4 && v <= info.max + 1e-4,
                    "{}: {} = {} outside [{}, {}]",
                    p.name,
                    key,
                    v,
                    info.min,
                    info.max
                );
            }
        }
    }

    #[test]
    fn find_works() {
        let first = &presets()[0];
        assert!(find(first.name).is_some());
        assert!(find("definitely not a preset").is_none());
    }
}

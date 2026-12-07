//! The documented quiet-exception table is part of the contract.
//!
//! Parse `docs/PRESETS.md`, compare every row with the preset's declared
//! bounds, then re-measure through the shared path so a stale measured value
//! is caught as well.

use amp_core::preset::{self, LoudnessClass};
use amp_core::preset_metrics::measure_preset;

#[test]
fn documented_quiet_exceptions_match_preset_data() {
    let docs = include_str!("../../docs/PRESETS.md");
    let rows: Vec<Vec<&str>> = docs
        .lines()
        .skip_while(|line| !line.starts_with("| Quiet exception"))
        .skip(2)
        .take_while(|line| line.starts_with('|'))
        .map(|line| {
            line.trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect()
        })
        .collect();

    let exceptions: Vec<_> = preset::presets()
        .iter()
        .filter_map(|p| match p.loudness {
            LoudnessClass::Quiet {
                min_lufs,
                max_lufs,
                reason,
            } => Some((p, min_lufs, max_lufs, reason)),
            LoudnessClass::Standard => None,
        })
        .collect();

    assert_eq!(
        rows.len(),
        exceptions.len(),
        "docs/PRESETS.md has {} exception rows but the preset library has {}",
        rows.len(),
        exceptions.len()
    );

    for row in &rows {
        assert!(row.len() >= 4, "malformed exception row: {row:?}");
        let name = row[0];
        let (min, max) = row[1]
            .split_once("..")
            .unwrap_or_else(|| panic!("{name}: declared range is not min..max: {}", row[1]));
        let min: f32 = min.parse().unwrap_or_else(|_| panic!("{name}: bad min {min}"));
        let max: f32 = max.parse().unwrap_or_else(|_| panic!("{name}: bad max {max}"));
        let measured_text = row[2]
            .strip_suffix(" LUFS")
            .unwrap_or_else(|| panic!("{name}: measured value lacks LUFS suffix: {}", row[2]));
        let measured: f32 = measured_text
            .parse()
            .unwrap_or_else(|_| panic!("{name}: bad measured value {measured_text}"));
        assert!(!row[3].is_empty(), "{name}: missing documented reason");

        let (p, data_min, data_max, data_reason) = exceptions
            .iter()
            .find(|(p, _, _, _)| p.name == name)
            .unwrap_or_else(|| panic!("{name}: documented exception is not in the preset data"));

        assert!(
            (min - data_min).abs() < 1e-4 && (max - data_max).abs() < 1e-4,
            "{name}: docs declare {min}..{max} LUFS but preset data declares {data_min}..{data_max}"
        );
        assert_eq!(
            row[3], *data_reason,
            "{name}: documented reason differs from the preset data"
        );
        let actual = measure_preset(p, &[])
            .unwrap_or_else(|e| panic!("{name}: shared measurement failed: {e}"))
            .integrated_lufs;
        assert!(
            (actual - measured).abs() <= 0.1,
            "{name}: docs say {measured} LUFS but the shared measurement reads {actual:.2} LUFS"
        );
    }

    let standard = preset::presets().len() - exceptions.len();
    assert!(
        docs.contains(&format!("({standard} presets)")),
        "docs/PRESETS.md must state the standard-window count as {standard} presets"
    );
    let readme = include_str!("../../README.md");
    assert!(
        readme.contains(&format!("{standard} sit inside")),
        "README.md must state the standard-window count as {standard}"
    );
    assert!(
        readme.contains(&format!("{} naturally dynamic", exceptions.len())),
        "README.md must state the exception count as {}",
        exceptions.len()
    );
    assert!(
        docs.contains("Twelve naturally dynamic"),
        "docs/PRESETS.md must spell the exception count as Twelve in prose"
    );

    for (p, _, _, _) in &exceptions {
        assert!(
            rows.iter().any(|row| row[0] == p.name),
            "{}: preset is an exception but is absent from docs/PRESETS.md",
            p.name
        );
    }
}

//! Shared-contract regressions: one render/measure path, executable failure
//! diagnostics, and a finite-meter guard. The block-size equality regression
//! lives in the private unit module beside the shared path.

use amp_core::params::{CAB_A_LEVEL, OUT_GAIN, OUT_LIMITER};
use amp_core::preset::{self, Preset};
use amp_core::preset_metrics::{measure_preset, ContractReport, PresetMetrics};

fn preset(name: &str) -> &'static Preset {
    preset::find(name).unwrap_or_else(|| panic!("missing preset {name}"))
}

fn assert_violation(report: &ContractReport, kind: &str) {
    assert!(
        report
            .violations
            .iter()
            .any(|v| format!("{v}").contains(kind)),
        "expected a {kind} violation, got {:?}",
        report.diagnostics()
    );
}

#[test]
fn shared_contract_rejects_out_of_window_over_peak_and_over_limited_fixtures() {
    let p = preset("Twin Clean");

    let low = measure_preset(p, &[(OUT_GAIN, -24.0)]).expect("low fixture renders");
    let low_report = ContractReport::evaluate(p, low);
    assert_violation(&low_report, "integrated loudness");
    assert!(
        low_report
            .diagnostics()
            .iter()
            .any(|d| d.contains("Twin Clean") && d.contains("-29.4 LUFS")),
        "low fixture did not name its value: {:?}",
        low_report.diagnostics()
    );

    let hot_preset = preset("Jazz Chorus");
    let hot = measure_preset(hot_preset, &[(OUT_LIMITER, 0.0), (OUT_GAIN, 1.5)])
        .expect("over-peak fixture renders");
    let hot_report = ContractReport::evaluate(hot_preset, hot);
    assert_violation(&hot_report, "sample peak");
    assert!(
        hot_report
            .diagnostics()
            .iter()
            .any(|d| d.contains("sample peak") && d.contains("above the 0.701")),
        "over-peak fixture did not name its value: {:?}",
        hot_report.diagnostics()
    );

    let limited = measure_preset(p, &[(CAB_A_LEVEL, 12.0), (OUT_GAIN, -14.4)])
        .expect("limiter fixture renders");
    let limited_report = ContractReport::evaluate(p, limited);
    assert_violation(&limited_report, "limiter gain reduction");
    assert!(
        limited_report
            .diagnostics()
            .iter()
            .any(|d| d.contains("limiter gain reduction") && d.contains("beyond the -4.0")),
        "over-limited fixture did not name its value: {:?}",
        limited_report.diagnostics()
    );
}

#[test]
fn non_finite_metrics_are_rejected() {
    let p = preset("Twin Clean");
    let report = ContractReport::evaluate(
        p,
        PresetMetrics {
            sample_peak: f32::NAN,
            rms: 0.1,
            integrated_lufs: -14.0,
            true_peak_db: -6.0,
            limiter_min_db: -1.0,
            finite: true,
            render_ms: 0.0,
        },
    );
    assert!(!report.is_clean());
    assert!(
        report
            .diagnostics()
            .iter()
            .any(|d| d.contains("non-finite sample peak measurement")),
        "NaN sample peak was not diagnosed: {:?}",
        report.diagnostics()
    );
}

#[test]
fn shared_contract_accepts_the_factory_preset() {
    let p = preset("Twin Clean");
    let report = ContractReport::evaluate(p, measure_preset(p, &[]).expect("preset renders"));
    assert!(report.is_clean(), "factory preset failed: {:?}", report.diagnostics());
}


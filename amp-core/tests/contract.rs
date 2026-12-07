//! Shared-contract regressions: one render/measure path, executable failure
//! diagnostics, and a limiter minimum that does not depend on host block size.

use amp_core::params::{CAB_A_LEVEL, OUT_GAIN, OUT_LIMITER};
use amp_core::preset::{self, Preset};
use amp_core::preset_metrics::{
    measure_preset, measure_preset_at_block, ContractReport, ContractViolation,
};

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
fn shared_contract_accepts_the_factory_preset() {
    let p = preset("Twin Clean");
    let report = ContractReport::evaluate(p, measure_preset(p, &[]).expect("preset renders"));
    assert!(report.is_clean(), "factory preset failed: {:?}", report.diagnostics());
}

#[test]
fn limiter_minimum_is_identical_across_render_blocks() {
    let p = preset("Recto Modern");
    let mut measured = Vec::new();
    for block in [1usize, 32, 128, 512] {
        let m = measure_preset_at_block(
            p,
            &[],
            amp_core::preset_metrics::CONTRACT_SAMPLE_RATE,
            amp_core::preset_metrics::CONTRACT_SECONDS,
            amp_core::preset_metrics::CONTRACT_NOTE,
            block,
        )
        .unwrap_or_else(|e| panic!("block {block}: {e}"));
        measured.push((block, m.limiter_min_db));
    }
    let reference = measured[0].1;
    for &(block, value) in &measured[1..] {
        assert!(
            (value - reference).abs() < 1e-6,
            "limiter minimum changed with block size: {measured:?} (1 vs {block})"
        );
    }
}

#[test]
fn violation_enum_is_constructible_and_has_no_hidden_state() {
    // A small compile-time/diagnostic guard: every public failure case is a
    // value that Formats with its measured number.
    let cases = [
        ContractViolation::Loudness {
            measured: -20.0,
            min: -15.5,
            max: -12.5,
        },
        ContractViolation::Peak {
            measured: 0.9,
            limit: 0.7005,
        },
        ContractViolation::Limiter {
            measured: -6.0,
            limit: -4.0,
        },
    ];
    for case in cases {
        let text = case.to_string();
        assert!(text.chars().any(|c| c.is_ascii_digit()), "{text}");
    }
}

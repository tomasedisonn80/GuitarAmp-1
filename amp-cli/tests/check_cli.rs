//! The contract's failure behavior is executable at the CLI boundary too.
//!
//! These tests run the real `ampforge` binary with one parameter override that
//! deliberately breaks each clause, then check both the exit status and the
//! diagnostic that names the measured value. The core-side equivalent lives in
//! `amp-core/tests/contract.rs` and evaluates the same fixtures through the
//! shared contract helper.

use std::process::Command;

fn check(args: &[&str]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_ampforge"))
        .args(args)
        .output()
        .expect("failed to run ampforge");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn assert_failed(args: &[&str], diagnostic: &str, value_fragment: &str) {
    let (ok, stdout, stderr) = check(args);
    assert!(!ok, "ampforge unexpectedly passed with {args:?}\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(
        stdout.contains(diagnostic),
        "missing diagnostic {diagnostic:?}\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains(value_fragment),
        "diagnostic did not name the offending value {value_fragment:?}\nstdout:\n{stdout}"
    );
    assert!(
        stderr.contains("preset check(s) failed"),
        "stderr did not report the failed check: {stderr}"
    );
}

#[test]
fn check_exits_nonzero_for_out_of_window_preset() {
    assert_failed(
        &[
            "check",
            "--preset",
            "Twin Clean",
            "--param",
            "Output Level=-24",
        ],
        "integrated loudness",
        "-29.4 LUFS",
    );
}

#[test]
fn check_exits_nonzero_for_over_peak_preset() {
    assert_failed(
        &[
            "check",
            "--preset",
            "Jazz Chorus",
            "--param",
            "Output Limiter=Off",
            "--param",
            "Output Level=1.5",
        ],
        "sample peak",
        "above the 0.701 ceiling",
    );
}

#[test]
fn check_exits_nonzero_for_over_limited_preset() {
    assert_failed(
        &[
            "check",
            "--preset",
            "Twin Clean",
            "--param",
            "Cab A Level=12",
            "--param",
            "Output Level=-14.4",
        ],
        "limiter gain reduction",
        "beyond the -4.0 dB guideline",
    );
}

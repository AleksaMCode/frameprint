//! Runs the real `frameprint-cli` binary and checks output and exit codes.

use std::process::{Command, Output};

#[expect(
    clippy::expect_used,
    reason = "test helper: if the binary cannot start, the test must fail"
)]
fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_frameprint-cli"))
        .args(args)
        .output()
        .expect("failed to start frameprint-cli")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn version_flag_succeeds_and_prints_version() {
    let output = run(&["--version"]);
    assert!(output.status.success());
    assert_eq!(
        stdout(&output).trim(),
        format!("frameprint-cli {}", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(stderr(&output), "");
}

#[test]
fn no_arguments_succeeds_and_prints_usage() {
    let output = run(&[]);
    assert!(output.status.success());
    assert!(stdout(&output).starts_with("Usage: frameprint-cli"));
}

#[test]
fn unknown_argument_fails_with_error_and_usage_on_stderr() {
    let output = run(&["--bogus"]);
    assert_eq!(output.status.code(), Some(1_i32));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("error: unknown argument \"--bogus\""), "{err}");
    assert!(err.contains("Usage: frameprint-cli"), "{err}");
}

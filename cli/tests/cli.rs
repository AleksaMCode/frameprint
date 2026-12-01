//! Runs the real `frameprint-cli` binary and checks output and exit codes.

use std::ffi::OsString;
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    run_os(&args.iter().map(OsString::from).collect::<Vec<_>>())
}

#[expect(
    clippy::expect_used,
    reason = "test helper: if the binary cannot start, the test must fail"
)]
fn run_os(args: &[OsString]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_frameprint-cli"))
        .args(args)
        .output()
        .expect("failed to start frameprint-cli")
}

/// "a" followed by a byte sequence that is not valid Unicode on this OS.
#[cfg(unix)]
fn invalid_unicode() -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(vec![b'a', 0xFF])
}

/// "a" followed by an unpaired UTF-16 surrogate.
#[cfg(windows)]
fn invalid_unicode() -> OsString {
    use std::os::windows::ffi::OsStringExt;
    OsString::from_wide(&[u16::from(b'a'), 0xD800])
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

#[test]
fn non_unicode_argument_fails_with_error_and_usage_instead_of_panicking() {
    let output = run_os(&[invalid_unicode()]);
    assert_eq!(output.status.code(), Some(1_i32));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("is not valid Unicode"), "{err}");
    assert!(err.contains("Usage: frameprint-cli"), "{err}");
    assert!(!err.contains("panicked"), "{err}");
}

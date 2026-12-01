//! Runs the real `xtask` binary and checks output and exit codes.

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
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
        .output()
        .expect("failed to start xtask")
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
fn help_succeeds_and_lists_tasks() {
    for args in [&[][..], &["help"][..], &["--help"][..]] {
        let output = run(args);
        assert!(output.status.success(), "args {args:?}");
        let out = stdout(&output);
        assert!(
            out.starts_with("Usage: cargo xtask"),
            "args {args:?}: {out}"
        );
        assert!(out.contains("fetch-ffmpeg"), "args {args:?}: {out}");
    }
}

#[test]
fn fetch_ffmpeg_rejects_extra_arguments() {
    let output = run(&["fetch-ffmpeg", "--force"]);
    assert_eq!(output.status.code(), Some(1_i32));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(
        err.contains("error: unexpected argument \"--force\""),
        "{err}"
    );
    assert!(err.contains("Usage: cargo xtask"), "{err}");
}

#[test]
fn unknown_task_fails_with_error_and_usage_on_stderr() {
    let output = run(&["deploy"]);
    assert_eq!(output.status.code(), Some(1_i32));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("error: unknown task \"deploy\""), "{err}");
    assert!(err.contains("Usage: cargo xtask"), "{err}");
}

#[test]
fn non_unicode_argument_fails_with_error_and_usage_instead_of_panicking() {
    let output = run_os(&[invalid_unicode()]);
    assert_eq!(output.status.code(), Some(1_i32));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("is not valid Unicode"), "{err}");
    assert!(err.contains("Usage: cargo xtask"), "{err}");
    assert!(!err.contains("panicked"), "{err}");
}

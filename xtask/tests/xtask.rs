//! Runs the real `xtask` binary and checks output and exit codes.

use std::process::{Command, Output};

#[expect(
    clippy::expect_used,
    reason = "test helper: if the binary cannot start, the test must fail"
)]
fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
        .output()
        .expect("failed to start xtask")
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
fn fetch_ffmpeg_reports_not_implemented() {
    let output = run(&["fetch-ffmpeg"]);
    assert_eq!(output.status.code(), Some(1_i32));
    assert!(stderr(&output).contains("not implemented yet"));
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

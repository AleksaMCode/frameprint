//! Exposes to the library:
//! - the target triple as `FRAMEPRINT_TARGET`, so FFmpeg sidecar file names
//!   (`ffmpeg-<triple>`) can be built at runtime;
//! - the git commit as `FRAMEPRINT_COMMIT`, when building from a git
//!   checkout, so `--version` and the About panel can name it.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=FRAMEPRINT_TARGET={target}");

    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let git = Path::new(&manifest).join("..").join(".git");
    watch_head(&git);
    if let Some(commit) = commit() {
        println!("cargo:rustc-env=FRAMEPRINT_COMMIT={commit}");
    }
}

/// Builds again when the checked-out commit changes: `HEAD` moves to
/// another branch, or the branch moves to another commit.
fn watch_head(git: &Path) {
    let head = git.join("HEAD");
    // Watching a file that does not exist would rebuild every time.
    if !head.is_file() {
        return;
    }
    println!("cargo:rerun-if-changed={}", head.display());
    let branch = std::fs::read_to_string(&head).unwrap_or_default();
    if let Some(reference) = branch.trim().strip_prefix("ref: ") {
        for file in [git.join(reference), git.join("packed-refs")] {
            if file.is_file() {
                println!("cargo:rerun-if-changed={}", file.display());
            }
        }
    }
}

/// The checked-out commit, abbreviated to 12 characters, or `None` outside a
/// git checkout or without git.
fn commit() -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()?;
    let commit = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    let is_hash = !commit.is_empty() && commit.bytes().all(|b| b.is_ascii_hexdigit());
    (output.status.success() && is_hash).then_some(commit)
}

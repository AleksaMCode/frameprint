//! Exposes to the library:
//! - the target triple as `FRAMEPRINT_TARGET`, so FFmpeg sidecar file names
//!   (`ffmpeg-<triple>`) can be built at runtime;
//! - the git commit as `FRAMEPRINT_COMMIT`, when building from a git
//!   checkout, so `--version` and the About panel can name it.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=FRAMEPRINT_TARGET={target}");

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    watch_head(&manifest);
    if let Some(commit) = commit(&manifest) {
        println!("cargo:rustc-env=FRAMEPRINT_COMMIT={commit}");
    }
}

/// Builds again when the checked-out commit changes: `HEAD` moves to
/// another branch or commit, or the branch moves to another commit.
///
/// Git says where these files are (`rev-parse --git-path`): in a linked
/// worktree `.git` is a file, `HEAD` is in the worktree's own git folder and
/// the branches are in the shared one.
fn watch_head(dir: &Path) {
    let Some(head) = git_path(dir, "HEAD") else {
        return;
    };
    watch(&head);
    let Some(branch) = git(dir, &["symbolic-ref", "-q", "HEAD"]) else {
        // A detached HEAD holds the commit itself.
        return;
    };
    if let Some(file) = git_path(dir, &branch) {
        if file.is_file() {
            watch(&file);
        } else if let Some(refs) = git_path(dir, "refs") {
            // A branch kept only in packed-refs gets its own file when it
            // next moves, maybe in folders that do not exist yet (for
            // `feat/x`, `refs/heads/feat`). Watch the nearest folder that
            // does, up to `refs`: Cargo notices files appearing inside it.
            if let Some(folder) = file
                .ancestors()
                .skip(1)
                .take_while(|folder| folder.starts_with(&refs))
                .find(|folder| folder.is_dir())
            {
                watch(folder);
            }
        }
    }
    for shared in ["packed-refs", "reftable"] {
        if let Some(path) = git_path(dir, shared) {
            watch(&path);
        }
    }
}

/// Tells Cargo to build again when `path` changes. A path that does not
/// exist is skipped: Cargo would treat it as changed on every build.
fn watch(path: &Path) {
    if path.exists() {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

/// Where git keeps `name` (such as `HEAD` or `refs/heads/main`) for the
/// checkout `dir` is in.
fn git_path(dir: &Path, name: &str) -> Option<PathBuf> {
    // Printed relative to `dir`, or absolute; joining handles both.
    git(dir, &["rev-parse", "--git-path", name]).map(|path| dir.join(path))
}

/// The checked-out commit, abbreviated to 12 characters, or `None` outside a
/// git checkout or without git.
fn commit(dir: &Path) -> Option<String> {
    git(dir, &["rev-parse", "--short=12", "HEAD"])
        .filter(|commit| commit.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// What `git <args>` prints in `dir`, trimmed; `None` when git is missing,
/// fails or prints nothing.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

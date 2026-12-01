//! Runs the FFmpeg sidecars installed by `cargo xtask fetch-ffmpeg`.
//!
//! When they are not installed the tests are skipped, unless
//! `FRAMEPRINT_REQUIRE_FFMPEG=1` is set (as in CI), in which case they fail.

use std::path::PathBuf;

use frameprint_core::ffmpeg::{Search, TARGET_TRIPLE, Tool, build_info};

fn sidecar(tool: Tool) -> Option<PathBuf> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("app")
        .join("src-tauri")
        .join("binaries")
        .join(tool.sidecar_file_name(TARGET_TRIPLE));
    if path.is_file() {
        return Some(path);
    }
    assert!(
        std::env::var_os("FRAMEPRINT_REQUIRE_FFMPEG").is_none_or(|v| v != "1"),
        "{} is missing; run `cargo xtask fetch-ffmpeg`",
        path.display()
    );
    eprintln!("skipped: {} is not installed", path.display());
    None
}

#[test]
fn sidecars_run_and_are_lgpl_builds() {
    for tool in Tool::ALL {
        let Some(path) = sidecar(tool) else {
            continue;
        };
        let info = build_info(tool, &path).unwrap();
        assert!(info.version.starts_with('n'), "{info:?}");
        assert!(!info.configuration.is_empty(), "{info:?}");
        assert!(info.is_lgpl(), "{tool} is not LGPL: {}", info.configuration);
    }
}

#[test]
fn sidecars_are_found_next_to_the_program() {
    for tool in Tool::ALL {
        let Some(path) = sidecar(tool) else {
            continue;
        };
        let search = Search {
            exe_dir: path.parent().map(PathBuf::from),
            ..Search::default()
        };
        let found = search.locate(tool).unwrap();
        assert!(found.is_absolute(), "{found:?}");
        assert_eq!(
            std::fs::canonicalize(found).unwrap(),
            std::fs::canonicalize(&path).unwrap()
        );
    }
}

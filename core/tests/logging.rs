//! What the library logs while it renders and saves, caught by a logger
//! that keeps each line. The logger and its level are shared by the whole
//! process, so the tests take turns (see [`keep_lines`]), and each reads
//! only the lines logged on its own thread.
//!
//! Skipped when the FFmpeg sidecars are missing, unless
//! `FRAMEPRINT_REQUIRE_FFMPEG=1` (as in CI).

#![expect(
    clippy::unwrap_used,
    reason = "test setup helpers: a failed setup must fail the test"
)]

use std::ffi::OsString;
use std::ops::ControlFlow;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

use frameprint_core::barcode::{self, CropMode, Mode, Options, Tools};
use frameprint_core::ffmpeg::{TARGET_TRIPLE, Tool};
use frameprint_core::logging;
use frameprint_core::output;
use frameprint_core::render::{Layout, Size};
use log::{Level, LevelFilter, Log, Metadata, Record};
use tempfile::TempDir;

/// Every line logged, with the thread it came from.
struct Keeper {
    lines: Mutex<Vec<(ThreadId, Level, String, String)>>,
}

impl Log for Keeper {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &Record<'_>) {
        self.lines.lock().unwrap().push((
            std::thread::current().id(),
            record.level(),
            record.target().to_owned(),
            record.args().to_string(),
        ));
    }

    fn flush(&self) {}
}

static KEEPER: Keeper = Keeper {
    lines: Mutex::new(Vec::new()),
};

/// Held by the test that is running: the log level is one for the whole
/// process, so a test that changes it must not run beside one that logs.
static TURN: Mutex<()> = Mutex::new(());

/// Waits for this test's turn, then keeps every line until the returned
/// guard is dropped. The first test to call it installs the logger. Taken
/// at the start of a test, before anything is logged.
fn keep_lines() -> MutexGuard<'static, ()> {
    // A test that failed holding the turn has already reported its failure.
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = log::set_logger(&KEEPER);
    log::set_max_level(LevelFilter::Trace);
    turn
}

/// The lines this thread logged, as `level message`.
fn my_lines() -> Vec<String> {
    let me = std::thread::current().id();
    KEEPER
        .lines
        .lock()
        .unwrap()
        .iter()
        .filter(|(thread, ..)| *thread == me)
        .inspect(|(_, _, target, _)| assert!(target.starts_with(logging::TARGET), "{target}"))
        .map(|(_, level, _, message)| format!("{level} {message}"))
        .collect()
}

fn tools() -> Option<(Tools, TempDir)> {
    let binaries = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/src-tauri/binaries");
    let ffmpeg = binaries.join(Tool::Ffmpeg.sidecar_file_name(TARGET_TRIPLE));
    let ffprobe = binaries.join(Tool::Ffprobe.sidecar_file_name(TARGET_TRIPLE));
    if ffmpeg.is_file() && ffprobe.is_file() {
        return Some((Tools { ffmpeg, ffprobe }, TempDir::new().unwrap()));
    }
    assert!(
        std::env::var_os("FRAMEPRINT_REQUIRE_FFMPEG").is_none_or(|v| v != "1"),
        "FFmpeg sidecars are missing; run `cargo xtask fetch-ffmpeg`"
    );
    eprintln!("skipped: FFmpeg sidecars are not installed");
    None
}

/// One second of red, 24 frames, lossless.
fn red_clip(tools: &Tools, dir: &Path) -> PathBuf {
    let path = dir.join("red clip.mkv");
    let mut output = OsString::from("file:");
    output.push(&path);
    let made = Command::new(&tools.ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .args(["color=red:s=64x36:r=24:d=1,format=gbrp", "-c:v", "ffv1"])
        .arg(output)
        .status()
        .unwrap();
    assert!(made.success());
    path
}

/// The drive `path` is on, on Windows.
fn drive(path: &Path) -> Option<Component<'_>> {
    path.components()
        .next()
        .filter(|c| matches!(c, Component::Prefix(_)))
}

/// `path` reached through a folder with a space in its name, made in `dir`,
/// and back out of it: the same file, but a path that the log must quote,
/// as for a checkout in such a folder. `path` as it is when the two are on
/// different drives, where no such path leads.
fn through_a_space(dir: &Path, path: &Path) -> PathBuf {
    let spaced = dir.join("tools here");
    std::fs::create_dir_all(&spaced).unwrap();
    if drive(&spaced) != drive(path) {
        return path.to_path_buf();
    }
    // The folders from the root down, with any `..` taken back.
    let named = |path: &Path| {
        let mut names = Vec::new();
        for component in path.components() {
            match component {
                Component::Normal(name) => names.push(name.to_owned()),
                Component::ParentDir => {
                    names.pop();
                }
                _ => {}
            }
        }
        names
    };
    let mut through = spaced.clone();
    through.extend(named(&spaced).iter().map(|_| ".."));
    through.extend(named(path));
    through
}

#[test]
fn a_render_and_a_save_are_logged() {
    let _turn = keep_lines();
    let Some((tools, dir)) = tools() else { return };
    let clip = red_clip(&tools, dir.path());
    let tools = Tools {
        ffmpeg: through_a_space(dir.path(), &tools.ffmpeg),
        ffprobe: through_a_space(dir.path(), &tools.ffprobe),
    };

    let mut options = Options::new(4);
    options.crop = CropMode::Off;
    let barcode = barcode::compute(&tools, &clip, &options, &mut |_| {}).unwrap();
    let saved = dir.path().join("barcode.png");
    let size = Size {
        width: 8,
        height: 2,
        dpi: None,
    };
    output::write(&saved, &barcode, &options, &clip, Layout::Strip, size).unwrap();

    let lines = my_lines();
    let expected_start = format!(
        "INFO reading {} (full render, 4 stripes, average colours, crop off)",
        clip.display()
    );
    assert_eq!(lines.first(), Some(&expected_start), "{lines:#?}");
    // The commands are given whole, with the paths that have a space
    // quoted: the clip's, and here the tools' too.
    let ran = |tool: Tool| {
        lines.iter().any(|line| {
            line.starts_with(&format!(
                "DEBUG running {}",
                shown(&tools_path(&tools, tool).display().to_string())
            )) && line.contains(&shown(&format!("file:{}", clip.display())))
        })
    };
    assert!(ran(Tool::Ffprobe), "{lines:#?}");
    assert!(ran(Tool::Ffmpeg), "{lines:#?}");
    assert!(
        lines.contains(
            &"DEBUG the video is 64×36 at 24 fps and 1000 ms long; decoding 24 frames at 24 fps"
                .to_owned()
        ),
        "{lines:#?}"
    );
    assert!(
        lines.contains(&"INFO not cropping".to_owned()),
        "{lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("INFO done: 24 frames in ")),
        "{lines:#?}"
    );
    assert_eq!(
        lines.last(),
        Some(&format!("INFO saved {}", saved.display())),
        "{lines:#?}"
    );
}

/// A part of a logged command as the log writes it: quoted when it is empty
/// or holds a space or a quote, as it is otherwise.
fn shown(part: &str) -> String {
    if part.is_empty() || part.contains(|c: char| c.is_whitespace() || c == '"') {
        format!("{part:?}")
    } else {
        part.to_owned()
    }
}

#[test]
fn parts_of_a_command_are_quoted_only_when_they_need_it() {
    assert_eq!(shown("ffmpeg"), "ffmpeg");
    assert_eq!(shown(r"C:\tools\ffmpeg.exe"), r"C:\tools\ffmpeg.exe");
    // Quoted as Rust writes strings, so backslashes are doubled.
    assert_eq!(
        shown(r"C:\my tools\ffmpeg.exe"),
        r#""C:\\my tools\\ffmpeg.exe""#
    );
    assert_eq!(shown("/my tools/ffmpeg"), r#""/my tools/ffmpeg""#);
    assert_eq!(shown("say \"hi\""), r#""say \"hi\"""#);
    assert_eq!(shown(""), r#""""#);
}

fn tools_path(tools: &Tools, tool: Tool) -> &Path {
    match tool {
        Tool::Ffmpeg => &tools.ffmpeg,
        Tool::Ffprobe => &tools.ffprobe,
    }
}

#[test]
fn a_cancelled_render_says_how_far_it_got() {
    let _turn = keep_lines();
    let Some((tools, dir)) = tools() else { return };
    let clip = red_clip(&tools, dir.path());

    let mut options = Options::new(4);
    options.mode = Mode::Quick;
    let stop_at = |frames: u64| {
        move |progress: frameprint_core::video::Progress| {
            if progress.frames_done == frames {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        }
    };
    for frames in [0, 2] {
        let result = barcode::compute_cancellable(&tools, &clip, &options, &mut stop_at(frames));
        assert!(matches!(result, Err(barcode::Error::Cancelled)));
    }

    let lines = my_lines();
    let cancels: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains("cancelled"))
        .collect();
    assert_eq!(
        cancels,
        [
            "INFO cancelled after 0 of 4 frames",
            "INFO cancelled after 2 of 4 frames"
        ],
        "{lines:#?}"
    );
    // Auto crop on a clip without bars.
    assert!(
        lines.contains(&"INFO not cropping".to_owned()),
        "{lines:#?}"
    );
    assert!(
        lines.iter().all(|line| !line.starts_with("INFO done")),
        "{lines:#?}"
    );
}

#[test]
fn nothing_is_logged_when_no_logger_wants_it() {
    // The level the program sets is what the library's lines obey. It is
    // set back before the turn ends.
    let _turn = keep_lines();
    log::set_max_level(LevelFilter::Off);
    log::info!(target: logging::TARGET, "hidden");
    log::set_max_level(LevelFilter::Trace);
    assert_eq!(my_lines(), Vec::<String>::new());
}

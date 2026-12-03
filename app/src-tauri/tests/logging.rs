//! What the app writes to its log: how it started, which FFmpeg it uses,
//! renders that fail or are replaced, failed saves, and panics. A logger
//! that keeps each line stands in for the log file. Tests run side by side
//! in one process, so each one reads only the lines from its own thread.

#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failed setup must fail the test"
)]

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread::ThreadId;

use frameprint_app::logging::{log_ffmpeg, log_panics, log_start};
use frameprint_app::protocol::{ColourMethod, CropChoice, LayoutChoice, RenderMode};
use frameprint_app::{RenderError, RenderRequest, SaveRequest, Session};
use frameprint_core::about::{self, Ffmpeg};
use frameprint_core::barcode::Tools;
use frameprint_core::ffmpeg::BuildInfo;
use log::{Level, LevelFilter, Log, Metadata, Record};

struct Keeper {
    lines: Mutex<Vec<(ThreadId, Level, String)>>,
}

impl Log for Keeper {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &Record<'_>) {
        self.lines.lock().unwrap().push((
            std::thread::current().id(),
            record.level(),
            record.args().to_string(),
        ));
    }

    fn flush(&self) {}
}

static KEEPER: Keeper = Keeper {
    lines: Mutex::new(Vec::new()),
};

/// The lines this thread logged, as `LEVEL message`, after installing the
/// logger if no test has yet.
fn my_lines(work: impl FnOnce()) -> Vec<String> {
    let _ = log::set_logger(&KEEPER);
    log::set_max_level(LevelFilter::Trace);
    work();
    let me = std::thread::current().id();
    KEEPER
        .lines
        .lock()
        .unwrap()
        .iter()
        .filter(|(thread, ..)| *thread == me)
        .map(|(_, level, message)| format!("{level} {message}"))
        .collect()
}

#[test]
fn the_start_says_which_program_and_where_the_log_is() {
    let lines = my_lines(|| {
        log_start(Some(Path::new("logs/frameprint.log")));
        log_start(None);
    });
    let started = format!(
        "INFO frameprint {} started on {}",
        about::version_line(),
        about::system()
    );
    assert_eq!(
        lines,
        [
            started.as_str(),
            "INFO logging to logs/frameprint.log",
            started.as_str(),
            "WARN there is no folder for the log file",
        ]
    );
}

#[test]
fn the_ffmpeg_in_use_is_named_or_its_absence_explained() {
    let ffmpeg = Ffmpeg::new(
        PathBuf::from("ffmpeg.exe"),
        &BuildInfo {
            version: "n9.1".into(),
            configuration: "--enable-version3".into(),
        },
        true,
    );
    let lines = my_lines(|| {
        log_ffmpeg(Ok(&ffmpeg));
        log_ffmpeg(Err("ffmpeg was not found next to the app or on PATH"));
    });
    assert_eq!(
        lines,
        [
            "INFO using FFmpeg n9.1 (bundled, LGPL 3.0 or later) at ffmpeg.exe",
            "WARN FFmpeg was not found: ffmpeg was not found next to the app or on PATH",
        ]
    );
}

#[test]
fn a_panic_is_logged_with_where_it_happened() {
    let lines = my_lines(|| {
        log_panics();
        let caught = std::panic::catch_unwind(|| panic!("the stripes ran out"));
        assert!(caught.is_err());
    });
    let panic = lines
        .iter()
        .find(|line| line.starts_with("ERROR the app stopped unexpectedly: "))
        .unwrap_or_else(|| panic!("{lines:#?}"));
    assert!(panic.contains("the stripes ran out"), "{panic}");
    assert!(panic.contains("logging.rs"), "{panic}");
}

fn request(stripes: u32) -> RenderRequest {
    RenderRequest {
        input: PathBuf::from("film.mkv"),
        mode: RenderMode::Quick,
        stripes,
        method: ColourMethod::Average,
        k: 5,
        vibrance: 1.0,
        crop: CropChoice::Auto,
        start: String::new(),
        end: String::new(),
    }
}

#[test]
fn failed_and_replaced_renders_and_failed_saves_are_logged() {
    // Tools that do not exist: every render that starts fails.
    let tools = Tools {
        ffmpeg: PathBuf::from("no-such-ffmpeg"),
        ffprobe: PathBuf::from("no-such-ffprobe"),
    };
    let session = Session::default();
    let lines = my_lines(|| {
        let replaced = session.begin();
        let failing = session.begin();
        assert_eq!(
            session.render(replaced, &tools, &request(4), &mut |_| {}),
            Err(RenderError::Cancelled)
        );
        assert!(matches!(
            session.render(failing, &tools, &request(4), &mut |_| {}),
            Err(RenderError::Failed(_))
        ));
        let bad = session.begin();
        assert!(
            session
                .render(bad, &tools, &request(0), &mut |_| {})
                .is_err()
        );
        assert!(
            session
                .save(&SaveRequest {
                    path: PathBuf::from("barcode.png"),
                    layout: LayoutChoice::Strip,
                    hole: 0,
                    equal_area: false,
                    turns: 5,
                    row_seconds: 300,
                    size: "hd".into(),
                })
                .is_err()
        );
    });

    let (replaced, failing, bad) = (1_u64, 2_u64, 3_u64);
    assert_eq!(
        lines.first().map(String::as_str),
        Some(format!("INFO render {replaced} was replaced before it started").as_str()),
        "{lines:#?}"
    );
    let failed = format!("ERROR render {failing} failed: ");
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with(&failed) && line.contains("no-such-ffprobe")),
        "{lines:#?}"
    );
    assert!(
        lines.contains(&format!(
            "ERROR render {bad} failed: the number of stripes must be 1 to 100000, not 0"
        )),
        "{lines:#?}"
    );
    assert_eq!(
        lines.last().map(String::as_str),
        Some("ERROR saving failed: there is no barcode to save yet"),
        "{lines:#?}"
    );
}

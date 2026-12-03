//! The app's log: a file in the system's folder for app logs, with what the
//! library, the app and the window record. Every line has the home folder
//! written as `~`, so the file can be attached to a bug report as it is.
//!
//! - Windows: `%LOCALAPPDATA%\io.github.aleksamcode.frameprint\logs`
//! - Linux: `~/.local/share/io.github.aleksamcode.frameprint/logs`
//!
//! The file starts over beside the old one when it reaches
//! [`MAX_FILE_SIZE`]; [`KEEP_OLD_FILES`] old ones are kept.

use std::path::{Path, PathBuf};

use frameprint_core::about::{self, Ffmpeg};
use frameprint_core::logging::{self, hide_home};

use crate::session::describe;
use log::{Level, LevelFilter};
use tauri::Runtime;
use tauri::plugin::TauriPlugin;
use tauri_plugin_log::{RotationStrategy, Target, TargetKind, TimezoneStrategy, WEBVIEW_TARGET};
use time::OffsetDateTime;

/// The log file's name, without `.log`.
pub const FILE_NAME: &str = "frameprint";

/// Size at which the log starts a new file: a few thousand renders.
pub const MAX_FILE_SIZE: u128 = 1_000_000;

/// How many old log files are kept besides the current one.
pub const KEEP_OLD_FILES: usize = 3;

/// The target of the app's own lines, for filtering by source.
const APP_TARGET: &str = "frameprint_app";

/// How much is logged: `FRAMEPRINT_LOG`, or each step by default.
pub fn level() -> LevelFilter {
    logging::level_from_environment(LevelFilter::Info)
}

/// The current log file, in the folder for app logs.
pub fn file(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME).with_extension("log")
}

/// The plugin that writes the log: to the file, and in development also to
/// the terminal. frameprint's own lines are kept at [`level`]; the
/// libraries it builds on (Tauri, the web view) only log warnings.
pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    let level = level();
    let mut targets = vec![Target::new(TargetKind::LogDir {
        file_name: Some(FILE_NAME.to_owned()),
    })];
    if cfg!(debug_assertions) {
        targets.push(Target::new(TargetKind::Stdout));
    }
    tauri_plugin_log::Builder::new()
        .clear_targets()
        .targets(targets)
        .max_file_size(MAX_FILE_SIZE)
        .rotation_strategy(RotationStrategy::KeepSome(KEEP_OLD_FILES))
        .level(LevelFilter::Warn)
        .level_for(logging::TARGET, level)
        .level_for(APP_TARGET, level)
        .level_for(WEBVIEW_TARGET, level)
        .format(|out, message, record| {
            out.finish(format_args!(
                "{}",
                line(
                    TimezoneStrategy::UseLocal.get_now(),
                    record.level(),
                    record.target(),
                    &message.to_string(),
                )
            ));
        })
        .build()
}

/// One line of the log:
/// `2026-12-02 14:03:11.042 +01:00 INFO  core: reading ~/film.mkv`.
///
/// The source is shortened to `core`, `app` or `window`; other libraries
/// keep their full name.
pub fn line(time: OffsetDateTime, level: Level, target: &str, message: &str) -> String {
    let source = if target.starts_with(WEBVIEW_TARGET) {
        "window"
    } else if target.starts_with(logging::TARGET) {
        "core"
    } else if target.starts_with(APP_TARGET) {
        "app"
    } else {
        target
    };
    format!(
        "{} {level:<5} {source}: {}",
        timestamp(time),
        hide_home(message)
    )
}

/// `2026-12-02 14:03:11.042 +01:00`: local time, with its offset from UTC
/// (`+00:00` where the local offset cannot be found).
fn timestamp(time: OffsetDateTime) -> String {
    let offset = time.offset();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {}{:02}:{:02}",
        time.year(),
        u8::from(time.month()),
        time.day(),
        time.hour(),
        time.minute(),
        time.second(),
        time.millisecond(),
        if offset.is_negative() { '-' } else { '+' },
        offset.whole_hours().unsigned_abs(),
        offset.minutes_past_hour().unsigned_abs(),
    )
}

/// Records which program this is and where the log is, when the app starts.
pub fn log_start(log_file: Option<&Path>) {
    log::info!(
        "{} {} started on {}",
        about::NAME,
        about::version_line(),
        about::system()
    );
    match log_file {
        Some(file) => log::info!("logging to {}", file.display()),
        None => log::warn!("there is no folder for the log file"),
    }
}

/// Records which FFmpeg renders will use, or why there is none.
pub fn log_ffmpeg(ffmpeg: Result<&Ffmpeg, &str>) {
    match ffmpeg {
        Ok(ffmpeg) => log::info!(
            "using FFmpeg {} ({}, {}) at {}",
            ffmpeg.version,
            if ffmpeg.bundled { "bundled" } else { "system" },
            ffmpeg.licence.name,
            ffmpeg.path.display()
        ),
        Err(reason) => log::warn!("FFmpeg was not found: {reason}"),
    }
}

/// Shows `file` selected in the file manager, or, while it does not exist
/// yet, its folder (made if needed).
///
/// On Windows this runs Explorer itself. The opener plugin's way,
/// `SHOpenFolderAndSelectItems`, reported success but opened nothing when
/// called from a background thread, which is where Tauri runs commands.
/// Elsewhere the plugin asks the file manager over D-Bus, and opens the
/// folder when that fails (not every Linux file manager answers).
///
/// # Errors
///
/// A message when the folder cannot be made or nothing could be started.
pub fn show(file: &Path) -> Result<(), String> {
    let dir = file.parent().unwrap_or(file);
    if !file.is_file() {
        std::fs::create_dir_all(dir).map_err(|err| describe(&err))?;
        return open_folder(dir);
    }
    reveal(file, dir)
}

/// Opens `dir` in the file manager.
///
/// # Errors
///
/// A message when nothing could be started.
pub fn show_folder(dir: &Path) -> Result<(), String> {
    open_folder(dir)
}

#[cfg(windows)]
fn reveal(file: &Path, _dir: &Path) -> Result<(), String> {
    explorer(&explorer_arguments(file, true))
}

#[cfg(not(windows))]
fn reveal(file: &Path, dir: &Path) -> Result<(), String> {
    tauri_plugin_opener::reveal_item_in_dir(file).or_else(|err| {
        log::debug!("the file manager could not select the log ({err}); opening its folder");
        open_folder(dir)
    })
}

#[cfg(windows)]
fn open_folder(dir: &Path) -> Result<(), String> {
    explorer(&explorer_arguments(dir, false))
}

#[cfg(not(windows))]
fn open_folder(dir: &Path) -> Result<(), String> {
    tauri_plugin_opener::open_path(dir, None::<&str>).map_err(|err| describe(&err))
}

/// Explorer's command line: `/select,"<file>"` to open the folder with the
/// file selected, or `"<folder>"`. Explorer reads its command line itself,
/// so the path is quoted by hand; Windows paths cannot contain `"`.
#[cfg(any(windows, test))]
fn explorer_arguments(path: &Path, select: bool) -> String {
    let quoted = format!("\"{}\"", path.display());
    if select {
        format!("/select,{quoted}")
    } else {
        quoted
    }
}

/// Starts Explorer with `arguments`. Its exit code is not checked: it is 1
/// even when the window opens.
#[cfg(windows)]
fn explorer(arguments: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    std::process::Command::new("explorer.exe")
        .raw_arg(arguments)
        .status()
        .map(drop)
        .map_err(|err| format!("could not start Explorer: {}", describe(&err)))
}

/// Writes a panic to the log before the app ends. A release build on
/// Windows has no console, so without this a crash would leave no trace.
/// The hook in place before (which prints the panic) still runs.
pub fn log_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!(
            "the app stopped unexpectedly: {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        log::logger().flush();
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn lines_have_the_time_level_and_a_short_source() {
        let time = datetime!(2026-12-02 14:03:11.042 +01:00);
        assert_eq!(
            line(time, Level::Info, "frameprint_core::barcode", "done"),
            "2026-12-02 14:03:11.042 +01:00 INFO  core: done"
        );
        assert_eq!(
            line(time, Level::Error, "frameprint_app::session", "failed"),
            "2026-12-02 14:03:11.042 +01:00 ERROR app: failed"
        );
        assert_eq!(
            line(
                time,
                Level::Warn,
                "webview::f@http://tauri.localhost/x.js:1:2",
                "oops"
            ),
            "2026-12-02 14:03:11.042 +01:00 WARN  window: oops"
        );
        assert_eq!(
            line(time, Level::Warn, "tao::platform", "slow"),
            "2026-12-02 14:03:11.042 +01:00 WARN  tao::platform: slow"
        );
    }

    #[test]
    fn times_west_of_utc_and_in_utc_are_written_with_their_offset() {
        let line = |time| line(time, Level::Debug, "frameprint_app", "x");
        assert_eq!(
            line(datetime!(2027-01-09 03:04:05.006 -03:30)),
            "2027-01-09 03:04:05.006 -03:30 DEBUG app: x"
        );
        assert_eq!(
            line(datetime!(2027-01-09 23:59:59.999 UTC)),
            "2027-01-09 23:59:59.999 +00:00 DEBUG app: x"
        );
    }

    #[test]
    fn the_home_folder_is_hidden_in_every_line() {
        let Some(home) = std::env::home_dir() else {
            return;
        };
        let message = format!("reading {}", home.join("films").join("a.mkv").display());
        let time = datetime!(2026-12-02 14:03:11 UTC);
        let shown = line(time, Level::Info, "frameprint_core::barcode", &message);
        assert!(
            shown.ends_with(&format!(
                "core: reading {}",
                Path::new("~").join("films").join("a.mkv").display()
            )),
            "{shown}"
        );
    }

    #[test]
    fn explorer_gets_the_path_quoted_whole() {
        let file = Path::new(r"C:\Users\A B\AppData\Local\x\logs\frameprint.log");
        assert_eq!(
            explorer_arguments(file, true),
            r#"/select,"C:\Users\A B\AppData\Local\x\logs\frameprint.log""#
        );
        assert_eq!(
            explorer_arguments(Path::new(r"C:\logs"), false),
            r#""C:\logs""#
        );
    }

    #[test]
    fn the_log_file_is_named_after_the_app() {
        assert_eq!(
            file(Path::new("logs")),
            Path::new("logs").join("frameprint.log")
        );
        assert_eq!(Some(APP_TARGET), module_path!().split("::").next());
    }
}

//! Development tasks for frameprint, run with `cargo xtask <task>`.
//!
//! `fetch-ffmpeg` is listed but not implemented yet.

use std::ffi::OsString;
use std::process::ExitCode;

#[derive(Debug, PartialEq, Eq)]
enum Task {
    FetchFfmpeg,
    Help,
}

fn main() -> ExitCode {
    let task = match to_strings(std::env::args_os().skip(1)).and_then(|args| parse(&args)) {
        Ok(task) => task,
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!("{}", usage());
            return ExitCode::FAILURE;
        }
    };

    match task {
        Task::Help => {
            println!("{}", usage());
            ExitCode::SUCCESS
        }
        Task::FetchFfmpeg => {
            eprintln!("fetch-ffmpeg is not implemented yet");
            ExitCode::FAILURE
        }
    }
}

/// Converts raw arguments to strings, rejecting any that are not valid Unicode
/// instead of panicking like `std::env::args()` does.
fn to_strings(args: impl IntoIterator<Item = OsString>) -> Result<Vec<String>, String> {
    args.into_iter()
        .map(|arg| {
            arg.into_string()
                .map_err(|raw| format!("argument {:?} is not valid Unicode", raw.to_string_lossy()))
        })
        .collect()
}

fn parse(args: &[String]) -> Result<Task, String> {
    match args.first().map(String::as_str) {
        None | Some("help" | "-h" | "--help") => Ok(Task::Help),
        Some("fetch-ffmpeg") => Ok(Task::FetchFfmpeg),
        Some(other) => Err(format!("unknown task {other:?}")),
    }
}

fn usage() -> String {
    "Usage: cargo xtask <task>\n\
     \n\
     Tasks:\n  \
       fetch-ffmpeg   Download the pinned LGPL FFmpeg build into app/src-tauri/binaries/\n  \
       help           Show this message"
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn no_task_means_help() {
        assert_eq!(parse(&args(&[])), Ok(Task::Help));
        assert_eq!(parse(&args(&["--help"])), Ok(Task::Help));
    }

    #[test]
    fn fetch_ffmpeg_is_recognised() {
        assert_eq!(parse(&args(&["fetch-ffmpeg"])), Ok(Task::FetchFfmpeg));
    }

    #[test]
    fn unknown_task_is_an_error() {
        assert!(parse(&args(&["deploy"])).is_err());
    }

    #[test]
    fn usage_lists_every_task() {
        let text = usage();
        assert!(text.contains("fetch-ffmpeg"));
        assert!(text.contains("help"));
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

    #[test]
    fn valid_arguments_convert_unchanged() {
        let raw = vec![OsString::from("fetch-ffmpeg"), OsString::from("ünïcödé")];
        assert_eq!(to_strings(raw), Ok(args(&["fetch-ffmpeg", "ünïcödé"])));
    }

    #[test]
    fn non_unicode_argument_is_an_error_not_a_panic() {
        let raw = vec![invalid_unicode()];
        let err = to_strings(raw).unwrap_err();
        assert_eq!(err, "argument \"a\u{FFFD}\" is not valid Unicode");
    }
}

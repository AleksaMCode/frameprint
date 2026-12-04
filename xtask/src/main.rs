//! Development tasks for frameprint, run with `cargo xtask <task>`.

mod ffmpeg;
mod package;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, PartialEq, Eq)]
enum Task {
    FetchFfmpeg,
    Package,
    FfmpegSources,
    Checksums(PathBuf),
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

    execute(&task, workspace_root())
}

/// Runs `task` for the workspace at `root`.
fn execute(task: &Task, root: &Path) -> ExitCode {
    match task {
        Task::Help => {
            println!("{}", usage());
            ExitCode::SUCCESS
        }
        Task::FetchFfmpeg => report(ffmpeg::run(root)),
        Task::Package => report(package::run(root)),
        Task::FfmpegSources => report(package::sources::run_with(root, &mut ffmpeg::download)),
        Task::Checksums(dir) => report(
            package::archive::write_checksums(&root.join(dir))
                .map(|file| println!("Wrote {}", file.display())),
        ),
    }
}

/// Success, or the error and its causes on stderr.
fn report<T>(result: anyhow::Result<T>) -> ExitCode {
    match result {
        Ok(_) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

/// The workspace root: the folder above `xtask/`.
fn workspace_root() -> &'static Path {
    let xtask_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask_dir.parent().unwrap_or(xtask_dir)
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
    let mut rest = args.iter().skip(1);
    let task = match args.first().map(String::as_str) {
        None | Some("help" | "-h" | "--help") => Task::Help,
        Some("fetch-ffmpeg") => Task::FetchFfmpeg,
        Some("package") => Task::Package,
        Some("ffmpeg-sources") => Task::FfmpegSources,
        Some("checksums") => Task::Checksums(PathBuf::from(
            rest.next()
                .ok_or("checksums needs a folder, e.g. release/1.0.0")?,
        )),
        Some(other) => return Err(format!("unknown task {other:?}")),
    };
    match rest.next() {
        Some(extra) => Err(format!("unexpected argument {extra:?}")),
        None => Ok(task),
    }
}

fn usage() -> String {
    "Usage: cargo xtask <task>\n\
     \n\
     Tasks:\n  \
       fetch-ffmpeg      Download the pinned LGPL FFmpeg build into app/src-tauri/binaries/\n  \
       package           Build this system's release files into release/<version>/\n  \
       ffmpeg-sources    Download the FFmpeg source mirror's files into release/ffmpeg-<version>/\n  \
       checksums <dir>   Write SHA256SUMS for the files in <dir>\n  \
       help              Show this message"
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
        assert_eq!(parse(&args(&["help"])), Ok(Task::Help));
        assert_eq!(parse(&args(&["-h"])), Ok(Task::Help));
        assert_eq!(parse(&args(&["--help"])), Ok(Task::Help));
    }

    #[test]
    fn fetch_ffmpeg_is_recognised() {
        assert_eq!(parse(&args(&["fetch-ffmpeg"])), Ok(Task::FetchFfmpeg));
    }

    #[test]
    fn packaging_tasks_are_recognised() {
        assert_eq!(parse(&args(&["package"])), Ok(Task::Package));
        assert_eq!(parse(&args(&["ffmpeg-sources"])), Ok(Task::FfmpegSources));
        assert_eq!(
            parse(&args(&["checksums", "release/1.0.0"])),
            Ok(Task::Checksums(PathBuf::from("release/1.0.0")))
        );
        assert_eq!(
            parse(&args(&["checksums"])),
            Err("checksums needs a folder, e.g. release/1.0.0".to_owned())
        );
        assert!(parse(&args(&["checksums", "a", "b"])).is_err());
        assert!(parse(&args(&["package", "--fast"])).is_err());
    }

    #[test]
    fn execute_checksums_writes_the_list_or_fails_cleanly() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join("out")).unwrap();
        std::fs::write(dir.path().join("out").join("a.zip"), b"").unwrap();
        let task = Task::Checksums(PathBuf::from("out"));
        assert_eq!(execute(&task, dir.path()), ExitCode::SUCCESS);
        assert!(dir.path().join("out").join("SHA256SUMS").is_file());
        let missing = Task::Checksums(PathBuf::from("missing"));
        assert_eq!(execute(&missing, dir.path()), ExitCode::FAILURE);
    }

    #[test]
    fn unknown_task_is_an_error() {
        assert_eq!(
            parse(&args(&["deploy"])),
            Err("unknown task \"deploy\"".to_owned())
        );
    }

    #[test]
    fn extra_arguments_are_an_error() {
        assert_eq!(
            parse(&args(&["fetch-ffmpeg", "--force"])),
            Err("unexpected argument \"--force\"".to_owned())
        );
        assert!(parse(&args(&["help", "x"])).is_err());
    }

    #[test]
    fn usage_lists_every_task() {
        let text = usage();
        for task in ["fetch-ffmpeg", "package", "ffmpeg-sources", "checksums"] {
            assert!(text.contains(task), "{task}");
        }
        assert!(text.contains("help"));
    }

    #[test]
    fn execute_help_succeeds() {
        let dir = tempfile::TempDir::new().unwrap();
        assert_eq!(execute(&Task::Help, dir.path()), ExitCode::SUCCESS);
    }

    #[test]
    fn execute_fetch_ffmpeg_fails_cleanly_without_a_pins_file() {
        // An empty folder has no xtask/ffmpeg.toml, so the task stops with an
        // error before any download.
        let dir = tempfile::TempDir::new().unwrap();
        assert_eq!(execute(&Task::FetchFfmpeg, dir.path()), ExitCode::FAILURE);
    }

    #[test]
    fn workspace_root_contains_the_pins_file() {
        assert!(ffmpeg::under(workspace_root(), ffmpeg::PINS_FILE).is_file());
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

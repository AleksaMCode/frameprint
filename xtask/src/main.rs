//! Development tasks for frameprint, run with `cargo xtask <task>`.
//!
//! `fetch-ffmpeg` is listed but not implemented yet.

use std::process::ExitCode;

#[derive(Debug, PartialEq, Eq)]
enum Task {
    FetchFfmpeg,
    Help,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let task = match parse(&args) {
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
}

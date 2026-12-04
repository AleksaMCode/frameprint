//! Reading video through the FFmpeg executables.
//!
//! - [`probe`] asks `ffprobe` for the size, frame rate and duration.
//! - [`FrameRequest`] describes how `ffmpeg` should decode: optional crop,
//!   scale to a small size, constant frame rate, raw RGB on stdout.
//!   [`read_frames`] runs it and yields [`Frame`]s one by one.
//! - [`ChunkPlan`] maps frame numbers to barcode stripes.
//! - [`detect_crop`] finds black bars to crop away.
//!
//! Input files are always passed to FFmpeg as `file:<absolute path>`. FFmpeg
//! treats its input as a URL, so a file name such as `concat:a|b` or one
//! starting with `-` would otherwise be read as a protocol or an option.

mod chunks;
mod crop;
mod frames;
mod probe;

pub use chunks::{ChunkPlan, Progress};
pub use crop::{content_box, detect_crop, sample_times_ms, sanitise};
pub use frames::{Crop, FfmpegFrames, Frame, FrameReader, FrameRequest, Part, read_frames};
pub use probe::{Clock, Rational, VideoInfo, parse_probe_output, probe};

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use crate::ffmpeg::Tool;

/// Errors from probing or decoding a video.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The input path could not be turned into an absolute path.
    #[error("invalid input path {path:?}")]
    InputPath {
        /// The path as given.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
    /// An FFmpeg tool could not be started.
    #[error("could not run {path:?}")]
    Run {
        /// The executable.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
    /// An FFmpeg tool ran but failed.
    #[error("{tool} failed on {input:?} ({status}): {message}")]
    Failed {
        /// The tool that failed.
        tool: Tool,
        /// The input file.
        input: PathBuf,
        /// Its exit status.
        status: ExitStatus,
        /// What it printed on stderr, trimmed.
        message: String,
    },
    /// `ffprobe` printed something that is not the expected JSON.
    #[error("could not read ffprobe output for {input:?}")]
    ProbeOutput {
        /// The input file.
        input: PathBuf,
        /// The underlying error.
        #[source]
        source: serde_json::Error,
    },
    /// The file has no video stream (cover images do not count).
    #[error("{input:?} has no video stream")]
    NoVideoStream {
        /// The input file.
        input: PathBuf,
    },
    /// The video stream's metadata is missing or unusable.
    #[error("{input:?}: {problem}")]
    BadMetadata {
        /// The input file.
        input: PathBuf,
        /// What is wrong.
        problem: String,
    },
    /// The request itself is invalid, e.g. a zero frame size.
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// Reading decoded frames from `ffmpeg` failed.
    #[error("could not read decoded frames")]
    Read(#[source] io::Error),
    /// The decoded stream ended part-way through a frame.
    #[error("decoded video ended in the middle of a frame ({got} of {expected} bytes)")]
    TruncatedFrame {
        /// Bytes received for the last frame.
        got: usize,
        /// Bytes in a full frame.
        expected: usize,
    },
}

/// `file:<absolute path>`, the form in which inputs are passed to FFmpeg.
fn input_arg(input: &Path) -> Result<OsString, Error> {
    let absolute = std::path::absolute(input).map_err(|source| Error::InputPath {
        path: input.to_path_buf(),
        source,
    })?;
    let mut arg = OsString::from("file:");
    arg.push(absolute);
    Ok(arg)
}

/// `program` and `args` as one line, for the log: each part that is empty
/// or holds a space or a quote is quoted, so the line can be told apart
/// into its parts again.
fn command_line(program: &Path, args: &[OsString]) -> String {
    std::iter::once(program.as_os_str())
        .chain(args.iter().map(OsString::as_os_str))
        .map(|part| {
            let part = part.to_string_lossy();
            if part.is_empty() || part.contains(|c: char| c.is_whitespace() || c == '"') {
                format!("{part:?}")
            } else {
                part.into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The last part of a tool's stderr, trimmed, for error messages.
fn tail(stderr: &[u8]) -> String {
    const LIMIT: usize = 2000;
    let text = String::from_utf8_lossy(stderr);
    let text = text.trim();
    let start = text.len().saturating_sub(LIMIT);
    let start = (start..text.len())
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(text.len());
    text.get(start..).unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_arg_is_an_absolute_file_url() {
        let arg = input_arg(Path::new("-clip.mkv")).unwrap();
        let text = arg.to_string_lossy();
        let path = text.strip_prefix("file:").unwrap();
        assert!(Path::new(path).is_absolute(), "{text}");
        assert!(path.ends_with("-clip.mkv"), "{text}");
    }

    #[test]
    fn input_arg_rejects_an_empty_path() {
        let err = input_arg(Path::new("")).unwrap_err();
        assert!(matches!(err, Error::InputPath { .. }), "{err:?}");
    }

    #[test]
    fn command_lines_quote_only_what_needs_it() {
        let args: Vec<OsString> = ["-i", "file:C:\\My films\\a.mkv", "", "say \"hi\"", "-"]
            .into_iter()
            .map(OsString::from)
            .collect();
        assert_eq!(
            command_line(Path::new("ffmpeg"), &args),
            r#"ffmpeg -i "file:C:\\My films\\a.mkv" "" "say \"hi\"" -"#
        );
        assert_eq!(command_line(Path::new("ffprobe"), &[]), "ffprobe");
    }

    #[test]
    fn tail_keeps_the_end_and_trims() {
        assert_eq!(tail(b"  error: oops \n"), "error: oops");
        let long = "x".repeat(5000) + "END";
        let kept = tail(long.as_bytes());
        assert_eq!(kept.len(), 2000);
        assert!(kept.ends_with("END"));
    }

    #[test]
    fn tail_never_splits_a_character() {
        let text = "é".repeat(1500);
        let kept = tail(text.as_bytes());
        assert!(kept.chars().all(|c| c == 'é'));
        assert!(kept.len() <= 2000);
    }
}

//! Decoding frames with `ffmpeg` and reading them from its output.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};
use std::thread::JoinHandle;

use super::{Clock, Error, Rational, command_line, input_arg, tail};
use crate::colour::Srgb8;
use crate::ffmpeg::{self, Tool};

/// Largest accepted output frame side, in pixels.
const MAX_SIDE: u32 = 4096;

/// How much of `ffmpeg`'s stderr is kept for error messages: the last 8 KiB,
/// enough for the 2000 characters an error shows even at 4 bytes each.
const STDERR_KEEP: usize = 8 * 1024;

/// A rectangle to keep from each source frame, in source pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crop {
    /// Width to keep.
    pub width: u32,
    /// Height to keep.
    pub height: u32,
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
}

/// A part of a video to take frames from: `start_ms..end_ms` from its
/// beginning, on the stream's `clock`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    /// Where the part starts; a frame at exactly this time is in it.
    pub start_ms: u64,
    /// Where the part ends; a frame at exactly this time is not in it.
    pub end_ms: u64,
    /// The stream's clock (from [`crate::video::probe`]), with which the
    /// part's edges become the stream's own timestamps exactly. Without it
    /// they are given in microseconds, which FFmpeg rounds to the nearest
    /// tick.
    pub clock: Option<Clock>,
}

/// How `ffmpeg` should decode a video for analysis.
///
/// Frames are always decoded in the orientation they are stored in
/// (`-noautorotate`): FFmpeg would otherwise turn rotated videos (such as
/// phone recordings) upright before any filter runs, while `ffprobe` reports
/// the stored size. Keeping the stored orientation means sizes, crop
/// detection and crops all use the same coordinates. Average colours do not
/// depend on orientation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameRequest {
    /// The video file.
    pub input: PathBuf,
    /// Output frame width after scaling.
    pub width: u32,
    /// Output frame height after scaling.
    pub height: u32,
    /// Constant output frame rate. FFmpeg's `fps` filter duplicates or drops
    /// frames to keep it, so frame `n` always shows time `n / frame_rate` and
    /// a clip of `d` seconds gives `d × frame_rate` frames.
    pub frame_rate: Rational,
    /// Part of the source frame to keep before scaling, if any, in stored
    /// (unrotated) pixels.
    pub crop: Option<Crop>,
    /// Where to start decoding, in milliseconds from the beginning. Seeking
    /// happens before decoding (`-ss` before `-i`), so it is fast.
    ///
    /// Decoding starts at the keyframe at or before the start
    /// (`-noaccurate_seek`), and every frame from there on is kept. Times
    /// still count from the start asked for, frames before it being
    /// negative, and the `fps` filter keeps only the last of those, for
    /// time 0: the frame on screen at the start. An exact seek would drop
    /// it with the others, so a start between frames would show the next
    /// frame early, and one inside a video's last frame no frame at all.
    pub start_ms: Option<u64>,
    /// Stop after this many frames.
    pub frame_limit: Option<u32>,
    /// Quick mode: decode only keyframes (`-skip_frame nokey`), which skips
    /// most of the decoding work. The value is the video's duration in
    /// milliseconds: each keyframe is held until the next and the last one
    /// until the end, so `frame_rate` still yields evenly spaced frames over
    /// the whole video, each showing the latest keyframe.
    ///
    /// Combined with `start_ms`, the keyframe at or before the start is
    /// kept (see there), so it shows until the next keyframe's own time, and
    /// a start after a video's last keyframe still gives frames.
    pub keyframes_only: Option<u64>,
    /// Use only source frames from this part of the video; the rest are
    /// dropped before anything else happens to them. With `keyframes_only`
    /// and `start_ms`, this keeps the keyframe at or before the start from
    /// coming from outside the part.
    pub within: Option<Part>,
}

impl FrameRequest {
    /// Bytes in one output frame (RGB, 3 bytes per pixel).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidRequest`] if a side is 0 or larger than 4096.
    pub fn frame_bytes(&self) -> Result<usize, Error> {
        for (name, side) in [("width", self.width), ("height", self.height)] {
            if side == 0 || side > MAX_SIDE {
                return Err(Error::InvalidRequest(format!(
                    "frame {name} must be 1 to {MAX_SIDE}, not {side}"
                )));
            }
        }
        let bytes = u64::from(self.width) * u64::from(self.height) * 3;
        usize::try_from(bytes).map_err(|_| Error::InvalidRequest("frame too large".to_owned()))
    }

    /// The video filter chain: constant frame rate first (so dropped frames
    /// are never scaled), then the crop, then scaling to the output size and
    /// converting to RGB in one step. In keyframes-only mode the order is
    /// reversed: crop and scale the few keyframes, then repeat them. Scaling
    /// uses area averaging and bit-exact arithmetic, so every CPU produces the
    /// same pixels.
    ///
    /// The `fps` filter always starts at time 0 (`start_time=0`), repeating
    /// the first frame if the video starts later than the file (for example
    /// after its audio), so frame `n` really shows time `n / frame_rate`. In
    /// keyframes-only mode it also rounds up (`round=up`): each keyframe
    /// first appears on the first output time at or after its own, so every
    /// frame shows the latest keyframe at or before its time, never a later
    /// one.
    ///
    /// Otherwise the end of the video is rounded up too (`eof_action=pass`):
    /// by default FFmpeg rounds it to the nearest output time, which drops
    /// the last frame when the video ends less than half a frame after it
    /// starts, as a part trimmed from a start between frames can. Every
    /// frame starting before the end is kept, as many as
    /// `frames_before` in the barcode counts.
    ///
    /// The crop uses `exact=1`: by default FFmpeg rounds the crop position
    /// down to the chroma grid of subsampled video, so on 4:2:0 video a crop
    /// at row 15 would really start at row 14 and keep a letterbox row.
    ///
    /// With [`within`](Self::within), a `trim` filter comes first, keeping
    /// exactly the frames from the part's start up to, not including, its
    /// end. It compares the stream's own timestamps, which FFmpeg counts
    /// from the file's start and, after a seek, from the seek point, so the
    /// part's start is usually negative (see [`trim_edges`]). Given in
    /// seconds, FFmpeg would round each edge to the nearest tick instead:
    /// on a microsecond clock a keyframe a quarter of a millisecond before
    /// the start would be kept, and one that far before the end dropped.
    pub fn filter(&self) -> String {
        let chain = self.chain();
        let Some(part) = self.within else {
            return chain;
        };
        let seek_ms = self.start_ms.unwrap_or(0);
        if let Some(clock) = part.clock {
            let (start, end) = trim_edges(clock, seek_ms, part);
            format!("trim=start_pts={start}:end_pts={end},{chain}")
        } else {
            let edge = |ms: u64| signed_seconds((i128::from(ms) - i128::from(seek_ms)) * 1000);
            format!(
                "trim=start={}:end={},{chain}",
                edge(part.start_ms),
                edge(part.end_ms)
            )
        }
    }

    /// [`filter`](Self::filter) without the `trim` for
    /// [`within`](Self::within).
    fn chain(&self) -> String {
        let crop = self
            .crop
            .map(|c| format!("crop={}:{}:{}:{}:exact=1,", c.width, c.height, c.x, c.y));
        let crop_and_scale = format!(
            "{}scale={}:{}:flags=area+accurate_rnd+bitexact,format=rgb24",
            crop.unwrap_or_default(),
            self.width,
            self.height
        );
        match self.keyframes_only {
            // Keyframes are cropped and scaled first, so the duplicates the
            // fps filter makes are copies of small frames. Without tpad, the
            // fps filter would stop at the last keyframe's timestamp; trim
            // then cuts at the exact duration. After a seek the last keyframe
            // may lie up to the whole start before time 0, so the padding
            // covers that too.
            Some(duration_ms) => {
                let padding = seconds(duration_ms.saturating_add(self.start_ms.unwrap_or(0)));
                let duration = seconds(duration_ms);
                format!(
                    "{crop_and_scale},tpad=stop_mode=clone:stop_duration={padding},\
                     fps={}:round=up:start_time=0,trim=duration={duration}",
                    self.frame_rate
                )
            }
            None => format!(
                "fps={}:start_time=0:eof_action=pass,{crop_and_scale}",
                self.frame_rate
            ),
        }
    }

    /// Arguments for `ffmpeg`: raw RGB frames of the first real video stream
    /// on stdout, only errors on stderr.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidRequest`] for an invalid size, [`Error::InputPath`] if
    /// the input path cannot be made absolute.
    pub fn args(&self) -> Result<Vec<OsString>, Error> {
        self.frame_bytes()?;
        let mut args: Vec<OsString> = ["-nostdin", "-hide_banner", "-loglevel", "error"]
            .into_iter()
            .map(Into::into)
            .collect();
        if let Some(start_ms) = self.start_ms {
            args.push("-ss".into());
            args.push(seconds(start_ms).into());
            // Keeps the frame on screen at the start (see `start_ms`).
            args.push("-noaccurate_seek".into());
        }
        if self.keyframes_only.is_some() {
            args.push("-skip_frame".into());
            args.push("nokey".into());
        }
        args.push("-noautorotate".into());
        args.push("-i".into());
        args.push(input_arg(&self.input)?);
        args.push("-map".into());
        args.push("0:V:0".into());
        if let Some(limit) = self.frame_limit {
            args.push("-frames:v".into());
            args.push(limit.to_string().into());
        }
        for arg in [
            "-sws_flags".to_owned(),
            "area+accurate_rnd+bitexact".to_owned(),
            "-vf".to_owned(),
            self.filter(),
            "-fps_mode".to_owned(),
            "passthrough".to_owned(),
            "-f".to_owned(),
            "rawvideo".to_owned(),
            "-pix_fmt".to_owned(),
            "rgb24".to_owned(),
            "pipe:1".to_owned(),
        ] {
            args.push(arg.into());
        }
        Ok(args)
    }
}

/// The first and the last-plus-one timestamp, in ticks of `clock`, of the
/// frames in `part` once decoding starts at `seek_ms`.
///
/// FFmpeg moves every timestamp back by the seek plus the file's start
/// time, turned into ticks rounded to the nearest, halves away from 0 (as
/// `av_rescale_q` does), so a frame `t` microseconds into the video gets
/// `ticks(t + file start) − ticks(seek + file start)`. A tick count is
/// whole, so it is at or after the part's start exactly when it is at or
/// after that start in ticks rounded up, and likewise before its end.
fn trim_edges(clock: Clock, seek_ms: u64, part: Part) -> (i128, i128) {
    let Rational { num, den } = clock.time_base;
    // Microseconds from the file's start as a fraction of ticks:
    // t µs × den / (num × 1 000 000).
    let ticks = |ms: u64| {
        let micros = i128::from(ms) * 1000 + i128::from(clock.start_us);
        (micros * i128::from(den), i128::from(num) * 1_000_000)
    };
    let (shift, per_tick) = ticks(seek_ms);
    let shift = round_half_away(shift, per_tick);
    let edge = |ms: u64| {
        let (value, per_tick) = ticks(ms);
        div_ceil(value, per_tick) - shift
    };
    (edge(part.start_ms), edge(part.end_ms))
}

/// `value / divisor` rounded up; `divisor` is positive.
fn div_ceil(value: i128, divisor: i128) -> i128 {
    value.div_euclid(divisor) + i128::from(value.rem_euclid(divisor) != 0)
}

/// `value / divisor` rounded to the nearest, halves away from 0; `divisor`
/// is positive.
fn round_half_away(value: i128, divisor: i128) -> i128 {
    let away = (value.abs() * 2 + divisor) / (divisor * 2);
    if value < 0 { -away } else { away }
}

/// Milliseconds as FFmpeg seconds with exactly three decimals, e.g. `83.045`.
fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// Microseconds, which may be negative, as FFmpeg seconds with exactly six
/// decimals, e.g. `-0.800500`.
fn signed_seconds(us: i128) -> String {
    let sign = if us < 0 { "-" } else { "" };
    let us = us.unsigned_abs();
    format!("{sign}{}.{:06}", us / 1_000_000, us % 1_000_000)
}

/// One decoded frame: `width` × `height` RGB pixels, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    index: u64,
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Frame {
    /// Position in the decoded stream, starting at 0.
    pub const fn index(&self) -> u64 {
        self.index
    }

    /// Width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The raw RGB bytes, 3 per pixel, row by row.
    pub fn as_bytes(&self) -> &[u8] {
        &self.data
    }

    /// Every pixel, row by row.
    pub fn pixels(&self) -> impl Iterator<Item = Srgb8> + '_ {
        self.data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[r, g, b]| Srgb8::new(r, g, b))
    }

    /// The pixels of row `y`, or `None` if there is no such row.
    pub fn row(&self, y: u32) -> Option<impl Iterator<Item = Srgb8> + '_> {
        let row_bytes = usize::try_from(self.width).ok()? * 3;
        let start = usize::try_from(y).ok()?.checked_mul(row_bytes)?;
        let bytes = self.data.get(start..start.checked_add(row_bytes)?)?;
        Some(
            bytes
                .as_chunks::<3>()
                .0
                .iter()
                .map(|&[r, g, b]| Srgb8::new(r, g, b)),
        )
    }
}

/// Splits a stream of raw RGB bytes into [`Frame`]s.
#[derive(Debug)]
pub struct FrameReader<R> {
    inner: R,
    width: u32,
    height: u32,
    frame_bytes: usize,
    next_index: u64,
    done: bool,
}

impl<R: Read> FrameReader<R> {
    /// Reads frames of `width` × `height` RGB pixels from `inner`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidRequest`] for a zero or oversized frame.
    pub fn new(inner: R, width: u32, height: u32) -> Result<Self, Error> {
        let probe = FrameRequest {
            input: PathBuf::new(),
            width,
            height,
            frame_rate: Rational { num: 1, den: 1 },
            crop: None,
            start_ms: None,
            frame_limit: None,
            keyframes_only: None,
            within: None,
        };
        Ok(Self {
            frame_bytes: probe.frame_bytes()?,
            inner,
            width,
            height,
            next_index: 0,
            done: false,
        })
    }

    /// The next frame, `None` at a clean end of stream.
    ///
    /// # Errors
    ///
    /// [`Error::Read`] if reading fails, [`Error::TruncatedFrame`] if the
    /// stream ends part-way through a frame.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, Error> {
        if self.done {
            return Ok(None);
        }
        let mut data = vec![0_u8; self.frame_bytes];
        let filled = read_full(&mut self.inner, &mut data).map_err(|err| {
            self.done = true;
            Error::Read(err)
        })?;
        if filled == 0 {
            self.done = true;
            return Ok(None);
        }
        if filled < self.frame_bytes {
            self.done = true;
            return Err(Error::TruncatedFrame {
                got: filled,
                expected: self.frame_bytes,
            });
        }
        let frame = Frame {
            index: self.next_index,
            width: self.width,
            height: self.height,
            data,
        };
        self.next_index += 1;
        Ok(Some(frame))
    }
}

impl<R: Read> Iterator for FrameReader<R> {
    type Item = Result<Frame, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_frame().transpose()
    }
}

/// Fills `buffer` from `reader`, stopping early only at end of stream.
/// Returns how many bytes were read.
fn read_full(reader: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while let Some(rest) = buffer.get_mut(filled..).filter(|rest| !rest.is_empty()) {
        match reader.read(rest) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

/// Reads `reader` to the end and returns only its last `keep` bytes, so
/// memory stays bounded however much is written. Stops early on a read error
/// and returns what it has.
fn drain_keeping_tail(reader: &mut impl Read, keep: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        let read = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        kept.extend_from_slice(chunk.get(..read).unwrap_or_default());
        // Trim only once the buffer is twice the limit, so each byte is
        // moved at most a couple of times.
        if kept.len() > keep.saturating_mul(2) {
            kept.drain(..kept.len() - keep);
        }
    }
    if kept.len() > keep {
        kept.drain(..kept.len() - keep);
    }
    kept
}

/// Frames decoded by a running `ffmpeg` process.
///
/// Iterating yields each frame in order. When the stream ends, `ffmpeg`'s exit
/// status is checked and a failure is yielded as a last [`Error::Failed`].
/// Dropping the iterator early stops `ffmpeg`.
#[derive(Debug)]
pub struct FfmpegFrames {
    child: Child,
    reader: FrameReader<ChildStdout>,
    stderr: Option<JoinHandle<Vec<u8>>>,
    input: PathBuf,
    finished: bool,
}

/// Starts `ffmpeg` for `request` and returns its frames.
///
/// # Errors
///
/// [`Error::InvalidRequest`] or [`Error::InputPath`] for a bad request,
/// [`Error::Run`] if `ffmpeg` cannot be started.
pub fn read_frames(ffmpeg: &Path, request: &FrameRequest) -> Result<FfmpegFrames, Error> {
    let args = request.args()?;
    log::debug!("running {}", command_line(ffmpeg, &args));
    let run_error = |source| Error::Run {
        path: ffmpeg.to_path_buf(),
        source,
    };
    let mut child = ffmpeg::command(ffmpeg)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(run_error)?;
    let (Some(stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(run_error(io::Error::other("ffmpeg output pipes missing")));
    };
    // Drain stderr on its own thread so a chatty ffmpeg can never block on a
    // full pipe while we wait for frames on stdout.
    let stderr = std::thread::spawn(move || drain_keeping_tail(&mut stderr, STDERR_KEEP));
    Ok(FfmpegFrames {
        reader: FrameReader::new(stdout, request.width, request.height)?,
        child,
        stderr: Some(stderr),
        input: request.input.clone(),
        finished: false,
    })
}

impl FfmpegFrames {
    /// Waits for `ffmpeg` to exit and turns a failure into an error.
    fn finish(&mut self) -> Option<Error> {
        self.finished = true;
        let status = match self.child.wait() {
            Ok(status) => status,
            Err(source) => {
                return Some(Error::Run {
                    path: PathBuf::from(Tool::Ffmpeg.name()),
                    source,
                });
            }
        };
        let stderr = self
            .stderr
            .take()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        (!status.success()).then(|| Error::Failed {
            tool: Tool::Ffmpeg,
            input: self.input.clone(),
            status,
            message: tail(&stderr),
        })
    }

    /// Stops `ffmpeg` without waiting for the rest of the video.
    fn stop(&mut self) {
        self.finished = true;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Iterator for FfmpegFrames {
    type Item = Result<Frame, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        match self.reader.next_frame() {
            Ok(Some(frame)) => Some(Ok(frame)),
            Ok(None) => self.finish().map(Err),
            Err(err) => {
                // ffmpeg's own error explains a cut-off stream better than
                // the truncated read does.
                if let Some(failure) = self.finish() {
                    return Some(Err(failure));
                }
                Some(Err(err))
            }
        }
    }
}

impl Drop for FfmpegFrames {
    fn drop(&mut self) {
        if !self.finished {
            self.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn request() -> FrameRequest {
        FrameRequest {
            input: PathBuf::from("clip.mkv"),
            width: 4,
            height: 2,
            frame_rate: Rational {
                num: 30000,
                den: 1001,
            },
            crop: None,
            start_ms: None,
            frame_limit: None,
            keyframes_only: None,
            within: None,
        }
    }

    fn texts(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn frame_bytes_and_size_limits() {
        assert_eq!(request().frame_bytes().unwrap(), 24);
        for (width, height) in [(0, 2), (4, 0), (4097, 2), (4, 4097)] {
            let r = FrameRequest {
                width,
                height,
                ..request()
            };
            let err = r.frame_bytes().unwrap_err();
            assert!(err.to_string().contains("must be 1 to 4096"), "{err}");
        }
        let largest = FrameRequest {
            width: 4096,
            height: 4096,
            ..request()
        };
        assert_eq!(largest.frame_bytes().unwrap(), 4096 * 4096 * 3);
    }

    #[test]
    fn filter_sets_rate_then_crops_then_scales_bit_exactly() {
        assert_eq!(
            request().filter(),
            "fps=30000/1001:start_time=0:eof_action=pass,scale=4:2:flags=area+accurate_rnd+bitexact,format=rgb24"
        );
        let cropped = FrameRequest {
            crop: Some(Crop {
                width: 1920,
                height: 800,
                x: 0,
                y: 140,
            }),
            ..request()
        };
        assert_eq!(
            cropped.filter(),
            "fps=30000/1001:start_time=0:eof_action=pass,crop=1920:800:0:140:exact=1,scale=4:2:flags=area+accurate_rnd+bitexact,format=rgb24"
        );
    }

    #[test]
    fn args_decode_to_raw_rgb_at_a_constant_rate() {
        let args = texts(&request().args().unwrap());
        assert_eq!(
            args[..6],
            [
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-noautorotate",
                "-i"
            ]
        );
        assert!(args[6].starts_with("file:") && args[6].ends_with("clip.mkv"));
        assert_eq!(
            args[7..],
            [
                "-map",
                "0:V:0",
                "-sws_flags",
                "area+accurate_rnd+bitexact",
                "-vf",
                "fps=30000/1001:start_time=0:eof_action=pass,scale=4:2:flags=area+accurate_rnd+bitexact,format=rgb24",
                "-fps_mode",
                "passthrough",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
                "pipe:1",
            ]
        );
    }

    #[test]
    fn args_seek_before_the_input_and_limit_frames_after_it() {
        let r = FrameRequest {
            start_ms: Some(83_045),
            frame_limit: Some(3),
            ..request()
        };
        let args = texts(&r.args().unwrap());
        assert_eq!(
            args[..9],
            [
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                "83.045",
                "-noaccurate_seek",
                "-noautorotate",
                "-i"
            ]
        );
        assert!(args[9].starts_with("file:"));
        assert_eq!(args[10..14], ["-map", "0:V:0", "-frames:v", "3"]);
        let zero = FrameRequest {
            start_ms: Some(5),
            ..request()
        };
        assert!(texts(&zero.args().unwrap()).contains(&"0.005".to_owned()));
    }

    #[test]
    fn keyframes_only_skips_other_frames_and_covers_the_whole_duration() {
        let r = FrameRequest {
            keyframes_only: Some(7_200_500),
            frame_rate: Rational {
                num: 1920,
                den: 7200,
            },
            ..request()
        };
        assert_eq!(
            r.filter(),
            "scale=4:2:flags=area+accurate_rnd+bitexact,format=rgb24,\
             tpad=stop_mode=clone:stop_duration=7200.500,fps=1920/7200:round=up:start_time=0,\
             trim=duration=7200.500"
        );
        let args = texts(&r.args().unwrap());
        let skip = args.iter().position(|a| a == "-skip_frame").unwrap();
        let input = args.iter().position(|a| a == "-i").unwrap();
        assert_eq!(args[skip + 1], "nokey");
        assert!(skip < input, "-skip_frame must come before -i: {args:?}");
        assert!(!texts(&request().args().unwrap()).contains(&"-skip_frame".to_owned()));
        let cropped = FrameRequest {
            crop: Some(Crop {
                width: 1920,
                height: 800,
                x: 0,
                y: 140,
            }),
            ..r
        };
        assert!(
            cropped
                .filter()
                .starts_with("crop=1920:800:0:140:exact=1,scale=4:2:"),
            "{}",
            cropped.filter()
        );
    }

    /// The part from `from` to `to` ms on a clock of `time_base` ticks
    /// from a file starting at `start_us`.
    fn part(from: u64, to: u64, time_base: (u32, u32), start_us: i64) -> Part {
        Part {
            start_ms: from,
            end_ms: to,
            clock: Some(Clock {
                time_base: Rational {
                    num: time_base.0,
                    den: time_base.1,
                },
                start_us,
            }),
        }
    }

    #[test]
    fn frames_outside_a_part_are_dropped_first() {
        // A sample at 4.8 s of the part 4 s to 8 s on a millisecond clock:
        // times count from the seek point.
        let sample = FrameRequest {
            start_ms: Some(4800),
            frame_limit: Some(3),
            keyframes_only: Some(8000),
            within: Some(part(4000, 8000, (1, 1000), 0)),
            ..request()
        };
        assert_eq!(
            sample.filter(),
            "trim=start_pts=-800:end_pts=3200,\
             scale=4:2:flags=area+accurate_rnd+bitexact,format=rgb24,\
             tpad=stop_mode=clone:stop_duration=12.800,fps=30000/1001:round=up:start_time=0,\
             trim=duration=8.000"
        );
        // Without a seek, times count from the video's start.
        let whole = FrameRequest {
            within: Some(part(1000, 2500, (1, 90000), 0)),
            ..request()
        };
        assert_eq!(
            whole.filter(),
            "trim=start_pts=90000:end_pts=225000,\
             fps=30000/1001:start_time=0:eof_action=pass,scale=4:2:flags=area+accurate_rnd+bitexact,format=rgb24"
        );
        // Without a clock, the edges are exact microseconds.
        let unknown = FrameRequest {
            start_ms: Some(4800),
            within: Some(Part {
                clock: None,
                ..part(4000, 8000, (1, 1), 0)
            }),
            ..request()
        };
        assert!(
            unknown
                .filter()
                .starts_with("trim=start=-0.800000:end=3.200000,fps="),
            "{}",
            unknown.filter()
        );
        assert!(request().filter().starts_with("fps="));
    }

    #[test]
    fn a_part_s_edges_keep_exactly_the_frames_inside_it() {
        // A microsecond clock, the part 1 s to 2 s, a seek to 1 s: the
        // seek moves times back by 1 000 000 ticks. A keyframe 250 µs
        // before the start (at -250) is out, one 250 µs before the end (at
        // 999 750) in; at exactly the start in, at exactly the end out.
        let edges = |seek_ms: u64, part: Part| trim_edges(part.clock.unwrap(), seek_ms, part);
        assert_eq!(
            edges(1000, part(1000, 2000, (1, 1_000_000), 0)),
            (0, 1_000_000)
        );
        // The same without a seek.
        assert_eq!(
            edges(0, part(1000, 2000, (1, 1_000_000), 0)),
            (1_000_000, 2_000_000)
        );
        // Ticks of 1/25 s, 40 ms: an edge between ticks becomes the first
        // tick after it. A seek to 4.83 s (120.75 ticks) moves times back by
        // 121 ticks, to 4.81 s (120.25) by 120, to 4.86 s (121.5) by 122.
        assert_eq!(
            edges(4830, part(4010, 4830, (1, 25), 0)),
            (101 - 121, 121 - 121)
        );
        assert_eq!(
            edges(4810, part(4000, 4810, (1, 25), 0)),
            (100 - 120, 121 - 120)
        );
        assert_eq!(
            edges(4860, part(4000, 4860, (1, 25), 0)),
            (100 - 122, 122 - 122)
        );
        // MPEG-TS: 90 kHz from a file starting at 1.44 s, which FFmpeg
        // counts from.
        assert_eq!(
            edges(4830, part(4000, 8000, (1, 90000), 1_440_000)),
            (-74_700, 285_300)
        );
        // A file starting before 0, on ticks of 1001/24000 s: FFmpeg moves
        // times forward by its start, 0.983 ticks, rounded to 1, even
        // without a seek. The part's edges are 22.99 and 46.97 ticks in.
        assert_eq!(
            edges(0, part(1000, 2000, (1001, 24000), -41_000)),
            (23 + 1, 47 + 1)
        );
        assert_eq!(
            (div_ceil(-7, 2), div_ceil(7, 2), div_ceil(6, 2)),
            (-3, 4, 3)
        );
        assert_eq!(
            (
                round_half_away(5, 2),
                round_half_away(-5, 2),
                round_half_away(-4, 3)
            ),
            (3, -3, -1)
        );
    }

    #[test]
    fn signed_seconds_have_six_decimals() {
        assert_eq!(signed_seconds(0), "0.000000");
        assert_eq!(signed_seconds(-500), "-0.000500");
        assert_eq!(signed_seconds(83_045_000), "83.045000");
        assert_eq!(signed_seconds(-1_200_001), "-1.200001");
    }

    #[test]
    fn keyframe_samples_keep_the_keyframe_before_the_start() {
        let sample = FrameRequest {
            start_ms: Some(1000),
            frame_limit: Some(3),
            keyframes_only: Some(2000),
            ..request()
        };
        let args = texts(&sample.args().unwrap());
        let input = args.iter().position(|a| a == "-i").unwrap();
        let inexact = args.iter().position(|a| a == "-noaccurate_seek").unwrap();
        assert!(inexact < input, "{args:?}");
        // Times stay on the requested timeline, the keyframe before the
        // start being negative, and the padding reaches past the end even
        // from a keyframe the whole start (1 s) before it.
        assert_eq!(
            sample.filter(),
            "scale=4:2:flags=area+accurate_rnd+bitexact,format=rgb24,\
             tpad=stop_mode=clone:stop_duration=3.000,fps=30000/1001:round=up:start_time=0,\
             trim=duration=2.000"
        );

        // Without a start there is no seek; every frame is decoded from a
        // start the same way as keyframes are.
        let whole = FrameRequest {
            start_ms: None,
            ..sample.clone()
        };
        assert!(!texts(&whole.args().unwrap()).contains(&"-noaccurate_seek".to_owned()));
        let every_frame = FrameRequest {
            keyframes_only: None,
            ..sample
        };
        assert!(texts(&every_frame.args().unwrap()).contains(&"-noaccurate_seek".to_owned()));
        for other in [whole, every_frame] {
            assert!(!other.filter().contains("setpts"), "{}", other.filter());
        }
    }

    #[test]
    fn args_reject_an_invalid_size() {
        let r = FrameRequest {
            width: 0,
            ..request()
        };
        assert!(matches!(r.args(), Err(Error::InvalidRequest(_))));
    }

    /// Two 2×1 frames: red, green / blue, white.
    const TWO_FRAMES: [u8; 12] = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];

    #[test]
    fn reads_frames_in_order() {
        let frames: Vec<Frame> = FrameReader::new(Cursor::new(TWO_FRAMES), 2, 1)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].index(), 0);
        assert_eq!(frames[1].index(), 1);
        assert_eq!((frames[1].width(), frames[1].height()), (2, 1));
        assert_eq!(frames[0].as_bytes(), &TWO_FRAMES[..6]);
        let pixels: Vec<Srgb8> = frames[1].pixels().collect();
        assert_eq!(pixels, [Srgb8::new(0, 0, 255), Srgb8::new(255, 255, 255)]);
    }

    #[test]
    fn rows_are_addressable() {
        // One 2×2 frame: row 0 is red, red; row 1 is black, white.
        let data = [255, 0, 0, 255, 0, 0, 0, 0, 0, 255, 255, 255];
        let frame = FrameReader::new(Cursor::new(data), 2, 2)
            .unwrap()
            .next_frame()
            .unwrap()
            .unwrap();
        let row0: Vec<Srgb8> = frame.row(0).unwrap().collect();
        let row1: Vec<Srgb8> = frame.row(1).unwrap().collect();
        assert_eq!(row0, [Srgb8::new(255, 0, 0); 2]);
        assert_eq!(row1, [Srgb8::new(0, 0, 0), Srgb8::new(255, 255, 255)]);
        assert!(frame.row(2).is_none());
        assert!(frame.row(u32::MAX).is_none());
    }

    #[test]
    fn empty_stream_has_no_frames() {
        let mut reader = FrameReader::new(Cursor::new(Vec::new()), 2, 1).unwrap();
        assert!(reader.next().is_none());
        assert!(reader.next().is_none());
    }

    #[test]
    fn partial_last_frame_is_an_error_then_the_stream_ends() {
        let mut reader = FrameReader::new(Cursor::new(&TWO_FRAMES[..9]), 2, 1).unwrap();
        assert!(reader.next().unwrap().is_ok());
        match reader.next() {
            Some(Err(Error::TruncatedFrame { got, expected })) => {
                assert_eq!((got, expected), (3, 6));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(reader.next().is_none());
    }

    /// Returns data one byte at a time, with interruptions in between.
    struct Trickle {
        data: Vec<u8>,
        position: usize,
        interrupt: bool,
    }

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.interrupt = !self.interrupt;
            if self.interrupt {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            let Some(&byte) = self.data.get(self.position) else {
                return Ok(0);
            };
            buf[0] = byte;
            self.position += 1;
            Ok(1)
        }
    }

    #[test]
    fn short_and_interrupted_reads_still_give_whole_frames() {
        let source = Trickle {
            data: TWO_FRAMES.to_vec(),
            position: 0,
            interrupt: false,
        };
        let frames: Vec<Frame> = FrameReader::new(source, 2, 1)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1].as_bytes(), &TWO_FRAMES[6..]);
    }

    struct Broken;

    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("pipe broke"))
        }
    }

    #[test]
    fn read_errors_are_reported_once() {
        let mut reader = FrameReader::new(Broken, 2, 1).unwrap();
        match reader.next() {
            Some(Err(Error::Read(err))) => assert_eq!(err.to_string(), "pipe broke"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(reader.next().is_none());
    }

    /// Serves `total` bytes counting 0, 1, 2, ... (mod 251) and records how
    /// many were read, optionally failing or being interrupted part-way.
    struct Chatty {
        total: usize,
        position: usize,
        fail_at: Option<usize>,
        interrupt_every: usize,
        calls: usize,
    }

    impl Chatty {
        fn new(total: usize) -> Self {
            Self {
                total,
                position: 0,
                fail_at: None,
                interrupt_every: 0,
                calls: 0,
            }
        }

        fn byte(index: usize) -> u8 {
            u8::try_from(index % 251).unwrap()
        }
    }

    impl Read for Chatty {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.calls += 1;
            if self.interrupt_every > 0 && self.calls.is_multiple_of(self.interrupt_every) {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            if self.fail_at.is_some_and(|at| self.position >= at) {
                return Err(io::Error::other("stderr broke"));
            }
            let end = self
                .total
                .min(self.position + buf.len())
                .min(self.fail_at.unwrap_or(usize::MAX));
            let count = end - self.position;
            for (slot, index) in buf.iter_mut().zip(self.position..end) {
                *slot = Self::byte(index);
            }
            self.position = end;
            Ok(count)
        }
    }

    fn expected_tail(total: usize, keep: usize) -> Vec<u8> {
        (total.saturating_sub(keep)..total)
            .map(Chatty::byte)
            .collect()
    }

    #[test]
    fn drain_keeps_everything_when_short() {
        let mut source = Chatty::new(100);
        assert_eq!(
            drain_keeping_tail(&mut source, 8192),
            expected_tail(100, 100)
        );
        assert_eq!(source.position, 100);
    }

    #[test]
    fn drain_reads_everything_but_keeps_only_the_tail() {
        let total = 5 * 1024 * 1024;
        let mut source = Chatty::new(total);
        let kept = drain_keeping_tail(&mut source, STDERR_KEEP);
        assert_eq!(source.position, total, "must keep draining to the end");
        assert_eq!(kept.len(), STDERR_KEEP);
        assert_eq!(kept, expected_tail(total, STDERR_KEEP));
        assert!(kept.capacity() <= 4 * STDERR_KEEP, "{}", kept.capacity());
    }

    #[test]
    fn drain_retries_interrupted_reads() {
        let mut source = Chatty::new(20_000);
        source.interrupt_every = 3;
        assert_eq!(
            drain_keeping_tail(&mut source, 1000),
            expected_tail(20_000, 1000)
        );
        assert_eq!(source.position, 20_000);
    }

    #[test]
    fn drain_stops_at_a_read_error_with_what_it_has() {
        let mut source = Chatty::new(20_000);
        source.fail_at = Some(10_000);
        assert_eq!(
            drain_keeping_tail(&mut source, 1000),
            expected_tail(10_000, 1000)
        );
    }

    #[test]
    fn drain_with_zero_keep_returns_nothing() {
        let mut source = Chatty::new(10_000);
        assert_eq!(drain_keeping_tail(&mut source, 0), Vec::<u8>::new());
        assert_eq!(source.position, 10_000);
    }

    #[test]
    fn reader_rejects_an_invalid_size() {
        assert!(FrameReader::new(Cursor::new(TWO_FRAMES), 0, 1).is_err());
    }

    #[test]
    fn read_frames_reports_a_program_that_cannot_start() {
        let err = read_frames(Path::new("no-such-ffmpeg"), &request()).unwrap_err();
        assert!(matches!(err, Error::Run { .. }), "{err:?}");
    }
}

//! Video metadata from `ffprobe`.

use std::fmt;
use std::path::Path;

use serde::Deserialize;

use super::{Error, command_line, input_arg, tail};
use crate::ffmpeg::{self, Tool};

/// A positive rational number, e.g. the frame rate `30000/1001`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rational {
    /// Numerator, never 0.
    pub num: u32,
    /// Denominator, never 0.
    pub den: u32,
}

impl Rational {
    /// Parses `"num/den"` or a whole number. `None` unless both parts are
    /// positive; ffprobe reports an unknown rate as `"0/0"`.
    pub fn parse(text: &str) -> Option<Self> {
        let (num, den) = text.trim().split_once('/').unwrap_or((text.trim(), "1"));
        let num: u32 = num.parse().ok()?;
        let den: u32 = den.parse().ok()?;
        (num > 0 && den > 0).then_some(Self { num, den })
    }

    /// The value as a float.
    pub fn as_f64(self) -> f64 {
        f64::from(self.num) / f64::from(self.den)
    }

    /// The value for people: `24` for a whole number, otherwise the
    /// fraction and its value, `24000/1001 (23.976)`.
    pub fn readable(self) -> String {
        if self.den == 1 {
            self.num.to_string()
        } else {
            format!("{self} ({:.3})", self.as_f64())
        }
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.num, self.den)
    }
}

/// How a video stream's timestamps count time, so a time can be turned into
/// one exactly (see [`crate::video::Part`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// The length of one tick, in seconds: `1/90000` in MPEG-TS, often
    /// `1/1000` in Matroska.
    pub time_base: Rational,
    /// When the file starts on that clock, in microseconds: FFmpeg counts
    /// every time from there. Often 0; 1.4 s in a typical MPEG-TS; negative
    /// for some MP4s.
    pub start_us: i64,
}

/// What frameprint needs to know about a video stream.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoInfo {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Frame rate: the average rate if known, otherwise the stream's base rate.
    pub frame_rate: Rational,
    /// Length of the video's timeline in seconds, always positive. It is
    /// measured from the start of the file, as FFmpeg decodes it: a video
    /// that starts after the file (for example after its audio) includes
    /// that delay, during which its first frame is shown.
    pub duration: f64,
    /// Frame count stored in the container, if any. Often missing or rough.
    pub frame_count: Option<u64>,
    /// The stream's clock, if its time base is known.
    pub clock: Option<Clock>,
}

impl VideoInfo {
    /// Number of frames when decoded at a constant `frame_rate`: the duration
    /// times the rate, rounded, and at least 1.
    pub fn expected_frames(&self) -> u64 {
        let frames = (self.duration * self.frame_rate.as_f64()).round();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "duration and rate are positive and finite; `as` saturates huge values"
        )]
        let frames = frames as u64;
        frames.max(1)
    }

    /// The duration in whole milliseconds, at least 1.
    pub fn duration_ms(&self) -> u64 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the duration is positive and finite; `as` saturates huge values"
        )]
        let ms = (self.duration * 1000.0_f64).round() as u64;
        ms.max(1)
    }
}

#[derive(Debug, Deserialize)]
struct ProbeOutput {
    #[serde(default)]
    streams: Vec<ProbeStream>,
    format: Option<ProbeFormat>,
}

#[derive(Debug, Deserialize)]
struct ProbeStream {
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    nb_frames: Option<String>,
    duration: Option<String>,
    start_time: Option<String>,
    time_base: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
    start_time: Option<String>,
}

/// A finite number of seconds from ffprobe, which writes `N/A` when unknown.
fn seconds(text: Option<&str>) -> Option<f64> {
    text?.trim().parse::<f64>().ok().filter(|s| s.is_finite())
}

/// A time ffprobe writes in seconds, such as `1.400000` or `-0.041000`, in
/// whole microseconds, read exactly: `None` for `N/A` or anything else that
/// is not such a number. Digits past the sixth decimal are dropped; ffprobe
/// writes six, the microseconds FFmpeg keeps such times in.
fn micros(text: &str) -> Option<i64> {
    let text = text.trim();
    let (negative, text) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) if digits(fraction) => (whole, fraction),
        Some(_) => return None,
        None => (text, ""),
    };
    if !digits(whole) {
        return None;
    }
    let mut micros: i64 = whole.parse::<i64>().ok()?.checked_mul(1_000_000)?;
    let mut scale = 100_000;
    for digit in fraction.bytes().take(6) {
        micros = micros.checked_add(i64::from(digit - b'0') * scale)?;
        scale /= 10;
    }
    Some(if negative { -micros } else { micros })
}

/// How long after the file's start a stream starts, in seconds: 0 when
/// either time is unknown, never negative.
fn delay(stream_start: Option<&str>, file_start: Option<&str>) -> f64 {
    match (seconds(stream_start), seconds(file_start)) {
        (Some(stream), Some(file)) => (stream - file).max(0.0_f64),
        _ => 0.0_f64,
    }
}

/// Runs `ffprobe` on `input` and returns its first real video stream.
///
/// # Errors
///
/// [`Error::Run`] or [`Error::Failed`] if `ffprobe` cannot run or fails, and
/// the errors of [`parse_probe_output`].
pub fn probe(ffprobe: &Path, input: &Path) -> Result<VideoInfo, Error> {
    let args = probe_args(input)?;
    log::debug!("running {}", command_line(ffprobe, &args));
    let output = ffmpeg::command(ffprobe)
        .args(args)
        .output()
        .map_err(|source| Error::Run {
            path: ffprobe.to_path_buf(),
            source,
        })?;
    if !output.status.success() {
        return Err(Error::Failed {
            tool: Tool::Ffprobe,
            input: input.to_path_buf(),
            status: output.status,
            message: tail(&output.stderr),
        });
    }
    parse_probe_output(&String::from_utf8_lossy(&output.stdout), input)
}

/// Arguments for `ffprobe`. `V:0` is the first video stream that is not an
/// attached picture such as cover art.
fn probe_args(input: &Path) -> Result<Vec<std::ffi::OsString>, Error> {
    let mut args: Vec<std::ffi::OsString> = [
        "-v",
        "error",
        "-select_streams",
        "V:0",
        "-show_entries",
        "stream=width,height,avg_frame_rate,r_frame_rate,nb_frames,duration,start_time,time_base:\n         format=duration,start_time",
        "-of",
        "json",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    args.push(input_arg(input)?);
    Ok(args)
}

/// Parses `ffprobe -of json` output. `input` is only used in error messages.
///
/// # Errors
///
/// [`Error::ProbeOutput`] for invalid JSON, [`Error::NoVideoStream`] if there
/// is no stream, [`Error::BadMetadata`] if size, rate or duration is unusable.
pub fn parse_probe_output(json: &str, input: &Path) -> Result<VideoInfo, Error> {
    let output: ProbeOutput = serde_json::from_str(json).map_err(|source| Error::ProbeOutput {
        input: input.to_path_buf(),
        source,
    })?;
    let bad = |problem: &str| Error::BadMetadata {
        input: input.to_path_buf(),
        problem: problem.to_owned(),
    };
    let stream = output
        .streams
        .into_iter()
        .next()
        .ok_or_else(|| Error::NoVideoStream {
            input: input.to_path_buf(),
        })?;

    let (width, height) = match (stream.width, stream.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => (w, h),
        _ => return Err(bad("unknown frame size")),
    };
    let frame_rate = [&stream.avg_frame_rate, &stream.r_frame_rate]
        .into_iter()
        .flatten()
        .find_map(|rate| Rational::parse(rate))
        .ok_or_else(|| bad("unknown frame rate"))?;
    let format = output.format.unwrap_or(ProbeFormat {
        duration: None,
        start_time: None,
    });
    // The stream's own duration is preferred: the container's may include a
    // longer audio track. It starts at the stream's start, though, which can
    // be later than the file's (MP4 keeps such a delay in an edit list), so
    // the delay is added back. The container's duration already starts at
    // the file's start.
    let duration = match seconds(stream.duration.as_deref()).filter(|d| *d > 0.0_f64) {
        Some(own) => own + delay(stream.start_time.as_deref(), format.start_time.as_deref()),
        None => seconds(format.duration.as_deref())
            .filter(|d| *d > 0.0_f64)
            .ok_or_else(|| bad("unknown duration"))?,
    };
    let frame_count = stream.nb_frames.and_then(|n| n.trim().parse().ok());
    // FFmpeg counts from the file's start when it knows it, else from 0.
    let clock = stream
        .time_base
        .as_deref()
        .and_then(Rational::parse)
        .map(|time_base| Clock {
            time_base,
            start_us: format.start_time.as_deref().and_then(micros).unwrap_or(0),
        });

    Ok(VideoInfo {
        width,
        height,
        frame_rate,
        duration,
        frame_count,
        clock,
    })
}

#[cfg(test)]
#[expect(
    clippy::default_numeric_fallback,
    reason = "test values; every number is used as f64, u32 or u64"
)]
mod tests {
    use super::*;

    const MP4: &str = r#"{
        "streams": [{"width": 160, "height": 90, "r_frame_rate": "30000/1001",
                     "avg_frame_rate": "30000/1001", "duration": "1.001000", "nb_frames": "30"}],
        "format": {"duration": "1.001000"}
    }"#;

    const MKV: &str = r#"{
        "streams": [{"width": 160, "height": 90, "r_frame_rate": "24/1", "avg_frame_rate": "24/1"}],
        "format": {"duration": "2.000000"}
    }"#;

    fn parse(json: &str) -> Result<VideoInfo, Error> {
        parse_probe_output(json, Path::new("clip"))
    }

    fn problem(json: &str) -> String {
        match parse(json) {
            Err(Error::BadMetadata { problem, .. }) => problem,
            other => panic!("expected BadMetadata, got {other:?}"),
        }
    }

    #[test]
    fn rational_parsing() {
        assert_eq!(
            Rational::parse("30000/1001"),
            Some(Rational {
                num: 30000,
                den: 1001
            })
        );
        assert_eq!(Rational::parse(" 25 "), Some(Rational { num: 25, den: 1 }));
        for bad in ["0/0", "24/0", "0/1", "-24/1", "x/1", "24/y", "", "1/2/3"] {
            assert_eq!(Rational::parse(bad), None, "{bad:?}");
        }
        assert_eq!(Rational { num: 25, den: 1 }.readable(), "25");
        assert_eq!(
            Rational {
                num: 24000,
                den: 1001
            }
            .readable(),
            "24000/1001 (23.976)"
        );
        let rate = Rational::parse("30000/1001").unwrap();
        assert_eq!(rate.to_string(), "30000/1001");
        assert!((rate.as_f64() - 29.970_029_970_029_97).abs() < 1e-12);
    }

    #[test]
    fn parses_mp4_with_stream_duration_and_frame_count() {
        let info = parse(MP4).unwrap();
        assert_eq!((info.width, info.height), (160, 90));
        assert_eq!(info.frame_rate.to_string(), "30000/1001");
        assert!((info.duration - 1.001).abs() < 1e-12);
        assert_eq!(info.frame_count, Some(30));
        assert_eq!(info.expected_frames(), 30);
    }

    #[test]
    fn parses_mkv_using_the_container_duration() {
        let info = parse(MKV).unwrap();
        assert!((info.duration - 2.0).abs() < 1e-12);
        assert_eq!(info.frame_count, None);
        assert_eq!(info.expected_frames(), 48);
    }

    #[test]
    fn stream_duration_wins_over_container_duration() {
        let json = MKV.replace(
            r#""avg_frame_rate": "24/1""#,
            r#""avg_frame_rate": "24/1", "duration": "1.5""#,
        );
        assert!((parse(&json).unwrap().duration - 1.5).abs() < 1e-12);
    }

    #[test]
    fn unusable_stream_duration_falls_back_to_container() {
        let json = MKV.replace(
            r#""avg_frame_rate": "24/1""#,
            r#""avg_frame_rate": "24/1", "duration": "N/A""#,
        );
        assert!((parse(&json).unwrap().duration - 2.0).abs() < 1e-12);
    }

    /// A video that starts 0.5 s into a file whose audio starts at 0.
    const DELAYED_MP4: &str = r#"{
        "streams": [{"width": 160, "height": 90, "avg_frame_rate": "24/1", "nb_frames": "36",
                     "start_time": "0.500000", "duration": "1.500000"}],
        "format": {"start_time": "0.000000", "duration": "2.000000"}
    }"#;

    #[test]
    fn a_delayed_stream_includes_its_delay() {
        let info = parse(DELAYED_MP4).unwrap();
        assert!((info.duration - 2.0).abs() < 1e-12, "{info:?}");
        assert_eq!(info.expected_frames(), 48);
        // A later-starting file (nothing before the video) has no delay.
        let alone = DELAYED_MP4
            .replace(r#""start_time": "0.000000""#, r#""start_time": "0.500000""#)
            .replace(r#""duration": "2.000000""#, r#""duration": "1.500000""#);
        assert!((parse(&alone).unwrap().duration - 1.5).abs() < 1e-12);
    }

    #[test]
    fn unknown_or_odd_start_times_add_no_delay() {
        for (stream, file) in [
            ("N/A", "0.000000"),
            ("0.500000", "N/A"),
            ("0.500000", "1.000000"),
            ("nan", "0"),
        ] {
            let json = DELAYED_MP4
                .replace(
                    r#""start_time": "0.500000""#,
                    &format!(r#""start_time": "{stream}""#),
                )
                .replace(
                    r#""start_time": "0.000000""#,
                    &format!(r#""start_time": "{file}""#),
                );
            assert!(
                (parse(&json).unwrap().duration - 1.5).abs() < 1e-12,
                "{stream} {file}"
            );
        }
        assert!((delay(None, Some("0")) - 0.0).abs() < 1e-12);
        assert!((delay(Some("1.25"), Some("0.25")) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn the_container_duration_is_not_given_the_delay() {
        // Without its own duration the container's is used as it is: it
        // already runs from the file's start.
        let json = DELAYED_MP4.replace(r#""duration": "1.500000""#, r#""duration": "N/A""#);
        assert!((parse(&json).unwrap().duration - 2.0).abs() < 1e-12);
    }

    #[test]
    fn unknown_average_rate_falls_back_to_base_rate() {
        let json = MKV.replace(r#""avg_frame_rate": "24/1""#, r#""avg_frame_rate": "0/0""#);
        assert_eq!(parse(&json).unwrap().frame_rate.to_string(), "24/1");
    }

    #[test]
    fn missing_or_bad_metadata_is_reported() {
        assert_eq!(
            problem(&MKV.replace(r#""width": 160, "#, "")),
            "unknown frame size"
        );
        assert_eq!(
            problem(&MKV.replace(r#""height": 90"#, r#""height": 0"#)),
            "unknown frame size"
        );
        assert_eq!(
            problem(
                &MKV.replace(r#""r_frame_rate": "24/1""#, r#""r_frame_rate": "0/0""#)
                    .replace(r#""avg_frame_rate": "24/1""#, r#""avg_frame_rate": "0/0""#)
            ),
            "unknown frame rate"
        );
        for duration in [r#""0.000000""#, r#""-1""#, r#""inf""#, r#""N/A""#] {
            assert_eq!(
                problem(&MKV.replace(r#""2.000000""#, duration)),
                "unknown duration",
                "{duration}"
            );
        }
        assert_eq!(
            problem(r#"{"streams": [{"width": 1, "height": 1, "avg_frame_rate": "1/1"}]}"#),
            "unknown duration"
        );
    }

    #[test]
    fn no_stream_and_invalid_json_are_errors() {
        assert!(matches!(
            parse(r#"{"streams": [], "format": {"duration": "1"}}"#),
            Err(Error::NoVideoStream { .. })
        ));
        assert!(matches!(parse("{}"), Err(Error::NoVideoStream { .. })));
        let err = parse("not json").unwrap_err();
        assert!(matches!(err, Error::ProbeOutput { .. }), "{err:?}");
        assert_eq!(
            err.to_string(),
            "could not read ffprobe output for \"clip\""
        );
    }

    #[test]
    fn the_clock_is_the_stream_s_time_base_from_the_file_s_start() {
        let json = DELAYED_MP4
            .replace(
                r#""avg_frame_rate": "24/1""#,
                r#""avg_frame_rate": "24/1", "time_base": "1/90000""#,
            )
            .replace(r#""start_time": "0.000000""#, r#""start_time": "1.400000""#);
        assert_eq!(
            parse(&json).unwrap().clock,
            Some(Clock {
                time_base: Rational { num: 1, den: 90000 },
                start_us: 1_400_000,
            })
        );
        // An unknown file start counts from 0, as FFmpeg does.
        let unknown = json.replace(r#""start_time": "1.400000""#, r#""start_time": "N/A""#);
        assert_eq!(parse(&unknown).unwrap().clock.unwrap().start_us, 0);
        // Without a time base there is no clock.
        assert_eq!(parse(DELAYED_MP4).unwrap().clock, None);
        let bad = json.replace(r#""1/90000""#, r#""0/0""#);
        assert_eq!(parse(&bad).unwrap().clock, None);
    }

    #[test]
    fn times_in_seconds_are_read_to_the_microsecond_exactly() {
        assert_eq!(micros("1.400000"), Some(1_400_000));
        assert_eq!(micros("-0.041000"), Some(-41_000));
        assert_eq!(micros("0.000001"), Some(1));
        assert_eq!(micros(" 2 "), Some(2_000_000));
        assert_eq!(micros("2.5"), Some(2_500_000));
        assert_eq!(micros("0.1234567"), Some(123_456));
        assert_eq!(micros("95443.717678"), Some(95_443_717_678));
        for bad in [
            "N/A",
            "",
            "-",
            ".5",
            "1.",
            "1.2.3",
            "1e3",
            "+1",
            "x",
            "99999999999999999",
        ] {
            assert_eq!(micros(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn unreadable_frame_count_is_ignored() {
        let json = MP4.replace(r#""nb_frames": "30""#, r#""nb_frames": "N/A""#);
        assert_eq!(parse(&json).unwrap().frame_count, None);
    }

    #[test]
    fn expected_frames_rounds_and_is_at_least_one() {
        let info = |duration: f64| VideoInfo {
            width: 1,
            height: 1,
            frame_rate: Rational { num: 24, den: 1 },
            duration,
            frame_count: None,
            clock: None,
        };
        assert_eq!(info(2.0).expected_frames(), 48);
        assert_eq!(info(2.02).expected_frames(), 48);
        assert_eq!(info(2.03).expected_frames(), 49);
        assert_eq!(info(0.001).expected_frames(), 1);
        assert_eq!(info(7200.0).expected_frames(), 172_800);
    }

    #[test]
    fn duration_in_whole_milliseconds() {
        let info = |duration: f64| VideoInfo {
            width: 1,
            height: 1,
            frame_rate: Rational { num: 24, den: 1 },
            duration,
            frame_count: None,
            clock: None,
        };
        assert_eq!(info(2.0).duration_ms(), 2000);
        assert_eq!(info(1.0004).duration_ms(), 1000);
        assert_eq!(info(1.0005).duration_ms(), 1001);
        assert_eq!(info(0.0001).duration_ms(), 1);
    }

    #[test]
    fn probe_args_select_the_first_real_video_stream() {
        let args = probe_args(Path::new("clip.mkv")).unwrap();
        let text: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(text[..4], ["-v", "error", "-select_streams", "V:0"]);
        assert!(text.contains(&"json".to_owned()));
        assert!(text.last().unwrap().starts_with("file:"));
    }

    #[test]
    fn probe_reports_a_program_that_cannot_start() {
        let err = probe(Path::new("no-such-ffprobe"), Path::new("clip.mkv")).unwrap_err();
        assert!(matches!(err, Error::Run { .. }), "{err:?}");
    }
}

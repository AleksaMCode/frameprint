//! Runs the real `frameprint-cli` binary.
//!
//! Tests that need FFmpeg use the sidecars from `cargo xtask fetch-ffmpeg`.
//! They are skipped when the sidecars are missing, unless
//! `FRAMEPRINT_REQUIRE_FFMPEG=1` is set (as in CI), in which case they fail.
//!
//! Golden tests compare the PNG byte for byte with a file in `tests/golden/`,
//! so any change in decoding, colour maths or PNG encoding shows up, on every
//! platform. After an intended change, run the tests with
//! `FRAMEPRINT_UPDATE_GOLDEN=1` to rewrite the files, and check the new
//! images before committing them.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test setup helpers: a failed setup must fail the test"
)]

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use frameprint_core::colour::Srgb8;
use frameprint_core::ffmpeg::{TARGET_TRIPLE, Tool};
use tempfile::TempDir;

fn run<S: AsRef<OsStr>>(args: &[S]) -> Output {
    run_with_env(args, &[])
}

/// Runs frameprint-cli with extra environment variables. A log level set
/// in the shell running the tests is left out.
fn run_with_env<S: AsRef<OsStr>>(args: &[S], env: &[(&str, &str)]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_frameprint-cli"))
        .args(args)
        .env_remove("FRAMEPRINT_LOG")
        .envs(env.iter().copied())
        .output()
        .expect("failed to start frameprint-cli")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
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
fn short_version_flag_prints_only_the_version() {
    let output = run(&["-V"]);
    assert!(output.status.success());
    assert_eq!(
        stdout(&output).trim(),
        format!("frameprint-cli {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn long_version_flag_prints_author_licence_links_and_ffmpeg() {
    let output = run(&["--version"]);
    assert!(output.status.success());
    let text = stdout(&output);
    let first = text.lines().next().unwrap_or_default();
    assert!(
        first.starts_with(&format!("frameprint-cli {}", env!("CARGO_PKG_VERSION"))),
        "{text}"
    );
    for expected in [
        "Author: Aleksa Majkić <aleksamcode@gmail.com>",
        "Licence: MIT",
        "Repository: https://github.com/AleksaMCode/frameprint",
        "Report a problem: https://github.com/AleksaMCode/frameprint/issues",
        "System: ",
        "FFmpeg: ",
    ] {
        assert!(
            text.contains(expected),
            "{expected:?} missing in
{text}"
        );
    }
}

#[test]
fn long_version_says_why_ffmpeg_is_missing() {
    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("no-ffmpeg");
    let output = run_with_env(
        &["--version"],
        &[("FRAMEPRINT_FFMPEG", missing.to_str().unwrap())],
    );
    assert!(output.status.success());
    let text = stdout(&output);
    let last = text.trim_end().lines().last().unwrap_or_default();
    assert!(last.starts_with("FFmpeg: not found: "), "{text}");
    assert!(last.contains("no-ffmpeg"), "{text}");
}

#[test]
fn long_version_writes_the_home_folder_as_tilde_when_ffmpeg_is_unusable() {
    let home = TempDir::new().unwrap();
    let tools = home.path().join("tools");
    std::fs::create_dir(&tools).unwrap();
    // Not a program at all: it exists, but cannot be run as FFmpeg.
    let not_ffmpeg = tools.join("not-ffmpeg.exe");
    std::fs::write(&not_ffmpeg, "not a program").unwrap();
    for ffmpeg in [tools.join("missing-ffmpeg"), not_ffmpeg] {
        let output = run_with_env(
            &["--version"],
            &[
                ("HOME", home.path().to_str().unwrap()),
                ("USERPROFILE", home.path().to_str().unwrap()),
                ("FRAMEPRINT_FFMPEG", ffmpeg.to_str().unwrap()),
            ],
        );
        let text = stdout(&output);
        let last = text.trim_end().lines().last().unwrap_or_default();
        let name = ffmpeg.file_name().unwrap().to_str().unwrap();
        assert!(last.starts_with("FFmpeg: not found: "), "{text}");
        assert!(last.contains(name), "{text}");
        assert!(last.contains('~'), "{text}");
        // Neither as typed nor quoted with doubled backslashes.
        let home_text = home.path().display().to_string();
        assert!(!last.contains(&home_text), "{last}");
        assert!(!last.contains(&home_text.replace('\\', "\\\\")), "{last}");
    }
}

#[test]
fn long_version_names_the_ffmpeg_and_its_exact_source() {
    let Some(tools) = tools() else { return };
    let output = run_with_env(
        &["--version"],
        &[("FRAMEPRINT_FFMPEG", tools.ffmpeg.to_str().unwrap())],
    );
    let text = stdout(&output);
    assert!(text.contains("LGPL"), "{text}");
    assert!(
        text.contains("FFmpeg source: https://github.com/FFmpeg/FFmpeg/tree/"),
        "{text}"
    );
}

#[test]
fn help_flag_prints_usage() {
    let output = run(&["--help"]);
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("Usage: frameprint-cli"), "{text}");
    assert!(text.contains("--output <FILE>"), "{text}");
    assert!(
        text.contains(
            "--layout <strip|strip-vertical|wheel|rings|rings-in|squares|squares-in|spiral|grid|skyline|waveform|sunburst>"
        ),
        "{text}"
    );
    assert!(text.contains("--turns <1-50>"), "{text}");
    assert!(text.contains("--row-length <LENGTH>"), "{text}");
    assert!(text.contains("--start <TIME>"), "{text}");
    assert!(text.contains("--end <TIME>"), "{text}");
}

#[test]
fn missing_arguments_are_a_usage_error() {
    let output = run::<&str>(&[]);
    assert_eq!(output.status.code(), Some(2_i32));
    assert_eq!(stdout(&output), "");
    assert!(stderr(&output).contains("Usage: frameprint-cli"));
}

#[test]
fn unknown_argument_is_a_usage_error() {
    let output = run(&["film.mkv", "-o", "out.png", "--bogus"]);
    assert_eq!(output.status.code(), Some(2_i32));
    assert!(stderr(&output).contains("--bogus"));
}

#[test]
fn too_large_an_image_is_a_usage_error_before_any_decoding() {
    // The input does not exist and no ffmpeg is given: if the size were only
    // checked after decoding, this would fail later with code 1 instead.
    let dir = TempDir::new().unwrap();
    let output = run(&[
        dir.path().join("missing.mkv").into_os_string(),
        OsString::from("-o"),
        dir.path().join("out.png").into_os_string(),
        OsString::from("--width"),
        OsString::from("20000"),
        OsString::from("--height"),
        OsString::from("6000"),
        OsString::from("--ffmpeg"),
        dir.path().join("no-ffmpeg").into_os_string(),
    ]);
    assert_eq!(output.status.code(), Some(2_i32));
    let err = stderr(&output);
    assert!(err.contains("20000×6000"), "{err}");
    assert!(err.contains("at most 100000000 pixels"), "{err}");
    assert!(err.contains("Usage: frameprint-cli"), "{err}");
    assert!(!dir.path().join("out.png").exists());
}

#[test]
fn non_unicode_paths_are_handled_without_a_panic() {
    let dir = TempDir::new().unwrap();
    let mut input = dir.path().as_os_str().to_owned();
    input.push(std::path::MAIN_SEPARATOR_STR);
    input.push(invalid_unicode());
    let output = run(&[
        input,
        OsString::from("-o"),
        dir.path().join("out.png").into_os_string(),
        OsString::from("--ffmpeg"),
        dir.path().join("no-ffmpeg").into_os_string(),
    ]);
    assert_eq!(output.status.code(), Some(1_i32));
    let err = stderr(&output);
    assert!(err.starts_with("error: "), "{err}");
    assert!(!err.contains("panicked"), "{err}");
}

struct Tools {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    dir: TempDir,
}

/// The installed sidecars and a temporary folder, or `None` (test skipped)
/// when FFmpeg is not installed.
fn tools() -> Option<Tools> {
    let binaries = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("app")
        .join("src-tauri")
        .join("binaries");
    let ffmpeg = binaries.join(Tool::Ffmpeg.sidecar_file_name(TARGET_TRIPLE));
    let ffprobe = binaries.join(Tool::Ffprobe.sidecar_file_name(TARGET_TRIPLE));
    if ffmpeg.is_file() && ffprobe.is_file() {
        return Some(Tools {
            ffmpeg,
            ffprobe,
            dir: TempDir::new().unwrap(),
        });
    }
    assert!(
        std::env::var_os("FRAMEPRINT_REQUIRE_FFMPEG").is_none_or(|v| v != "1"),
        "FFmpeg sidecars are missing; run `cargo xtask fetch-ffmpeg`"
    );
    eprintln!("skipped: FFmpeg sidecars are not installed");
    None
}

impl Tools {
    /// Runs ffmpeg with `args` to write `name` in the temporary folder.
    /// Encoding is single-threaded and bit-exact so the clip is the same on
    /// every machine.
    fn make_clip(&self, name: &str, args: &[&str]) -> PathBuf {
        let path = self.dir.path().join(name);
        let mut output = OsString::from("file:");
        output.push(&path);
        let result = Command::new(&self.ffmpeg)
            .args(["-v", "error", "-y"])
            .args(args)
            .args([
                "-threads",
                "1",
                "-fflags",
                "+bitexact",
                "-flags",
                "+bitexact",
            ])
            .arg(output)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "making {name} failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        path
    }

    /// Runs frameprint-cli on `input` (plus `extra` arguments) and returns
    /// its output and the PNG.
    fn barcode(&self, input: &Path, width: u32, height: u32, extra: &[&str]) -> (Output, Vec<u8>) {
        let output = self.run_on(input, width, height, extra);
        assert!(
            output.status.success(),
            "frameprint-cli failed: {}",
            stderr(&output)
        );
        let bytes = std::fs::read(self.dir.path().join("barcode.png")).unwrap();
        (output, bytes)
    }

    /// Runs frameprint-cli on `input` (plus `extra` arguments), writing
    /// `barcode.png` in the temporary folder, whatever the outcome.
    fn run_on(&self, input: &Path, width: u32, height: u32, extra: &[&str]) -> Output {
        self.run_on_with_env(input, width, height, extra, &[])
    }

    /// Like [`Tools::run_on`], with extra environment variables.
    fn run_on_with_env(
        &self,
        input: &Path,
        width: u32,
        height: u32,
        extra: &[&str],
        env: &[(&str, &str)],
    ) -> Output {
        let png = self.dir.path().join("barcode.png");
        let (width, height) = (width.to_string(), height.to_string());
        let mut args: Vec<&OsStr> = vec![
            input.as_os_str(),
            "-o".as_ref(),
            png.as_os_str(),
            "--width".as_ref(),
            width.as_ref(),
            "--height".as_ref(),
            height.as_ref(),
            "--ffmpeg".as_ref(),
            self.ffmpeg.as_os_str(),
            "--ffprobe".as_ref(),
            self.ffprobe.as_os_str(),
        ];
        args.extend(extra.iter().map(OsStr::new));
        run_with_env(&args, env)
    }
}

/// Decodes a PNG into its size and pixels.
fn decode(bytes: &[u8]) -> (u32, u32, Vec<Srgb8>) {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buffer).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgb);
    buffer.truncate(info.buffer_size());
    let pixels = buffer
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[r, g, b]| Srgb8::new(r, g, b))
        .collect();
    (info.width, info.height, pixels)
}

/// Compares `bytes` with `tests/golden/<name>`, or rewrites the file when
/// `FRAMEPRINT_UPDATE_GOLDEN=1`.
fn assert_golden(name: &str, bytes: &[u8]) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(name);
    if std::env::var_os("FRAMEPRINT_UPDATE_GOLDEN").is_some_and(|v| v == "1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        eprintln!("updated {}", path.display());
        return;
    }
    let expected = std::fs::read(&path).unwrap_or_else(|err| {
        panic!(
            "cannot read {}: {err}; run with FRAMEPRINT_UPDATE_GOLDEN=1 to create it",
            path.display()
        )
    });
    assert!(
        bytes == expected.as_slice(),
        "{name} differs from the golden file ({} bytes vs {}); if the change is intended, rerun with FRAMEPRINT_UPDATE_GOLDEN=1",
        bytes.len(),
        expected.len()
    );
}

#[test]
fn red_then_blue_clip_gives_a_red_and_blue_barcode() {
    let Some(tools) = tools() else { return };
    let clip = tools.make_clip(
        "red-blue.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x90:r=24:d=1,format=gbrp",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=160x90:r=24:d=1,format=gbrp",
            "-filter_complex",
            "[0][1]concat=n=2:v=1",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "gbrp",
        ],
    );
    let (output, png) = tools.barcode(&clip, 8, 2, &[]);

    let (width, height, pixels) = decode(&png);
    assert_eq!((width, height), (8, 2));
    let red = Srgb8::new(255, 0, 0);
    let blue = Srgb8::new(0, 0, 255);
    let row = [red, red, red, red, blue, blue, blue, blue];
    assert_eq!(pixels, [row, row].concat());

    let out = stdout(&output);
    assert!(out.starts_with("Wrote "), "{out}");
    assert!(out.contains("8x2, 8 stripes"), "{out}");
    assert!(stderr(&output).contains("100%"), "{}", stderr(&output));
    assert_golden("red-blue-8x2.png", &png);
}

#[test]
fn test_pattern_barcode_matches_golden_file() {
    let Some(tools) = tools() else { return };
    // A moving test pattern in 4:2:0, so decoding, chroma conversion,
    // scaling and averaging all contribute to the colours.
    let clip = tools.make_clip(
        "testsrc.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:r=25:d=2",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let (_, png) = tools.barcode(&clip, 50, 4, &[]);
    let (width, height, pixels) = decode(&png);
    assert_eq!((width, height), (50, 4));
    // 2 s at 25 fps over 50 stripes: one frame per stripe, and the pattern
    // moves, so neighbouring stripes are not all the same colour.
    let first_row = &pixels[..50];
    assert!(first_row.windows(2).any(|pair| pair[0] != pair[1]));
    assert_golden("testsrc2-50x4.png", &png);
}

#[test]
fn quiet_hides_progress_but_keeps_the_summary() {
    let Some(tools) = tools() else { return };
    let clip = tools.make_clip(
        "quiet.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x90:r=24:d=1,format=gbrp",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "gbrp",
        ],
    );
    for flag in ["-q", "--quiet"] {
        let (output, png) = tools.barcode(&clip, 4, 1, &[flag]);
        assert_eq!(stderr(&output), "", "{flag}");
        assert!(stdout(&output).starts_with("Wrote "), "{flag}");
        let (_, _, pixels) = decode(&png);
        assert_eq!(pixels, [Srgb8::new(255, 0, 0); 4]);
    }
}

#[test]
fn verbose_says_what_is_done_on_stderr() {
    let Some(tools) = tools() else { return };
    let clip = tools.make_clip(
        "verbose.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x90:r=24:d=1,format=gbrp",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "gbrp",
        ],
    );
    let lines = |extra: &[&str], env: &[(&str, &str)]| {
        let output = tools.run_on_with_env(&clip, 4, 1, extra, env);
        assert!(output.status.success(), "{}", stderr(&output));
        assert!(stdout(&output).starts_with("Wrote "));
        stderr(&output)
    };

    // -v: each step, among the progress.
    let info = lines(&["-q", "-v"], &[]);
    assert!(info.starts_with("info: reading "), "{info}");
    assert!(
        info.contains("(full render, 4 stripes, average colours, crop auto)"),
        "{info}"
    );
    assert!(info.contains("\ninfo: done: 24 frames in "), "{info}");
    assert!(info.contains("\ninfo: saved "), "{info}");
    assert!(!info.contains("debug:"), "{info}");

    // -vv, or FRAMEPRINT_LOG without -v: the FFmpeg commands too.
    for debug in [
        lines(&["-q", "-vv"], &[]),
        lines(&["-q"], &[("FRAMEPRINT_LOG", "debug")]),
    ] {
        assert!(debug.contains("\ndebug: running "), "{debug}");
        assert!(debug.contains("\ninfo: done: "), "{debug}");
    }

    // Nothing by default.
    assert_eq!(lines(&["-q"], &[]), "");
}

/// 1 s of a 160x60 red picture with 15-pixel black bars above and below, in
/// lossless RGB so colours are exact.
fn letterboxed_red(tools: &Tools) -> PathBuf {
    tools.make_clip(
        "letterboxed-red.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x60:r=24:d=1,format=gbrp,pad=160:90:0:15:black",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "gbrp",
        ],
    )
}

#[test]
fn black_bars_are_cropped_automatically() {
    let Some(tools) = tools() else { return };
    let clip = letterboxed_red(&tools);
    let (output, png) = tools.barcode(&clip, 4, 1, &[]);
    assert_eq!(decode(&png).2, [Srgb8::new(255, 0, 0); 4]);
    let out = stdout(&output);
    assert!(out.contains("4 stripes, crop 160:60:0:15)"), "{out}");
}

#[test]
fn crop_off_keeps_the_bars_and_darkens_the_colour() {
    let Some(tools) = tools() else { return };
    let clip = letterboxed_red(&tools);
    let (output, png) = tools.barcode(&clip, 4, 1, &["--crop", "off"]);
    // 60 of 90 rows are red: linear 2/3 encodes to about 213, not 255.
    let pixels = decode(&png).2;
    assert!(
        pixels
            .iter()
            .all(|p| (205..=220).contains(&p.r) && p.g == 0 && p.b == 0),
        "{pixels:?}"
    );
    assert!(
        stdout(&output).contains(", no crop)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn manual_crop_is_used_as_given() {
    let Some(tools) = tools() else { return };
    let clip = letterboxed_red(&tools);
    let (output, png) = tools.barcode(&clip, 4, 1, &["--crop", "80:30:40:30"]);
    assert_eq!(decode(&png).2, [Srgb8::new(255, 0, 0); 4]);
    assert!(
        stdout(&output).contains("crop 80:30:40:30)"),
        "{}",
        stdout(&output)
    );
}

/// A lossless clip of four seconds: red, green (lime), blue, then white.
fn four_colours(tools: &Tools) -> PathBuf {
    let mut args = Vec::new();
    for colour in ["red", "lime", "blue", "white"] {
        args.extend([
            "-f".to_owned(),
            "lavfi".to_owned(),
            "-i".to_owned(),
            format!("color={colour}:s=160x90:r=24:d=1,format=gbrp"),
        ]);
    }
    args.extend(
        [
            "-filter_complex",
            "[0][1][2][3]concat=n=4:v=1",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "gbrp",
        ]
        .map(str::to_owned),
    );
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    tools.make_clip("four.mkv", &args)
}

#[test]
fn start_and_end_trim_the_video_exactly() {
    let Some(tools) = tools() else { return };
    let clip = four_colours(&tools);
    for quick in [false, true] {
        // Skip the first second and the last: green then blue.
        let mut extra = vec![
            "--start",
            "1s",
            "--end",
            "-1s",
            "--stripes",
            "2",
            "--crop",
            "off",
        ];
        if quick {
            extra.push("--quick");
        }
        let (output, files) = tools.outputs(&clip, &["trim.json"], &extra);
        let json: serde_json::Value = serde_json::from_slice(&files[0]).unwrap();
        assert_eq!(json["duration"], 2.0_f64, "quick {quick}");
        assert_eq!(json["trim"]["start"], 1.0_f64);
        assert_eq!(json["trim"]["end"], 3.0_f64);
        let stripes = json["stripes"].as_array().unwrap();
        let colours: Vec<&str> = stripes
            .iter()
            .map(|s| s["colour"].as_str().unwrap())
            .collect();
        assert_eq!(colours, ["#00ff00", "#0000ff"], "quick {quick}");
        assert_eq!(stripes[0]["start"], 1.0_f64);
        assert_eq!(stripes[1]["end"], 3.0_f64);
        assert!(
            stdout(&output).contains("2 stripes, 0:01 to 0:03, no crop"),
            "{}",
            stdout(&output)
        );
    }
    // From a clock time to past the end: the last two seconds.
    let (_, files) = tools.outputs(
        &clip,
        &["end.json"],
        &[
            "--start",
            "0:02",
            "--end",
            "1:00",
            "--stripes",
            "4",
            "--crop",
            "off",
        ],
    );
    let json: serde_json::Value = serde_json::from_slice(&files[0]).unwrap();
    let colours: Vec<&str> = json["stripes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["colour"].as_str().unwrap())
        .collect();
    assert_eq!(colours, ["#0000ff", "#0000ff", "#ffffff", "#ffffff"]);
    assert_eq!(json["trim"]["end"], 4.0_f64);
}

#[test]
fn a_quick_trim_keeps_its_own_timeline_between_keyframes() {
    let Some(tools) = tools() else { return };
    // Red for 4 s, then blue for 2 s, with keyframes only at 0 and 4 s, so
    // a quick render's seek lands on the red keyframe before the start.
    let clip = tools.make_clip(
        "keyframes.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=64x36:r=24:d=4",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=64x36:r=24:d=2",
            "-filter_complex",
            "[0][1]concat=n=2:v=1",
            "-c:v",
            "mpeg4",
            "-g",
            "1000",
            "-force_key_frames",
            "0,4",
        ],
    );
    let names = |json: &serde_json::Value| -> Vec<&'static str> {
        json["stripes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|stripe| {
                let [red, _, blue] = channels(stripe["colour"].as_str().unwrap());
                if red > blue { "red" } else { "blue" }
            })
            .collect()
    };
    // Mid-way between keyframes, exactly on one, and after the last: the
    // keyframe before the start shows only until the next one's time.
    for (start, stripes, expected) in [
        ("3s", "3", vec!["red", "blue", "blue"]),
        ("4s", "2", vec!["blue", "blue"]),
        ("5s", "1", vec!["blue"]),
    ] {
        for quick in [false, true] {
            let mut extra = vec!["--start", start, "--stripes", stripes, "--crop", "off"];
            if quick {
                extra.push("--quick");
            }
            let (_, files) = tools.outputs(&clip, &["keyframes.json"], &extra);
            let json: serde_json::Value = serde_json::from_slice(&files[0]).unwrap();
            assert_eq!(names(&json), expected, "from {start}, quick {quick}");
        }
    }
}

#[test]
fn a_trim_keeps_every_frame_before_its_end_and_none_at_it() {
    let Some(tools) = tools() else { return };
    // One frame a second: red at 0 s, blue at 1 s, lime at 2 s.
    let clip = tools.make_clip(
        "one-a-second.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=64x36:r=1:d=1",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=64x36:r=1:d=1",
            "-f",
            "lavfi",
            "-i",
            "color=lime:s=64x36:r=1:d=1",
            "-filter_complex",
            "[0][1][2]concat=n=3:v=1",
            "-c:v",
            "ffv1",
            "-r",
            "1",
        ],
    );
    // Named by the strongest channel: YUV moves the colours a little.
    let name = |colour: &str| {
        let [r, g, b] = channels(colour);
        if r > g.max(b) {
            "red"
        } else if g > b {
            "lime"
        } else {
            "blue"
        }
    };
    // With more stripes than frames, each frame's stripes show it: one
    // frame repeats, two split the stripes between them.
    for (start, end, expected) in [
        ("0", "1.25s", ["red", "red", "blue", "blue"]),
        ("0", "1.001s", ["red", "red", "blue", "blue"]),
        ("0", "1s", ["red"; 4]),
        ("1s", "2.5s", ["blue", "blue", "lime", "lime"]),
        ("1s", "2s", ["blue"; 4]),
    ] {
        let (_, files) = tools.outputs(
            &clip,
            &["one-a-second.json"],
            &[
                "--start",
                start,
                "--end",
                end,
                "--stripes",
                "4",
                "--crop",
                "off",
            ],
        );
        let json: serde_json::Value = serde_json::from_slice(&files[0]).unwrap();
        let colours: Vec<&str> = json["stripes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|stripe| name(stripe["colour"].as_str().unwrap()))
            .collect();
        assert_eq!(colours, expected, "from {start} to {end}");
    }
}

/// The red, green and blue of a `#rrggbb` colour.
fn channels(colour: &str) -> [u8; 3] {
    assert!(
        colour.len() == 7 && colour.starts_with('#'),
        "not #rrggbb: {colour}"
    );
    [1, 3, 5].map(|at| u8::from_str_radix(&colour[at..at + 2], 16).unwrap())
}

/// True when every channel of `colour` is above 0xf0: white, give or take
/// what lossy video does to it.
fn near_white(colour: &str) -> bool {
    channels(colour).iter().all(|&channel| channel > 0xf0)
}

#[test]
fn colours_are_compared_channel_by_channel() {
    assert_eq!(channels("#ff8001"), [0xff, 0x80, 0x01]);
    assert!(near_white("#ffffff"));
    assert!(near_white("#f1fef9"));
    // As text, pure red sorts after "#f0f0f0"; it is far from white.
    assert!("#ff0000" > "#f0f0f0");
    assert!(!near_white("#ff0000"));
    assert!(!near_white("#f0ffff"));
    assert!(!near_white("#ffff00"));
}

#[test]
fn bars_are_found_in_the_trimmed_part_only() {
    let Some(tools) = tools() else { return };
    let bars = serde_json::json!({"width": 64_u32, "height": 24_u32, "x": 0_u32, "y": 6_u32});
    // White filling the frame for 4 s, then letterboxed to 64×24 for 4 s,
    // with keyframes only where forced (none added at the change of
    // picture). With keyframes at 0, 3 and 6 s, a sample just after 4 s
    // seeks back to the full-frame keyframe at 3 s, outside the trimmed
    // part; with keyframes at 0 and 4 s, every sample's keyframe lies
    // exactly on the part's start.
    for (name, keyframes) in [("before.mkv", "0,3,6"), ("on-start.mkv", "0,4")] {
        let clip = tools.make_clip(
            name,
            &[
                "-f",
                "lavfi",
                "-i",
                "color=white:s=64x36:r=24:d=4",
                "-f",
                "lavfi",
                "-i",
                "color=white:s=64x24:r=24:d=4,pad=64:36:0:6",
                "-filter_complex",
                "[0][1]concat=n=2:v=1",
                "-c:v",
                "mpeg4",
                "-q:v",
                "2",
                "-g",
                "1000",
                "-sc_threshold",
                "1000000000",
                "-force_key_frames",
                keyframes,
            ],
        );
        let run = |extra: &[&str]| {
            let mut args = vec!["--stripes", "2"];
            args.extend(extra);
            let (_, files) = tools.outputs(&clip, &["letterboxed.json"], &args);
            let json: serde_json::Value = serde_json::from_slice(&files[0]).unwrap();
            let colours: Vec<String> = json["stripes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|stripe| stripe["colour"].as_str().unwrap().to_owned())
                .collect();
            (json["crop"].clone(), colours)
        };
        for quick in [&[][..], &["--quick"]] {
            let mut extra = vec!["--start", "4s"];
            extra.extend(quick);
            let (crop, colours) = run(&extra);
            assert_eq!(crop, bars, "{name}, quick: {quick:?}");
            for colour in &colours {
                assert!(near_white(colour), "{name}: {colour}, quick: {quick:?}");
            }
        }
        // The whole video still keeps the full frame its first half needs,
        // so the bars darken the second half.
        let (crop, colours) = run(&[]);
        assert_eq!(crop, serde_json::Value::Null, "{name}");
        assert!(
            channels(&colours[1]).iter().all(|&channel| channel < 0xe0),
            "{name}: {colours:?}"
        );
    }
}

#[test]
fn bars_are_found_in_a_trimmed_part_without_a_keyframe() {
    let Some(tools) = tools() else { return };
    // Letterboxed to 64×24 throughout, with its only keyframe at 0: the part
    // from 0.5 s to 1.5 s holds none, so detection must look at ordinary
    // frames there.
    let clip = tools.make_clip(
        "one-keyframe.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=white:s=64x24:r=24:d=4,pad=64:36:0:6",
            "-c:v",
            "mpeg4",
            "-q:v",
            "2",
            "-g",
            "1000",
            "-sc_threshold",
            "1000000000",
        ],
    );
    for quick in [&[][..], &["--quick"]] {
        let mut args = vec!["--stripes", "2", "--start", "0.5s", "--end", "1.5s"];
        args.extend(quick);
        let (_, files) = tools.outputs(&clip, &["trimmed.json"], &args);
        let json: serde_json::Value = serde_json::from_slice(&files[0]).unwrap();
        assert_eq!(
            json["crop"],
            serde_json::json!({"width": 64_u32, "height": 24_u32, "x": 0_u32, "y": 6_u32}),
            "quick: {quick:?}"
        );
        for stripe in json["stripes"].as_array().unwrap() {
            let colour = stripe["colour"].as_str().unwrap();
            assert!(near_white(colour), "{colour}, quick: {quick:?}");
        }
    }
}

#[test]
fn a_trim_that_leaves_nothing_is_an_error() {
    let Some(tools) = tools() else { return };
    let clip = four_colours(&tools);
    let output = tools.run_on(&clip, 4, 1, &["--start", "3s", "--end", "0:02"]);
    assert_eq!(output.status.code(), Some(1_i32));
    let err = stderr(&output);
    assert!(
        err.contains(
            "nothing is left of the 0:04 video from 0:03 to 0:02: the start must come before the end"
        ),
        "{err}"
    );
    assert!(!tools.dir.path().join("barcode.png").exists());
}

#[test]
fn manual_crop_outside_the_frame_is_an_error() {
    let Some(tools) = tools() else { return };
    let clip = letterboxed_red(&tools);
    let output = tools.run_on(&clip, 4, 1, &["--crop", "160:60:0:40"]);
    assert_eq!(output.status.code(), Some(1_i32));
    let err = stderr(&output);
    assert!(
        err.contains("crop 160:60:0:40 does not fit inside the 160×90 video"),
        "{err}"
    );
    assert!(!tools.dir.path().join("barcode.png").exists());
}

/// 2 s of a moving test pattern in 4:2:0 at 25 fps.
fn test_pattern(tools: &Tools) -> PathBuf {
    tools.make_clip(
        "testsrc-dominant.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:r=25:d=2",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "yuv420p",
        ],
    )
}

#[test]
fn dominant_method_keeps_pure_colours_pure() {
    let Some(tools) = tools() else { return };
    let clip = tools.make_clip(
        "red-blue-dominant.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x90:r=24:d=1,format=gbrp",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=160x90:r=24:d=1,format=gbrp",
            "-filter_complex",
            "[0][1]concat=n=2:v=1",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "gbrp",
        ],
    );
    let (_, png) = tools.barcode(&clip, 8, 2, &["--method", "dominant"]);
    let red = Srgb8::new(255, 0, 0);
    let blue = Srgb8::new(0, 0, 255);
    let row = [red, red, red, red, blue, blue, blue, blue];
    assert_eq!(decode(&png).2, [row, row].concat());
}

#[test]
fn dominant_barcode_matches_golden_file_and_differs_from_average() {
    let Some(tools) = tools() else { return };
    let clip = test_pattern(&tools);
    let (_, dominant) = tools.barcode(&clip, 50, 4, &["--method", "dominant"]);
    let (_, average) = tools.barcode(&clip, 50, 4, &["--method", "average"]);
    assert_ne!(decode(&dominant).2, decode(&average).2);
    assert_golden("testsrc2-dominant-50x4.png", &dominant);
}

#[test]
fn dominant_barcode_is_identical_on_every_run() {
    let Some(tools) = tools() else { return };
    let clip = test_pattern(&tools);
    let (_, first) = tools.barcode(&clip, 50, 4, &["--method", "dominant"]);
    let (_, second) = tools.barcode(&clip, 50, 4, &["--method", "dominant"]);
    assert!(first == second, "two runs gave different PNGs");
}

#[test]
fn dominant_barcode_is_identical_with_one_or_many_threads() {
    let Some(tools) = tools() else { return };
    let clip = test_pattern(&tools);
    let png = |threads: &str| {
        let output = tools.run_on_with_env(
            &clip,
            50,
            4,
            &["--method", "dominant"],
            &[("RAYON_NUM_THREADS", threads)],
        );
        assert!(output.status.success(), "{}", stderr(&output));
        std::fs::read(tools.dir.path().join("barcode.png")).unwrap()
    };
    let one = png("1");
    assert!(one == png("8"), "1 and 8 threads gave different PNGs");
}

#[test]
fn k_and_vibrance_change_the_dominant_colours() {
    let Some(tools) = tools() else { return };
    let clip = test_pattern(&tools);
    let (_, default) = tools.barcode(&clip, 50, 4, &["--method", "dominant"]);
    let (_, largest) = tools.barcode(&clip, 50, 4, &["--method", "dominant", "--vibrance", "0"]);
    let (_, three) = tools.barcode(&clip, 50, 4, &["--method", "dominant", "--k", "3"]);
    assert_ne!(decode(&default).2, decode(&largest).2);
    assert_ne!(decode(&default).2, decode(&three).2);
}

#[test]
fn k_without_dominant_is_a_usage_error() {
    let output = run(&["film.mkv", "-o", "out.png", "--k", "5"]);
    assert_eq!(output.status.code(), Some(2_i32));
    assert!(stderr(&output).contains("only apply to --method dominant"));
}

/// The pHYs pixels per metre of a PNG, if any.
fn pixels_per_metre(bytes: &[u8]) -> Option<u32> {
    let reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    reader.info().pixel_dims.map(|dims| dims.xppu)
}

/// 1 s red then 1 s blue, lossless RGB (every frame is a keyframe).
fn red_blue_lossless(tools: &Tools, name: &str) -> PathBuf {
    tools.make_clip(
        name,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x90:r=24:d=1,format=gbrp",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=160x90:r=24:d=1,format=gbrp",
            "-filter_complex",
            "[0][1]concat=n=2:v=1",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "gbrp",
        ],
    )
}

#[test]
fn quick_preview_gives_the_same_halves() {
    let Some(tools) = tools() else { return };
    let clip = red_blue_lossless(&tools, "quick.mkv");
    let (output, png) = tools.barcode(&clip, 8, 2, &["--quick"]);
    let red = Srgb8::new(255, 0, 0);
    let blue = Srgb8::new(0, 0, 255);
    let row = [red, red, red, red, blue, blue, blue, blue];
    assert_eq!(decode(&png).2, [row, row].concat());
    assert!(
        stdout(&output).contains(", quick preview)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn stripes_are_stretched_across_the_width() {
    let Some(tools) = tools() else { return };
    let clip = red_blue_lossless(&tools, "stripes.mkv");
    let (output, png) = tools.barcode(&clip, 8, 1, &["--stripes", "2"]);
    let red = Srgb8::new(255, 0, 0);
    let blue = Srgb8::new(0, 0, 255);
    assert_eq!(decode(&png).2, [red, red, red, red, blue, blue, blue, blue]);
    assert!(
        stdout(&output).contains("8x1, 2 stripes"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn print_preset_size_and_dpi() {
    let Some(tools) = tools() else { return };
    let clip = red_blue_lossless(&tools, "print.mkv");
    let png_path = tools.dir.path().join("a3.png");
    let output = run(&[
        clip.as_os_str(),
        "-o".as_ref(),
        png_path.as_os_str(),
        "--size".as_ref(),
        "a3".as_ref(),
        "--stripes".as_ref(),
        "8".as_ref(),
        "--quick".as_ref(),
        "--ffmpeg".as_ref(),
        tools.ffmpeg.as_os_str(),
        "--ffprobe".as_ref(),
        tools.ffprobe.as_os_str(),
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    let png = std::fs::read(&png_path).unwrap();
    let (width, height, _) = decode(&png);
    assert_eq!((width, height), (4961, 3508));
    assert_eq!(pixels_per_metre(&png), Some(11_811));
    assert!(
        stdout(&output).contains("4961x3508, 300 DPI, 8 stripes"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn dpi_option_marks_a_screen_size_and_none_by_default() {
    let Some(tools) = tools() else { return };
    let clip = red_blue_lossless(&tools, "dpi.mkv");
    let (_, plain) = tools.barcode(&clip, 8, 2, &[]);
    assert_eq!(pixels_per_metre(&plain), None);
    let (_, marked) = tools.barcode(&clip, 8, 2, &["--dpi", "150"]);
    assert_eq!(pixels_per_metre(&marked), Some(5906));
    assert_eq!(decode(&marked).2, decode(&plain).2);
}

impl Tools {
    /// Runs frameprint-cli on `input`, writing each of `names` in the
    /// temporary folder, and returns its output and each file's bytes.
    fn outputs(&self, input: &Path, names: &[&str], extra: &[&str]) -> (Output, Vec<Vec<u8>>) {
        let paths: Vec<PathBuf> = names
            .iter()
            .map(|name| self.dir.path().join(name))
            .collect();
        let mut args: Vec<&OsStr> = vec![input.as_os_str()];
        for path in &paths {
            args.push("-o".as_ref());
            args.push(path.as_os_str());
        }
        args.extend([
            OsStr::new("--ffmpeg"),
            self.ffmpeg.as_os_str(),
            OsStr::new("--ffprobe"),
            self.ffprobe.as_os_str(),
        ]);
        args.extend(extra.iter().map(OsStr::new));
        let output = run(&args);
        assert!(
            output.status.success(),
            "frameprint-cli failed: {}",
            stderr(&output)
        );
        let files = paths
            .iter()
            .map(|path| std::fs::read(path).unwrap())
            .collect();
        (output, files)
    }
}

/// Decodes an RGBA PNG into its size and pixels.
fn decode_rgba(bytes: &[u8]) -> (u32, u32, Vec<[u8; 4]>) {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buffer).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    buffer.truncate(info.buffer_size());
    (info.width, info.height, buffer.as_chunks::<4>().0.to_vec())
}

#[test]
fn one_decoding_writes_png_svg_and_json() {
    let Some(tools) = tools() else { return };
    let clip = red_blue_lossless(&tools, "red-blue.mkv");
    let (output, files) = tools.outputs(
        &clip,
        &["strip.png", "strip.svg", "stripes.json"],
        &["--size", "8x2", "--crop", "off"],
    );
    let red = Srgb8::new(255, 0, 0);
    let blue = Srgb8::new(0, 0, 255);
    let row = [red, red, red, red, blue, blue, blue, blue];
    assert_eq!(decode(&files[0]).2, [row, row].concat());
    assert_golden("red-blue-8x2.png", &files[0]);
    assert_golden("red-blue-8x2.svg", &files[1]);
    assert_golden("red-blue-8.json", &files[2]);

    let svg = String::from_utf8(files[1].clone()).unwrap();
    assert!(
        svg.contains("<rect x=\"0\" width=\"4\" height=\"1\" fill=\"#ff0000\"/>"),
        "{svg}"
    );
    assert!(
        svg.contains("<rect x=\"4\" width=\"4\" height=\"1\" fill=\"#0000ff\"/>"),
        "{svg}"
    );
    let json = String::from_utf8(files[2].clone()).unwrap();
    assert!(json.contains("\"input\": \"red-blue.mkv\","), "{json}");
    assert!(json.contains("\"duration\": 2.000,"), "{json}");
    assert!(
        json.contains("{\"start\": 1.750, \"end\": 2.000, \"colour\": \"#0000ff\""),
        "{json}"
    );

    let out = stdout(&output);
    let folder = tools.dir.path();
    let expected = format!(
        "Wrote {}, {}, {} (8x2, 8 stripes, no crop)",
        folder.join("strip.png").display(),
        folder.join("strip.svg").display(),
        folder.join("stripes.json").display()
    );
    assert_eq!(out.trim(), expected);
}

#[test]
fn wheel_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    let clip = red_blue_lossless(&tools, "wheel.mkv");
    let (output, files) = tools.outputs(
        &clip,
        &["wheel.png", "wheel.svg"],
        &[
            "--layout",
            "wheel",
            "--size",
            "24x24",
            "--stripes",
            "8",
            "--crop",
            "off",
        ],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (24, 24));
    let at = |x: usize, y: usize| pixels[y * 24 + x];
    // Red on the right half (the first second), blue on the left, clear
    // corners.
    assert_eq!(at(18, 12), [255, 0, 0, 255]);
    assert_eq!(at(5, 12), [0, 0, 255, 255]);
    assert_eq!(at(0, 0), [0, 0, 0, 0]);
    assert_eq!(at(23, 23), [0, 0, 0, 0]);
    assert_golden("red-blue-wheel-24.png", &files[0]);

    let svg = String::from_utf8(files[1].clone()).unwrap();
    // Red reaches under blue, blue reaches past 12 o'clock under red, and red
    // is drawn again exactly on top: red is visible on the right half only.
    let paths: Vec<&str> = svg.lines().filter(|l| l.starts_with("<path ")).collect();
    assert_eq!(
        paths,
        [
            "<path d=\"M12 0 A12 12 0 1 1 0 12 L12 12Z\" fill=\"#ff0000\"/>",
            "<path d=\"M12 24 A12 12 0 1 1 24 12 L12 12Z\" fill=\"#0000ff\"/>",
            "<path d=\"M12 0 A12 12 0 0 1 12 24 L12 12Z\" fill=\"#ff0000\"/>",
        ]
    );
    assert_golden("red-blue-wheel-24.svg", &files[1]);
    assert!(
        stdout(&output).contains("(wheel, 24x24, 8 stripes, no crop)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn test_pattern_wheel_and_json_match_golden_files() {
    let Some(tools) = tools() else { return };
    // Many different stripes and a hole, so anti-aliasing, merging and
    // number formatting are all exercised.
    let clip = test_pattern(&tools);
    let (_, files) = tools.outputs(
        &clip,
        &["pattern.png", "pattern.svg", "pattern.json"],
        &[
            "--layout",
            "wheel",
            "--hole",
            "30",
            "--size",
            "64x48",
            "--stripes",
            "50",
        ],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (64, 48));
    // The middle of the hole is clear; somewhere on the ring is opaque.
    assert_eq!(pixels[24 * 64 + 32], [0, 0, 0, 0]);
    assert_eq!(pixels[2 * 64 + 32][3], 255);
    assert_golden("testsrc2-wheel-64x48.png", &files[0]);
    assert_golden("testsrc2-wheel-64x48.svg", &files[1]);
    assert_golden("testsrc2-50.json", &files[2]);
}

#[test]
fn rings_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    let clip = red_blue_lossless(&tools, "rings.mkv");
    let (output, files) = tools.outputs(
        &clip,
        &["rings.png", "rings.svg"],
        &["--layout", "rings", "--size", "24x24", "--crop", "off"],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (24, 24));
    let at = |x: usize, y: usize| pixels[y * 24 + x];
    // The first second (red) in the middle, the last (blue) outside it,
    // clear corners.
    assert_eq!(at(12, 12), [255, 0, 0, 255]);
    assert_eq!(at(12, 8), [255, 0, 0, 255]);
    assert_eq!(at(12, 2), [0, 0, 255, 255]);
    assert_eq!(at(21, 12), [0, 0, 255, 255]);
    assert_eq!(at(0, 0), [0, 0, 0, 0]);
    assert_eq!(at(23, 23), [0, 0, 0, 0]);
    assert_golden("red-blue-rings-24.png", &files[0]);

    // One ring per pixel of radius by default: 12 stripes, so two discs,
    // blue drawn first and red on top.
    let svg = String::from_utf8(files[1].clone()).unwrap();
    let circles: Vec<&str> = svg.lines().filter(|l| l.starts_with("<circle ")).collect();
    assert_eq!(
        circles,
        [
            "<circle cx=\"12\" cy=\"12\" r=\"12\" fill=\"#0000ff\"/>",
            "<circle cx=\"12\" cy=\"12\" r=\"6\" fill=\"#ff0000\"/>",
        ]
    );
    assert!(
        svg.contains("12 stripes in rings from the centre outward"),
        "{svg}"
    );
    assert_golden("red-blue-rings-24.svg", &files[1]);
    assert!(
        stdout(&output).contains("(rings, 24x24, 12 stripes, no crop)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn inward_rings_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    let clip = red_blue_lossless(&tools, "rings-in.mkv");
    let (output, files) = tools.outputs(
        &clip,
        &["rings-in.png", "rings-in.svg"],
        &["--layout", "rings-in", "--size", "24x24", "--crop", "off"],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (24, 24));
    let at = |x: usize, y: usize| pixels[y * 24 + x];
    // The first second (red) outside, the last (blue) in the middle.
    assert_eq!(at(12, 12), [0, 0, 255, 255]);
    assert_eq!(at(12, 8), [0, 0, 255, 255]);
    assert_eq!(at(12, 2), [255, 0, 0, 255]);
    assert_eq!(at(0, 0), [0, 0, 0, 0]);
    assert_golden("red-blue-rings-in-24.png", &files[0]);

    let svg = String::from_utf8(files[1].clone()).unwrap();
    let circles: Vec<&str> = svg.lines().filter(|l| l.starts_with("<circle ")).collect();
    assert_eq!(
        circles,
        [
            "<circle cx=\"12\" cy=\"12\" r=\"12\" fill=\"#ff0000\"/>",
            "<circle cx=\"12\" cy=\"12\" r=\"6\" fill=\"#0000ff\"/>",
        ]
    );
    assert!(
        svg.contains("12 stripes in rings from the edge inward"),
        "{svg}"
    );
    assert_golden("red-blue-rings-in-24.svg", &files[1]);
    assert!(
        stdout(&output).contains("(rings-in, 24x24, 12 stripes, no crop)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn equal_area_rings_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    let clip = red_blue_lossless(&tools, "rings-area.mkv");
    let (output, files) = tools.outputs(
        &clip,
        &["rings-area.png", "rings-area.svg"],
        &[
            "--layout",
            "rings",
            "--ring-width",
            "area",
            "--size",
            "24x24",
            "--crop",
            "off",
        ],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (24, 24));
    let at = |x: usize, y: usize| pixels[y * 24 + x];
    // Red and blue each cover half the disc: the border is at 12·√½ ≈ 8.49
    // from the centre, not at 6, so red reaches 8 pixels out.
    assert_eq!(at(12, 12), [255, 0, 0, 255]);
    assert_eq!(at(12, 4), [255, 0, 0, 255]);
    assert_eq!(at(12, 2), [0, 0, 255, 255]);
    assert_eq!(at(0, 0), [0, 0, 0, 0]);
    assert_golden("red-blue-rings-area-24.png", &files[0]);

    let svg = String::from_utf8(files[1].clone()).unwrap();
    let circles: Vec<&str> = svg.lines().filter(|l| l.starts_with("<circle ")).collect();
    assert_eq!(
        circles,
        [
            "<circle cx=\"12\" cy=\"12\" r=\"12\" fill=\"#0000ff\"/>",
            "<circle cx=\"12\" cy=\"12\" r=\"8.485\" fill=\"#ff0000\"/>",
        ]
    );
    assert!(
        svg.contains("12 stripes in rings of equal area from the centre outward"),
        "{svg}"
    );
    assert_golden("red-blue-rings-area-24.svg", &files[1]);
    assert!(
        stdout(&output).contains("(rings, 24x24, 12 stripes, no crop)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn inward_equal_area_rings_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    let clip = red_blue_lossless(&tools, "rings-in-area.mkv");
    let (_, files) = tools.outputs(
        &clip,
        &["rings-in-area.png", "rings-in-area.svg"],
        &[
            "--layout",
            "rings-in",
            "--ring-width",
            "area",
            "--size",
            "24x24",
            "--crop",
            "off",
        ],
    );
    let (_, _, pixels) = decode_rgba(&files[0]);
    let at = |x: usize, y: usize| pixels[y * 24 + x];
    // The first second (red) outside, the last (blue) a disc of half the
    // area in the middle.
    assert_eq!(at(12, 12), [0, 0, 255, 255]);
    assert_eq!(at(12, 4), [0, 0, 255, 255]);
    assert_eq!(at(12, 2), [255, 0, 0, 255]);
    assert_golden("red-blue-rings-in-area-24.png", &files[0]);
    let svg = String::from_utf8(files[1].clone()).unwrap();
    assert!(
        svg.contains("<circle cx=\"12\" cy=\"12\" r=\"8.485\" fill=\"#0000ff\"/>"),
        "{svg}"
    );
    assert!(
        svg.contains("12 stripes in rings of equal area from the edge inward"),
        "{svg}"
    );
    assert_golden("red-blue-rings-in-area-24.svg", &files[1]);
}

#[test]
fn grid_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    // 2 seconds in rows of a second: red fills the first row, blue the
    // second. One stripe per pixel of row by default: 2 rows of 16.
    let clip = red_blue_lossless(&tools, "grid.mkv");
    let (output, files) = tools.outputs(
        &clip,
        &["grid.png", "grid.svg"],
        &[
            "--layout",
            "grid",
            "--row-length",
            "1s",
            "--size",
            "16x19",
            "--crop",
            "off",
        ],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (16, 19));
    let at = |x: usize, y: usize| pixels[y * 16 + x];
    // Rows 9 high, 10 apart: a 1-pixel gap at y = 9.
    assert_eq!(at(3, 4), [255, 0, 0, 255]);
    assert_eq!(at(12, 4), [255, 0, 0, 255]);
    assert_eq!(at(3, 9), [0, 0, 0, 0]);
    assert_eq!(at(3, 14), [0, 0, 255, 255]);
    assert_eq!(at(12, 14), [0, 0, 255, 255]);
    assert_golden("red-blue-grid-16x19.png", &files[0]);

    let svg = String::from_utf8(files[1].clone()).unwrap();
    let rects: Vec<&str> = svg.lines().filter(|l| l.starts_with("<rect ")).collect();
    assert_eq!(
        rects,
        [
            "<rect x=\"0\" y=\"0\" width=\"16\" height=\"9\" fill=\"#ff0000\"/>",
            "<rect x=\"0\" y=\"10\" width=\"16\" height=\"9\" fill=\"#0000ff\"/>",
        ]
    );
    assert!(
        svg.contains("32 stripes in a grid of 1-second rows"),
        "{svg}"
    );
    assert_golden("red-blue-grid-16x19.svg", &files[1]);
    assert!(
        stdout(&output).contains("(grid, 16x19, 32 stripes, no crop)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn test_pattern_grid_matches_golden_files() {
    let Some(tools) = tools() else { return };
    // 45 stripes of a 2-second film in rows of a second on an odd size:
    // borders fall inside pixels, and stripe 22 (0.978 s to 1.022 s) runs
    // on from the end of the first row to the start of the second.
    let clip = test_pattern(&tools);
    let (_, files) = tools.outputs(
        &clip,
        &["pattern.png", "pattern.svg"],
        &[
            "--layout",
            "grid",
            "--row-length",
            "1s",
            "--size",
            "61x47",
            "--stripes",
            "45",
        ],
    );
    let (width, height, _) = decode_rgba(&files[0]);
    assert_eq!((width, height), (61, 47));
    assert_golden("testsrc2-grid-61x47.png", &files[0]);
    assert_golden("testsrc2-grid-61x47.svg", &files[1]);
}

#[test]
fn spiral_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    // Many different stripes on few turns, so pieces, reaches and band
    // edges are all exercised.
    let clip = test_pattern(&tools);
    let (output, files) = tools.outputs(
        &clip,
        &["spiral.png", "spiral.svg"],
        &[
            "--layout",
            "spiral",
            "--turns",
            "3",
            "--size",
            "64x48",
            "--stripes",
            "50",
        ],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (64, 48));
    // Corners clear; the last coil straight down (radius 15.3–20.7 around
    // (32, 24), pitch 6) is opaque.
    assert_eq!(pixels[0], [0, 0, 0, 0]);
    assert_eq!(pixels[42 * 64 + 32][3], 255);
    assert_golden("testsrc2-spiral-64x48.png", &files[0]);
    let svg = String::from_utf8(files[1].clone()).unwrap();
    assert!(svg.contains("50 stripes in a spiral of 3 turns"), "{svg}");
    assert_golden("testsrc2-spiral-64x48.svg", &files[1]);
    assert!(
        stdout(&output).contains("(spiral, 64x48, 50 stripes"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn inward_squares_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    // A wide image: the frames are wide too. Half the shorter side gives
    // 12 stripes, the first second (red) the outer frames.
    let clip = red_blue_lossless(&tools, "squares-in.mkv");
    let (output, files) = tools.outputs(
        &clip,
        &["squares-in.png", "squares-in.svg"],
        &["--layout", "squares-in", "--size", "32x24", "--crop", "off"],
    );
    // Every pixel is covered, so the PNG has no alpha channel.
    let (width, height, pixels) = decode(&files[0]);
    assert_eq!((width, height), (32, 24));
    let at = |x: usize, y: usize| pixels[y * 32 + x];
    let (red, blue) = (Srgb8::new(255, 0, 0), Srgb8::new(0, 0, 255));
    // Blue fills the middle 16 x 12, red the frame around it.
    assert_eq!(at(16, 12), blue);
    assert_eq!(at(8, 6), blue);
    assert_eq!(at(23, 17), blue);
    assert_eq!(at(7, 12), red);
    assert_eq!(at(16, 5), red);
    assert_eq!(at(0, 0), red);
    assert_eq!(at(31, 23), red);
    assert_golden("red-blue-squares-in-32x24.png", &files[0]);

    let svg = String::from_utf8(files[1].clone()).unwrap();
    let rects: Vec<&str> = svg.lines().filter(|l| l.starts_with("<rect ")).collect();
    assert_eq!(
        rects,
        [
            "<rect x=\"0\" y=\"0\" width=\"32\" height=\"24\" fill=\"#ff0000\"/>",
            "<rect x=\"8\" y=\"6\" width=\"16\" height=\"12\" fill=\"#0000ff\"/>",
        ]
    );
    assert!(
        svg.contains("12 stripes in squares from the edge inward"),
        "{svg}"
    );
    assert_golden("red-blue-squares-in-32x24.svg", &files[1]);
    assert!(
        stdout(&output).contains("(squares-in, 32x24, 12 stripes, no crop)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn test_pattern_squares_match_golden_files() {
    let Some(tools) = tools() else { return };
    // More frames than pixels of the shorter half on an odd size, so thin
    // frames are mixed and borders fall inside pixels.
    let clip = test_pattern(&tools);
    let (_, files) = tools.outputs(
        &clip,
        &["pattern.png", "pattern.svg"],
        &["--layout", "squares", "--size", "61x47", "--stripes", "50"],
    );
    let (width, height, _) = decode(&files[0]);
    assert_eq!((width, height), (61, 47));
    assert_golden("testsrc2-squares-61x47.png", &files[0]);
    assert_golden("testsrc2-squares-61x47.svg", &files[1]);
}

#[test]
fn skyline_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    // Red, lime, blue and white: blue is the darkest, so at the floor (3% of
    // 100 pixels), white the brightest, so full height, and red and lime in
    // between by their lightness.
    let clip = four_colours(&tools);
    let (output, files) = tools.outputs(
        &clip,
        &["skyline.png", "skyline.svg"],
        &[
            "--layout",
            "skyline",
            "--size",
            "40x100",
            "--stripes",
            "4",
            "--crop",
            "off",
        ],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (40, 100));
    let at = |x: usize, y: usize| pixels[y * 40 + x];
    // The bottom row is every colour in turn, the top row only white.
    assert_eq!(at(5, 99), [255, 0, 0, 255]);
    assert_eq!(at(15, 99), [0, 255, 0, 255]);
    assert_eq!(at(25, 99), [0, 0, 255, 255]);
    assert_eq!(at(35, 99), [255, 255, 255, 255]);
    assert_eq!(at(35, 0), [255, 255, 255, 255]);
    for x in [5, 15, 25] {
        assert_eq!(at(x, 0)[3], 0, "{x}");
    }
    // Lime is taller than red, red taller than blue.
    let top = |x: usize| (0..100).find(|&y| at(x, y)[3] > 0).unwrap();
    assert!(
        top(15) < top(5) && top(5) < top(25),
        "{} {} {}",
        top(15),
        top(5),
        top(25)
    );
    assert_golden("four-colours-skyline-40x100.png", &files[0]);

    let svg = String::from_utf8(files[1].clone()).unwrap();
    assert!(
        svg.contains(
            "4 stripes in a skyline, heights scaled to the film's lightness (0.45 to 1.00)"
        ),
        "{svg}"
    );
    assert_eq!(svg.lines().filter(|l| l.starts_with("<rect ")).count(), 4);
    assert!(
        svg.contains("<rect x=\"2\" y=\"97\" width=\"1\" height=\"3\" fill=\"#0000ff\"/>"),
        "{svg}"
    );
    assert_golden("four-colours-skyline-40x100.svg", &files[1]);
    assert!(
        stdout(&output).contains("(skyline, 40x100, 4 stripes, no crop)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn vertical_strip_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    // A size in pixels is used as given: 6 wide, 20 tall, red, lime, blue
    // and white from the top, five rows each.
    let clip = four_colours(&tools);
    let (output, files) = tools.outputs(
        &clip,
        &["vertical.png", "vertical.svg"],
        &[
            "--layout",
            "strip-vertical",
            "--size",
            "6x20",
            "--stripes",
            "4",
            "--crop",
            "off",
        ],
    );
    let (width, height, pixels) = decode(&files[0]);
    assert_eq!((width, height), (6, 20));
    let rows: Vec<Srgb8> = (0..20).map(|y| pixels[y * 6 + 3]).collect();
    let [red, lime, blue, white] = [(255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 255)]
        .map(|(r, g, b)| Srgb8::new(r, g, b));
    assert_eq!(rows, [[red; 5], [lime; 5], [blue; 5], [white; 5]].concat());
    assert_golden("four-colours-strip-vertical-6x20.png", &files[0]);

    let svg = String::from_utf8(files[1].clone()).unwrap();
    assert!(
        svg.contains("width=\"6\" height=\"20\" viewBox=\"0 0 1 4\""),
        "{svg}"
    );
    assert!(
        svg.contains("4 stripes in a vertical strip, top to bottom"),
        "{svg}"
    );
    assert_golden("four-colours-strip-vertical-6x20.svg", &files[1]);
    assert!(
        stdout(&output).contains("(strip-vertical, 6x20, 4 stripes, no crop)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn sunburst_png_and_svg_match_golden_files() {
    let Some(tools) = tools() else { return };
    // Red, lime, blue and white, a quarter turn each clockwise from 12
    // o'clock. The hole has a radius of 6 and the rim 30: white (the
    // brightest, top left) reaches the rim, lime (bottom right) 24.3, red
    // (top right) 14.2, and blue (the darkest, bottom left) only 6.72, under
    // a pixel past the hole.
    let clip = four_colours(&tools);
    let (output, files) = tools.outputs(
        &clip,
        &["sunburst.png", "sunburst.svg"],
        &[
            "--layout",
            "sunburst",
            "--size",
            "60x60",
            "--stripes",
            "4",
            "--crop",
            "off",
        ],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (60, 60));
    let at = |x: usize, y: usize| pixels[y * 60 + x];
    // Pixels about 20 from the centre, in the middle of each quarter.
    assert_eq!(at(10, 10), [255, 255, 255, 255], "white");
    assert_eq!(at(44, 44), [0, 255, 0, 255], "lime");
    assert_eq!(at(44, 15)[3], 0, "past red's tip");
    assert_eq!(at(39, 20), [255, 0, 0, 255], "red, nearer the middle");
    assert_eq!(at(20, 40)[3], 0, "past blue's tip");
    let blue = at(25, 34);
    assert!(blue[2] == 255 && blue[3] > 0 && blue[3] < 255, "{blue:?}");
    assert_eq!(at(30, 30)[3], 0, "the hole");
    assert_eq!(at(0, 0)[3], 0, "outside the rim");
    assert_golden("four-colours-sunburst-60x60.png", &files[0]);

    let svg = String::from_utf8(files[1].clone()).unwrap();
    assert!(
        svg.contains(
            "4 stripes in a sunburst with a 20% hole, heights scaled to the film's lightness (0.45 to 1.00)"
        ),
        "{svg}"
    );
    assert_golden("four-colours-sunburst-60x60.svg", &files[1]);
    assert!(
        stdout(&output).contains("(sunburst, 60x60, 4 stripes, no crop)"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn test_pattern_waveform_matches_golden_files() {
    let Some(tools) = tools() else { return };
    // More stripes than pixels on an odd size, so bars are mixed and their
    // tops fall inside pixels.
    let clip = test_pattern(&tools);
    let (_, files) = tools.outputs(
        &clip,
        &["pattern.png", "pattern.svg"],
        &["--layout", "waveform", "--size", "61x47", "--stripes", "80"],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (61, 47));
    // The middle row is covered all along; the bars are mirrored.
    assert!((0..61).all(|x| pixels[23 * 61 + x][3] == 255));
    for x in 0..61 {
        assert_eq!(pixels[x][3], pixels[46 * 61 + x][3], "{x}");
    }
    assert_golden("testsrc2-waveform-61x47.png", &files[0]);
    assert_golden("testsrc2-waveform-61x47.svg", &files[1]);
}

#[test]
fn test_pattern_rings_match_golden_files() {
    let Some(tools) = tools() else { return };
    // More rings than pixels of radius, so thin rings are mixed.
    let clip = test_pattern(&tools);
    let (_, files) = tools.outputs(
        &clip,
        &["pattern.png", "pattern.svg"],
        &["--layout", "rings", "--size", "64x48", "--stripes", "50"],
    );
    let (width, height, pixels) = decode_rgba(&files[0]);
    assert_eq!((width, height), (64, 48));
    assert_eq!(pixels[24 * 64 + 32][3], 255);
    assert_eq!(pixels[0], [0, 0, 0, 0]);
    assert_golden("testsrc2-rings-64x48.png", &files[0]);
    assert_golden("testsrc2-rings-64x48.svg", &files[1]);
}

#[test]
fn a_wheel_is_the_same_with_one_or_many_threads() {
    let Some(tools) = tools() else { return };
    let clip = test_pattern(&tools);
    let wheel = |threads: &str| {
        let png = tools.dir.path().join(format!("threads-{threads}.png"));
        let output = run_with_env(
            &[
                clip.as_os_str(),
                "-o".as_ref(),
                png.as_os_str(),
                "--layout".as_ref(),
                "wheel".as_ref(),
                "--size".as_ref(),
                "200x200".as_ref(),
                "--ffmpeg".as_ref(),
                tools.ffmpeg.as_os_str(),
                "--ffprobe".as_ref(),
                tools.ffprobe.as_os_str(),
            ],
            &[("RAYON_NUM_THREADS", threads)],
        );
        assert!(output.status.success(), "{}", stderr(&output));
        std::fs::read(&png).unwrap()
    };
    assert_eq!(wheel("1"), wheel("8"));
}

#[test]
fn unknown_output_formats_are_a_usage_error_before_any_decoding() {
    let dir = TempDir::new().unwrap();
    let output = run(&[
        dir.path().join("missing.mkv").into_os_string(),
        OsString::from("-o"),
        dir.path().join("out.png").into_os_string(),
        OsString::from("-o"),
        dir.path().join("out.jpg").into_os_string(),
        OsString::from("--ffmpeg"),
        dir.path().join("no-ffmpeg").into_os_string(),
    ]);
    assert_eq!(output.status.code(), Some(2_i32));
    let err = stderr(&output);
    assert!(err.contains("out.jpg"), "{err}");
    assert!(err.contains("use a .png, .svg or .json file"), "{err}");
    assert!(!dir.path().join("out.png").exists());
}

//! Probes and decodes small clips generated with the FFmpeg sidecars from
//! `cargo xtask fetch-ffmpeg`.
//!
//! When the sidecars are not installed the tests are skipped, unless
//! `FRAMEPRINT_REQUIRE_FFMPEG=1` is set (as in CI), in which case they fail.
//!
//! Colour sources are forced to `gbrp` (planar RGB) so the clips are exact:
//! otherwise filters such as `concat` may pick a YUV format and shift colours.

#![expect(
    clippy::unwrap_used,
    clippy::default_numeric_fallback,
    reason = "test setup helpers: a failed setup must fail the test"
)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use frameprint_core::colour::{LinearMean, Srgb8};
use frameprint_core::ffmpeg::{TARGET_TRIPLE, Tool};
use frameprint_core::video::{
    ChunkPlan, Clock, Crop, Error, Frame, FrameRequest, Part, Rational, VideoInfo, detect_crop,
    probe, read_frames,
};
use tempfile::TempDir;

const RED: Srgb8 = Srgb8::new(255, 0, 0);
const BLUE: Srgb8 = Srgb8::new(0, 0, 255);
const BLACK: Srgb8 = Srgb8::new(0, 0, 0);

struct Tools {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    dir: TempDir,
}

/// The installed sidecars and a temporary folder for clips, or `None` (test
/// skipped) when FFmpeg is not installed.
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
    fn make_clip(&self, name: &str, args: &[&str]) -> PathBuf {
        let path = self.dir.path().join(name);
        let mut output = OsString::from("file:");
        output.push(&path);
        let result = Command::new(&self.ffmpeg)
            .args(["-v", "error", "-y"])
            .args(args)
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

    /// 1 s of red then 1 s of blue, 160×90 at 24 fps, lossless RGB.
    fn red_then_blue(&self, name: &str) -> PathBuf {
        self.make_clip(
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

    fn frames(&self, request: &FrameRequest) -> Vec<Frame> {
        read_frames(&self.ffmpeg, request)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }
}

fn request(input: &Path, info: &VideoInfo, width: u32, height: u32) -> FrameRequest {
    FrameRequest {
        input: input.to_path_buf(),
        width,
        height,
        frame_rate: info.frame_rate,
        crop: None,
        start_ms: None,
        frame_limit: None,
        keyframes_only: None,
        within: None,
    }
}

fn assert_all(frame: &Frame, colour: Srgb8) {
    for pixel in frame.pixels() {
        assert_eq!(pixel, colour, "frame {}", frame.index());
    }
}

#[test]
fn probes_and_reads_a_lossless_clip_frame_by_frame() {
    let Some(tools) = tools() else { return };
    let clip = tools.red_then_blue("red-blue.mkv");

    let info = probe(&tools.ffprobe, &clip).unwrap();
    assert_eq!((info.width, info.height), (160, 90));
    assert_eq!(info.frame_rate, Rational { num: 24, den: 1 });
    assert!((info.duration - 2.0).abs() < 1e-9, "{}", info.duration);
    assert_eq!(info.expected_frames(), 48);

    let frames = tools.frames(&request(&clip, &info, 16, 9));
    assert_eq!(frames.len(), 48);
    for (index, frame) in (0_u64..).zip(&frames) {
        assert_eq!(frame.index(), index);
        assert_eq!((frame.width(), frame.height()), (16, 9));
        assert_eq!(frame.as_bytes().len(), 16 * 9 * 3);
    }
    assert_all(&frames[0], RED);
    assert_all(&frames[23], RED);
    assert_all(&frames[24], BLUE);
    assert_all(&frames[47], BLUE);
}

#[test]
fn chunking_by_time_gives_one_colour_per_half() {
    let Some(tools) = tools() else { return };
    let clip = tools.red_then_blue("halves.mkv");
    let info = probe(&tools.ffprobe, &clip).unwrap();
    let plan = ChunkPlan::new(2, info.expected_frames()).unwrap();

    let mut means = [LinearMean::new(), LinearMean::new()];
    for frame in read_frames(&tools.ffmpeg, &request(&clip, &info, 8, 4)).unwrap() {
        let frame = frame.unwrap();
        let stripe = usize::try_from(plan.stripe_of(frame.index())).unwrap();
        for pixel in frame.pixels() {
            means[stripe].add_srgb8(pixel);
        }
    }
    assert_eq!(means[0].mean().unwrap().to_srgb8(), RED);
    assert_eq!(means[1].mean().unwrap().to_srgb8(), BLUE);
    assert_eq!(means[0].count(), 24 * 8 * 4);
}

#[test]
fn crop_removes_letterbox_bars() {
    let Some(tools) = tools() else { return };
    // A 160×60 red picture with 15-pixel black bars above and below.
    let clip = tools.make_clip(
        "letterbox.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x60:r=24:d=0.5,format=gbrp,pad=160:90:0:15:black",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "gbrp",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    assert_eq!((info.width, info.height), (160, 90));

    // Unscaled: the first and last rows are bars.
    let full = tools.frames(&request(&clip, &info, 160, 90));
    let first = &full[0];
    assert!(first.row(0).unwrap().all(|p| p == BLACK));
    assert!(first.row(14).unwrap().all(|p| p == BLACK));
    assert!(first.row(15).unwrap().all(|p| p == RED));
    assert!(first.row(89).unwrap().all(|p| p == BLACK));

    let cropped = FrameRequest {
        crop: Some(Crop {
            width: 160,
            height: 60,
            x: 0,
            y: 15,
        }),
        ..request(&clip, &info, 16, 6)
    };
    for frame in tools.frames(&cropped) {
        assert_all(&frame, RED);
    }
}

/// True if every channel differs by at most `tolerance`.
fn near(a: Srgb8, b: Srgb8, tolerance: u8) -> bool {
    a.r.abs_diff(b.r) <= tolerance
        && a.g.abs_diff(b.g) <= tolerance
        && a.b.abs_diff(b.b) <= tolerance
}

#[test]
fn crop_at_an_odd_row_is_exact_on_subsampled_video() {
    let Some(tools) = tools() else { return };
    // 4:2:0 video: chroma is stored for pairs of rows, so FFmpeg's default
    // crop would round row 15 down to row 14 and keep a bar row.
    let clip = tools.make_clip(
        "letterbox-420.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x60:r=24:d=0.5,format=gbrp,pad=160:90:0:15:black,format=yuv420p",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    let source = &tools.frames(&request(&clip, &info, 160, 90))[0];
    let cropped_request = FrameRequest {
        crop: Some(Crop {
            width: 160,
            height: 60,
            x: 0,
            y: 15,
        }),
        ..request(&clip, &info, 160, 60)
    };
    let cropped = &tools.frames(&cropped_request)[0];

    let row = |frame: &Frame, y: u32| -> Vec<Srgb8> { frame.row(y).unwrap().collect() };
    let red_gap = |a: Srgb8, b: Srgb8| a.r.abs_diff(b.r);

    // At the edges, 4:2:0 chroma is shared by row pairs, so an odd crop cannot
    // reproduce the edge row exactly. What matters is which source row the
    // crop starts and ends on: the edge rows must be closer to source rows 15
    // and 74 than to the bar rows 14 and 75 (a crop rounded to row 14 would
    // match row 14 exactly).
    let (first, last) = (row(cropped, 0)[0], row(cropped, 59)[0]);
    assert!(red_gap(row(source, 14)[0], row(source, 15)[0]) > 20);
    assert!(
        red_gap(first, row(source, 15)[0]) < red_gap(first, row(source, 14)[0]),
        "cropped row 0 is {first}: nearer the bar row 14 ({}) than row 15 ({})",
        row(source, 14)[0],
        row(source, 15)[0]
    );
    assert!(
        red_gap(last, row(source, 74)[0]) < red_gap(last, row(source, 75)[0]),
        "cropped row 59 is {last}: nearer the bar row 75 ({}) than row 74 ({})",
        row(source, 75)[0],
        row(source, 74)[0]
    );
    // Away from the edges (where the shifted chroma pairing reaches two rows
    // in) every row matches its source row, within 4:2:0 rounding.
    for cropped_y in 3..=56 {
        for (got, want) in row(cropped, cropped_y)
            .into_iter()
            .zip(row(source, cropped_y + 15))
        {
            assert!(
                near(got, want, 4),
                "cropped row {cropped_y} is {got}, source row {} is {want}",
                cropped_y + 15
            );
        }
    }
}

#[test]
fn reads_a_lossy_mp4_at_ntsc_frame_rate() {
    let Some(tools) = tools() else { return };
    let clip = tools.make_clip(
        "green.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=green:s=160x90:r=30000/1001:d=1",
            "-c:v",
            "mpeg4",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    assert_eq!(
        info.frame_rate,
        Rational {
            num: 30000,
            den: 1001
        }
    );
    assert_eq!(info.frame_count, Some(30));
    assert_eq!(info.expected_frames(), 30);

    let frames = tools.frames(&request(&clip, &info, 8, 4));
    assert_eq!(frames.len(), 30);
    // FFmpeg's "green" is #008000; lossy YUV coding moves it a little.
    for pixel in frames[15].pixels() {
        assert!(pixel.r <= 3 && pixel.b <= 3, "{pixel}");
        assert!((125..=131).contains(&pixel.g), "{pixel}");
    }
}

#[test]
fn constant_output_rate_drops_frames_evenly() {
    let Some(tools) = tools() else { return };
    let clip = tools.red_then_blue("rate.mkv");
    let info = probe(&tools.ffprobe, &clip).unwrap();
    let half_rate = FrameRequest {
        frame_rate: Rational { num: 12, den: 1 },
        ..request(&clip, &info, 4, 2)
    };
    let frames = tools.frames(&half_rate);
    assert_eq!(frames.len(), 24);
    assert_all(&frames[11], RED);
    assert_all(&frames[12], BLUE);
}

#[test]
fn file_names_that_look_like_options_or_urls_are_read_as_files() {
    let Some(tools) = tools() else { return };
    let clip = tools.red_then_blue("-odd name ü.mkv");
    let info = probe(&tools.ffprobe, &clip).unwrap();
    assert_eq!(info.expected_frames(), 48);
    assert_eq!(tools.frames(&request(&clip, &info, 2, 2)).len(), 48);
}

#[test]
fn a_file_that_is_not_a_video_is_reported() {
    let Some(tools) = tools() else { return };
    let text = tools.dir.path().join("notes.txt");
    std::fs::write(&text, "not a video").unwrap();

    let err = probe(&tools.ffprobe, &text).unwrap_err();
    match &err {
        Error::Failed { tool, message, .. } => {
            assert_eq!(*tool, Tool::Ffprobe);
            assert_ne!(message, "");
        }
        other => panic!("unexpected {other:?}"),
    }

    let request = FrameRequest {
        input: text,
        width: 4,
        height: 2,
        frame_rate: Rational { num: 24, den: 1 },
        crop: None,
        start_ms: None,
        frame_limit: None,
        keyframes_only: None,
        within: None,
    };
    let results: Vec<_> = read_frames(&tools.ffmpeg, &request).unwrap().collect();
    assert_eq!(results.len(), 1);
    match &results[0] {
        Err(Error::Failed { tool, message, .. }) => {
            assert_eq!(*tool, Tool::Ffmpeg);
            assert_ne!(message, "");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn a_missing_file_is_reported() {
    let Some(tools) = tools() else { return };
    let missing = tools.dir.path().join("missing.mkv");
    assert!(matches!(
        probe(&tools.ffprobe, &missing),
        Err(Error::Failed { .. })
    ));
}

#[test]
fn stopping_early_ends_ffmpeg() {
    let Some(tools) = tools() else { return };
    let clip = tools.red_then_blue("stop.mkv");
    let info = probe(&tools.ffprobe, &clip).unwrap();
    // Unscaled frames fill the pipe quickly; dropping the reader after a few
    // must stop ffmpeg instead of hanging.
    let mut frames = read_frames(&tools.ffmpeg, &request(&clip, &info, 160, 90)).unwrap();
    for _ in 0..3 {
        frames.next().unwrap().unwrap();
    }
    drop(frames);
}

#[test]
fn decoding_twice_gives_identical_bytes() {
    let Some(tools) = tools() else { return };
    let clip = tools.make_clip(
        "noise.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:r=25:d=1",
            "-c:v",
            "mpeg4",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    let decode = || -> Vec<u8> {
        tools
            .frames(&request(&clip, &info, 64, 36))
            .iter()
            .flat_map(|frame| frame.as_bytes().to_vec())
            .collect()
    };
    let first = decode();
    assert_eq!(first.len(), 25 * 64 * 36 * 3);
    assert!(first == decode(), "two decodes of the same clip differ");
}

/// Runs crop detection on a clip made with `filter` (a lavfi source chain),
/// encoded as 4:2:0 FFV1.
fn detect(tools: &Tools, name: &str, filter: &str) -> Option<Crop> {
    let clip = tools.make_clip(
        name,
        &[
            "-f", "lavfi", "-i", filter, "-c:v", "ffv1", "-pix_fmt", "yuv420p",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    detect_crop(&tools.ffmpeg, &clip, &info, None).unwrap()
}

#[test]
fn detects_a_letterbox() {
    let Some(tools) = tools() else { return };
    // A 320x136 picture (about 2.35:1) with 22-pixel bars in a 16:9 frame.
    let found = detect(
        &tools,
        "letterbox-detect.mkv",
        "testsrc2=s=320x136:r=24:d=4,pad=320:180:0:22:black",
    );
    assert_eq!(
        found,
        Some(Crop {
            width: 320,
            height: 136,
            x: 0,
            y: 22
        })
    );
}

#[test]
fn detects_a_pillarbox() {
    let Some(tools) = tools() else { return };
    // 4:3 picture in a 16:9 frame.
    let found = detect(
        &tools,
        "pillarbox-detect.mkv",
        "testsrc2=s=240x180:r=24:d=4,pad=320:180:40:0:black",
    );
    assert_eq!(
        found,
        Some(Crop {
            width: 240,
            height: 180,
            x: 40,
            y: 0
        })
    );
}

#[test]
fn a_full_frame_picture_needs_no_crop() {
    let Some(tools) = tools() else { return };
    assert_eq!(
        detect(&tools, "full-detect.mkv", "testsrc2=s=320x180:r=24:d=4"),
        None
    );
}

#[test]
fn an_all_black_video_needs_no_crop() {
    let Some(tools) = tools() else { return };
    assert_eq!(
        detect(&tools, "black-detect.mkv", "color=black:s=320x180:r=24:d=4"),
        None
    );
}

#[test]
fn dark_scenes_do_not_shrink_the_crop() {
    let Some(tools) = tools() else { return };
    // 4 s of black, then 4 s of letterboxed picture: the black samples find
    // nothing, the picture samples find the real box.
    let clip = tools.make_clip(
        "dark-then-letterbox.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=320x180:r=24:d=4,format=yuv420p",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x136:r=24:d=4,pad=320:180:0:22:black,format=yuv420p",
            "-filter_complex",
            "[0][1]concat=n=2:v=1",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    assert_eq!(
        detect_crop(&tools.ffmpeg, &clip, &info, None).unwrap(),
        Some(Crop {
            width: 320,
            height: 136,
            x: 0,
            y: 22
        })
    );
}

#[test]
fn rotated_videos_use_the_stored_orientation_throughout() {
    use frameprint_core::barcode;

    let Some(tools) = tools() else { return };
    // A pillarboxed clip, and the same stream flagged to be shown rotated by
    // 90 degrees (as phone recordings often are).
    let upright = tools.make_clip(
        "pillarbox-upright.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=240x180:r=24:d=4,pad=320:180:40:0:black",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let source = format!("file:{}", upright.display());
    let rotated = tools.make_clip(
        "pillarbox-rotated.mkv",
        &["-display_rotation:v:0", "90", "-i", &source, "-c", "copy"],
    );

    let barcode_tools = barcode::Tools {
        ffmpeg: tools.ffmpeg.clone(),
        ffprobe: tools.ffprobe.clone(),
    };
    let make = |clip: &Path| {
        barcode::compute(
            &barcode_tools,
            clip,
            &barcode::Options::new(12),
            &mut |_| {},
        )
        .unwrap()
    };
    let (straight, turned) = (make(&upright), make(&rotated));
    let expected_crop = Crop {
        width: 240,
        height: 180,
        x: 40,
        y: 0,
    };
    assert_eq!(straight.crop, Some(expected_crop));
    assert_eq!(turned.crop, Some(expected_crop));
    assert_eq!(turned.colours, straight.colours);
}

/// 1 s of red then 1 s of blue at 24 fps, MPEG-4 with a keyframe every
/// `gop` frames and no extra keyframe at the cut.
fn red_blue_mpeg4(tools: &Tools, name: &str, gop: &str) -> PathBuf {
    tools.make_clip(
        name,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x90:r=24:d=1",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=160x90:r=24:d=1",
            "-filter_complex",
            "[0][1]concat=n=2:v=1",
            "-c:v",
            "mpeg4",
            "-g",
            gop,
            "-sc_threshold",
            "1000000000",
            "-pix_fmt",
            "yuv420p",
        ],
    )
}

/// Runs the barcode in `mode` and returns the colours and how many frames
/// were decoded.
fn barcode_in(
    tools: &Tools,
    clip: &Path,
    mode: frameprint_core::barcode::Mode,
) -> (Vec<Srgb8>, u64) {
    use frameprint_core::barcode::{self, Options};
    let barcode_tools = barcode::Tools {
        ffmpeg: tools.ffmpeg.clone(),
        ffprobe: tools.ffprobe.clone(),
    };
    let options = Options {
        mode,
        ..Options::new(8)
    };
    let mut frames = 0;
    let result = barcode::compute(&barcode_tools, clip, &options, &mut |progress| {
        frames = progress.frames_done;
    })
    .unwrap();
    (result.colours, frames)
}

#[test]
fn a_trimmed_part_shows_every_frame_on_screen_during_it() {
    use frameprint_core::barcode::{self, CropMode, Options};
    use frameprint_core::trim::{TimePoint, Trim};
    let Some(tools) = tools() else { return };
    // One frame a second, ending at 4 s: red at 0 s, blue at 1 s, lime at
    // 2 s, white at 3 s.
    let clip = tools.make_clip(
        "four-seconds.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=16x9:r=1:d=4,format=gbrp,geq=\
             r='255*(lt(T,1)+gte(T,3))':\
             g='255*gte(T,2)':\
             b='255*(gte(T,1)*lt(T,2)+gte(T,3))'",
            "-c:v",
            "ffv1",
        ],
    );
    assert_eq!(probe(&tools.ffprobe, &clip).unwrap().expected_frames(), 4);
    let barcode_tools = barcode::Tools {
        ffmpeg: tools.ffmpeg.clone(),
        ffprobe: tools.ffprobe.clone(),
    };
    let lime = Srgb8::new(0, 255, 0);
    let white = Srgb8::new(255, 255, 255);
    // Each part runs to the end of the file, and its frame n shows what is
    // on screen n seconds after its start, to the nearest frame.
    for (start, colours) in [
        // 3.25 s left: frames at 0, 1, 2 and 3 s of the part. The file ends
        // a quarter of a frame after the last one starts; the fps filter
        // would round that down and drop it.
        (750, vec![BLUE, lime, white, white]),
        // Red is still on screen at the start; an exact seek would drop it.
        (250, vec![RED, BLUE, lime, white]),
        (1000, vec![BLUE, lime, white]),
        // Starting inside the last frame: it is all there is, and an exact
        // seek would drop it, leaving no frames at all.
        (3250, vec![white]),
        (3500, vec![white]),
    ] {
        let frames = u64::try_from(colours.len()).unwrap();
        let options = Options {
            crop: CropMode::Off,
            trim: Trim {
                start: Some(TimePoint::FromStart(start)),
                end: None,
            },
            ..Options::new(u32::try_from(colours.len()).unwrap())
        };
        let (mut done, mut expected) = (0, 0);
        let barcode = barcode::compute(&barcode_tools, &clip, &options, &mut |progress| {
            (done, expected) = (progress.frames_done, progress.frames_expected);
        })
        .unwrap_or_else(|err| panic!("from {start} ms: {err}"));
        assert_eq!((done, expected), (frames, frames), "from {start} ms");
        assert_eq!(barcode.colours, colours, "from {start} ms");
    }
}

#[test]
fn no_frame_from_after_a_trimmed_part_s_end_is_shown() {
    use frameprint_core::barcode::{self, CropMode, Mode, Options};
    use frameprint_core::trim::{TimePoint, Trim};
    let Some(tools) = tools() else { return };
    // One frame a second: red at 0 s, blue at 1 s, lime at 2 s, white at
    // 3 s, each a keyframe.
    let clip = tools.make_clip(
        "four-seconds-to-trim.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=16x9:r=1:d=4,format=gbrp,geq=\
             r='255*(lt(T,1)+gte(T,3))':\
             g='255*gte(T,2)':\
             b='255*(gte(T,1)*lt(T,2)+gte(T,3))'",
            "-c:v",
            "ffv1",
        ],
    );
    let barcode_tools = barcode::Tools {
        ffmpeg: tools.ffmpeg.clone(),
        ffprobe: tools.ffprobe.clone(),
    };
    for (mode, start, end, colours) in [
        // 750 to 1800 ms: two frames. Shifted by the start, lime at 2 s is
        // at 1.25 s, which the fps filter rounds to the second frame, but
        // it only starts after the part's end. Blue is on screen until
        // then.
        (Mode::Full, 750, 1800, vec![BLUE, BLUE]),
        // Red is still on screen at the start, so it is kept.
        (Mode::Full, 250, 1500, vec![RED, BLUE]),
        // Keyframes only: lime is a keyframe after the end, and never
        // shown either.
        (Mode::Quick, 750, 1800, vec![RED, BLUE]),
    ] {
        let options = Options {
            crop: CropMode::Off,
            mode,
            trim: Trim {
                start: Some(TimePoint::FromStart(start)),
                end: Some(TimePoint::FromStart(end)),
            },
            ..Options::new(u32::try_from(colours.len()).unwrap())
        };
        let barcode = barcode::compute(&barcode_tools, &clip, &options, &mut |_| {})
            .unwrap_or_else(|err| panic!("{mode} from {start} to {end} ms: {err}"));
        assert_eq!(barcode.colours, colours, "{mode} from {start} to {end} ms");
    }
}

#[test]
fn a_part_keeps_exactly_its_own_frames_on_a_fine_clock() {
    let Some(tools) = tools() else { return };
    // Keyframes on a microsecond clock: red at 0, blue at 999.75 ms, just
    // before the part from 1 s to 2 s, lime at 1.2 s, white at 1999.75 ms,
    // just before its end, and black at 2.5 s, after it.
    let clip = tools.make_clip(
        "microseconds.mov",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=16x9:r=1:d=5,format=gbrp,geq=             r='255*(eq(N,0)+eq(N,3))':             g='255*(eq(N,2)+eq(N,3))':             b='255*(eq(N,1)+eq(N,3))',             settb=1/1000000,             setpts='(eq(N,1)*0.99975+eq(N,2)*1.2+eq(N,3)*1.99975+eq(N,4)*2.5)/TB'",
            "-fps_mode",
            "passthrough",
            "-enc_time_base",
            "1/1000000",
            "-video_track_timescale",
            "1000000",
            "-c:v",
            "ffv1",
            "-g",
            "1",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    let clock = info.clock.unwrap();
    assert_eq!(
        clock.time_base,
        Rational {
            num: 1,
            den: 1_000_000
        }
    );
    assert_eq!(
        clock,
        Clock {
            start_us: 0,
            ..clock
        }
    );
    let (lime, white) = (Srgb8::new(0, 255, 0), Srgb8::new(255, 255, 255));
    // At 10 frames a second, from the part's start: lime from 0 (the first
    // frame in the part, repeated back to its start), white from 1 s, the
    // nearest frame time to 999.75 ms.
    let mut expected = vec![lime; 10];
    expected.push(white);
    let colours = |start_ms: Option<u64>, keyframes_only: Option<u64>, frame_limit| {
        let request = FrameRequest {
            frame_rate: Rational { num: 10, den: 1 },
            start_ms,
            frame_limit,
            keyframes_only,
            within: Some(Part {
                start_ms: 1000,
                end_ms: 2000,
                clock: Some(clock),
            }),
            ..request(&clip, &info, 2, 2)
        };
        tools
            .frames(&request)
            .iter()
            .map(|frame| frame.pixels().next().unwrap())
            .collect::<Vec<Srgb8>>()
    };
    // As crop detection samples the part: keyframes, from its start.
    assert_eq!(
        colours(Some(1000), Some(info.duration_ms()), Some(11)),
        expected
    );
    // Every frame, from the start or from the video's beginning (where the
    // part's frames come at 1 s on).
    assert_eq!(colours(Some(1000), None, Some(11)), expected);
    let from_beginning = colours(None, None, None);
    assert!(!from_beginning.contains(&BLUE), "{from_beginning:?}");
    assert!(from_beginning.contains(&white), "{from_beginning:?}");
}

fn reddish(colour: Srgb8) -> bool {
    colour.r > 200 && colour.b < 60
}

fn bluish(colour: Srgb8) -> bool {
    colour.b > 200 && colour.r < 60
}

#[test]
fn quick_mode_decodes_keyframes_only() {
    use frameprint_core::barcode::Mode;
    let Some(tools) = tools() else { return };
    // A single keyframe, at the start: everything after it is a predicted
    // frame, so a keyframes-only decode never sees the blue second.
    let clip = red_blue_mpeg4(&tools, "one-keyframe.mp4", "1000");
    let (full, full_frames) = barcode_in(&tools, &clip, Mode::Full);
    assert!(full[..4].iter().all(|&c| reddish(c)), "{full:?}");
    assert!(full[4..].iter().all(|&c| bluish(c)), "{full:?}");
    assert_eq!(full_frames, 48);

    let (quick, quick_frames) = barcode_in(&tools, &clip, Mode::Quick);
    assert!(quick.iter().all(|&c| reddish(c)), "{quick:?}");
    assert_eq!(quick_frames, 8, "one frame per stripe");
}

#[test]
fn quick_mode_holds_each_keyframe_until_the_next() {
    use frameprint_core::barcode::Mode;
    let Some(tools) = tools() else { return };
    // Keyframes at 0 s (red) and 1 s (blue).
    let clip = red_blue_mpeg4(&tools, "two-keyframes.mp4", "24");
    let (quick, frames) = barcode_in(&tools, &clip, Mode::Quick);
    assert!(quick[..4].iter().all(|&c| reddish(c)), "{quick:?}");
    assert!(quick[4..].iter().all(|&c| bluish(c)), "{quick:?}");
    assert_eq!(frames, 8);
}

#[test]
fn crop_is_found_when_samples_fall_after_the_last_keyframe() {
    let Some(tools) = tools() else { return };
    // Letterboxed, with a single keyframe at the start: every sample point
    // lies after the last keyframe.
    let clip = tools.make_clip(
        "letterbox-one-keyframe.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x136:r=24:d=2,pad=320:180:0:22:black",
            "-c:v",
            "mpeg4",
            "-q:v",
            "1",
            "-g",
            "1000",
            "-sc_threshold",
            "1000000000",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    let found = detect_crop(&tools.ffmpeg, &clip, &info, None)
        .unwrap()
        .expect("the bars must be found");
    // Lossy coding can blur the picture edge by a row.
    assert_eq!((found.x, found.width), (0, 320));
    assert!((21..=22).contains(&found.y), "{found}");
    assert!((136..=138).contains(&found.height), "{found}");
}

#[test]
fn a_later_keyframe_never_stands_for_an_earlier_crop_sample() {
    let Some(tools) = tools() else { return };
    // 25 fps: the whole frame is picture until 1.4 s, letterboxed from
    // then on, with keyframes only at 0 and 1.4 s. Trimmed to 0.5–1.5 s,
    // the samples at 0.55 and 1 s see no keyframe of the part on screen:
    // the one at 0 is outside it, and the one at 1.4 s comes later and is
    // letterboxed. They must look at ordinary frames, which fill the frame,
    // so nothing may be cropped.
    let clip = tools.make_clip(
        "letterboxed-from-the-second-keyframe.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=white:s=320x180:r=25:d=1.4",
            "-f",
            "lavfi",
            "-i",
            "color=white:s=320x136:r=25:d=0.6,pad=320:180:0:22",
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
            "expr:eq(n,0)+eq(n,35)",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    assert_eq!(
        detect_crop(&tools.ffmpeg, &clip, &info, Some((500, 1500))).unwrap(),
        None
    );
    // From 1.4 s on, the keyframe there is on screen for every sample, and
    // the letterbox is found.
    let found = detect_crop(&tools.ffmpeg, &clip, &info, Some((1400, 2000)))
        .unwrap()
        .expect("the bars must be found");
    assert_eq!((found.x, found.width), (0, 320));
    assert!((21..=22).contains(&found.y), "{found}");
    assert!((136..=138).contains(&found.height), "{found}");
}

#[test]
fn quick_stripes_never_show_a_later_keyframe() {
    use frameprint_core::barcode::Mode;
    let Some(tools) = tools() else { return };
    // Keyframes at 0 s (red) and 1/3 s (blue). With 8 stripes over 2 s the
    // stripe times are 0, 0.25, 0.5, ...: the 0.25 s stripe must still be
    // red, because blue only starts after it.
    let clip = tools.make_clip(
        "keyframe-at-a-third.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x90:r=24:d=0.3333333",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=160x90:r=24:d=1.6666667",
            "-filter_complex",
            "[0][1]concat=n=2:v=1",
            "-c:v",
            "mpeg4",
            "-g",
            "1000",
            "-sc_threshold",
            "1000000000",
            "-force_key_frames",
            "expr:eq(n,0)+eq(n,8)",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let (quick, frames) = barcode_in(&tools, &clip, Mode::Quick);
    assert_eq!(frames, 8);
    assert!(quick[..2].iter().all(|&c| reddish(c)), "{quick:?}");
    assert!(quick[2..].iter().all(|&c| bluish(c)), "{quick:?}");
}

#[test]
fn a_video_starting_after_its_audio_keeps_its_timing() {
    use frameprint_core::barcode::Mode;
    let Some(tools) = tools() else { return };
    // Silent audio from 0 s; video from 0.6 s, red until 1.5 s, then blue.
    // Stripe times 0, 0.25, ..., 1.75: before the video starts the first
    // frame is repeated, so stripes 0 to 5 are red and 6 and 7 blue.
    let clip = tools.make_clip(
        "late-video.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=mono",
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x90:r=24:d=0.9,format=gbrp",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=160x90:r=24:d=0.5,format=gbrp",
            "-filter_complex",
            "[1][2]concat=n=2:v=1,setpts=PTS+0.6/TB[v]",
            "-map",
            "[v]",
            "-map",
            "0:a",
            "-t",
            "2",
            "-c:v",
            "ffv1",
            "-pix_fmt",
            "gbrp",
            "-c:a",
            "pcm_s16le",
        ],
    );
    let red = Srgb8::new(255, 0, 0);
    let blue = Srgb8::new(0, 0, 255);
    let expected = [red, red, red, red, red, red, blue, blue];
    for mode in [Mode::Quick, Mode::Full] {
        let (colours, _) = barcode_in(&tools, &clip, mode);
        assert_eq!(colours, expected, "{mode:?}");
    }
}

#[test]
fn a_delayed_mp4_video_keeps_its_whole_timeline() {
    use frameprint_core::barcode::Mode;
    let Some(tools) = tools() else { return };
    // MP4 stores the delay in an edit list: the video stream reports a start
    // of 0.5 s and a duration of 1.5 s, while the audio runs from 0 to 2 s.
    // Red keyframe at 0.5 s, blue keyframe at 1.5 s. Over the two-second
    // timeline stripes 0 to 5 are red and 6 and 7 blue.
    let clip = tools.make_clip(
        "late-video.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=mono",
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x90:r=24:d=1,format=gbrp",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=160x90:r=24:d=0.5,format=gbrp",
            "-filter_complex",
            "[1][2]concat=n=2:v=1,setpts=PTS+0.5/TB[v]",
            "-map",
            "[v]",
            "-map",
            "0:a",
            "-t",
            "2",
            "-c:v",
            "mpeg4",
            "-q:v",
            "1",
            "-g",
            "1000",
            "-sc_threshold",
            "1000000000",
            "-force_key_frames",
            "expr:eq(n,0)+eq(n,24)",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    assert!((info.duration - 2.0).abs() < 0.01, "{info:?}");
    assert_eq!(info.expected_frames(), 48);
    for mode in [Mode::Quick, Mode::Full] {
        let (colours, frames) = barcode_in(&tools, &clip, mode);
        assert!(
            colours[..6].iter().all(|&c| reddish(c)),
            "{mode:?} {colours:?}"
        );
        assert!(
            colours[6..].iter().all(|&c| bluish(c)),
            "{mode:?} {colours:?}"
        );
        if mode == Mode::Quick {
            assert_eq!(frames, 8);
        }
    }
}

#[test]
fn a_video_only_mp4_with_an_edit_list_delay_is_not_padded() {
    use frameprint_core::barcode::Mode;
    let Some(tools) = tools() else { return };
    // Without other streams the file itself starts at 0.5 s, so FFmpeg's
    // timeline starts with the video: 1.5 s, red for 1.125 s then blue.
    let clip = tools.make_clip(
        "delayed-video-only.mp4",
        &[
            "-f",
            "lavfi",
            "-i",
            "color=red:s=160x90:r=24:d=1.125,format=gbrp",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=160x90:r=24:d=0.375,format=gbrp",
            "-filter_complex",
            "[0][1]concat=n=2:v=1,setpts=PTS+0.5/TB",
            "-c:v",
            "mpeg4",
            "-q:v",
            "1",
            "-g",
            "1000",
            "-sc_threshold",
            "1000000000",
            "-force_key_frames",
            "expr:eq(n,0)+eq(n,27)",
            "-pix_fmt",
            "yuv420p",
        ],
    );
    let info = probe(&tools.ffprobe, &clip).unwrap();
    assert!((info.duration - 1.5).abs() < 0.01, "{info:?}");
    // Stripes are 0.1875 s wide: blue from 1.125 s fills stripes 6 and 7.
    for mode in [Mode::Quick, Mode::Full] {
        let (colours, _) = barcode_in(&tools, &clip, mode);
        assert!(
            colours[..6].iter().all(|&c| reddish(c)),
            "{mode:?} {colours:?}"
        );
        assert!(
            colours[6..].iter().all(|&c| bluish(c)),
            "{mode:?} {colours:?}"
        );
    }
}

#[test]
fn a_render_can_be_cancelled_before_and_during_decoding() {
    use frameprint_core::barcode::{self, Error, Options};
    use std::ops::ControlFlow;
    use std::time::{Duration, Instant};
    let Some(tools) = tools() else { return };
    // Five minutes of video: decoding it all would take far longer than the
    // time allowed below.
    let clip = tools.make_clip(
        "long.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:r=25:d=300",
            "-c:v",
            "mpeg4",
            "-q:v",
            "5",
        ],
    );
    let barcode_tools = barcode::Tools {
        ffmpeg: tools.ffmpeg.clone(),
        ffprobe: tools.ffprobe.clone(),
    };
    let options = Options {
        crop: barcode::CropMode::Off,
        ..Options::new(100)
    };

    let mut calls = Vec::new();
    let before = barcode::compute_cancellable(&barcode_tools, &clip, &options, &mut |progress| {
        calls.push(progress.frames_done);
        ControlFlow::Break(())
    });
    assert!(matches!(before, Err(Error::Cancelled)), "{before:?}");
    assert_eq!(calls, [0], "nothing may be decoded");

    let started = Instant::now();
    let mut seen = 0;
    let during = barcode::compute_cancellable(&barcode_tools, &clip, &options, &mut |progress| {
        seen = progress.frames_done;
        assert_eq!(progress.frames_expected, 7500);
        if progress.frames_done >= 50 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    assert!(matches!(during, Err(Error::Cancelled)), "{during:?}");
    assert_eq!(seen, 50);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "took {:?}",
        started.elapsed()
    );
}

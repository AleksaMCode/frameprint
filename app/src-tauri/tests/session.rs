//! The app's session with the real FFmpeg sidecars: what the window gets
//! for a render, saving, and renders replaced or cancelled part-way. A
//! render to be stopped is held in its progress callback until the test has
//! acted, so the tests never depend on timing.
//!
//! Skipped when the sidecars are missing, unless `FRAMEPRINT_REQUIRE_FFMPEG=1`
//! (as in CI).

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test setup helpers: a failed setup must fail the test"
)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use frameprint_app::protocol::{ColourMethod, CropChoice, LayoutChoice, RenderMode};
use frameprint_app::{RenderError, RenderRequest, RenderResult, SaveRequest, SaveResult, Session};
use frameprint_core::barcode::Tools;
use frameprint_core::ffmpeg::{TARGET_TRIPLE, Tool};
use tempfile::TempDir;

/// The sidecars, or `None` (test skipped) when they are not installed.
fn tools() -> Option<Tools> {
    let binaries = Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries");
    let ffmpeg = binaries.join(Tool::Ffmpeg.sidecar_file_name(TARGET_TRIPLE));
    let ffprobe = binaries.join(Tool::Ffprobe.sidecar_file_name(TARGET_TRIPLE));
    if ffmpeg.is_file() && ffprobe.is_file() {
        return Some(Tools { ffmpeg, ffprobe });
    }
    assert!(
        std::env::var_os("FRAMEPRINT_REQUIRE_FFMPEG").is_none_or(|v| v != "1"),
        "FFmpeg sidecars are missing; run `cargo xtask fetch-ffmpeg`"
    );
    eprintln!("skipped: FFmpeg sidecars are not installed");
    None
}

/// Runs ffmpeg with `args` to write `name` in `dir`.
fn make_clip(tools: &Tools, dir: &Path, name: &str, args: &[&str]) -> PathBuf {
    let path = dir.join(name);
    let mut output = OsString::from("file:");
    output.push(&path);
    let result = Command::new(&tools.ffmpeg)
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

/// 1 s red then 1 s blue, lossless, every frame a keyframe.
fn red_blue(tools: &Tools, dir: &Path) -> PathBuf {
    make_clip(
        tools,
        dir,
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
    )
}

/// Five minutes of video, far longer to decode than the tests wait.
fn long_clip(tools: &Tools, dir: &Path) -> PathBuf {
    make_clip(
        tools,
        dir,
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
    )
}

fn request(input: &Path, mode: RenderMode, stripes: u32) -> RenderRequest {
    RenderRequest {
        input: input.to_path_buf(),
        mode,
        stripes,
        method: ColourMethod::Average,
        k: 5,
        vibrance: 1.0,
        crop: CropChoice::Auto,
        start: String::new(),
        end: String::new(),
    }
}

/// A render running on another thread, held part-way through decoding.
struct HeldRender {
    release: mpsc::Sender<()>,
    thread: JoinHandle<(Result<RenderResult, RenderError>, u64, u64)>,
}

impl HeldRender {
    /// Begins a render (as the window's request would) and runs it on another
    /// thread; returns once decoding is under way, with the render paused in
    /// its progress callback until [`HeldRender::finish`].
    fn start(session: &Arc<Session>, tools: &Tools, request: RenderRequest) -> Self {
        let (entered, decoding) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let session = Arc::clone(session);
        let tools = tools.clone();
        let job = session.begin();
        let thread = std::thread::spawn(move || {
            let mut held = false;
            let (mut done, mut expected) = (0, 0);
            let result = session.render(job, &tools, &request, &mut |progress| {
                (done, expected) = (progress.frames_done, progress.frames_expected);
                if !held && progress.frames_done > 0 {
                    held = true;
                    entered.send(()).unwrap();
                    released.recv().unwrap();
                }
            });
            (result, done, expected)
        });
        decoding
            .recv_timeout(Duration::from_secs(60))
            .expect("the render never started decoding");
        Self { release, thread }
    }

    /// Lets the render go on; returns its result and how many of the
    /// expected frames it had decoded when it ended.
    fn finish(self) -> (Result<RenderResult, RenderError>, u64, u64) {
        self.release.send(()).unwrap();
        let released = Instant::now();
        let outcome = self.thread.join().unwrap();
        // A stopped render ends at its next frame, not after the whole video.
        assert!(
            released.elapsed() < Duration::from_secs(10),
            "{:?}",
            released.elapsed()
        );
        outcome
    }
}

#[test]
fn quick_then_full_render_and_save() {
    let Some(tools) = tools() else { return };
    let dir = TempDir::new().unwrap();
    let clip = red_blue(&tools, dir.path());
    let session = Session::default();
    let expected = [
        "#ff0000", "#ff0000", "#ff0000", "#ff0000", "#0000ff", "#0000ff", "#0000ff", "#0000ff",
    ];

    let png = dir.path().join("barcode.png");
    let save_png = || {
        session.save(&SaveRequest {
            path: png.clone(),
            layout: LayoutChoice::Strip,
            hole: 0,
            equal_area: false,
            turns: 5,
            row_seconds: 300,
            size: "8x2".into(),
        })
    };
    for mode in [RenderMode::Quick, RenderMode::Full] {
        let mut reports = Vec::new();
        let result = session
            .render(
                session.begin(),
                &tools,
                &request(&clip, mode, 8),
                &mut |p| reports.push(p),
            )
            .unwrap();
        assert_eq!(result.colours, expected, "{mode:?}");
        assert_eq!(result.mode, mode);
        assert_eq!(result.duration_ms, 2000);
        assert_eq!(result.crop, None);
        // The first report comes before decoding, the last at the end.
        assert_eq!(reports.first().map(|p| p.frames_done), Some(0));
        let last = reports.last().unwrap();
        assert_eq!(last.frames_done, last.frames_expected);
        // Saving says which render the file was made from.
        assert_eq!(
            save_png().unwrap(),
            SaveResult {
                format: "png".into(),
                mode
            }
        );
    }

    let mut reader = png::Decoder::new(std::io::Cursor::new(std::fs::read(&png).unwrap()))
        .read_info()
        .unwrap();
    assert_eq!((reader.info().width, reader.info().height), (8, 2));
    // The file says what it is: the video's name, the program, and how the
    // last render (the full one) was made.
    let text: Vec<(&str, &str)> = reader
        .info()
        .uncompressed_latin1_text
        .iter()
        .map(|chunk| (chunk.keyword.as_str(), chunk.text.as_str()))
        .collect();
    assert_eq!(
        text,
        [
            ("Title", "red-blue"),
            (
                "Software",
                &*format!("frameprint {}", env!("CARGO_PKG_VERSION"))
            ),
            (
                "Description",
                "A movie barcode of red-blue.mkv (0:02): 8 stripes in a strip, each the average \
                 colour of its frames, from every frame, not cropped."
            ),
        ]
    );
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut pixels).unwrap();
    assert_eq!(&pixels[..3], [255, 0, 0]);
    assert_eq!(&pixels[21..24], [0, 0, 255]);
}

#[test]
fn a_newer_render_or_a_cancel_stops_the_running_one() {
    let Some(tools) = tools() else { return };
    let dir = TempDir::new().unwrap();
    let long = long_clip(&tools, dir.path());
    let short = red_blue(&tools, dir.path());
    let session = Arc::new(Session::default());

    // A long full render is decoding when a short one is asked for: the
    // short one runs, and the long one stops part-way.
    let running = HeldRender::start(&session, &tools, request(&long, RenderMode::Full, 100));
    let short_result = session
        .render(
            session.begin(),
            &tools,
            &request(&short, RenderMode::Quick, 2),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(short_result.colours, ["#ff0000", "#0000ff"]);
    let (result, done, expected) = running.finish();
    assert_eq!(result, Err(RenderError::Cancelled));
    assert!(0 < done && done < expected, "{done} of {expected} frames");

    // The short render is what gets saved, not the replaced one.
    let saved_input = |name: &str| {
        let json = dir.path().join(name);
        session
            .save(&SaveRequest {
                path: json.clone(),
                layout: LayoutChoice::Strip,
                hole: 0,
                equal_area: false,
                turns: 5,
                row_seconds: 300,
                size: "hd".into(),
            })
            .unwrap();
        std::fs::read_to_string(&json).unwrap()
    };
    assert!(saved_input("after-replace.json").contains("\"input\": \"red-blue.mkv\""));

    // A cancel stops a decoding render too, and nothing new is kept: saving
    // again, after the cancelled render has ended, still writes the short one.
    let running = HeldRender::start(&session, &tools, request(&long, RenderMode::Full, 100));
    session.cancel();
    let (result, done, expected) = running.finish();
    assert_eq!(result, Err(RenderError::Cancelled));
    assert!(0 < done && done < expected, "{done} of {expected} frames");
    assert!(saved_input("after-cancel.json").contains("\"input\": \"red-blue.mkv\""));
}

#[test]
fn a_render_stopped_before_its_work_starts_is_never_kept() {
    let Some(tools) = tools() else { return };
    let dir = TempDir::new().unwrap();
    let clip = red_blue(&tools, dir.path());
    let session = Session::default();
    let save = |name: &str| {
        session.save(&SaveRequest {
            path: dir.path().join(name),
            layout: LayoutChoice::Strip,
            hole: 0,
            equal_area: false,
            turns: 5,
            row_seconds: 300,
            size: "hd".into(),
        })
    };

    // The window asked for a render, then cancelled; the cancel ran before
    // the render's work started.
    let job = session.begin();
    session.cancel();
    let late = session.render(
        job,
        &tools,
        &request(&clip, RenderMode::Quick, 2),
        &mut |_| {},
    );
    assert_eq!(late, Err(RenderError::Cancelled));
    assert_eq!(
        save("cancelled.json").unwrap_err(),
        "there is no barcode to save yet"
    );

    // Two renders, the older one's work starting last: the newer one is kept.
    let older = session.begin();
    let newer = session.begin();
    let newer_result = session
        .render(
            newer,
            &tools,
            &request(&clip, RenderMode::Quick, 4),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(newer_result.colours.len(), 4);
    let older_result = session.render(
        older,
        &tools,
        &request(&clip, RenderMode::Quick, 2),
        &mut |_| {},
    );
    assert_eq!(older_result, Err(RenderError::Cancelled));
    save("kept.json").unwrap();
    let json = std::fs::read_to_string(dir.path().join("kept.json")).unwrap();
    assert_eq!(json.matches("\"colour\"").count(), 4, "{json}");
}

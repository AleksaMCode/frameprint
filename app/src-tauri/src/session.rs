//! The app's state between requests: which render is current, and the
//! latest finished barcode, which is what gets saved.

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use frameprint_core::barcode::{self, Barcode, Options, Tools};
use frameprint_core::ffmpeg::{Search, Tool};
use frameprint_core::output;
use frameprint_core::video::Progress;

use crate::protocol::{RenderError, RenderRequest, RenderResult, SaveRequest, SaveResult};

/// Numbers renders so that starting a new one, or cancelling, makes every
/// older one stop at its next frame.
#[derive(Debug, Default)]
pub struct Jobs {
    current: AtomicU64,
}

impl Jobs {
    /// Starts a new job, replacing the current one, and returns its number.
    pub fn start(&self) -> u64 {
        self.current.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Stops the current job.
    pub fn cancel(&self) {
        self.current.fetch_add(1, Ordering::SeqCst);
    }

    /// True while `job` has not been replaced or cancelled.
    pub fn is_current(&self, job: u64) -> bool {
        self.current.load(Ordering::SeqCst) == job
    }
}

/// Passes on progress at most once per thousandth of the work (and always
/// the first and last report), so the window is not flooded with one message
/// per frame.
#[derive(Debug, Default)]
pub struct Throttle {
    last: Option<u64>,
}

impl Throttle {
    /// True when `progress` should be passed on.
    pub fn should_send(&mut self, progress: Progress) -> bool {
        let step = progress
            .frames_done
            .saturating_mul(1000)
            .checked_div(progress.frames_expected)
            .unwrap_or(1000)
            .min(1000);
        let send = self.last != Some(step);
        self.last = Some(step);
        send
    }
}

/// A finished barcode and what it was made from.
#[derive(Debug, Clone, PartialEq)]
struct Rendered {
    barcode: Barcode,
    options: Options,
    input: PathBuf,
}

/// Everything the app keeps between requests.
#[derive(Debug, Default)]
pub struct Session {
    jobs: Jobs,
    latest: Mutex<Option<Rendered>>,
}

impl Session {
    /// Starts a render, stopping every older one, and returns the number to
    /// pass to [`Session::render`]. Taken when the window's request arrives,
    /// so a later [`Session::cancel`] or render always replaces it, however
    /// late the work itself starts.
    pub fn begin(&self) -> u64 {
        self.jobs.start()
    }

    /// Computes the barcode for `request` as render `job` (from
    /// [`Session::begin`]). Progress goes to `progress`, throttled. The result
    /// becomes the one [`Session::save`] writes, unless a newer render began
    /// or a cancel came before it finished. A render counts as finished once
    /// it has been checked and kept under the `latest` lock; a cancel after
    /// that is too late to stop it, and holding the lock in
    /// [`Session::cancel`] would only delay the cancel, not change that.
    ///
    /// # Errors
    ///
    /// [`RenderError::Cancelled`] when a newer render or [`Session::cancel`]
    /// replaced this one, even before it started; [`RenderError::Failed`] for
    /// anything else.
    pub fn render(
        &self,
        job: u64,
        tools: &Tools,
        request: &RenderRequest,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<RenderResult, RenderError> {
        self.admit(job)?;
        self.run(job, tools, request, progress)
    }

    /// As [`Session::render`], with the FFmpeg tools found by `locate` once
    /// the render is known to be current: a render replaced before it starts
    /// is cancelled, not failed for want of FFmpeg, and never looks for it.
    ///
    /// # Errors
    ///
    /// As [`Session::render`]; [`RenderError::Failed`] with `locate`'s
    /// message when the tools cannot be found.
    pub fn render_finding_tools(
        &self,
        job: u64,
        locate: impl FnOnce() -> Result<Tools, String>,
        request: &RenderRequest,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<RenderResult, RenderError> {
        self.admit(job)?;
        let tools = locate().map_err(|message| failed(job, message))?;
        self.run(job, &tools, request, progress)
    }

    /// [`RenderError::Cancelled`] when render `job` was replaced before it
    /// started.
    fn admit(&self, job: u64) -> Result<(), RenderError> {
        if self.jobs.is_current(job) {
            Ok(())
        } else {
            log::info!("render {job} was replaced before it started");
            Err(RenderError::Cancelled)
        }
    }

    /// The work of [`Session::render`] once the render is admitted.
    fn run(
        &self,
        job: u64,
        tools: &Tools,
        request: &RenderRequest,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<RenderResult, RenderError> {
        log::debug!("render {job} started");
        let options = request.options().map_err(|message| failed(job, message))?;
        let mut throttle = Throttle::default();
        let computed = barcode::compute_cancellable(tools, &request.input, &options, &mut |done| {
            if !self.jobs.is_current(job) {
                return ControlFlow::Break(());
            }
            if throttle.should_send(done) {
                progress(done);
            }
            ControlFlow::Continue(())
        });
        let barcode = match computed {
            Ok(barcode) => barcode,
            Err(barcode::Error::Cancelled) => return Err(RenderError::Cancelled),
            Err(err) => return Err(failed(job, describe(&err))),
        };
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        // A render replaced or cancelled before this point is dropped. The
        // check and the store happen under the lock, so whoever reads
        // `latest` next (a save, or a newer render's store) sees them as one
        // step: a newer render's store always lands after this one.
        if !self.jobs.is_current(job) {
            log::info!("render {job} was replaced as it finished, so it is not kept");
            return Err(RenderError::Cancelled);
        }
        log::debug!("render {job} is the one kept for saving");
        let result = RenderResult::new(&barcode, request.mode);
        *latest = Some(Rendered {
            barcode,
            options,
            input: request.input.clone(),
        });
        Ok(result)
    }

    /// Stops the render in progress, if any. A render already finished (see
    /// [`Session::render`]) stays the one that is saved.
    pub fn cancel(&self) {
        self.jobs.cancel();
    }

    /// Writes the latest finished barcode as `request` asks, and says what
    /// was written: the format, and whether the barcode was the quick or the
    /// full render (the window may show a newer one by the time it hears).
    ///
    /// # Errors
    ///
    /// A message when nothing has been rendered yet, or the request or the
    /// writing fails.
    pub fn save(&self, request: &SaveRequest) -> Result<SaveResult, String> {
        self.write(request)
            .inspect_err(|message| log::error!("saving failed: {message}"))
    }

    fn write(&self, request: &SaveRequest) -> Result<SaveResult, String> {
        let (layout, size) = request.style()?;
        let rendered = self
            .latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| "there is no barcode to save yet".to_owned())?;
        output::write(
            &request.path,
            &rendered.barcode,
            &rendered.options,
            &rendered.input,
            layout,
            size,
        )
        .map(|format| SaveResult {
            format: format.extension().to_owned(),
            mode: rendered.options.mode.into(),
        })
        .map_err(|err| describe(&err))
    }
}

/// Finds the FFmpeg tools the way the CLI does: `FRAMEPRINT_FFMPEG` and
/// `FRAMEPRINT_FFPROBE`, next to the app (where the bundled copies are), or
/// on `PATH`.
///
/// # Errors
///
/// A message naming the tool that is missing.
pub fn locate_tools() -> Result<Tools, String> {
    let locate = |tool: Tool| {
        Search::from_environment(tool, None)
            .locate(tool)
            .map_err(|err| describe(&err))
    };
    Ok(Tools {
        ffmpeg: locate(Tool::Ffmpeg)?,
        ffprobe: locate(Tool::Ffprobe)?,
    })
}

/// Logs that render `job` failed, and returns the error for the window.
fn failed(job: u64, message: String) -> RenderError {
    log::error!("render {job} failed: {message}");
    RenderError::Failed(message)
}

/// An error and its causes, as one line: `outer: inner: innermost`.
pub fn describe(err: &dyn std::error::Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        // Transparent wrappers repeat their cause's message.
        if !text.ends_with(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{ColourMethod, CropChoice, LayoutChoice, RenderMode};
    use frameprint_core::colour::Srgb8;
    use std::fmt;

    #[test]
    fn a_new_job_replaces_the_current_one() {
        let jobs = Jobs::default();
        let first = jobs.start();
        assert!(jobs.is_current(first));
        let second = jobs.start();
        assert!(!jobs.is_current(first));
        assert!(jobs.is_current(second));
        jobs.cancel();
        assert!(!jobs.is_current(second));
    }

    #[test]
    fn progress_is_sent_once_per_thousandth() {
        let mut throttle = Throttle::default();
        let sent: Vec<u64> = (0..=10_000)
            .filter(|&done| {
                throttle.should_send(Progress {
                    frames_done: done,
                    frames_expected: 10_000,
                })
            })
            .collect();
        assert_eq!(sent.len(), 1001);
        assert_eq!(sent.first(), Some(&0));
        assert_eq!(sent.last(), Some(&10_000));
        // Few frames: every one is sent; no total: only the first.
        let mut few = Throttle::default();
        assert!((0..=3).all(|done| few.should_send(Progress {
            frames_done: done,
            frames_expected: 3
        })));
        let mut unknown = Throttle::default();
        let unknown_progress = |frames_done| Progress {
            frames_done,
            frames_expected: 0,
        };
        assert!(unknown.should_send(unknown_progress(1)));
        assert!(!unknown.should_send(unknown_progress(2)));
    }

    fn request(input: &str) -> RenderRequest {
        RenderRequest {
            input: PathBuf::from(input),
            mode: RenderMode::Quick,
            stripes: 8,
            method: ColourMethod::Average,
            k: 5,
            vibrance: 1.0,
            crop: CropChoice::Off,
            start: String::new(),
            end: String::new(),
        }
    }

    fn missing_tools(dir: &std::path::Path) -> Tools {
        Tools {
            ffmpeg: dir.join("no-ffmpeg"),
            ffprobe: dir.join("no-ffprobe"),
        }
    }

    #[test]
    fn a_replaced_or_cancelled_render_stops_before_it_starts() {
        let dir = tempfile::TempDir::new().unwrap();
        let session = Session::default();
        let tools = missing_tools(dir.path());
        // Stopped before its work began: it never gets as far as FFmpeg,
        // which would fail here.
        let cancelled = session.begin();
        session.cancel();
        assert_eq!(
            session.render(cancelled, &tools, &request("film.mkv"), &mut |_| {}),
            Err(RenderError::Cancelled)
        );
        let replaced = session.begin();
        let newer = session.begin();
        assert_eq!(
            session.render(replaced, &tools, &request("film.mkv"), &mut |_| {}),
            Err(RenderError::Cancelled)
        );
        // The newest one runs (and fails, for want of FFmpeg).
        assert!(matches!(
            session.render(newer, &tools, &request("film.mkv"), &mut |_| {}),
            Err(RenderError::Failed(_))
        ));
    }

    #[test]
    fn a_render_looks_for_ffmpeg_only_once_it_is_current() {
        let session = Session::default();
        let looked = std::cell::Cell::new(0_u32);
        let missing = || {
            looked.set(looked.get() + 1_u32);
            Err("ffmpeg was not found".to_owned())
        };
        // Cancelled while it waited to start: cancelled, not failed, and
        // FFmpeg is never looked for.
        let cancelled = session.begin();
        session.cancel();
        assert_eq!(
            session.render_finding_tools(cancelled, missing, &request("film.mkv"), &mut |_| {}),
            Err(RenderError::Cancelled)
        );
        let replaced = session.begin();
        let current = session.begin();
        assert_eq!(
            session.render_finding_tools(replaced, missing, &request("film.mkv"), &mut |_| {}),
            Err(RenderError::Cancelled)
        );
        assert_eq!(looked.get(), 0_u32);
        // The current one still fails for want of FFmpeg, with its message.
        assert_eq!(
            session.render_finding_tools(current, missing, &request("film.mkv"), &mut |_| {}),
            Err(RenderError::Failed("ffmpeg was not found".to_owned()))
        );
        assert_eq!(looked.get(), 1_u32);
        // Found tools are used as by `render`: here they fail to run.
        let dir = tempfile::TempDir::new().unwrap();
        let found = session.begin();
        assert!(matches!(
            session.render_finding_tools(
                found,
                || Ok(missing_tools(dir.path())),
                &request("film.mkv"),
                &mut |_| {}
            ),
            Err(RenderError::Failed(_))
        ));
    }

    #[test]
    fn failures_are_described_and_nothing_is_kept() {
        let dir = tempfile::TempDir::new().unwrap();
        let session = Session::default();
        let err = session
            .render(
                session.begin(),
                &missing_tools(dir.path()),
                &request("film.mkv"),
                &mut |_| {},
            )
            .unwrap_err();
        let RenderError::Failed(message) = err else {
            panic!("expected a failure, got {err:?}");
        };
        assert!(message.contains("no-ffprobe"), "{message}");
        let save = SaveRequest {
            path: dir.path().join("out.png"),
            layout: LayoutChoice::Strip,
            hole: 0,
            equal_area: false,
            turns: 5,
            row_seconds: 300,
            size: "hd".into(),
        };
        assert_eq!(
            session.save(&save).unwrap_err(),
            "there is no barcode to save yet"
        );
        let bad = RenderRequest {
            stripes: 0,
            ..request("film.mkv")
        };
        assert!(matches!(
            session.render(
                session.begin(),
                &missing_tools(dir.path()),
                &bad,
                &mut |_| {}
            ),
            Err(RenderError::Failed(_))
        ));
    }

    #[test]
    fn saving_uses_the_latest_barcode() {
        let dir = tempfile::TempDir::new().unwrap();
        let session = Session::default();
        let barcode = Barcode {
            colours: vec![Srgb8::new(255, 0, 0), Srgb8::new(0, 0, 255)],
            crop: None,
            duration_ms: 1000,
            trim: None,
        };
        *session.latest.lock().unwrap() = Some(Rendered {
            barcode,
            options: Options::new(2),
            input: PathBuf::from("films/film.mkv"),
        });
        let save = |name: &str, layout| {
            session.save(&SaveRequest {
                path: dir.path().join(name),
                layout,
                hole: 20,
                equal_area: false,
                turns: 5,
                row_seconds: 300,
                size: "40x30".into(),
            })
        };
        for (name, layout, format) in [
            ("a.png", LayoutChoice::Wheel, "png"),
            ("a.svg", LayoutChoice::Strip, "svg"),
            ("a.json", LayoutChoice::Strip, "json"),
        ] {
            assert_eq!(
                save(name, layout).unwrap(),
                SaveResult {
                    format: format.into(),
                    mode: RenderMode::Full
                }
            );
        }
        let json = std::fs::read_to_string(dir.path().join("a.json")).unwrap();
        assert!(json.contains("\"input\": \"film.mkv\""), "{json}");
        let err = save("a.gif", LayoutChoice::Strip).unwrap_err();
        assert!(err.contains("use a .png, .svg or .json file"), "{err}");
    }

    #[derive(Debug)]
    struct Layer(&'static str, Option<Box<Layer>>);

    impl fmt::Display for Layer {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
    }

    impl std::error::Error for Layer {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            self.1.as_deref().map(|layer| layer as _)
        }
    }

    #[test]
    fn errors_are_described_with_their_causes() {
        let err = Layer(
            "could not read film.mkv",
            Some(Box::new(Layer(
                "ffprobe failed",
                Some(Box::new(Layer("ffprobe failed", None))),
            ))),
        );
        assert_eq!(describe(&err), "could not read film.mkv: ffprobe failed");
    }
}

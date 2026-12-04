//! Turning a video into one colour per stripe.
//!
//! Every frame is decoded at a small analysis size and handed to its stripe.
//! [`Method::Average`] adds every pixel to the stripe's linear-light mean;
//! [`Method::Dominant`] samples pixels and picks the stripe's dominant colour
//! (see [`crate::dominant`]). Frames are handled in decoding order, so the
//! result is the same on every run and every machine.
//!
//! Black bars are cropped away first (see [`CropMode`]), so they do not darken
//! every stripe.

use std::fmt;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Instant;

use rayon::prelude::*;

use crate::colour::{LinearMean, LinearRgb, Oklab, Srgb8};
use crate::dominant::{self, Cluster, Sampler};
use crate::trim::Trim;
use crate::video::{
    self, ChunkPlan, Clock, Crop, Frame, FrameRequest, Part, Progress, detect_crop, probe,
    read_frames,
};

/// Most stripes a barcode may have: far more than any image is wide, and
/// more than the frames of most films.
pub const MAX_STRIPES: u32 = 100_000;

/// Width frames are decoded at for analysis. Averaging only needs a small
/// picture, and small frames make decoding much cheaper to pass around.
pub const ANALYSIS_WIDTH: u32 = 64;
/// Height frames are decoded at for analysis.
pub const ANALYSIS_HEIGHT: u32 = 36;

/// Errors from computing a barcode.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Probing or decoding the video failed.
    #[error(transparent)]
    Video(#[from] video::Error),
    /// The video decoded to no frames at all.
    #[error("{input:?} produced no frames")]
    NoFrames {
        /// The input file.
        input: PathBuf,
    },
    /// The dominant-colour settings are out of range.
    #[error("invalid dominant-colour settings: {0}")]
    InvalidSettings(String),
    /// The caller stopped the work (see [`compute_cancellable`]).
    #[error("cancelled")]
    Cancelled,
    /// Trimming leaves nothing of the video: the start is at or after the
    /// end.
    #[error(
        "nothing is left of the {} video from {trim}: the start must come before the end",
        crate::trim::clock_text(*duration_ms)
    )]
    EmptyTrim {
        /// The trim asked for.
        trim: Trim,
        /// The video's length in milliseconds.
        duration_ms: u64,
    },
    /// A manual crop does not fit inside the video frame.
    #[error("crop {crop} does not fit inside the {width}×{height} video")]
    CropOutsideFrame {
        /// The requested crop.
        crop: Crop,
        /// Video width.
        width: u32,
        /// Video height.
        height: u32,
    },
}

/// How to deal with black bars around the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CropMode {
    /// Detect letterbox and pillarbox bars and crop them (the default).
    #[default]
    Auto,
    /// Use the whole frame.
    Off,
    /// Use this crop.
    Manual(Crop),
}

impl FromStr for CropMode {
    type Err = String;

    /// Parses `auto`, `off`, or a crop as `W:H:X:Y`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim() {
            "auto" => Ok(Self::Auto),
            "off" => Ok(Self::Off),
            other => other
                .parse()
                .map(Self::Manual)
                .map_err(|err| format!("expected auto, off or W:H:X:Y: {err}")),
        }
    }
}

impl fmt::Display for CropMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Off => f.write_str("off"),
            Self::Manual(crop) => crop.fmt(f),
        }
    }
}

/// How each stripe's colour is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Method {
    /// The mean of all its pixels, in linear light (the default).
    #[default]
    Average,
    /// The dominant colour, found by clustering sampled pixels.
    Dominant,
}

impl FromStr for Method {
    type Err = String;

    /// Parses `average` or `dominant`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim() {
            "average" => Ok(Self::Average),
            "dominant" => Ok(Self::Dominant),
            other => Err(format!("expected average or dominant, got {other:?}")),
        }
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Average => "average",
            Self::Dominant => "dominant",
        })
    }
}

/// How much of the video is decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Every frame, at the video's frame rate (the default).
    #[default]
    Full,
    /// Keyframes only, one frame per stripe: seconds instead of minutes, but
    /// each stripe shows a single keyframe, and stripes repeat when there are
    /// more stripes than keyframes. Meant for previews.
    Quick,
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Full => "full",
            Self::Quick => "quick",
        })
    }
}

/// What to compute.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// Number of stripes.
    pub stripes: u32,
    /// How to treat black bars.
    pub crop: CropMode,
    /// How each stripe's colour is chosen.
    pub method: Method,
    /// Settings for [`Method::Dominant`].
    pub dominant: dominant::Settings,
    /// How much of the video is decoded.
    pub mode: Mode,
    /// Which part of the video is used.
    pub trim: Trim,
}

impl Options {
    /// `stripes` stripes with every other setting at its default.
    pub fn new(stripes: u32) -> Self {
        Self {
            stripes,
            crop: CropMode::default(),
            method: Method::default(),
            dominant: dominant::Settings::default(),
            mode: Mode::default(),
            trim: Trim::default(),
        }
    }
}

/// Frames at `rate` that start before `duration_ms` milliseconds, at least 1.
///
/// Frame `n` shows time `n / rate` (see [`FrameRequest::frame_rate`]), so
/// these are the frames with `n / rate < duration`: the duration times the
/// rate, rounded up. A frame exactly at the end belongs to what comes after
/// it. Worked out exactly in whole numbers, so it can stop decoding at the
/// end itself, not only estimate progress.
fn frames_before(duration_ms: u64, rate: video::Rational) -> u64 {
    let num = u128::from(duration_ms) * u128::from(rate.num);
    let den = u128::from(rate.den) * 1000;
    u64::try_from(num.div_ceil(den)).unwrap_or(u64::MAX).max(1)
}

/// Frame rate that gives exactly `stripes` frames over `duration_ms`
/// milliseconds, as an exact fraction.
fn quick_rate(stripes: u32, duration_ms: u64) -> video::Rational {
    let num = u64::from(stripes) * 1000;
    let den = duration_ms.max(1);
    let divisor = gcd(num, den);
    let (num, den) = (num / divisor, den / divisor);
    // Both fit in u32 for any stripe count and any duration up to about 49
    // days; scale down evenly otherwise.
    let shift = num.max(den).checked_ilog2().unwrap_or(0).saturating_sub(31);
    video::Rational {
        num: u32::try_from(num >> shift).unwrap_or(u32::MAX).max(1),
        den: u32::try_from(den >> shift).unwrap_or(u32::MAX).max(1),
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

/// A computed barcode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Barcode {
    /// One colour per stripe.
    pub colours: Vec<Srgb8>,
    /// The crop that was applied, if any.
    pub crop: Option<Crop>,
    /// Length of the part of the video's timeline that the stripes divide
    /// evenly, in milliseconds: the whole video, or what is left of it after
    /// trimming.
    pub duration_ms: u64,
    /// The part of the video used, as milliseconds from its start
    /// (`start..end`), when it was trimmed; `None` for the whole video.
    pub trim: Option<(u64, u64)>,
}

impl Barcode {
    /// Where the stripes start, in milliseconds from the start of the video.
    pub fn start_ms(&self) -> u64 {
        self.trim.map_or(0, |(start, _)| start)
    }
}

/// The FFmpeg executables to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tools {
    /// `ffmpeg`.
    pub ffmpeg: PathBuf,
    /// `ffprobe`.
    pub ffprobe: PathBuf,
}

/// Collects frames into per-stripe linear-light means.
#[derive(Debug, Clone)]
pub struct StripeAverager {
    plan: ChunkPlan,
    means: Vec<LinearMean>,
}

impl StripeAverager {
    /// An averager for `plan`'s stripes, all empty.
    pub fn new(plan: ChunkPlan) -> Self {
        let stripes = usize::try_from(plan.stripes()).unwrap_or(usize::MAX);
        Self {
            plan,
            means: vec![LinearMean::new(); stripes],
        }
    }

    /// Adds every pixel of `frame` to the stripe its index belongs to.
    pub fn add_frame(&mut self, frame: &Frame) {
        let stripe = usize::try_from(self.plan.stripe_of(frame.index())).unwrap_or(usize::MAX);
        if let Some(mean) = self.means.get_mut(stripe) {
            for pixel in frame.pixels() {
                mean.add_srgb8(pixel);
            }
        }
    }

    /// One colour per stripe. Stripes that received no frames (possible when
    /// there are more stripes than frames) take the colour of the nearest
    /// earlier stripe, or the first filled one if they come first. `None` if
    /// no stripe received anything.
    pub fn finish(&self) -> Option<Vec<Srgb8>> {
        fill_gaps(
            self.means
                .iter()
                .map(|mean| mean.mean().map(LinearRgb::to_srgb8))
                .collect(),
        )
    }
}

/// Picks each stripe's dominant colour.
///
/// Frames arrive in order and stripes cover consecutive frames, so a stripe's
/// samples are complete as soon as a frame for a later stripe arrives.
/// Finished stripes are clustered in batches of [`CLUSTER_BATCH`] on rayon's
/// thread pool; each stripe has its own seeded generator and results are
/// stored by stripe number, so the number of threads never changes the
/// result. At most one batch of samples is held at a time.
///
/// Choosing each stripe's colour from its clusters happens at the end, in
/// stripe order, because the steadiness rule looks at the previous stripe.
#[derive(Debug)]
pub struct DominantCollector {
    plan: ChunkPlan,
    settings: dominant::Settings,
    current: Option<(u32, Sampler)>,
    pending: Vec<(u32, Sampler)>,
    clusters: Vec<Option<Vec<Cluster>>>,
}

/// Finished stripes clustered together in parallel.
pub const CLUSTER_BATCH: usize = 64;

impl DominantCollector {
    /// A collector for `plan`'s stripes.
    pub fn new(plan: ChunkPlan, settings: dominant::Settings) -> Self {
        let stripes = usize::try_from(plan.stripes()).unwrap_or(usize::MAX);
        Self {
            plan,
            settings,
            current: None,
            pending: Vec::new(),
            clusters: vec![None; stripes],
        }
    }

    /// Samples `frame`'s pixels for the stripe its index belongs to.
    pub fn add_frame(&mut self, frame: &Frame) {
        let stripe = self.plan.stripe_of(frame.index());
        if self
            .current
            .as_ref()
            .is_none_or(|(current, _)| *current != stripe)
        {
            if let Some(finished) = self.current.take() {
                self.pending.push(finished);
                if self.pending.len() >= CLUSTER_BATCH {
                    self.cluster_pending();
                }
            }
            self.current = Some((stripe, Sampler::new(stripe)));
        }
        if let Some((_, sampler)) = self.current.as_mut() {
            let pixels: Vec<Srgb8> = frame.pixels().collect();
            sampler.add_pixels(&pixels);
        }
    }

    /// Clusters every finished stripe waiting in `pending`, in parallel.
    fn cluster_pending(&mut self) {
        let k = self.settings.k;
        let done: Vec<(u32, Vec<Cluster>)> = std::mem::take(&mut self.pending)
            .into_par_iter()
            .map(|(stripe, sampler)| (stripe, sampler.clusters(k)))
            .collect();
        for (stripe, clusters) in done {
            let slot = usize::try_from(stripe).unwrap_or(usize::MAX);
            if let Some(entry) = self.clusters.get_mut(slot) {
                *entry = Some(clusters);
            }
        }
    }

    /// One colour per stripe. Each is chosen in stripe order with
    /// [`dominant::choose`], following the previous stripe's colour when two
    /// clusters are nearly tied. Gaps are filled as in
    /// [`StripeAverager::finish`]. `None` if no stripe received anything.
    pub fn finish(mut self) -> Option<Vec<Srgb8>> {
        if let Some(finished) = self.current.take() {
            self.pending.push(finished);
        }
        self.cluster_pending();
        let vibrance = self.settings.vibrance;
        let mut previous: Option<Oklab> = None;
        let colours = self
            .clusters
            .iter()
            .map(|clusters| {
                let chosen = dominant::choose(clusters.as_deref()?, vibrance, previous)?;
                previous = Some(chosen.centre);
                Some(chosen.centre.to_srgb8())
            })
            .collect();
        fill_gaps(colours)
    }
}

/// The per-stripe state of either method.
enum Collector {
    Average(StripeAverager),
    // Boxed: the collector holds a random-number generator, which makes it
    // much larger than the averager.
    Dominant(Box<DominantCollector>),
}

impl Collector {
    fn add_frame(&mut self, frame: &Frame) {
        match self {
            Self::Average(averager) => averager.add_frame(frame),
            Self::Dominant(collector) => collector.add_frame(frame),
        }
    }

    fn finish(self) -> Option<Vec<Srgb8>> {
        match self {
            Self::Average(averager) => averager.finish(),
            Self::Dominant(collector) => collector.finish(),
        }
    }
}

/// Replaces each `None` with the nearest earlier colour, or for leading
/// `None`s the first colour. `None` if there is no colour at all.
pub fn fill_gaps(colours: Vec<Option<Srgb8>>) -> Option<Vec<Srgb8>> {
    let first = colours.iter().flatten().next().copied()?;
    let mut last = first;
    Some(
        colours
            .into_iter()
            .map(|colour| {
                if let Some(colour) = colour {
                    last = colour;
                }
                last
            })
            .collect(),
    )
}

/// Decodes `input` and returns one colour per stripe, as set by `options`.
///
/// `progress` is called after every decoded frame.
///
/// # Errors
///
/// [`Error::InvalidSettings`] for out-of-range dominant-colour settings
/// (checked before anything is decoded), [`Error::Video`] if probing, crop
/// detection or decoding fails, [`Error::CropOutsideFrame`] for a manual
/// crop that does not fit, and [`Error::NoFrames`] if the video has no
/// frames.
pub fn compute(
    tools: &Tools,
    input: &Path,
    options: &Options,
    progress: &mut dyn FnMut(Progress),
) -> Result<Barcode, Error> {
    compute_cancellable(tools, input, options, &mut |done| {
        progress(done);
        ControlFlow::Continue(())
    })
}

/// Which part of a video is decoded, and how.
struct Decoding {
    /// Where the part used starts, in milliseconds.
    start_ms: u64,
    /// Where it ends, in milliseconds.
    end_ms: u64,
    /// True when that is not the whole video.
    trimmed: bool,
    /// The output frame rate.
    frame_rate: video::Rational,
    /// Frames expected from the part used.
    expected: u64,
    /// See [`FrameRequest::keyframes_only`].
    keyframes_only: Option<u64>,
    /// The stream's clock, to cut the part's end on exactly.
    clock: Option<Clock>,
}

impl Decoding {
    /// The part of the video `info` describes that `options` asks for.
    ///
    /// # Errors
    ///
    /// [`Error::EmptyTrim`] when the trim leaves nothing.
    fn new(info: &video::VideoInfo, options: &Options) -> Result<Self, Error> {
        let video_ms = info.duration_ms();
        let (start_ms, end_ms) = options.trim.span(video_ms).ok_or(Error::EmptyTrim {
            trim: options.trim,
            duration_ms: video_ms,
        })?;
        let trimmed = start_ms > 0 || end_ms < video_ms;
        let duration_ms = end_ms - start_ms;
        if trimmed {
            log::info!(
                "using {} to {} of {}",
                crate::trim::clock_text(start_ms),
                crate::trim::clock_text(end_ms),
                crate::trim::clock_text(video_ms)
            );
        }
        let (frame_rate, expected, keyframes_only) = match options.mode {
            Mode::Full if trimmed => (
                info.frame_rate,
                frames_before(duration_ms, info.frame_rate),
                None,
            ),
            Mode::Full => (info.frame_rate, info.expected_frames(), None),
            Mode::Quick => (
                quick_rate(options.stripes, duration_ms),
                u64::from(options.stripes),
                Some(duration_ms),
            ),
        };
        Ok(Self {
            start_ms,
            end_ms,
            trimmed,
            frame_rate,
            expected,
            keyframes_only,
            clock: info.clock,
        })
    }

    /// The frames to decode from `input`, cropped to `crop`.
    fn request(&self, input: &Path, crop: Option<Crop>) -> FrameRequest {
        FrameRequest {
            input: input.to_path_buf(),
            width: ANALYSIS_WIDTH,
            height: ANALYSIS_HEIGHT,
            frame_rate: self.frame_rate,
            crop,
            // Time starts again at 0 at the start, which shows the frame on
            // screen then (see `FrameRequest::start_ms`).
            start_ms: (self.start_ms > 0).then_some(self.start_ms),
            // A full render stops after the last frame before the end
            // (`frames_before` counts them exactly); a quick one stops at its
            // duration (see `FrameRequest::keyframes_only`).
            frame_limit: (self.trimmed && self.keyframes_only.is_none())
                .then(|| u32::try_from(self.expected).unwrap_or(u32::MAX)),
            keyframes_only: self.keyframes_only,
            // Source frames from the end on are dropped before the fps
            // filter, which rounds each frame to the nearest output time
            // and so could show one starting after the end. Nothing is cut
            // at the start: the frame on screen there comes from before it.
            within: self.trimmed.then_some(Part {
                start_ms: 0,
                end_ms: self.end_ms,
                clock: self.clock,
            }),
        }
    }
}

/// Like [`compute`], but `progress` can stop the work by returning
/// [`ControlFlow::Break`]: `ffmpeg` is stopped at once and
/// [`Error::Cancelled`] is returned. `progress` is also called once with no
/// frames done when decoding is about to start, after probing and crop
/// detection, so a cancelled job never starts decoding.
///
/// # Errors
///
/// As [`compute`], plus [`Error::Cancelled`].
pub fn compute_cancellable(
    tools: &Tools,
    input: &Path,
    options: &Options,
    progress: &mut dyn FnMut(Progress) -> ControlFlow<()>,
) -> Result<Barcode, Error> {
    if options.method == Method::Dominant {
        options
            .dominant
            .validate()
            .map_err(Error::InvalidSettings)?;
    }
    let started = Instant::now();
    log::info!(
        "reading {} ({} render, {} stripes, {} colours, crop {}{})",
        input.display(),
        options.mode,
        options.stripes,
        options.method,
        options.crop,
        if options.trim.is_whole() {
            String::new()
        } else {
            format!(", from {}", options.trim)
        }
    );
    let info = probe(&tools.ffprobe, input)?;
    let decoding = Decoding::new(&info, options)?;
    let (start_ms, end_ms, expected) = (decoding.start_ms, decoding.end_ms, decoding.expected);
    let duration_ms = end_ms - start_ms;
    let plan = ChunkPlan::new(options.stripes, expected)?;
    let crop = match options.crop {
        CropMode::Auto => detect_crop(
            &tools.ffmpeg,
            input,
            &info,
            decoding.trimmed.then_some((start_ms, end_ms)),
        )?,
        CropMode::Off => None,
        CropMode::Manual(crop) if crop.fits(info.width, info.height) => Some(crop),
        CropMode::Manual(crop) => {
            return Err(Error::CropOutsideFrame {
                crop,
                width: info.width,
                height: info.height,
            });
        }
    };
    log::debug!(
        "the video is {}×{} at {} fps and {duration_ms} ms long; decoding {expected} frames at {} fps",
        info.width,
        info.height,
        info.frame_rate.readable(),
        decoding.frame_rate.readable()
    );
    match crop {
        Some(crop) => log::info!("cropping to {crop}"),
        None => log::info!("not cropping"),
    }
    let request = decoding.request(input, crop);

    let mut collector = match options.method {
        Method::Average => Collector::Average(StripeAverager::new(plan)),
        Method::Dominant => {
            Collector::Dominant(Box::new(DominantCollector::new(plan, options.dominant)))
        }
    };
    let mut report = |frames_done| {
        progress(Progress {
            frames_done,
            frames_expected: expected,
        })
        .is_break()
    };
    let cancelled = |done| {
        log::info!("cancelled after {done} of {expected} frames");
        Err(Error::Cancelled)
    };
    if report(0) {
        return cancelled(0);
    }
    let mut decoded = 0;
    // Returning early drops the frames, which stops ffmpeg.
    for (done, frame) in (1_u64..).zip(read_frames(&tools.ffmpeg, &request)?) {
        collector.add_frame(&frame?);
        decoded = done;
        if report(done) {
            return cancelled(done);
        }
    }
    let colours = collector.finish().ok_or_else(|| Error::NoFrames {
        input: input.to_path_buf(),
    })?;
    log::info!(
        "done: {decoded} frames in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    Ok(Barcode {
        colours,
        crop,
        duration_ms,
        trim: decoding.trimmed.then_some((start_ms, end_ms)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::FrameReader;
    use std::io::Cursor;

    const RED: Srgb8 = Srgb8::new(255, 0, 0);
    const BLUE: Srgb8 = Srgb8::new(0, 0, 255);
    const WHITE: Srgb8 = Srgb8::new(255, 255, 255);
    const BLACK: Srgb8 = Srgb8::new(0, 0, 0);

    /// 2×1 frames, each filled with one colour per entry.
    fn frames(colours: &[[Srgb8; 2]]) -> Vec<Frame> {
        let bytes: Vec<u8> = colours
            .iter()
            .flatten()
            .flat_map(|c| [c.r, c.g, c.b])
            .collect();
        FrameReader::new(Cursor::new(bytes), 2, 1)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn average(stripes: u32, expected: u64, colours: &[[Srgb8; 2]]) -> Option<Vec<Srgb8>> {
        let mut averager = StripeAverager::new(ChunkPlan::new(stripes, expected).unwrap());
        for frame in frames(colours) {
            averager.add_frame(&frame);
        }
        averager.finish()
    }

    #[test]
    fn each_stripe_averages_its_own_frames() {
        let colours = [[RED; 2], [RED; 2], [BLUE; 2], [BLUE; 2]];
        assert_eq!(average(2, 4, &colours), Some(vec![RED, BLUE]));
    }

    #[test]
    fn stripe_mean_is_in_linear_light() {
        // One stripe of black and white pixels averages to #bcbcbc.
        let colours = [[BLACK, WHITE], [WHITE, BLACK]];
        assert_eq!(
            average(1, 2, &colours),
            Some(vec![Srgb8::new(188, 188, 188)])
        );
    }

    #[test]
    fn all_pixels_of_a_frame_count() {
        let colours = [[RED, BLUE]];
        assert_eq!(average(1, 1, &colours), Some(vec![Srgb8::new(188, 0, 188)]));
    }

    #[test]
    fn extra_frames_join_the_last_stripe() {
        let colours = [[RED; 2], [BLUE; 2], [BLUE; 2]];
        assert_eq!(average(2, 2, &colours), Some(vec![RED, BLUE]));
    }

    #[test]
    fn more_stripes_than_frames_repeats_colours() {
        // 2 frames over 5 stripes: frames 0 and 1 go to stripes 0 and 2
        // (floor(i × 5 / 2) = 0, 2); the others copy the stripe before.
        let colours = [[RED; 2], [BLUE; 2]];
        assert_eq!(
            average(5, 2, &colours),
            Some(vec![RED, RED, BLUE, BLUE, BLUE])
        );
    }

    #[test]
    fn no_frames_gives_nothing() {
        assert_eq!(average(3, 10, &[]), None);
    }

    fn dominant(stripes: u32, expected: u64, colours: &[[Srgb8; 2]]) -> Option<Vec<Srgb8>> {
        let plan = ChunkPlan::new(stripes, expected).unwrap();
        let mut collector = DominantCollector::new(plan, dominant::Settings::default());
        for frame in frames(colours) {
            collector.add_frame(&frame);
        }
        collector.finish()
    }

    #[test]
    fn dominant_picks_one_colour_per_stripe() {
        let colours = [[RED; 2], [RED; 2], [BLUE; 2], [BLUE; 2]];
        assert_eq!(dominant(2, 4, &colours), Some(vec![RED, BLUE]));
    }

    #[test]
    fn dominant_does_not_blend_colours_like_average_does() {
        // Half red, half blue in one stripe: the average is a purple that is
        // not in the video; the dominant colour is one of the two.
        let colours = [[RED, BLUE], [RED, BLUE]];
        assert_eq!(average(1, 2, &colours), Some(vec![Srgb8::new(188, 0, 188)]));
        let picked = dominant(1, 2, &colours).unwrap();
        assert!(picked == vec![RED] || picked == vec![BLUE], "{picked:?}");
    }

    #[test]
    fn dominant_fills_gaps_and_handles_no_frames() {
        assert_eq!(
            dominant(5, 2, &[[RED; 2], [BLUE; 2]]),
            Some(vec![RED, RED, BLUE, BLUE, BLUE])
        );
        assert_eq!(dominant(3, 10, &[]), None);
    }

    /// One frame of `pixels` pixels per entry, `first` then `second` in the
    /// given counts (25 pixels, so the sampler keeps every one).
    fn two_colour_frames(counts: &[(usize, usize)], first: Srgb8, second: Srgb8) -> Vec<Frame> {
        let mut bytes = Vec::new();
        for &(a, b) in counts {
            for _ in 0..a {
                bytes.extend([first.r, first.g, first.b]);
            }
            for _ in 0..b {
                bytes.extend([second.r, second.g, second.b]);
            }
        }
        FrameReader::new(Cursor::new(bytes), 25, 1)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn steadiness_stops_near_ties_from_flickering() {
        // Two greys whose shares alternate 52/48 and 48/52 from stripe to
        // stripe: without steadiness the winner would flip every stripe.
        let (dark, light) = (Srgb8::new(100, 100, 100), Srgb8::new(160, 160, 160));
        let counts: Vec<(usize, usize)> = (0..20_usize)
            .map(|i| {
                if i.is_multiple_of(2) {
                    (13_usize, 12_usize)
                } else {
                    (12, 13)
                }
            })
            .collect();
        let frames = two_colour_frames(&counts, dark, light);

        let plan = ChunkPlan::new(20, 20).unwrap();
        let mut collector = DominantCollector::new(plan, dominant::Settings::default());
        for frame in &frames {
            collector.add_frame(frame);
        }
        assert_eq!(collector.finish(), Some(vec![dark; 20]));

        // Each stripe on its own (no previous colour) does flip.
        let alone: Vec<Srgb8> = frames
            .iter()
            .enumerate()
            .map(|(stripe, frame)| {
                let mut sampler = Sampler::new(u32::try_from(stripe).unwrap());
                sampler.add_pixels(&frame.pixels().collect::<Vec<_>>());
                sampler.dominant(dominant::Settings::default()).unwrap()
            })
            .collect();
        assert_eq!(alone[0], dark);
        assert_eq!(alone[1], light);
    }

    /// Many stripes of varied colour, clustered with `threads` threads.
    fn dominant_with_threads(threads: usize) -> Vec<Srgb8> {
        let colours: Vec<[Srgb8; 2]> = (0..400_u32)
            .map(|i| {
                let v = u8::try_from(i % 251).unwrap();
                [
                    Srgb8::new(v, v.wrapping_mul(3), 255 - v),
                    Srgb8::new(255 - v, v / 2, v.wrapping_mul(7)),
                ]
            })
            .collect();
        let plan = ChunkPlan::new(200, 400).unwrap();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            let mut collector = DominantCollector::new(plan, dominant::Settings::default());
            for frame in frames(&colours) {
                collector.add_frame(&frame);
            }
            collector.finish().unwrap()
        })
    }

    #[test]
    fn thread_count_never_changes_the_result() {
        // 200 stripes: several full batches of 64 plus a partial one.
        let one = dominant_with_threads(1);
        assert_eq!(one.len(), 200);
        assert_eq!(dominant_with_threads(2), one);
        assert_eq!(dominant_with_threads(8), one);
    }

    #[test]
    fn method_text_and_options() {
        assert_eq!("average".parse::<Method>(), Ok(Method::Average));
        assert_eq!(" dominant ".parse::<Method>(), Ok(Method::Dominant));
        for method in [Method::Average, Method::Dominant] {
            assert_eq!(method.to_string().parse::<Method>(), Ok(method));
        }
        let err = "median".parse::<Method>().unwrap_err();
        assert_eq!(err, r#"expected average or dominant, got "median""#);
        assert_eq!(Mode::Full.to_string(), "full");
        assert_eq!(Mode::Quick.to_string(), "quick");
        let options = Options::new(1920);
        assert_eq!(options.stripes, 1920);
        assert_eq!(options.crop, CropMode::Auto);
        assert_eq!(options.method, Method::Average);
        assert_eq!(options.dominant, dominant::Settings::default());
        assert_eq!(options.mode, Mode::Full);
    }

    #[test]
    fn quick_rate_gives_one_frame_per_stripe() {
        // 1920 stripes over 2 hours: 1920/7200 s, reduced.
        assert_eq!(
            quick_rate(1920, 7_200_000),
            video::Rational { num: 4, den: 15 }
        );
        // 8 stripes over 2 s: 4 per second.
        assert_eq!(quick_rate(8, 2000), video::Rational { num: 4, den: 1 });
        // Uneven durations stay exact.
        assert_eq!(
            quick_rate(50, 2001),
            video::Rational {
                num: 50_000,
                den: 2001
            }
        );
        // A zero duration cannot divide by zero.
        assert_eq!(quick_rate(4, 0), video::Rational { num: 4000, den: 1 });
        // Huge values are scaled down but keep their ratio closely.
        let huge = quick_rate(u32::MAX, u64::MAX);
        let ratio = f64::from(huge.num) / f64::from(huge.den);
        // u64::MAX is 2^64 - 1, which is 2^32 × 2^32 in f64.
        let two_to_32 = 4_294_967_296.0_f64;
        let expected = f64::from(u32::MAX) * 1000.0_f64 / (two_to_32 * two_to_32);
        assert!(
            (ratio / expected - 1.0_f64).abs() < 1e-6_f64,
            "{ratio} vs {expected}"
        );
    }

    #[test]
    fn every_frame_before_the_end_of_a_trimmed_part_is_counted() {
        let rate = |num, den| video::Rational { num, den };
        assert_eq!(frames_before(2000, rate(24, 1)), 48);
        // 23.976 frames in a second: frame 23 is at 0.959 s, frame 24 after
        // the end.
        assert_eq!(frames_before(1000, rate(24_000, 1001)), 24);
        // 8879 s at 23.976 fps: 212 883.1 frames, so frame 212 883 at
        // 8878.996 s is still inside.
        assert_eq!(frames_before(8_879_000, rate(24_000, 1001)), 212_884);
        // At 1 fps, frames at 0 s and 1 s start before 1.25 s, and before
        // 1.001 s; one exactly at the end does not count.
        assert_eq!(frames_before(1250, rate(1, 1)), 2);
        assert_eq!(frames_before(1001, rate(1, 1)), 2);
        assert_eq!(frames_before(1000, rate(1, 1)), 1);
        assert_eq!(frames_before(500, rate(3, 1)), 2);
        // Nothing is still one frame.
        assert_eq!(frames_before(0, rate(24, 1)), 1);
    }

    #[test]
    fn an_empty_trim_is_explained() {
        use crate::trim::TimePoint;
        let err = Error::EmptyTrim {
            trim: Trim {
                start: Some(TimePoint::FromStart(90_000)),
                end: Some(TimePoint::FromEnd(60_000)),
            },
            duration_ms: 120_000,
        };
        assert_eq!(
            err.to_string(),
            "nothing is left of the 2:00 video from 1:30 to -1:00: \
             the start must come before the end"
        );
        assert_eq!(Options::new(5).trim, Trim::default());
    }

    #[test]
    fn greatest_common_divisor() {
        assert_eq!(gcd(12, 18), 6);
        assert_eq!(gcd(7, 0), 7);
        assert_eq!(gcd(0, 0), 1);
    }

    #[test]
    fn crop_mode_text() {
        assert_eq!("auto".parse::<CropMode>(), Ok(CropMode::Auto));
        assert_eq!(" off ".parse::<CropMode>(), Ok(CropMode::Off));
        let manual = CropMode::Manual(Crop {
            width: 1920,
            height: 800,
            x: 0,
            y: 140,
        });
        assert_eq!("1920:800:0:140".parse::<CropMode>(), Ok(manual));
        for mode in [CropMode::Auto, CropMode::Off, manual] {
            assert_eq!(mode.to_string().parse::<CropMode>(), Ok(mode));
        }
        assert_eq!(CropMode::default(), CropMode::Auto);
        let err = "sometimes".parse::<CropMode>().unwrap_err();
        assert!(err.starts_with("expected auto, off or W:H:X:Y"), "{err}");
    }

    #[test]
    fn crop_outside_frame_message() {
        let err = Error::CropOutsideFrame {
            crop: Crop {
                width: 1920,
                height: 800,
                x: 0,
                y: 300,
            },
            width: 1920,
            height: 1080,
        };
        assert_eq!(
            err.to_string(),
            "crop 1920:800:0:300 does not fit inside the 1920×1080 video"
        );
    }

    #[test]
    fn fill_gaps_cases() {
        assert_eq!(fill_gaps(vec![]), None);
        assert_eq!(fill_gaps(vec![None, None]), None);
        assert_eq!(
            fill_gaps(vec![None, Some(RED), None, Some(BLUE), None]),
            Some(vec![RED, RED, RED, BLUE, BLUE])
        );
        assert_eq!(fill_gaps(vec![Some(BLUE)]), Some(vec![BLUE]));
    }

    fn missing_tools() -> Tools {
        Tools {
            ffmpeg: PathBuf::from("no-such-ffmpeg"),
            ffprobe: PathBuf::from("no-such-ffprobe"),
        }
    }

    fn dominant_options(k: usize, vibrance: f64) -> Options {
        Options {
            method: Method::Dominant,
            dominant: dominant::Settings { k, vibrance },
            ..Options::new(4)
        }
    }

    #[test]
    fn invalid_dominant_settings_are_reported_before_decoding() {
        // The tools do not exist, so reaching FFmpeg would give a Run error;
        // InvalidSettings shows the check happens first.
        for options in [
            dominant_options(0, 1.0),
            dominant_options(9, 1.0),
            dominant_options(5, -1.0),
        ] {
            let err = compute(
                &missing_tools(),
                Path::new("clip.mkv"),
                &options,
                &mut |_| {},
            )
            .unwrap_err();
            assert!(matches!(err, Error::InvalidSettings(_)), "{err:?}");
        }
        let err = compute(
            &missing_tools(),
            Path::new("clip.mkv"),
            &dominant_options(0, 1.0),
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid dominant-colour settings: k must be 3 to 8, not 0"
        );
    }

    #[test]
    fn valid_dominant_settings_reach_decoding() {
        for k in [3, 8] {
            let err = compute(
                &missing_tools(),
                Path::new("clip.mkv"),
                &dominant_options(k, 0.0),
                &mut |_| {},
            )
            .unwrap_err();
            assert!(
                matches!(err, Error::Video(video::Error::Run { .. })),
                "k = {k}: {err:?}"
            );
        }
    }

    #[test]
    fn dominant_settings_are_ignored_by_the_average_method() {
        let options = Options {
            dominant: dominant::Settings {
                k: 0,
                vibrance: f64::NAN,
            },
            ..Options::new(4)
        };
        let err = compute(
            &missing_tools(),
            Path::new("clip.mkv"),
            &options,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(
            matches!(err, Error::Video(video::Error::Run { .. })),
            "{err:?}"
        );
    }

    #[test]
    fn average_stripes_reports_missing_tools() {
        let tools = Tools {
            ffmpeg: PathBuf::from("no-such-ffmpeg"),
            ffprobe: PathBuf::from("no-such-ffprobe"),
        };
        let err =
            compute(&tools, Path::new("clip.mkv"), &Options::new(4), &mut |_| {}).unwrap_err();
        assert!(
            matches!(err, Error::Video(video::Error::Run { .. })),
            "{err:?}"
        );
    }
}

//! Turning a video into one colour per stripe.
//!
//! Every frame is decoded at a small analysis size, every pixel of every frame
//! is added to its stripe's linear-light mean, and each mean becomes that
//! stripe's colour. Frames are added in decoding order, so the result is the
//! same on every run and every machine.
//!
//! Black bars are cropped away first (see [`CropMode`]), so they do not darken
//! every stripe.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use crate::colour::{LinearMean, LinearRgb, Srgb8};
use crate::video::{
    self, ChunkPlan, Crop, Frame, FrameRequest, Progress, detect_crop, probe, read_frames,
};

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

/// A computed barcode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Barcode {
    /// One colour per stripe.
    pub colours: Vec<Srgb8>,
    /// The crop that was applied, if any.
    pub crop: Option<Crop>,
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

/// Decodes `input` and returns one average colour per stripe, after
/// cropping according to `crop_mode`.
///
/// `progress` is called after every decoded frame.
///
/// # Errors
///
/// [`Error::Video`] if probing, crop detection or decoding fails,
/// [`Error::CropOutsideFrame`] for a manual crop that does not fit, and
/// [`Error::NoFrames`] if the video has no frames.
pub fn average_stripes(
    tools: &Tools,
    input: &Path,
    stripes: u32,
    crop_mode: CropMode,
    progress: &mut dyn FnMut(Progress),
) -> Result<Barcode, Error> {
    let info = probe(&tools.ffprobe, input)?;
    let expected = info.expected_frames();
    let plan = ChunkPlan::new(stripes, expected)?;
    let crop = match crop_mode {
        CropMode::Auto => detect_crop(&tools.ffmpeg, input, &info)?,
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
    let request = FrameRequest {
        input: input.to_path_buf(),
        width: ANALYSIS_WIDTH,
        height: ANALYSIS_HEIGHT,
        frame_rate: info.frame_rate,
        crop,
        start_ms: None,
        frame_limit: None,
    };

    let mut averager = StripeAverager::new(plan);
    for (done, frame) in (1_u64..).zip(read_frames(&tools.ffmpeg, &request)?) {
        averager.add_frame(&frame?);
        progress(Progress {
            frames_done: done,
            frames_expected: expected,
        });
    }
    let colours = averager.finish().ok_or_else(|| Error::NoFrames {
        input: input.to_path_buf(),
    })?;
    Ok(Barcode { colours, crop })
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

    #[test]
    fn average_stripes_reports_missing_tools() {
        let tools = Tools {
            ffmpeg: PathBuf::from("no-such-ffmpeg"),
            ffprobe: PathBuf::from("no-such-ffprobe"),
        };
        let err = average_stripes(
            &tools,
            Path::new("clip.mkv"),
            4,
            CropMode::Auto,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(
            matches!(err, Error::Video(video::Error::Run { .. })),
            "{err:?}"
        );
    }
}

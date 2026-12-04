//! Finding black bars: letterbox (top and bottom) and pillarbox (sides).
//!
//! FFmpeg's own `cropdetect` filter is GPL-only and missing from the LGPL
//! build frameprint ships, so detection happens here, on decoded frames:
//!
//! 1. Short samples are decoded at points spread over the video, skipping the
//!    first and last 5% (logos and credits often have other framing). Only
//!    keyframes are decoded: an exact seek otherwise decodes every frame
//!    back to the previous keyframe, and the picture area is just as visible
//!    in a keyframe. For a trimmed video the points are spread over the part
//!    used instead, and frames from outside it are ignored, so framing the
//!    barcode never shows cannot stop its bars from being cropped. A sample
//!    with no keyframe of the part on screen at its start (before the part's
//!    first keyframe) decodes a few ordinary frames from its start instead.
//! 2. In each frame, a row is picture if its average brightness is above a
//!    small threshold; columns are then measured within those rows. That
//!    gives the frame's picture box. All-black frames give nothing.
//! 3. The boxes of all frames are combined into the smallest rectangle that
//!    contains every one of them, so a dark scene can never cut real picture.
//! 4. An axis that loses under 2% is left uncropped (noise), and a crop that
//!    would keep under 40% of either side is ignored as a mistake.
//!
//! Coordinates are in the orientation frames are stored in; see
//! [`FrameRequest`] for why rotation is never applied.

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use super::{Crop, Error, Frame, FrameRequest, Part, VideoInfo, read_frames};
use crate::colour::Srgb8;

/// Average brightness (0 to 255) above which a row or column counts as
/// picture rather than black bar.
const BLACK_LIMIT: u64 = 16;
/// Frames decoded per sample.
const FRAMES_PER_SAMPLE: u32 = 3;
/// About one sample per this many seconds of video.
const SECONDS_PER_SAMPLE: f64 = 2.0;
const MIN_SAMPLES: u32 = 3;
const MAX_SAMPLES: u32 = 30;
/// Part of the video skipped at each end, as a fraction of the duration.
const EDGE_SKIP: f64 = 0.05;
/// Samples decoded at the same time.
const PARALLEL_SAMPLES: usize = 4;
/// Axes that would lose less than this (in percent) are not cropped.
const MIN_REMOVED_PERCENT: u64 = 2;
/// Crops that keep less than this (in percent) of a side are ignored.
const MIN_KEPT_PERCENT: u64 = 40;
/// Largest frame side decoded for detection; bigger videos are sampled at a
/// reduced size and the result is scaled back.
const MAX_ANALYSIS_SIDE: u32 = 4096;

impl fmt::Display for Crop {
    /// Formats as `W:H:X:Y`, the form FFmpeg and `--crop` use.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}:{}", self.width, self.height, self.x, self.y)
    }
}

impl FromStr for Crop {
    type Err = String;

    /// Parses `W:H:X:Y`; width and height must be at least 1.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("expected W:H:X:Y with whole numbers, got {text:?}");
        let parts: Vec<u32> = text
            .split(':')
            .map(|part| part.trim().parse().map_err(|_| invalid()))
            .collect::<Result<_, _>>()?;
        let [width, height, x, y] = parts[..] else {
            return Err(invalid());
        };
        if width == 0 || height == 0 {
            return Err(format!(
                "crop width and height must be at least 1, got {text:?}"
            ));
        }
        Ok(Self {
            width,
            height,
            x,
            y,
        })
    }
}

impl Crop {
    /// True if the crop lies entirely inside a `width` × `height` frame.
    pub fn fits(&self, width: u32, height: u32) -> bool {
        let right = u64::from(self.x) + u64::from(self.width);
        let bottom = u64::from(self.y) + u64::from(self.height);
        self.width > 0
            && self.height > 0
            && right <= u64::from(width)
            && bottom <= u64::from(height)
    }

    /// The smallest crop containing both `self` and `other`.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        let right = (u64::from(self.x) + u64::from(self.width))
            .max(u64::from(other.x) + u64::from(other.width));
        let bottom = (u64::from(self.y) + u64::from(self.height))
            .max(u64::from(other.y) + u64::from(other.height));
        Self {
            x: left,
            y: top,
            width: u32::try_from(right - u64::from(left)).unwrap_or(u32::MAX),
            height: u32::try_from(bottom - u64::from(top)).unwrap_or(u32::MAX),
        }
    }
}

/// Times (in milliseconds) at which to sample a video of `duration` seconds:
/// about one per 2 s, at least 3 and at most 30, evenly spread between 5% and
/// 95% of the duration.
pub fn sample_times_ms(duration: f64) -> Vec<u64> {
    if !duration.is_finite() || duration <= 0.0_f64 {
        return Vec::new();
    }
    let wanted = (duration / SECONDS_PER_SAMPLE).ceil();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "positive and finite; `as` saturates huge values before the clamp"
    )]
    let count = (wanted as u32).clamp(MIN_SAMPLES, MAX_SAMPLES);
    let start = duration * EDGE_SKIP;
    let span = duration * (1.0_f64 - 2.0_f64 * EDGE_SKIP);
    (0..count)
        .map(|i| {
            let seconds = start + span * (f64::from(i) + 0.5_f64) / f64::from(count);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "between 0 and the positive, finite duration"
            )]
            let ms = (seconds * 1000.0_f64).round() as u64;
            ms
        })
        .collect()
}

/// Perceived brightness of an 8-bit sRGB pixel, 0 to 255 (Rec. 709 weights
/// in integer arithmetic).
fn brightness(pixel: Srgb8) -> u64 {
    (54 * u64::from(pixel.r) + 183 * u64::from(pixel.g) + 19 * u64::from(pixel.b)) >> 8
}

/// The picture area of one frame: rows whose average brightness is above the
/// black limit, then columns measured within those rows. `None` for a frame
/// with no picture (all black).
pub fn content_box(frame: &Frame) -> Option<Crop> {
    let (width, height) = (frame.width(), frame.height());
    let row_is_picture = |y: u32| {
        frame
            .row(y)
            .is_some_and(|row| row.map(brightness).sum::<u64>() > BLACK_LIMIT * u64::from(width))
    };
    let top = (0..height).find(|&y| row_is_picture(y))?;
    let bottom = (top..height).rev().find(|&y| row_is_picture(y))?;

    let mut column_sums = vec![0_u64; usize::try_from(width).unwrap_or(0)];
    for y in top..=bottom {
        if let Some(row) = frame.row(y) {
            for (sum, pixel) in column_sums.iter_mut().zip(row) {
                *sum += brightness(pixel);
            }
        }
    }
    let rows = u64::from(bottom - top + 1);
    let column_is_picture = |sum: &u64| *sum > BLACK_LIMIT * rows;
    let left = column_sums.iter().position(column_is_picture)?;
    let right = column_sums.iter().rposition(column_is_picture)?;

    Some(Crop {
        x: u32::try_from(left).ok()?,
        y: top,
        width: u32::try_from(right - left + 1).ok()?,
        height: bottom - top + 1,
    })
}

/// Turns a detected picture box into the crop to use in a `width` × `height`
/// video, or `None` for no crop.
///
/// The box is clamped to the frame. An axis that would lose under 2% is
/// left whole. If nothing is left to crop, or the crop would keep under 40%
/// of either side (most likely dark scenes mistaken for bars), the result
/// is `None`.
pub fn sanitise(found: Crop, width: u32, height: u32) -> Option<Crop> {
    let (x, crop_width) = sanitise_axis(found.x, found.width, width)?;
    let (y, crop_height) = sanitise_axis(found.y, found.height, height)?;
    if crop_width == width && crop_height == height {
        return None;
    }
    Some(Crop {
        width: crop_width,
        height: crop_height,
        x,
        y,
    })
}

/// One axis of [`sanitise`]: start and length, or `None` if too little would
/// be kept.
fn sanitise_axis(start: u32, length: u32, full: u32) -> Option<(u32, u32)> {
    if full == 0 || start >= full {
        return None;
    }
    let length = length.min(full - start);
    let removed = u64::from(full - length);
    if removed * 100 < MIN_REMOVED_PERCENT * u64::from(full) {
        return Some((0, full));
    }
    if u64::from(length) * 100 < MIN_KEPT_PERCENT * u64::from(full) {
        return None;
    }
    Some((start, length))
}

/// How much smaller frames are decoded for detection: 1 for normal videos,
/// more for videos with a side above 4096 pixels.
fn reduction(width: u32, height: u32) -> u32 {
    width.max(height).div_ceil(MAX_ANALYSIS_SIDE).max(1)
}

/// Maps a crop found in a `reduced` frame back to the `full` frame (both as
/// width, height).
///
/// Each axis uses its own exact ratio `full / reduced`, which is not a whole
/// number when the full side is not a multiple of the reduction (5001 px
/// analysed at 2500). The start edge is rounded down and the end edge up, so
/// the result always contains every source pixel the reduced box covered and
/// never cuts a picture row or column.
fn scale_up(crop: Crop, reduced: (u32, u32), full: (u32, u32)) -> Crop {
    let (x, width) = scale_axis(crop.x, crop.width, reduced.0, full.0);
    let (y, height) = scale_axis(crop.y, crop.height, reduced.1, full.1);
    Crop {
        width,
        height,
        x,
        y,
    }
}

/// One axis of [`scale_up`]: start and length in the full frame.
fn scale_axis(start: u32, length: u32, reduced: u32, full: u32) -> (u32, u32) {
    if reduced == 0 {
        return (start, length);
    }
    let (reduced, full_side) = (u64::from(reduced), u64::from(full));
    let end = u64::from(start) + u64::from(length);
    let full_start = (u64::from(start) * full_side / reduced).min(full_side);
    let full_end = (end * full_side).div_ceil(reduced).min(full_side);
    (
        u32::try_from(full_start).unwrap_or(full),
        u32::try_from(full_end - full_start.min(full_end)).unwrap_or(0),
    )
}

/// Decodes one sample and returns the union of its frames' picture boxes,
/// using only frames from `span_ms` when given.
///
/// Keyframes are decoded first: the one on screen at the sample's start,
/// which a trimmed part must hold. When the part has none by then (its
/// keyframe before the sample is outside it, and the next may look nothing
/// like the frames before it), the sample decodes ordinary frames from its
/// start instead, still only from the part and still only a few.
fn sample(
    ffmpeg: &Path,
    input: &Path,
    info: &VideoInfo,
    start_ms: u64,
    span_ms: Option<(u64, u64)>,
) -> Result<Option<Crop>, Error> {
    let factor = reduction(info.width, info.height);
    let reduced = ((info.width / factor).max(1), (info.height / factor).max(1));
    let request = |keyframes_only: Option<u64>| FrameRequest {
        input: input.to_path_buf(),
        width: reduced.0,
        height: reduced.1,
        frame_rate: info.frame_rate,
        crop: None,
        start_ms: Some(start_ms),
        frame_limit: Some(FRAMES_PER_SAMPLE),
        keyframes_only,
        within: span_ms.map(|(part_start, part_end)| Part {
            start_ms: part_start,
            // Keyframes only from the part up to the sample's own time (to
            // the millisecond it is given in). Without the one on screen
            // then, the first later keyframe would be repeated back to the
            // sample's start and stand for frames it may not look like.
            end_ms: if keyframes_only.is_some() {
                part_end.min(start_ms.saturating_add(1))
            } else {
                part_end
            },
            clock: info.clock,
        }),
    };
    let found = match picture_in(ffmpeg, &request(Some(info.duration_ms())))? {
        Decoded::Frames(found) => found,
        Decoded::Nothing => match picture_in(ffmpeg, &request(None))? {
            Decoded::Frames(found) => found,
            Decoded::Nothing => None,
        },
    };
    Ok(found.map(|crop| scale_up(crop, reduced, (info.width, info.height))))
}

/// What decoding a sample gave.
enum Decoded {
    /// No frames at all.
    Nothing,
    /// Frames, with the union of their picture boxes (`None` if all black).
    Frames(Option<Crop>),
}

/// The frames `request` gives, and their picture.
fn picture_in(ffmpeg: &Path, request: &FrameRequest) -> Result<Decoded, Error> {
    let mut frames = 0_u32;
    let mut found: Option<Crop> = None;
    for frame in read_frames(ffmpeg, request)? {
        frames += 1;
        if let Some(picture) = content_box(&frame?) {
            found = Some(found.map_or(picture, |so_far| so_far.union(picture)));
        }
    }
    Ok(if frames == 0 {
        Decoded::Nothing
    } else {
        Decoded::Frames(found)
    })
}

/// Times (in milliseconds from the video's start) at which to sample the
/// part `span_ms` of it, or the whole video for `None`: spread as in
/// [`sample_times_ms`], over the part's own length.
fn sample_times_in(info: &VideoInfo, span_ms: Option<(u64, u64)>) -> Vec<u64> {
    match span_ms {
        Some((start, end)) => {
            #[expect(
                clippy::cast_precision_loss,
                reason = "exact for any length under 285 000 years"
            )]
            let seconds = end.saturating_sub(start) as f64 / 1000.0_f64;
            sample_times_ms(seconds)
                .into_iter()
                .map(|ms| ms + start)
                .collect()
        }
        None => sample_times_ms(info.duration),
    }
}

/// Finds black bars in `input` and returns the crop that removes them, or
/// `None` if there are none (or none can be detected reliably).
///
/// `span_ms` limits detection to the part of the video used, as `start..end`
/// milliseconds; `None` looks at the whole video.
///
/// Samples are decoded a few at a time in parallel; combining them takes the
/// union, which does not depend on the order, so the result is always the
/// same.
///
/// # Errors
///
/// The first error, if every sample failed (for example because `ffmpeg`
/// cannot be run). Samples that fail while others succeed are ignored.
pub fn detect_crop(
    ffmpeg: &Path,
    input: &Path,
    info: &VideoInfo,
    span_ms: Option<(u64, u64)>,
) -> Result<Option<Crop>, Error> {
    let times = sample_times_in(info, span_ms);
    let mut results = Vec::with_capacity(times.len());
    for batch in times.chunks(PARALLEL_SAMPLES) {
        std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .map(|&start_ms| {
                    scope.spawn(move || sample(ffmpeg, input, info, start_ms, span_ms))
                })
                .collect();
            for handle in handles {
                results.push(handle.join().unwrap_or_else(|_| {
                    Err(Error::InvalidRequest(
                        "crop detection thread panicked".to_owned(),
                    ))
                }));
            }
        });
    }

    let mut found: Option<Crop> = None;
    let mut first_error = None;
    let mut any_success = false;
    for result in results {
        match result {
            Ok(picture) => {
                any_success = true;
                if let Some(picture) = picture {
                    found = Some(found.map_or(picture, |so_far| so_far.union(picture)));
                }
            }
            Err(err) => {
                log::debug!("a crop detection sample failed: {err}");
                first_error.get_or_insert(err);
            }
        }
    }
    if !any_success && let Some(err) = first_error {
        return Err(err);
    }
    Ok(found.and_then(|picture| sanitise(picture, info.width, info.height)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::FrameReader;
    use std::io::Cursor;

    const BLACK: Srgb8 = Srgb8::new(0, 0, 0);
    const GREY: Srgb8 = Srgb8::new(128, 128, 128);

    fn crop(width: u32, height: u32, x: u32, y: u32) -> Crop {
        Crop {
            width,
            height,
            x,
            y,
        }
    }

    /// A `width` × `height` frame, black except `picture`, which is `colour`.
    fn frame(width: u32, height: u32, picture: Option<Crop>, colour: Srgb8) -> Frame {
        let mut bytes = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let inside = picture.is_some_and(|p| {
                    x >= p.x && x < p.x + p.width && y >= p.y && y < p.y + p.height
                });
                let pixel = if inside { colour } else { BLACK };
                bytes.extend([pixel.r, pixel.g, pixel.b]);
            }
        }
        FrameReader::new(Cursor::new(bytes), width, height)
            .unwrap()
            .next_frame()
            .unwrap()
            .unwrap()
    }

    #[test]
    fn crop_text_round_trips() {
        let c: Crop = "1920:800:0:140".parse().unwrap();
        assert_eq!(c, crop(1920, 800, 0, 140));
        assert_eq!(c.to_string(), "1920:800:0:140");
        assert_eq!(" 4 : 3 : 2 : 1 ".parse::<Crop>().unwrap(), crop(4, 3, 2, 1));
    }

    #[test]
    fn invalid_crop_text_is_rejected() {
        for bad in ["", "1:2:3", "1:2:3:4:5", "a:2:3:4", "-1:2:3:4", "1.5:2:3:4"] {
            let err = bad.parse::<Crop>().unwrap_err();
            assert!(err.contains("W:H:X:Y"), "{bad:?}: {err}");
        }
        for bad in ["0:2:0:0", "2:0:0:0"] {
            let err = bad.parse::<Crop>().unwrap_err();
            assert!(err.contains("at least 1"), "{bad:?}: {err}");
        }
    }

    #[test]
    fn fits_checks_every_edge() {
        assert!(crop(1920, 800, 0, 140).fits(1920, 1080));
        assert!(crop(1920, 1080, 0, 0).fits(1920, 1080));
        assert!(!crop(1920, 800, 1, 140).fits(1920, 1080));
        assert!(!crop(1920, 800, 0, 281).fits(1920, 1080));
        assert!(!crop(0, 800, 0, 0).fits(1920, 1080));
        assert!(!crop(u32::MAX, 1, u32::MAX, 0).fits(u32::MAX, 1));
    }

    #[test]
    fn union_is_the_smallest_rectangle_containing_both() {
        let a = crop(10, 10, 5, 5);
        let b = crop(4, 30, 12, 0);
        assert_eq!(a.union(b), crop(11, 30, 5, 0));
        assert_eq!(a.union(b), b.union(a));
        assert_eq!(a.union(a), a);
    }

    #[test]
    fn sample_times_are_spread_inside_the_middle_90_percent() {
        let times = sample_times_ms(7200.0);
        assert_eq!(times.len(), 30);
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(times[0] > 360_000, "{}", times[0]);
        assert!(*times.last().unwrap() < 6_840_000);

        assert_eq!(sample_times_ms(2.0).len(), 3);
        assert_eq!(sample_times_ms(20.0).len(), 10);
        assert_eq!(sample_times_ms(2.0), [400, 1000, 1600]);
        assert_eq!(sample_times_ms(0.0), Vec::<u64>::new());
        assert_eq!(sample_times_ms(f64::NAN), Vec::<u64>::new());
        assert_eq!(sample_times_ms(-1.0), Vec::<u64>::new());
    }

    #[test]
    fn a_trimmed_part_is_sampled_only_inside_itself() {
        let info = VideoInfo {
            width: 1920,
            height: 1080,
            frame_rate: crate::video::Rational { num: 24, den: 1 },
            duration: 7200.0,
            frame_count: None,
            clock: None,
        };
        // The whole video: as before.
        assert_eq!(sample_times_in(&info, None), sample_times_ms(7200.0));
        // 2 s from 60 s on: spread like a 2 s video, 60 s later.
        assert_eq!(
            sample_times_in(&info, Some((60_000, 62_000))),
            [60_400, 61_000, 61_600]
        );
        let times = sample_times_in(&info, Some((60_000, 120_000)));
        assert_eq!(times.len(), 30);
        assert!(times.iter().all(|&ms| (63_000..117_000).contains(&ms)));
        assert_eq!(
            sample_times_in(&info, Some((5000, 5000))),
            Vec::<u64>::new()
        );
    }

    #[test]
    fn brightness_uses_rec709_weights() {
        assert_eq!(brightness(BLACK), 0);
        assert_eq!(brightness(Srgb8::new(255, 255, 255)), 255);
        assert_eq!(brightness(Srgb8::new(0, 255, 0)), 182);
        assert_eq!(brightness(Srgb8::new(0, 0, 255)), 18);
    }

    #[test]
    fn finds_a_letterbox() {
        let picture = crop(32, 12, 0, 6);
        assert_eq!(
            content_box(&frame(32, 24, Some(picture), GREY)),
            Some(picture)
        );
    }

    #[test]
    fn finds_a_pillarbox() {
        let picture = crop(24, 18, 4, 0);
        assert_eq!(
            content_box(&frame(32, 18, Some(picture), GREY)),
            Some(picture)
        );
    }

    #[test]
    fn finds_a_windowbox() {
        let picture = crop(20, 10, 6, 3);
        assert_eq!(
            content_box(&frame(32, 18, Some(picture), GREY)),
            Some(picture)
        );
    }

    #[test]
    fn black_frame_has_no_picture() {
        assert_eq!(content_box(&frame(16, 9, None, GREY)), None);
    }

    #[test]
    fn very_dark_picture_counts_as_black() {
        let dark = Srgb8::new(10, 10, 10);
        assert_eq!(
            content_box(&frame(16, 9, Some(crop(16, 9, 0, 0)), dark)),
            None
        );
    }

    #[test]
    fn a_few_bright_pixels_in_a_bar_do_not_count() {
        // One bright pixel in a 32-wide black row: average 255 / 32 < 16.
        let mut f = frame(32, 4, Some(crop(32, 2, 0, 2)), GREY);
        let mut bytes = f.as_bytes().to_vec();
        bytes[0..3].copy_from_slice(&[255, 255, 255]);
        f = FrameReader::new(Cursor::new(bytes), 32, 4)
            .unwrap()
            .next_frame()
            .unwrap()
            .unwrap();
        assert_eq!(content_box(&f), Some(crop(32, 2, 0, 2)));
    }

    #[test]
    fn sanitise_keeps_real_bars() {
        // 2.39:1 inside 16:9.
        assert_eq!(
            sanitise(crop(1920, 804, 0, 138), 1920, 1080),
            Some(crop(1920, 804, 0, 138))
        );
        // 4:3 inside 16:9.
        assert_eq!(
            sanitise(crop(1440, 1080, 240, 0), 1920, 1080),
            Some(crop(1440, 1080, 240, 0))
        );
    }

    #[test]
    fn sanitise_ignores_tiny_borders_per_axis() {
        // 4 px off each side horizontally (under 2%) is noise; the
        // letterbox stays.
        assert_eq!(
            sanitise(crop(1912, 804, 4, 138), 1920, 1080),
            Some(crop(1920, 804, 0, 138))
        );
        assert_eq!(sanitise(crop(1912, 1076, 4, 2), 1920, 1080), None);
        assert_eq!(sanitise(crop(1920, 1080, 0, 0), 1920, 1080), None);
    }

    #[test]
    fn sanitise_rejects_crops_that_keep_too_little() {
        assert_eq!(sanitise(crop(1920, 400, 0, 340), 1920, 1080), None);
        assert_eq!(sanitise(crop(700, 1080, 600, 0), 1920, 1080), None);
        // Exactly 40% is kept.
        assert_eq!(
            sanitise(crop(1920, 432, 0, 324), 1920, 1080),
            Some(crop(1920, 432, 0, 324))
        );
    }

    #[test]
    fn sanitise_clamps_to_the_frame() {
        assert_eq!(
            sanitise(crop(5000, 804, 0, 138), 1920, 1080),
            Some(crop(1920, 804, 0, 138))
        );
        assert_eq!(sanitise(crop(10, 10, 1920, 0), 1920, 1080), None);
        assert_eq!(sanitise(crop(10, 10, 0, 0), 0, 1080), None);
    }

    #[test]
    fn large_videos_are_analysed_smaller() {
        assert_eq!(reduction(1920, 1080), 1);
        assert_eq!(reduction(4096, 2160), 1);
        assert_eq!(reduction(7680, 4320), 2);
        assert_eq!(reduction(12_288, 6480), 3);
        assert_eq!(reduction(0, 0), 1);
    }

    #[test]
    fn scaling_up_by_an_exact_factor_is_exact() {
        assert_eq!(
            scale_up(crop(3840, 1608, 0, 276), (3840, 2160), (7680, 4320)),
            crop(7680, 3216, 0, 552)
        );
        assert_eq!(
            scale_up(crop(2000, 900, 250, 0), (2500, 900), (5000, 900)),
            crop(4000, 900, 500, 0)
        );
    }

    #[test]
    fn scaling_up_with_an_uneven_ratio_keeps_the_far_edge() {
        // 5001 px analysed at 2500: [250, 2250) is really [500.1, 4500.9),
        // so the crop must reach source column 4500 inclusive.
        let scaled = scale_up(crop(2000, 900, 250, 0), (2500, 900), (5001, 900));
        assert_eq!(scaled, crop(4001, 900, 500, 0));
        // Multiplying by the whole factor 2 would end at 4500, cutting it.
        assert_eq!(scaled.x + scaled.width, 4501);
        // Height uses its own ratio: [101, 1101) × 4321/2160 is
        // [202.05, 2202.5), so rows 202 to 2202.
        let tall = scale_up(crop(10, 1000, 0, 101), (10, 2160), (10, 4321));
        assert_eq!(tall, crop(10, 2001, 0, 202));
    }

    #[test]
    fn scaling_up_the_whole_frame_gives_the_whole_frame() {
        assert_eq!(
            scale_up(crop(2500, 1406, 0, 0), (2500, 1406), (5001, 2813)),
            crop(5001, 2813, 0, 0)
        );
        // Same size: unchanged.
        assert_eq!(
            scale_up(crop(1440, 1080, 240, 0), (1920, 1080), (1920, 1080)),
            crop(1440, 1080, 240, 0)
        );
    }

    #[test]
    fn scaled_crop_always_contains_the_exact_source_interval() {
        // For every reduced interval, the mapped one covers the real
        // [start × ratio, end × ratio) and stays inside the frame.
        let (reduced, full) = (37_u32, 101_u32);
        for start in 0..reduced {
            for length in 1..=(reduced - start) {
                let (x, width) = scale_axis(start, length, reduced, full);
                let end = x + width;
                assert!(u64::from(x) * u64::from(reduced) <= u64::from(start) * u64::from(full));
                assert!(
                    u64::from(end) * u64::from(reduced)
                        >= u64::from(start + length) * u64::from(full)
                );
                assert!(end <= full);
            }
        }
    }

    #[test]
    fn detect_crop_reports_a_missing_ffmpeg() {
        let info = VideoInfo {
            width: 1920,
            height: 1080,
            frame_rate: crate::video::Rational { num: 24, den: 1 },
            duration: 10.0,
            frame_count: None,
            clock: None,
        };
        let err =
            detect_crop(Path::new("no-such-ffmpeg"), Path::new("x.mkv"), &info, None).unwrap_err();
        assert!(matches!(err, Error::Run { .. }), "{err:?}");
    }
}

//! The skyline and waveform layouts: the strip, with each stripe a bar whose
//! height follows its lightness, standing on the bottom edge (skyline) or
//! mirrored about the middle (waveform). Above and below the bars is
//! transparent.
//!
//! Heights are scaled to the film: the darkest stripes are low and the
//! brightest reach the full height, so a dark film still fills the frame and
//! shows its rises and falls. The range runs between the 2nd and 98th
//! percentiles of the stripes' lightness, so a single flash or white logo
//! cannot flatten the rest; stripes beyond it are at the floor or the top.

use super::wheel::{corners_differ, count_f64, paint, slice_of};
use super::{Error, Image};
use crate::colour::Srgb8;

/// The lowest bar, as a share of the full height, so black stretches (fades,
/// credits) still show rather than leaving gaps.
pub const FLOOR: f64 = 0.03;

/// Lightness at or below this percentile gives the lowest bar.
const LOW_PERCENTILE: f64 = 0.02;
/// Lightness at or above this percentile gives a full-height bar.
const HIGH_PERCENTILE: f64 = 0.98;

/// The height of every bar, and the lightness range they were scaled to.
#[derive(Debug, Clone, PartialEq)]
pub struct Heights {
    /// Oklab lightness given the lowest bar ([`FLOOR`]).
    pub darkest: f64,
    /// Oklab lightness given a full-height bar.
    pub brightest: f64,
    /// Each stripe's bar, as a share of the full height: [`FLOOR`] to 1.
    pub bars: Vec<f64>,
}

impl Heights {
    /// The bars for `colours`: each one's Oklab lightness placed between the
    /// 2nd and 98th percentiles of them all, from [`FLOOR`] to 1. When every
    /// stripe is equally light, every bar is full height.
    pub fn new(colours: &[Srgb8]) -> Self {
        let lightness: Vec<f64> = colours.iter().map(|colour| colour.to_oklab().l).collect();
        let mut sorted = lightness.clone();
        sorted.sort_by(f64::total_cmp);
        let darkest = percentile(&sorted, LOW_PERCENTILE);
        let brightest = percentile(&sorted, HIGH_PERCENTILE);
        let range = brightest - darkest;
        let bars = lightness
            .iter()
            .map(|&light| {
                if range > 0.0_f64 {
                    FLOOR + (1.0_f64 - FLOOR) * ((light - darkest) / range).clamp(0.0_f64, 1.0_f64)
                } else {
                    1.0_f64
                }
            })
            .collect();
        Self {
            darkest,
            brightest,
            bars,
        }
    }
}

/// The value `share` of the way through `sorted` (nearest rank), 0 if empty.
fn percentile(sorted: &[f64], share: f64) -> f64 {
    let last = count_f64(sorted.len().saturating_sub(1));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "share is in [0, 1], so the index is in [0, len - 1]"
    )]
    let index = (share * last).round() as usize;
    sorted.get(index).copied().unwrap_or(0.0_f64)
}

/// Draws a skyline (or, `mirrored`, a waveform): stripe `i` of `n` is a bar
/// from `i / n` to `(i + 1) / n` of the width, as in a strip, with the height
/// [`Heights`] gives it, standing on the bottom edge or centred on the middle
/// line. The rest is transparent. Pixels crossed by a bar's side or top are
/// sampled as in a wheel, so tops falling inside a pixel are smooth and bars
/// thinner than a pixel are mixed.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn skyline(colours: &[Srgb8], width: u32, height: u32, mirrored: bool) -> Result<Image, Error> {
    let bars = Heights::new(colours).bars;
    let (canvas_width, canvas_height) = (f64::from(width), f64::from(height));
    let stripe_at = |x: f64, y: f64| {
        let stripe = slice_of((x / canvas_width).clamp(0.0_f64, 1.0_f64), bars.len());
        let bar = bars.get(stripe).copied().unwrap_or(1.0_f64) * canvas_height;
        let inside = if mirrored {
            (y - canvas_height / 2.0_f64).abs() <= bar / 2.0_f64
        } else {
            y >= canvas_height - bar
        };
        inside.then_some(stripe)
    };
    paint(
        colours,
        width,
        height,
        |x, y| corners_differ(x, y, stripe_at),
        stripe_at,
    )
}

#[cfg(test)]
#[expect(
    clippy::default_numeric_fallback,
    reason = "test values; every number is used as f64, u8 or u32"
)]
mod tests {
    use super::*;

    const BLACK: Srgb8 = Srgb8::new(0, 0, 0);
    const GREY: Srgb8 = Srgb8::new(119, 119, 119);
    const WHITE: Srgb8 = Srgb8::new(255, 255, 255);
    const RED: Srgb8 = Srgb8::new(255, 0, 0);
    const BLUE: Srgb8 = Srgb8::new(0, 0, 255);

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn heights_span_the_floor_to_the_top() {
        let heights = Heights::new(&[BLACK, GREY, WHITE]);
        assert!(close(heights.darkest, 0.0), "{heights:?}");
        assert!(close(heights.brightest, 1.0), "{heights:?}");
        let [black, grey, white] = heights.bars.as_slice() else {
            panic!("{heights:?}")
        };
        assert!(close(*black, FLOOR));
        assert!(close(*white, 1.0));
        // Grey #777777 has a lightness of about 0.57.
        let expected = FLOOR + (1.0 - FLOOR) * GREY.to_oklab().l;
        assert!(close(*grey, expected), "{grey} {expected}");
    }

    #[test]
    fn heights_are_scaled_to_the_film_not_to_black_and_white() {
        // A dark film: lightness from about 0.2 to 0.4.
        let dark = Srgb8::new(20, 20, 20);
        let less_dark = Srgb8::new(60, 60, 60);
        let heights = Heights::new(&[dark, less_dark, dark]);
        assert_eq!(heights.bars, [FLOOR, 1.0, FLOOR]);
        assert!(close(heights.darkest, dark.to_oklab().l));
        assert!(close(heights.brightest, less_dark.to_oklab().l));
    }

    #[test]
    fn a_flash_does_not_flatten_the_rest() {
        // 99 stripes between black and grey, and one white flash: the 98th
        // percentile is grey, so grey reaches the top and so does the flash.
        let mut colours: Vec<Srgb8> = (0..99)
            .map(|i| if i % 2 == 0 { BLACK } else { GREY })
            .collect();
        colours.push(WHITE);
        let heights = Heights::new(&colours);
        assert!(close(heights.brightest, GREY.to_oklab().l));
        assert_eq!(heights.bars[1], 1.0);
        assert_eq!(heights.bars[99], 1.0);
        assert_eq!(heights.bars[0], FLOOR);
    }

    #[test]
    fn equally_light_stripes_are_all_full_height() {
        assert_eq!(Heights::new(&[RED, RED]).bars, [1.0, 1.0]);
        let empty = Heights::new(&[]);
        assert_eq!(empty.bars, Vec::<f64>::new());
        assert!(close(empty.darkest, 0.0));
    }

    #[test]
    fn percentiles_take_the_nearest_rank() {
        let sorted: Vec<f64> = (0..=100).map(f64::from).collect();
        assert!(close(percentile(&sorted, 0.02), 2.0));
        assert!(close(percentile(&sorted, 0.98), 98.0));
        assert!(close(percentile(&[5.0], 0.98), 5.0));
        assert!(close(percentile(&[], 0.5), 0.0));
    }

    #[test]
    fn a_skyline_stands_on_the_bottom_edge() {
        // Black at the floor (3% of 100 = 3 pixels), white full height.
        let image = skyline(&[BLACK, WHITE], 20, 100, false).unwrap();
        assert!(image.has_alpha());
        assert_eq!(image.alpha(5, 0), Some(0));
        assert_eq!(image.alpha(5, 96), Some(0));
        assert_eq!(image.alpha(5, 97), Some(255));
        assert_eq!(image.pixel(5, 99), Some(BLACK));
        assert_eq!(image.alpha(15, 0), Some(255));
        assert_eq!(image.pixel(15, 50), Some(WHITE));
    }

    #[test]
    fn a_waveform_is_mirrored_about_the_middle() {
        let image = skyline(&[BLACK, WHITE], 20, 100, true).unwrap();
        // 3 pixels tall, centred: rows 48.5 to 51.5.
        assert_eq!(image.alpha(5, 0), Some(0));
        assert_eq!(image.alpha(5, 99), Some(0));
        assert_eq!(image.alpha(5, 50), Some(255));
        assert_eq!(image.pixel(5, 50), Some(BLACK));
        let edge = image.alpha(5, 48).unwrap();
        assert!(edge > 0 && edge < 255, "{edge}");
        assert_eq!(image.alpha(15, 0), Some(255));
        assert_eq!(image.alpha(15, 99), Some(255));
    }

    #[test]
    fn tops_inside_a_pixel_are_smooth() {
        // Grey is about 59% tall: its top falls inside a pixel row.
        let image = skyline(&[BLACK, GREY, WHITE], 30, 10, false).unwrap();
        let tops: Vec<u8> = (0..10).map(|y| image.alpha(15, y).unwrap()).collect();
        assert!(
            tops.iter().any(|&alpha| alpha > 0 && alpha < 255),
            "{tops:?}"
        );
        assert_eq!(tops[9], 255);
        assert_eq!(tops[0], 0);
    }

    #[test]
    fn many_thin_bars_are_mixed_not_dropped() {
        // 1000 alternating bars in 10 pixels: red (lighter) full height, blue
        // at the floor, so the bottom rows mix to purple and above them only
        // the red bars show, half covering each pixel.
        let colours: Vec<Srgb8> = (0..1000)
            .map(|i| if i % 2 == 0 { RED } else { BLUE })
            .collect();
        let image = skyline(&colours, 10, 100, false).unwrap();
        let mixed = image.pixel(5, 99).unwrap();
        assert!(mixed.r > 100 && mixed.b > 100, "{mixed:?}");
        assert_eq!(image.pixel(5, 50), Some(RED));
        let half = image.alpha(5, 50).unwrap();
        assert!((100..160).contains(&half), "{half}");
    }

    #[test]
    fn invalid_skylines_are_refused() {
        assert!(matches!(skyline(&[], 4, 4, false), Err(Error::NoColours)));
        assert!(matches!(
            skyline(&[RED], 4, 0, true),
            Err(Error::InvalidSize { .. })
        ));
    }
}

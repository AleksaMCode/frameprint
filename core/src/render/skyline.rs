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

use super::wheel::{count_f64, overlap, paint_by_area, slice_of};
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
    /// 2nd and 98th percentiles of them all, from [`FLOOR`] to 1. When the
    /// two percentiles are the same lightness there is no range to scale by:
    /// stripes at or above it are full height and darker ones (outliers
    /// among stripes nearly all equally light) are at the floor. So when
    /// every stripe is equally light, every bar is full height.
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
                } else if light < darkest {
                    FLOOR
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
/// line. The rest is transparent. A pixel crossed by a bar's side or top
/// mixes its bars by the exact share of the pixel each covers, which is
/// also its opacity, so tops falling inside a pixel are smooth and bars
/// thinner than a pixel all count.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn skyline(colours: &[Srgb8], width: u32, height: u32, mirrored: bool) -> Result<Image, Error> {
    let skyline = Skyline::new(Heights::new(colours).bars, width, height, mirrored);
    paint_by_area(
        colours,
        width,
        height,
        |x, y| skyline.near_an_edge(x, y),
        |x, y| skyline.stripe_at(x, y),
        &|left, top, add| skyline.cover(left, top, add),
    )
}

/// The tallest of any run of neighbouring bars, found at once: for each
/// power of two, the tallest of every run that long (a sparse table). Lets a
/// pixel spanning many thin bars or rays know whether any reaches into it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Tallest {
    /// `levels[k][i]`: the tallest of the 2^k bars from bar `i`.
    levels: Vec<Vec<f64>>,
}

impl Tallest {
    pub(super) fn new(bars: &[f64]) -> Self {
        let mut levels = vec![bars.to_vec()];
        let mut length = 1_usize;
        while length * 2 <= bars.len() {
            let Some(previous) = levels.last() else {
                break;
            };
            let next = previous
                .iter()
                .zip(previous.get(length..).unwrap_or_default())
                .map(|(a, b)| a.max(*b))
                .collect();
            levels.push(next);
            length *= 2;
        }
        Self { levels }
    }

    /// The tallest of bars `first` to `last`, both included; 1, the most
    /// any bar can be, for a run outside the bars.
    pub(super) fn of(&self, first: usize, last: usize) -> f64 {
        let count = last.saturating_sub(first) + 1;
        let level = usize::try_from(count.ilog2()).unwrap_or(0);
        let run = |start: usize| {
            self.levels
                .get(level)
                .and_then(|row| row.get(start))
                .copied()
        };
        match (run(first), run(last + 1 - (1 << level))) {
            (Some(a), Some(b)) => a.max(b),
            _ => 1.0_f64,
        }
    }
}

/// Where a skyline's bars stand on a canvas, in pixels.
#[derive(Debug, Clone, PartialEq)]
struct Skyline {
    /// Each stripe's bar, as a share of the full height.
    bars: Vec<f64>,
    /// The tallest of any run of bars.
    tallest: Tallest,
    /// The canvas's width.
    width: f64,
    /// The canvas's height.
    height: f64,
    /// Whether the bars are centred on the middle line (a waveform).
    mirrored: bool,
}

impl Skyline {
    fn new(bars: Vec<f64>, width: u32, height: u32, mirrored: bool) -> Self {
        Self {
            tallest: Tallest::new(&bars),
            bars,
            width: f64::from(width),
            height: f64::from(height),
            mirrored,
        }
    }

    /// The stripe at `x`, as [`Skyline::stripe_at`] finds it.
    fn stripe_across(&self, x: f64) -> usize {
        slice_of((x / self.width).clamp(0.0_f64, 1.0_f64), self.bars.len())
    }

    /// Reports each bar's share of the pixel whose top-left corner is
    /// (`left`, `top`): the part of the pixel's width in its stripe times
    /// the part of its height the bar covers.
    fn cover(&self, left: f64, top: f64, add: &mut dyn FnMut(usize, f64)) {
        let count = count_f64(self.bars.len());
        let (right, bottom) = (left + 1.0_f64, top + 1.0_f64);
        for stripe in self.stripe_across(left)..=self.stripe_across(right) {
            let across = overlap(
                left,
                right,
                count_f64(stripe) * self.width / count,
                count_f64(stripe + 1) * self.width / count,
            );
            let bar = self.bars.get(stripe).copied().unwrap_or(1.0_f64) * self.height;
            let (from, to) = if self.mirrored {
                let (middle, half) = (self.height / 2.0_f64, bar / 2.0_f64);
                (middle - half, middle + half)
            } else {
                (self.height - bar, self.height)
            };
            add(stripe, across * overlap(top, bottom, from, to));
        }
    }

    /// The stripe at the point (`x`, `y`), or `None` above (or around) the
    /// bars.
    fn stripe_at(&self, x: f64, y: f64) -> Option<usize> {
        let stripe = self.stripe_across(x);
        let bar = self.bars.get(stripe).copied().unwrap_or(1.0_f64) * self.height;
        let inside = if self.mirrored {
            (y - self.height / 2.0_f64).abs() <= bar / 2.0_f64
        } else {
            y >= self.height - bar
        };
        inside.then_some(stripe)
    }

    /// True when the pixel centred at (`x`, `y`) may hold more than one
    /// stripe or a bar's edge, so it is sampled finely. Never false for a
    /// pixel a bar partly covers, however thin the bars: only a pixel no bar
    /// reaches, or one wholly inside a single bar, is plain.
    fn near_an_edge(&self, x: f64, y: f64) -> bool {
        // Rounding must not hide an edge on the pixel's border; the canvas's
        // own edges are not edges inside it.
        let slack = 1e-9_f64;
        let first = self.stripe_across(x - 0.5_f64 - slack);
        let last = self.stripe_across(x + 0.5_f64 + slack);
        let top = (y - 0.5_f64 - slack).max(0.0_f64);
        let bottom = (y + 0.5_f64 + slack).min(self.height);
        // The bar, as a share of the height, needed to reach the pixel's
        // nearest and farthest points.
        let (reach_any, cover_all) = if self.mirrored {
            let middle = self.height / 2.0_f64;
            let nearest = (top - middle).max(middle - bottom).max(0.0_f64);
            let farthest = (top - middle).abs().max((bottom - middle).abs());
            (
                2.0_f64 * nearest / self.height,
                2.0_f64 * farthest / self.height,
            )
        } else {
            (1.0_f64 - bottom / self.height, 1.0_f64 - top / self.height)
        };
        if self.tallest.of(first, last) < reach_any {
            return false;
        }
        first != last || self.bars.get(first).is_none_or(|&bar| bar < cover_all)
    }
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
    fn a_dark_outlier_stays_at_the_floor_when_the_percentiles_meet() {
        // One black stripe among 99 white: both percentiles are white, so
        // there is no range to scale by, yet black must not stand full
        // height.
        let mut colours = vec![BLACK];
        colours.extend([WHITE; 99]);
        let heights = Heights::new(&colours);
        assert!(close(heights.darkest, 1.0) && close(heights.brightest, 1.0));
        assert_eq!(heights.bars[0], FLOOR);
        assert!(heights.bars[1..].iter().all(|&bar| close(bar, 1.0)));
        // A bright outlier is at or above the bound: full height, like the
        // rest, as a flash beyond the range is.
        let mut colours = vec![WHITE];
        colours.extend([GREY; 99]);
        assert!(
            Heights::new(&colours)
                .bars
                .iter()
                .all(|&bar| close(bar, 1.0))
        );

        // In the PNG, black is a 3-pixel bar at the bottom and white fills
        // its columns.
        let mut colours = vec![BLACK];
        colours.extend([WHITE; 99]);
        let image = skyline(&colours, 100, 100, false).unwrap();
        assert_eq!(image.alpha(0, 50), Some(0));
        assert_eq!(image.pixel(0, 99), Some(BLACK));
        assert_eq!(image.alpha(1, 0), Some(255));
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

    /// `count` stripes whose lightness jumps about, so neighbouring bars
    /// differ a lot.
    fn jumpy(count: u32) -> Vec<Srgb8> {
        (0..count)
            .map(|i| {
                let grey = u8::try_from(i * 97 % 256).unwrap();
                Srgb8::new(grey, grey, grey)
            })
            .collect()
    }

    #[test]
    fn no_pixel_a_bar_reaches_is_left_plain() {
        // More stripes than pixels across: bars thinner than a pixel.
        for (width, height, stripes) in [
            (1, 1, 5),
            (7, 9, 3),
            (10, 40, 64),
            (13, 30, 200),
            (40, 25, 1000),
        ] {
            for mirrored in [false, true] {
                let skyline =
                    Skyline::new(Heights::new(&jumpy(stripes)).bars, width, height, mirrored);
                crate::render::wheel::assert_plain_pixels_are_whole(
                    width,
                    height,
                    |x, y| skyline.near_an_edge(x, y),
                    |x, y| skyline.stripe_at(x, y),
                );
            }
        }
    }

    #[test]
    fn the_tallest_of_any_run_is_found() {
        let bars: Vec<f64> = (0..37_u32).map(|i| f64::from(i * 53 % 41) / 40.0).collect();
        let tallest = Tallest::new(&bars);
        for first in 0..bars.len() {
            for last in first..bars.len() {
                let expected = bars[first..=last].iter().copied().fold(0.0, f64::max);
                assert_eq!(tallest.of(first, last), expected, "{first}..={last}");
            }
        }
        // Outside the bars: the most a bar can be.
        assert_eq!(tallest.of(30, 40), 1.0);
        assert_eq!(Tallest::new(&[]).of(0, 0), 1.0);
    }

    #[test]
    fn a_tall_bar_between_the_probes_still_shows() {
        // Four bars in one pixel, the tall white one second: the pixel's
        // centre and corners all miss it at the top, yet it covers a
        // quarter of the pixel.
        let image = skyline(&[BLACK, WHITE, BLACK, BLACK], 1, 10, false).unwrap();
        assert_eq!(image.pixel(0, 0), Some(WHITE));
        assert_eq!(image.alpha(0, 0), Some(64));
    }

    #[test]
    fn bars_lined_up_with_a_sampling_pattern_are_all_counted() {
        // 160 alternating bars on 20 pixels: 8 to a pixel, so a 4 × 4
        // sampling pattern would only ever land on the blue ones. Red is the
        // lighter, reaching the top; blue stays at the floor. By area, every
        // top pixel is half covered by red.
        let colours: Vec<Srgb8> = (0..160)
            .map(|i| if i % 2 == 0 { RED } else { BLUE })
            .collect();
        let image = skyline(&colours, 20, 10, false).unwrap();
        for x in 0..20 {
            assert_eq!(image.pixel(x, 0), Some(RED), "column {x}");
            assert_eq!(image.alpha(x, 0), Some(128), "column {x}");
            // At the bottom both colours meet.
            let bottom = image.pixel(x, 9).unwrap();
            assert!(bottom.r > 0 && bottom.b > 0, "column {x}: {bottom:?}");
        }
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

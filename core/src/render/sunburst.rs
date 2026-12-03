//! The sunburst layout: the skyline bent around a circle. Each stripe is a
//! ray from the hole (or the centre) outward, clockwise from 12 o'clock like
//! the wheel's slices, reaching as far as the stripe is light, scaled to the
//! film as in a skyline (see [`super::Heights`]).

use super::skyline::Heights;
use super::wheel::{Geometry, corners_differ, paint, slice_of};
use super::{Error, Image};
use crate::colour::Srgb8;

/// The hole a sunburst gets from the CLI when none is given, as a percentage
/// of the diameter: rays near the centre are thin, and a hole keeps them
/// apart.
pub const DEFAULT_SUNBURST_HOLE: u8 = 20;

/// Draws a sunburst: stripe `i` of `n` is the ray covering `i / n` to
/// `(i + 1) / n` of a turn, clockwise from 12 o'clock, from the hole out to
/// [`Geometry::reach`] of its height, on a wheel centred on a `width` ×
/// `height` canvas with a diameter of the shorter side and a hole of `hole`
/// percent of it. The rest is transparent. Pixels crossed by a ray's side or
/// tip, the hole or the rim are sampled as in a wheel, so edges are smooth.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn sunburst(colours: &[Srgb8], width: u32, height: u32, hole: u8) -> Result<Image, Error> {
    let geometry = Geometry::new(width, height, hole);
    let bars = Heights::new(colours).bars;
    let stripe_at = |x: f64, y: f64| {
        let (radius, turn) = geometry.polar(x, y);
        let stripe = slice_of(turn, bars.len());
        let reach = geometry.reach(bars.get(stripe).copied().unwrap_or(1.0_f64));
        (radius >= geometry.inner && radius <= reach).then_some(stripe)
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
    use crate::render::skyline::FLOOR;

    const BLACK: Srgb8 = Srgb8::new(0, 0, 0);
    const WHITE: Srgb8 = Srgb8::new(255, 255, 255);
    const RED: Srgb8 = Srgb8::new(255, 0, 0);
    const BLUE: Srgb8 = Srgb8::new(0, 0, 255);

    #[test]
    fn rays_reach_as_far_as_their_stripe_is_light() {
        // 200 × 200, hole 20%: from radius 20 to the rim at 100. White
        // (right half) reaches the rim; black (left half) the floor, 3% of
        // the 80 from the hole: radius 22.4.
        let image = sunburst(&[WHITE, BLACK], 200, 200, 20).unwrap();
        assert!(image.has_alpha());
        assert_eq!(image.pixel(190, 100), Some(WHITE));
        assert_eq!(image.alpha(190, 100), Some(255));
        assert_eq!(image.alpha(100, 100), Some(0), "the hole");
        assert_eq!(image.alpha(110, 100), Some(0), "inside the hole");
        assert_eq!(image.alpha(78, 100), Some(255), "black, just past the hole");
        assert_eq!(image.pixel(78, 100), Some(BLACK));
        assert_eq!(image.alpha(60, 100), Some(0), "past black's tip");
        assert_eq!(image.alpha(0, 0), Some(0), "outside the rim");
        assert!((Geometry::new(200, 200, 20).reach(FLOOR) - 22.4).abs() < 1e-9);
    }

    #[test]
    fn rays_run_clockwise_from_twelve_o_clock() {
        // Four stripes; the lightest (white) is the second, at 3 o'clock.
        let image = sunburst(&[BLACK, WHITE, BLACK, BLACK], 100, 100, 0).unwrap();
        assert_eq!(image.pixel(95, 50), Some(WHITE));
        assert_eq!(image.alpha(50, 5), Some(0));
        assert_eq!(image.alpha(5, 50), Some(0));
    }

    #[test]
    fn equally_light_stripes_make_a_wheel() {
        // All full height: the same picture as a wheel.
        let colours = [RED, RED, RED];
        assert_eq!(
            sunburst(&colours, 40, 30, 10).unwrap(),
            crate::render::wheel(&colours, 40, 30, 10).unwrap()
        );
    }

    #[test]
    fn tips_inside_a_pixel_are_smooth() {
        let image = sunburst(&[WHITE, BLUE], 201, 201, 0).unwrap();
        // Blue (the darker, on the left) ends at the floor, 3.015 from the
        // centre (100.5), inside pixel column 97 (2.5 to 3.5 away).
        let tip = image.alpha(97, 100).unwrap();
        assert!(tip > 0 && tip < 255, "{tip}");
    }

    #[test]
    fn invalid_sunbursts_are_refused() {
        assert!(matches!(sunburst(&[], 4, 4, 0), Err(Error::NoColours)));
        assert!(matches!(
            sunburst(&[RED], 0, 4, 0),
            Err(Error::InvalidSize { .. })
        ));
    }
}

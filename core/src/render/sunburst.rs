//! The sunburst layout: the skyline bent around a circle. Each stripe is a
//! ray from the hole (or the centre) outward, clockwise from 12 o'clock like
//! the wheel's slices, reaching as far as the stripe is light, scaled to the
//! film as in a skyline (see [`super::Heights`]).

use super::skyline::{Heights, Tallest};
use super::wheel::{Geometry, paint, slice_of};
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
    let sunburst = Sunburst::new(
        Geometry::new(width, height, hole),
        Heights::new(colours).bars,
    );
    paint(
        colours,
        width,
        height,
        |x, y| sunburst.near_an_edge(x, y),
        |x, y| sunburst.stripe_at(x, y),
    )
}

/// Where a sunburst's rays lie on a canvas.
#[derive(Debug, Clone, PartialEq)]
struct Sunburst {
    /// The wheel the rays fill.
    geometry: Geometry,
    /// Each ray's height, as a share of the way from the hole to the rim.
    bars: Vec<f64>,
    /// The tallest of any run of rays.
    tallest: Tallest,
}

impl Sunburst {
    fn new(geometry: Geometry, bars: Vec<f64>) -> Self {
        Self {
            geometry,
            tallest: Tallest::new(&bars),
            bars,
        }
    }

    /// The stripe at the point (`x`, `y`), or `None` off the rays.
    fn stripe_at(&self, x: f64, y: f64) -> Option<usize> {
        let (radius, turn) = self.geometry.polar(x, y);
        let stripe = slice_of(turn, self.bars.len());
        let reach = self
            .geometry
            .reach(self.bars.get(stripe).copied().unwrap_or(1.0_f64));
        (radius >= self.geometry.inner && radius <= reach).then_some(stripe)
    }

    /// True when the pixel centred at (`x`, `y`) may hold more than one
    /// stripe or a ray's edge, so it is sampled finely. Never false for a
    /// pixel a ray partly covers, however thin the rays: the pixel is
    /// bounded by its nearest and farthest radius and its smallest and
    /// largest angle, and only where no ray in that angle reaches it, or one
    /// ray covers all of it, is it plain.
    fn near_an_edge(&self, x: f64, y: f64) -> bool {
        let slack = 1e-9_f64;
        let (left, right) = (x - 0.5_f64, x + 0.5_f64);
        let (top, bottom) = (y - 0.5_f64, y + 0.5_f64);
        let geometry = &self.geometry;
        let (centre_x, centre_y) = (geometry.centre_x, geometry.centre_y);
        // A pixel holding the centre, or reaching the line from it to 12
        // o'clock (where the last ray meets the first and the angle wraps
        // from a whole turn to 0), is always sampled: a column at most.
        if left <= centre_x && centre_x <= right && top <= centre_y {
            return true;
        }
        let corners = [(left, top), (right, top), (left, bottom), (right, bottom)]
            .map(|(x, y)| geometry.polar(x, y));
        let nearest = geometry
            .polar(centre_x.clamp(left, right), centre_y.clamp(top, bottom))
            .0
            - slack;
        let farthest = corners
            .iter()
            .map(|&(radius, _)| radius)
            .fold(0.0_f64, f64::max)
            + slack;
        let first_angle = corners
            .iter()
            .map(|&(_, angle)| angle)
            .fold(1.0_f64, f64::min);
        let last_angle = corners
            .iter()
            .map(|&(_, angle)| angle)
            .fold(0.0_f64, f64::max);
        let stripes = self.bars.len();
        let first = slice_of((first_angle - slack).max(0.0_f64), stripes);
        let last = slice_of((last_angle + slack).min(1.0_f64), stripes);
        // Wholly in the hole, or beyond every ray in its angle: empty.
        if farthest < geometry.inner || nearest > geometry.reach(self.tallest.of(first, last)) {
            return false;
        }
        first != last
            || nearest < geometry.inner
            || self
                .bars
                .get(first)
                .is_none_or(|&bar| farthest > geometry.reach(bar))
    }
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
    fn no_pixel_a_ray_reaches_is_left_plain() {
        // Many rays: thinner than a pixel towards the middle.
        for (width, height, hole, stripes) in [
            (1, 1, 0, 5),
            (9, 7, 0, 12),
            (30, 30, 0, 200),
            (41, 33, 20, 500),
            (64, 64, 0, 2000),
        ] {
            let colours: Vec<Srgb8> = (0..stripes)
                .map(|i: u32| {
                    let grey = u8::try_from(i * 97 % 256).unwrap();
                    Srgb8::new(grey, grey, grey)
                })
                .collect();
            let sunburst = Sunburst::new(
                Geometry::new(width, height, hole),
                Heights::new(&colours).bars,
            );
            crate::render::wheel::assert_plain_pixels_are_whole(
                width,
                height,
                |x, y| sunburst.near_an_edge(x, y),
                |x, y| sunburst.stripe_at(x, y),
            );
        }
    }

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
    fn a_sunburst_smaller_than_a_pixel_still_shows() {
        // One colour on 1 × 1 with a 20% hole: the pixel's centre is in the
        // hole and its corners are beyond the rim, yet the ring between them
        // covers about three quarters of it (π × (0.5² − 0.1²) ≈ 0.75).
        let image = sunburst(&[RED], 1, 1, 20).unwrap();
        assert_eq!(image.pixel(0, 0), Some(RED));
        let alpha = image.alpha(0, 0).unwrap();
        assert!((150..230).contains(&alpha), "{alpha}");
        // A ring edge alone, away from the centre and the 12 o'clock seam: a
        // pixel the hole's edge (radius 4.2) crosses, and one the rim (10.5) runs through the middle of,
        // are both partly covered.
        let image = sunburst(&[RED], 21, 21, 40).unwrap();
        for (x, y) in [(7, 7), (2, 3)] {
            let alpha = image.alpha(x, y).unwrap();
            assert!(alpha > 0 && alpha < 255, "({x}, {y}): {alpha}");
        }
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

//! The spiral layout: the strip coiled into an Archimedean spiral, starting
//! in the middle at 12 o'clock and winding clockwise outward, with a thin
//! gap between coils.

use std::f64::consts::TAU;

use super::wheel::{paint, slice_of};
use super::{Error, Geometry, Image};
use crate::colour::Srgb8;

/// Turns a spiral has unless told otherwise.
pub const DEFAULT_TURNS: u8 = 5;
/// Most turns accepted.
pub const MAX_TURNS: u8 = 50;

/// The gap between neighbouring coils, as a fraction of the distance from
/// one coil to the next.
pub const GAP: f64 = 0.1;

/// Where a spiral sits on its canvas, in pixels: centred, as large as fits.
///
/// A point on the band is described by `t`, how far along the band it is in
/// turns, from 0 at the start in the middle to `turns` at the outer end. At
/// `t` the band runs from radius `pitch × (t + GAP / 2)` to
/// `pitch × (t + 1 − GAP / 2)`, at the angle of `t`'s fraction of a turn,
/// clockwise from 12 o'clock. The band's area from its start to `t` is
/// proportional to `t × (t + 1)`, so that is the share of the film shown up
/// to `t` ([`Spiral::share`]): every stripe gets the same length of band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spiral {
    /// Centre, from the left edge.
    pub centre_x: f64,
    /// Centre, from the top edge.
    pub centre_y: f64,
    /// The distance from one coil to the next, in pixels.
    pub pitch: f64,
    /// How many times the band goes round.
    pub turns: f64,
}

impl Spiral {
    /// The spiral of `turns` turns (1 to [`MAX_TURNS`]) on a `width` ×
    /// `height` canvas: its outer edge reaches the middle of the shorter
    /// side.
    pub fn new(width: u32, height: u32, turns: u8) -> Self {
        let geometry = Geometry::new(width, height, 0);
        let turns = f64::from(turns.clamp(1, MAX_TURNS));
        Self {
            centre_x: geometry.centre_x,
            centre_y: geometry.centre_y,
            // The outer edge of the last coil is one pitch beyond its start.
            pitch: geometry.outer / (turns + 1.0_f64),
            turns,
        }
    }

    /// How far along the band the point (`x`, `y`) is, in turns, or `None`
    /// off the band (in a gap, before its start or past its end).
    pub fn turn_at(&self, x: f64, y: f64) -> Option<f64> {
        let dx = x - self.centre_x;
        let up = self.centre_y - y;
        let radius = (dx * dx + up * up).sqrt();
        // Clockwise from 12 o'clock, as in a wheel.
        let mut angle = libm::atan2(dx, up);
        if angle < 0.0_f64 {
            angle += TAU;
        }
        let fraction = (angle / TAU).min(1.0_f64);
        let across = radius / self.pitch - fraction;
        if across < 0.0_f64 {
            return None;
        }
        let coil = across.floor();
        let within = across - coil;
        let half_gap = GAP / 2.0_f64;
        let turn = coil + fraction;
        (within >= half_gap && within <= 1.0_f64 - half_gap && turn < self.turns).then_some(turn)
    }

    /// The share of the band, from 0 to 1, before `turn`.
    pub fn share(&self, turn: f64) -> f64 {
        turn * (turn + 1.0_f64) / (self.turns * (self.turns + 1.0_f64))
    }

    /// The turn before which `share` of the band lies: the inverse of
    /// [`Spiral::share`].
    pub fn turn_of_share(&self, share: f64) -> f64 {
        let total = self.turns * (self.turns + 1.0_f64);
        ((1.0_f64 + 4.0_f64 * share * total).sqrt() - 1.0_f64) / 2.0_f64
    }

    /// The stripe at the point (`x`, `y`), of `stripes`, or `None` off the
    /// band.
    pub fn stripe_at(&self, x: f64, y: f64, stripes: usize) -> Option<usize> {
        self.turn_at(x, y)
            .map(|turn| slice_of(self.share(turn), stripes))
    }

    /// The point at `turn` along the band, at `across` (0 for the band's
    /// inner edge, 1 for its outer edge), as (x, y).
    pub fn point(&self, turn: f64, across: f64) -> (f64, f64) {
        let half_gap = GAP / 2.0_f64;
        let radius = self.pitch * (turn + half_gap + across * (1.0_f64 - GAP));
        let angle = turn * TAU;
        (
            self.centre_x + radius * libm::sin(angle),
            self.centre_y - radius * libm::cos(angle),
        )
    }
}

/// True when the pixel centred at (`x`, `y`) may hold more than one stripe
/// or an edge of the band: its corners and centre do not all show the same.
/// (A stripe thinner than a pixel and wholly inside one is missed, which
/// changes that pixel's colour a little at most.)
fn near_an_edge(spiral: &Spiral, x: f64, y: f64, stripes: usize) -> bool {
    let at = |x, y| spiral.stripe_at(x, y, stripes);
    let middle = at(x, y);
    [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)]
        .into_iter()
        .any(|(dx, dy)| at(x + dx, y + dy) != middle)
}

/// Draws a spiral of `turns` turns: the stripes run along the band from its
/// start in the middle at 12 o'clock, clockwise outward, each the same length
/// of band, so inner coils hold fewer stripes than outer ones. The spiral is
/// centred on a `width` × `height` canvas, as large as fits; the gaps and
/// everything outside the band are transparent. Edges are smoothed as in a
/// wheel.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn spiral(colours: &[Srgb8], width: u32, height: u32, turns: u8) -> Result<Image, Error> {
    let spiral = Spiral::new(width, height, turns);
    paint(
        colours,
        width,
        height,
        |x, y| near_an_edge(&spiral, x, y, colours.len()),
        |x, y| spiral.stripe_at(x, y, colours.len()),
    )
}

#[cfg(test)]
#[expect(
    clippy::default_numeric_fallback,
    reason = "test values; every number is used as f64, u8 or u32"
)]
mod tests {
    use super::*;

    const RED: Srgb8 = Srgb8::new(255, 0, 0);
    const BLUE: Srgb8 = Srgb8::new(0, 0, 255);

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_spiral_fits_the_shorter_side() {
        let s = Spiral::new(200, 120, 5);
        assert_eq!((s.centre_x, s.centre_y), (100.0, 60.0));
        assert!(close(s.pitch, 10.0));
        assert!(close(s.turns, 5.0));
        // Turns are kept between 1 and the maximum.
        assert!(close(Spiral::new(100, 100, 0).turns, 1.0));
        assert!(close(Spiral::new(100, 100, 200).turns, 50.0));
    }

    #[test]
    fn the_band_winds_clockwise_outward_from_twelve_o_clock() {
        // Pitch 10 around (100, 100).
        let s = Spiral::new(200, 200, 9);
        // Straight up, the coils are at radii 0.5–9.5, 10.5–19.5, …
        let up = |radius: f64| s.turn_at(100.0, 100.0 - radius);
        assert!(close(up(5.0).unwrap(), 0.0));
        assert!(close(up(15.0).unwrap(), 1.0));
        assert!(close(up(85.0).unwrap(), 8.0));
        // In the gaps, and past the last coil, there is no band.
        assert_eq!(up(10.0), None);
        assert_eq!(up(0.2), None);
        assert_eq!(up(95.0), None);
        // A quarter turn on, at 3 o'clock, the coils are 2.5 further out.
        let right = |radius: f64| s.turn_at(100.0 + radius, 100.0);
        assert!(close(right(7.5).unwrap(), 0.25));
        assert!(close(right(17.5).unwrap(), 1.25));
        // Inside the first coil's start there is nothing yet.
        assert_eq!(right(1.0), None);
        // The last coil ends at 12 o'clock, just short of the edge.
        let left = |radius: f64| s.turn_at(100.0 - radius, 100.0);
        assert!(close(left(92.5).unwrap(), 8.75));
    }

    #[test]
    fn shares_follow_the_length_of_band() {
        let s = Spiral::new(100, 100, 4);
        assert!(close(s.share(0.0), 0.0));
        assert!(close(s.share(4.0), 1.0));
        // The first turn is short: 2 of the band's 20 units.
        assert!(close(s.share(1.0), 0.1));
        for share in [0.0, 0.1, 0.37, 0.5, 0.99, 1.0] {
            assert!(close(s.share(s.turn_of_share(share)), share), "{share}");
        }
    }

    #[test]
    fn points_lie_on_the_band_edges() {
        let s = Spiral::new(200, 200, 9);
        let (x, y) = s.point(0.0, 0.0);
        assert!(close(x, 100.0) && close(y, 99.5), "{x} {y}");
        let (x, y) = s.point(1.25, 1.0);
        assert!(close(x, 100.0 + 22.0) && close(y, 100.0), "{x} {y}");
    }

    #[test]
    fn stripes_run_along_the_band() {
        // Two stripes on 2 turns: the band's first half (share 0.5) ends at
        // turn (√13 − 1) / 2 ≈ 1.30, a little past the second 12 o'clock.
        let s = Spiral::new(300, 300, 2);
        let middle = s.turn_of_share(0.5);
        assert!(close(middle, (13.0_f64.sqrt() - 1.0) / 2.0));
        let (x, y) = s.point(middle - 0.02, 0.5);
        assert_eq!(s.stripe_at(x, y, 2), Some(0));
        let (x, y) = s.point(middle + 0.02, 0.5);
        assert_eq!(s.stripe_at(x, y, 2), Some(1));
    }

    #[test]
    fn edges_are_found_where_corners_differ() {
        let s = Spiral::new(200, 200, 9);
        assert!(near_an_edge(&s, 100.0, 90.0, 2)); // the gap straight up
        assert!(!near_an_edge(&s, 107.5, 100.0, 2)); // inside the first coil
        // Just left of 12 o'clock near the middle, the band has not begun.
        assert!(near_an_edge(&s, 100.0, 95.0, 2));
        assert!(!near_an_edge(&s, 2.0, 2.0, 2)); // far outside
    }

    fn rgba(image: &Image, x: u32, y: u32) -> [u8; 4] {
        let colour = image.pixel(x, y).unwrap();
        [colour.r, colour.g, colour.b, image.alpha(x, y).unwrap()]
    }

    #[test]
    fn a_spiral_draws_its_band_and_leaves_the_gaps_clear() {
        // Centre (210, 210), pitch 42. At 3 o'clock (a quarter turn) the
        // first coil is at radius 12.6–50.4 and the gap after it at
        // 50.4–54.6; straight down, the last coil is at 149.1–186.9.
        let image = spiral(&[RED, BLUE], 420, 420, 4).unwrap();
        assert!(image.has_alpha());
        assert_eq!(rgba(&image, 255, 209), [255, 0, 0, 255]);
        assert_eq!(rgba(&image, 210, 380), [0, 0, 255, 255]);
        // The gap between coils, the corners and past the end are clear.
        assert_eq!(rgba(&image, 262, 209), [0, 0, 0, 0]);
        assert_eq!(rgba(&image, 0, 0), [0, 0, 0, 0]);
        assert_eq!(rgba(&image, 210, 20), [0, 0, 0, 0]);
        // A band edge is smoothed.
        let alpha = image.alpha(260, 209).unwrap();
        assert!(0 < alpha && alpha < 255, "{alpha}");
    }

    #[test]
    fn same_spiral_twice_gives_the_same_pixels() {
        let colours: Vec<Srgb8> = (0..=255).map(|i| Srgb8::new(i, 255 - i, i / 2)).collect();
        assert_eq!(
            spiral(&colours, 64, 48, 3).unwrap(),
            spiral(&colours, 64, 48, 3).unwrap()
        );
    }

    #[test]
    fn invalid_spirals_are_refused() {
        assert!(matches!(spiral(&[], 4, 4, 5), Err(Error::NoColours)));
        assert!(matches!(
            spiral(&[RED], 0, 4, 5),
            Err(Error::InvalidSize { .. })
        ));
    }
}

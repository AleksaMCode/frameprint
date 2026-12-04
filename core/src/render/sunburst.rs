//! The sunburst layout: the skyline bent around a circle. Each stripe is a
//! ray from the hole (or the centre) outward, clockwise from 12 o'clock like
//! the wheel's slices, reaching as far as the stripe is light, scaled to the
//! film as in a skyline (see [`super::Heights`]).

use std::f64::consts::TAU;
use std::ops::Range;

use super::skyline::{Heights, Tallest};
use super::wheel::{Geometry, count_f64, paint_by_area, slice_of};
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
/// percent of it. The rest is transparent. A pixel crossed by a ray's side or
/// tip, the hole or the rim mixes the rays in it by the exact share of the
/// pixel each covers, so edges are smooth and no ray is lost, however thin.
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
    paint_by_area(
        colours,
        width,
        height,
        |x, y| sunburst.near_an_edge(x, y),
        |x, y| sunburst.stripe_at(x, y),
        &|left, top, report| sunburst.cover(left, top, report),
    )
}

/// A point relative to a wheel's centre, in pixels: rightwards and upwards
/// (towards 12 o'clock).
type Point = (f64, f64);

/// The z component of the cross product of `a` and `b`: positive when `b`
/// is anticlockwise of `a`.
fn cross(a: Point, b: Point) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

/// The direction of `turn` (a fraction of a turn clockwise from 12 o'clock)
/// as a unit vector.
fn direction(turn: f64) -> Point {
    let angle = turn * TAU;
    (libm::sin(angle), libm::cos(angle))
}

/// A convex polygon, its corners anticlockwise: a pixel, cut down to a ray's
/// angle. A square cut by two lines has at most six corners.
#[derive(Debug, Clone, Copy)]
struct Polygon {
    corners: [Point; 8],
    len: usize,
}

impl Polygon {
    /// The pixel with its top left corner at (`left`, `top`) on the canvas,
    /// relative to the centre (`centre_x`, `centre_y`).
    fn pixel(left: f64, top: f64, centre_x: f64, centre_y: f64) -> Self {
        let (x0, x1) = (left - centre_x, left + 1.0_f64 - centre_x);
        let (y0, y1) = (centre_y - top - 1.0_f64, centre_y - top);
        let none = (0.0_f64, 0.0_f64);
        Self {
            corners: [
                (x0, y0),
                (x1, y0),
                (x1, y1),
                (x0, y1),
                none,
                none,
                none,
                none,
            ],
            len: 4,
        }
    }

    fn corners(&self) -> &[Point] {
        self.corners.get(..self.len).unwrap_or_default()
    }

    /// Each side as its start and end corner.
    fn sides(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        let corners = self.corners();
        corners
            .iter()
            .copied()
            .zip(corners.iter().copied().cycle().skip(1))
    }

    /// The part where `side` of a point is not negative.
    fn keep(&self, side: impl Fn(Point) -> f64) -> Self {
        let mut kept = Self {
            corners: [(0.0_f64, 0.0_f64); 8],
            len: 0,
        };
        let mut push = |point: Point| {
            if let Some(slot) = kept.corners.get_mut(kept.len) {
                *slot = point;
                kept.len += 1;
            }
        };
        for (from, to) in self.sides() {
            let (side_from, side_to) = (side(from), side(to));
            if side_from >= 0.0_f64 {
                push(from);
            }
            if (side_from < 0.0_f64) != (side_to < 0.0_f64) {
                let t = side_from / (side_from - side_to);
                push((from.0 + t * (to.0 - from.0), from.1 + t * (to.1 - from.1)));
            }
        }
        kept
    }

    /// The area of the part within `radius` of the centre.
    fn area_within(&self, radius: f64) -> f64 {
        if radius <= 0.0_f64 {
            return 0.0_f64;
        }
        let inside = |(x, y): Point| x * x + y * y <= radius * radius;
        let doubled: f64 = if self.corners().iter().all(|&corner| inside(corner)) {
            self.sides().map(|(from, to)| cross(from, to)).sum()
        } else {
            self.sides()
                .map(|(from, to)| doubled_area_within(from, to, radius))
                .sum()
        };
        (doubled / 2.0_f64).max(0.0_f64)
    }
}

/// Twice the signed area of the part of the triangle (centre, `from`, `to`)
/// within `radius` of the centre: the straight parts inside the circle, and
/// circular sectors where the side runs outside it.
fn doubled_area_within(from: Point, to: Point, radius: f64) -> f64 {
    let sector =
        |a: Point, b: Point| radius * radius * libm::atan2(cross(a, b), a.0 * b.0 + a.1 * b.1);
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    // The side's points from + t (to − from) that are `radius` from the
    // centre: where length² t² + 2 along t + beyond = 0.
    let length_squared = dx * dx + dy * dy;
    let along = from.0 * dx + from.1 * dy;
    let beyond = from.0 * from.0 + from.1 * from.1 - radius * radius;
    let discriminant = along * along - length_squared * beyond;
    if length_squared <= 0.0_f64 || discriminant <= 0.0_f64 {
        return sector(from, to);
    }
    let root = discriminant.sqrt();
    let enter = ((-along - root) / length_squared).clamp(0.0_f64, 1.0_f64);
    let leave = ((-along + root) / length_squared).clamp(0.0_f64, 1.0_f64);
    if enter >= leave {
        return sector(from, to);
    }
    let at = |t: f64| (from.0 + t * dx, from.1 + t * dy);
    let (entry, exit) = (at(enter), at(leave));
    sector(from, entry) + cross(entry, exit) + sector(exit, to)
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
    /// The direction of each border between rays, clockwise from 12
    /// o'clock: ray `i` lies between border `i` and border `i + 1`, and the
    /// last border is the first again.
    borders: Vec<Point>,
}

impl Sunburst {
    fn new(geometry: Geometry, bars: Vec<f64>) -> Self {
        let count = count_f64(bars.len());
        let mut borders: Vec<Point> = (0..bars.len())
            .map(|i| direction(count_f64(i) / count))
            .collect();
        borders.push(direction(0.0_f64));
        Self {
            geometry,
            tallest: Tallest::new(&bars),
            bars,
            borders,
        }
    }

    /// Reports each ray in the pixel with its top left corner at (`left`,
    /// `top`) and the exact share of the pixel it covers: the part of the
    /// pixel within the ray's angle, between the hole and the ray's tip.
    fn cover(&self, left: f64, top: f64, report: &mut dyn FnMut(usize, f64)) {
        let geometry = &self.geometry;
        let pixel = Polygon::pixel(left, top, geometry.centre_x, geometry.centre_y);
        let whole_turn = self.bars.len() < 2;
        for stripe in self.stripes_by(left, top).into_iter().flatten() {
            let (Some(&bar), Some(&start), Some(&end)) = (
                self.bars.get(stripe),
                self.borders.get(stripe),
                self.borders.get(stripe + 1),
            ) else {
                continue;
            };
            // A ray is at most half a turn here, so it is the points
            // clockwise of its start and anticlockwise of its end.
            let ray = if whole_turn {
                pixel
            } else {
                pixel
                    .keep(|point| -cross(start, point))
                    .keep(|point| cross(end, point))
            };
            report(
                stripe,
                ray.area_within(geometry.reach(bar)) - ray.area_within(geometry.inner),
            );
        }
    }

    /// The rays whose angle reaches the pixel with its top left corner at
    /// (`left`, `top`), and perhaps one either side: every ray for a pixel
    /// holding the centre, else those between its corners' angles, in two
    /// runs where it crosses the line from the centre to 12 o'clock. Each
    /// ray is in at most one run.
    fn stripes_by(&self, left: f64, top: f64) -> [Range<usize>; 2] {
        let slack = 1e-9_f64;
        let stripes = self.bars.len();
        let geometry = &self.geometry;
        let (centre_x, centre_y) = (geometry.centre_x, geometry.centre_y);
        let (right, bottom) = (left + 1.0_f64, top + 1.0_f64);
        let across = left <= centre_x && centre_x <= right;
        if across && top <= centre_y && centre_y <= bottom {
            return [0..stripes, 0..0];
        }
        let angles = [(left, top), (right, top), (left, bottom), (right, bottom)]
            .map(|(x, y)| geometry.polar(x, y).1);
        let first = |angles: &mut dyn Iterator<Item = f64>| {
            slice_of(
                (angles.fold(1.0_f64, f64::min) - slack).max(0.0_f64),
                stripes,
            )
        };
        let last = |angles: &mut dyn Iterator<Item = f64>| {
            slice_of(
                (angles.fold(0.0_f64, f64::max) + slack).min(1.0_f64),
                stripes,
            )
        };
        if across && bottom < centre_y && stripes > 1 {
            // Above the centre, across 12 o'clock: from the left corners'
            // angles (late in the turn) to the end, and from the start to
            // the right corners' angles. One ray is the whole turn, both
            // sides of the seam, so it is listed once, below.
            let from = first(&mut angles.into_iter().filter(|&angle| angle >= 0.5_f64));
            let to = last(&mut angles.into_iter().filter(|&angle| angle < 0.5_f64));
            return [from..stripes, 0..to + 1];
        }
        let (from, to) = (
            first(&mut angles.into_iter()),
            last(&mut angles.into_iter()),
        );
        [from..to + 1, 0..0]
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
        // All full height: the wheel's picture, but for its edges, which the
        // wheel samples 4 × 4 times and a sunburst works out exactly.
        let colours = [RED, RED, RED];
        let (width, height) = (40, 30);
        let rays = sunburst(&colours, width, height, 10).unwrap();
        let wheel = crate::render::wheel(&colours, width, height, 10).unwrap();
        for y in 0..height {
            for x in 0..width {
                let (ray, slice) = (rays.alpha(x, y).unwrap(), wheel.alpha(x, y).unwrap());
                assert!(ray.abs_diff(slice) <= 24, "({x}, {y}): {ray} and {slice}");
                if ray == 255 && slice == 255 {
                    assert_eq!(rays.pixel(x, y), wheel.pixel(x, y), "({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn a_pixel_s_part_within_a_radius_is_exact() {
        use std::f64::consts::PI;
        // A pixel centred on the centre: a disc inside it, then the whole
        // pixel; and a pixel at a quarter of a disc.
        let middle = Polygon::pixel(0.0, 0.0, 0.5, 0.5);
        assert!((middle.area_within(0.1) - PI * 0.01).abs() < 1e-12);
        assert!((middle.area_within(0.5) - PI / 4.0).abs() < 1e-12);
        assert!((middle.area_within(1.0) - 1.0).abs() < 1e-12);
        assert_eq!(middle.area_within(0.0), 0.0);
        let corner = Polygon::pixel(0.0, 0.0, 0.0, 1.0);
        assert!((corner.area_within(1.0) - PI / 4.0).abs() < 1e-12);
        assert!((corner.area_within(2.0_f64.sqrt()) - 1.0).abs() < 1e-12);
        // Cut to the right half, then to the top right quarter.
        let right = middle.keep(|(x, _)| x);
        assert!((right.area_within(1.0) - 0.5).abs() < 1e-12);
        let quarter = right.keep(|(_, y)| y);
        assert!((quarter.area_within(0.5) - PI / 16.0).abs() < 1e-12);
        assert_eq!(quarter.keep(|(x, _)| -x - 1.0).area_within(1.0), 0.0);
    }

    #[test]
    fn each_ray_s_share_of_a_pixel_is_what_fine_sampling_finds() {
        const POINTS: u32 = 64;
        for (width, height, hole, stripes) in [
            (1, 1, 20, 7),
            (9, 7, 0, 12),
            (12, 12, 30, 40),
            (21, 21, 40, 1),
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
            for y in 0..height {
                for x in 0..width {
                    let (left, top) = (f64::from(x), f64::from(y));
                    let mut shares = vec![0.0; colours.len()];
                    sunburst.cover(left, top, &mut |stripe, share| shares[stripe] += share);
                    let mut found = vec![0.0; colours.len()];
                    for row in 0..POINTS {
                        for column in 0..POINTS {
                            let at = |i: u32| (f64::from(i) + 0.5) / f64::from(POINTS);
                            if let Some(stripe) =
                                sunburst.stripe_at(left + at(column), top + at(row))
                            {
                                found[stripe] += 1.0 / f64::from(POINTS * POINTS);
                            }
                        }
                    }
                    for (stripe, (share, found)) in shares.iter().zip(&found).enumerate() {
                        assert!(
                            (share - found).abs() < 0.03,
                            "{width}×{height}, pixel ({x}, {y}), ray {stripe}: {share} but {found}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn one_ray_is_counted_once_at_twelve_o_clock() {
        // 21 × 21, 40% hole (radius 4.2), one ray: the whole turn. Pixel
        // (10, 6) sits on the line from the centre to 12 o'clock, where the
        // turn wraps, and the hole's edge crosses it. The one ray is listed
        // once, and the pixel is as opaque as the share of it outside the
        // hole, found by sampling it finely.
        const POINTS: u32 = 256;
        let ray = Sunburst::new(Geometry::new(21, 21, 40), vec![1.0]);
        let [first, second] = ray.stripes_by(10.0, 6.0);
        assert_eq!((first, second), (0..1, 0..0));
        let mut inside = 0;
        for row in 0..POINTS {
            for column in 0..POINTS {
                let at = |i: u32| (f64::from(i) + 0.5) / f64::from(POINTS);
                if ray.stripe_at(10.0 + at(column), 6.0 + at(row)).is_some() {
                    inside += 1;
                }
            }
        }
        let share = f64::from(inside) / f64::from(POINTS * POINTS);
        assert!(share > 0.1 && share < 0.9, "{share}");
        let image = sunburst(&[RED], 21, 21, 40).unwrap();
        let alpha = f64::from(image.alpha(10, 6).unwrap());
        assert!((alpha - share * 255.0).abs() <= 2.0, "{alpha} for {share}");
        // More rays still split there: the last ones, then the first.
        let two = Sunburst::new(Geometry::new(21, 21, 40), vec![1.0, 1.0]);
        assert_eq!(two.stripes_by(10.0, 6.0), [1..2, 0..1]);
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
    fn rays_thinner_than_the_sampling_still_show() {
        // 1 × 1, 20% hole (radius 0.1 to the rim at 0.5), 100 rays: three
        // white ones reaching the rim, in the first 3% of the turn, which no
        // point of a 4 × 4 pattern falls in, and 97 black ones ending at the
        // floor (radius 0.112), short of every such point. White covers
        // 0.03 × π × (0.5² − 0.1²) ≈ 0.0226 of the pixel and black
        // 0.97 × π × (0.112² − 0.1²) ≈ 0.0078: 0.0304 in all (alpha 8), three
        // quarters white in linear light (sRGB 224).
        let mut colours = vec![WHITE; 3];
        colours.extend([BLACK; 97]);
        let image = sunburst(&colours, 1, 1, 20).unwrap();
        assert_eq!(image.alpha(0, 0), Some(8));
        assert_eq!(image.pixel(0, 0), Some(Srgb8::new(224, 224, 224)));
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

//! The wheel layout: time runs clockwise around a circle, starting at 12
//! o'clock, one slice per stripe.

use std::f64::consts::TAU;

use rayon::prelude::*;

use super::{Error, Image, checked_bytes};
use crate::colour::{LinearMean, LinearRgb, Srgb8};

/// Largest accepted hole, as a percentage of the wheel's diameter.
pub const MAX_HOLE: u8 = 90;

/// Sub-pixel samples per side when a pixel straddles an edge: 4 × 4 = 16
/// samples, so edges get 16 levels of coverage.
const SAMPLES: u32 = 4;

/// A pixel is sampled more finely when its centre is closer than this to an
/// edge, in pixels: just over half a pixel's diagonal, so any pixel an edge
/// passes through is caught.
pub(super) const EDGE_MARGIN: f64 = 0.75;

/// Where a wheel sits on its canvas, in pixels: centred, as large as fits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    /// Centre, from the left edge.
    pub centre_x: f64,
    /// Centre, from the top edge.
    pub centre_y: f64,
    /// Outer radius: half the shorter side.
    pub outer: f64,
    /// Radius of the hole in the middle; 0 for none.
    pub inner: f64,
}

impl Geometry {
    /// The wheel for a `width` × `height` canvas with a hole of `hole`
    /// percent of the diameter (at most [`MAX_HOLE`]).
    pub fn new(width: u32, height: u32, hole: u8) -> Self {
        let outer = f64::from(width.min(height)) / 2.0_f64;
        Self {
            centre_x: f64::from(width) / 2.0_f64,
            centre_y: f64::from(height) / 2.0_f64,
            outer,
            inner: outer * f64::from(hole.min(MAX_HOLE)) / 100.0_f64,
        }
    }

    /// The radius `share` of the way from the hole (or the centre) to the
    /// rim: where a sunburst's ray of that height ends.
    pub fn reach(&self, share: f64) -> f64 {
        self.inner + share * (self.outer - self.inner)
    }

    /// Where the point (`x`, `y`) falls: its distance from the centre and its
    /// position around the wheel as a fraction of a turn, from 0 at 12
    /// o'clock increasing clockwise, below 1.
    pub(super) fn polar(&self, x: f64, y: f64) -> (f64, f64) {
        let dx = x - self.centre_x;
        let up = self.centre_y - y;
        let radius = (dx * dx + up * up).sqrt();
        // Screen y grows downwards, so `up` points to 12 o'clock and
        // atan2(dx, up) is the clockwise angle from there. (Computing `up`
        // directly keeps it +0 at the centre: atan2(0, -0) would be π.)
        let mut angle = libm::atan2(dx, up);
        if angle < 0.0_f64 {
            angle += TAU;
        }
        (radius, (angle / TAU).min(1.0_f64))
    }

    /// The slice the point (`x`, `y`) is in, of `slices`, or `None` outside
    /// the ring.
    pub fn slice_at(&self, x: f64, y: f64, slices: usize) -> Option<usize> {
        let (radius, turn) = self.polar(x, y);
        (radius <= self.outer && radius >= self.inner).then(|| slice_of(turn, slices))
    }

    /// True when a pixel centred at (`x`, `y`) may be crossed by an edge: the
    /// rim, the hole or a border between slices.
    fn near_an_edge(&self, x: f64, y: f64, slices: usize) -> bool {
        let (radius, turn) = self.polar(x, y);
        if (self.inner <= 0.0_f64 && radius < EDGE_MARGIN)
            || (radius - self.outer).abs() < EDGE_MARGIN
            || (self.inner > 0.0_f64 && (radius - self.inner).abs() < EDGE_MARGIN)
        {
            return true;
        }
        if slices < 2 || radius > self.outer + EDGE_MARGIN || radius < self.inner - EDGE_MARGIN {
            return false;
        }
        let count = count_f64(slices);
        let position = turn * count;
        let from_border = (position - position.floor()).min(position.ceil() - position);
        from_border * TAU * radius / count < EDGE_MARGIN
    }
}

/// The slice at `turn` (a fraction of a full turn) of `slices` equal slices.
/// Also the ring at a fraction of the radius (see [`super::rings`]).
pub(super) fn slice_of(turn: f64, slices: usize) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "turn is in [0, 1], so the product is in [0, slices]"
    )]
    let slice = (turn * count_f64(slices)).floor() as usize;
    slice.min(slices.saturating_sub(1))
}

/// A slice count as `f64`. Counts are far below 2^52, so this is exact.
pub(super) fn count_f64(count: usize) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "stripe counts are far below 2^52"
    )]
    let value = count as f64;
    value
}

/// Draws a wheel: stripe `i` of `n` fills the slice from `i / n` to
/// `(i + 1) / n` of a turn, clockwise from 12 o'clock, between the hole and
/// the rim. The wheel is centred on a `width` × `height` canvas with a
/// diameter of the shorter side. Everything outside the ring is transparent.
///
/// Pixels crossed by an edge are sampled 4 × 4 times: colours are mixed in
/// linear light and the coverage becomes the pixel's opacity, so edges are
/// smooth. All the maths is deterministic, so the image is the same on every
/// machine.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn wheel(colours: &[Srgb8], width: u32, height: u32, hole: u8) -> Result<Image, Error> {
    let geometry = Geometry::new(width, height, hole);
    paint(
        colours,
        width,
        height,
        |x, y| geometry.near_an_edge(x, y, colours.len()),
        |x, y| geometry.slice_at(x, y, colours.len()),
    )
}

/// Draws a round layout on a `width` × `height` RGBA canvas: `stripe_at`
/// gives the stripe a point falls in (`None` for none, left transparent),
/// and pixels whose centre is `near_an_edge` are sampled 4 × 4 times, as
/// [`wheel`] describes.
pub(super) fn paint(
    colours: &[Srgb8],
    width: u32,
    height: u32,
    near_an_edge: impl Fn(f64, f64) -> bool + Sync,
    stripe_at: impl Fn(f64, f64) -> Option<usize> + Sync,
) -> Result<Image, Error> {
    if colours.is_empty() {
        return Err(Error::NoColours);
    }
    let bytes = checked_bytes(width, height, 4)?;
    let row_bytes = usize::try_from(width).unwrap_or(usize::MAX) * 4;
    let mut data = vec![0_u8; bytes];
    data.par_chunks_mut(row_bytes)
        .zip(0..height)
        .for_each(|(row, y)| {
            for (pixel, x) in row.as_chunks_mut::<4>().0.iter_mut().zip(0..width) {
                *pixel = shade(colours, x, y, &near_an_edge, &stripe_at);
            }
        });
    Ok(Image {
        width,
        height,
        data,
        dpi: None,
        alpha: true,
        metadata: None,
    })
}

/// Reports the stripes in one pixel: called with a pixel's left and top
/// edges and a callback taking a stripe and the share of the pixel it
/// covers (0 to 1).
pub(super) type Cover<'a> = dyn Fn(f64, f64, &mut dyn FnMut(usize, f64)) + Sync + 'a;

/// Draws a layout whose shapes' share of a pixel can be worked out exactly,
/// on a `width` × `height` RGBA canvas. A pixel whose centre is not
/// `near_an_edge` takes the colour of the stripe `stripe_at` its centre
/// (transparent for `None`). Any other pixel mixes the stripes `cover`
/// reports in linear light, each by the share of the pixel it covers, and
/// that coverage becomes its opacity. Unlike sampling on a fixed pattern,
/// every stripe counts, however thin, and none can be picked out or
/// dropped by lining up with the pattern; a border along a pixel's edge
/// stays sharp.
pub(super) fn paint_by_area(
    colours: &[Srgb8],
    width: u32,
    height: u32,
    near_an_edge: impl Fn(f64, f64) -> bool + Sync,
    stripe_at: impl Fn(f64, f64) -> Option<usize> + Sync,
    cover: &Cover<'_>,
) -> Result<Image, Error> {
    if colours.is_empty() {
        return Err(Error::NoColours);
    }
    let bytes = checked_bytes(width, height, 4)?;
    let linear: Vec<LinearRgb> = colours.iter().map(|colour| colour.to_linear()).collect();
    let row_bytes = usize::try_from(width).unwrap_or(usize::MAX) * 4;
    let mut data = vec![0_u8; bytes];
    data.par_chunks_mut(row_bytes)
        .zip(0..height)
        .for_each(|(row, y)| {
            for (pixel, x) in row.as_chunks_mut::<4>().0.iter_mut().zip(0..width) {
                let (left, top) = (f64::from(x), f64::from(y));
                let (centre_x, centre_y) = (left + 0.5_f64, top + 0.5_f64);
                *pixel = if near_an_edge(centre_x, centre_y) {
                    mix(&linear, left, top, cover)
                } else {
                    stripe_at(centre_x, centre_y)
                        .and_then(|stripe| colours.get(stripe))
                        .map_or([0; 4], |c| [c.r, c.g, c.b, u8::MAX])
                };
            }
        });
    Ok(Image {
        width,
        height,
        data,
        dpi: None,
        alpha: true,
        metadata: None,
    })
}

/// The RGBA value of the pixel at (`left`, `top`): the stripes `cover`
/// reports, mixed by their shares, with their total share as opacity.
fn mix(linear: &[LinearRgb], left: f64, top: f64, cover: &Cover<'_>) -> [u8; 4] {
    let mut sum = LinearRgb::new(0.0_f64, 0.0_f64, 0.0_f64);
    let mut covered = 0.0_f64;
    cover(left, top, &mut |stripe, share| {
        if let Some(colour) = linear.get(stripe)
            && share > 0.0_f64
        {
            sum.r += share * colour.r;
            sum.g += share * colour.g;
            sum.b += share * colour.b;
            covered += share;
        }
    });
    if covered <= 0.0_f64 {
        return [0; 4];
    }
    let colour = LinearRgb::new(sum.r / covered, sum.g / covered, sum.b / covered).to_srgb8();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the coverage is clamped to 0 to 1, so the product is 0 to 255"
    )]
    let alpha = (covered.min(1.0_f64) * 255.0_f64).round() as u8;
    [colour.r, colour.g, colour.b, alpha]
}

/// The length of the overlap of `low..high` and `from..to`, 0 if none.
pub(super) fn overlap(low: f64, high: f64, from: f64, to: f64) -> f64 {
    (high.min(to) - low.max(from)).max(0.0_f64)
}

/// True when the pixel centred at (`x`, `y`) may hold more than one stripe
/// or an edge: its corners and centre do not all fall in the same stripe (or
/// all outside), by `stripe_at`. A stripe thinner than a pixel and wholly
/// inside one is missed, which changes that pixel's colour a little at most.
pub(super) fn corners_differ(
    x: f64,
    y: f64,
    stripe_at: impl Fn(f64, f64) -> Option<usize>,
) -> bool {
    let middle = stripe_at(x, y);
    [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)]
        .into_iter()
        .any(|(dx, dy)| stripe_at(x + dx, y + dy) != middle)
}

/// Checks a layout's `near_an_edge` on a `width` × `height` canvas: wherever
/// a pixel is left plain, a 16 × 16 grid of points in it all fall where its
/// centre does, by `stripe_at` (in one stripe, or outside them all).
#[cfg(test)]
#[track_caller]
pub(super) fn assert_plain_pixels_are_whole(
    width: u32,
    height: u32,
    near_an_edge: impl Fn(f64, f64) -> bool,
    stripe_at: impl Fn(f64, f64) -> Option<usize>,
) {
    const POINTS: u32 = 16;
    for y in 0..height {
        for x in 0..width {
            let (x, y) = (f64::from(x) + 0.5_f64, f64::from(y) + 0.5_f64);
            if near_an_edge(x, y) {
                continue;
            }
            let centre = stripe_at(x, y);
            for row in 0..POINTS {
                for column in 0..POINTS {
                    let offset = |i: u32| (f64::from(i) + 0.5_f64) / f64::from(POINTS) - 0.5_f64;
                    let (px, py) = (x + offset(column), y + offset(row));
                    assert_eq!(
                        stripe_at(px, py),
                        centre,
                        "{width}×{height}: pixel ({x}, {y}) is plain, but ({px}, {py}) differs"
                    );
                }
            }
        }
    }
}

/// The RGBA value of pixel (`x`, `y`).
fn shade(
    colours: &[Srgb8],
    x: u32,
    y: u32,
    near_an_edge: impl Fn(f64, f64) -> bool,
    stripe_at: impl Fn(f64, f64) -> Option<usize>,
) -> [u8; 4] {
    let (left, top) = (f64::from(x), f64::from(y));
    let (centre_x, centre_y) = (left + 0.5_f64, top + 0.5_f64);
    if !near_an_edge(centre_x, centre_y) {
        return stripe_at(centre_x, centre_y)
            .and_then(|stripe| colours.get(stripe))
            .map_or([0; 4], |c| [c.r, c.g, c.b, u8::MAX]);
    }
    let mut mean = LinearMean::new();
    let step = 1.0_f64 / f64::from(SAMPLES);
    for row in 0..SAMPLES {
        for column in 0..SAMPLES {
            let sample_x = left + (f64::from(column) + 0.5_f64) * step;
            let sample_y = top + (f64::from(row) + 0.5_f64) * step;
            if let Some(colour) =
                stripe_at(sample_x, sample_y).and_then(|stripe| colours.get(stripe))
            {
                mean.add_srgb8(*colour);
            }
        }
    }
    let covered = mean.count();
    let Some(colour) = mean.mean().map(LinearRgb::to_srgb8) else {
        return [0; 4];
    };
    // Coverage out of 16 samples, as 0 to 255, rounded.
    let total = u64::from(SAMPLES * SAMPLES);
    let alpha = u8::try_from((covered * 255 + total / 2) / total).unwrap_or(u8::MAX);
    [colour.r, colour.g, colour.b, alpha]
}

#[cfg(test)]
#[expect(
    clippy::default_numeric_fallback,
    reason = "test values; every number is used as f64, u8 or u32"
)]
mod tests {
    use super::*;

    const RED: Srgb8 = Srgb8::new(255, 0, 0);
    const GREEN: Srgb8 = Srgb8::new(0, 255, 0);
    const BLUE: Srgb8 = Srgb8::new(0, 0, 255);
    const WHITE: Srgb8 = Srgb8::new(255, 255, 255);

    #[test]
    fn geometry_is_centred_and_fits_the_shorter_side() {
        let g = Geometry::new(200, 100, 0);
        assert_eq!(
            (g.centre_x, g.centre_y, g.outer, g.inner),
            (100.0, 50.0, 50.0, 0.0)
        );
        let holed = Geometry::new(100, 100, 40);
        assert!((holed.inner - 20.0).abs() < 1e-12);
        // Holes are capped.
        assert!((Geometry::new(100, 100, 200).inner - 45.0).abs() < 1e-12);
    }

    #[test]
    fn slices_run_clockwise_from_twelve_o_clock() {
        let g = Geometry::new(100, 100, 0);
        // Four slices: top-right, bottom-right, bottom-left, top-left.
        assert_eq!(g.slice_at(60.0, 10.0, 4), Some(0));
        assert_eq!(g.slice_at(90.0, 60.0, 4), Some(1));
        assert_eq!(g.slice_at(40.0, 90.0, 4), Some(2));
        assert_eq!(g.slice_at(10.0, 40.0, 4), Some(3));
        // Just left of 12 o'clock is the end of the last slice.
        assert_eq!(g.slice_at(49.9, 1.0, 4), Some(3));
        assert_eq!(g.slice_at(50.0, 1.0, 4), Some(0));
        // The centre belongs to the first slice; outside the rim to none.
        assert_eq!(g.slice_at(50.0, 50.0, 4), Some(0));
        assert_eq!(g.slice_at(1.0, 1.0, 4), None);
        assert_eq!(g.slice_at(50.0, -0.1, 4), None);
    }

    #[test]
    fn the_hole_belongs_to_no_slice() {
        let g = Geometry::new(100, 100, 50);
        assert_eq!(g.slice_at(50.0, 40.0, 4), None);
        assert_eq!(g.slice_at(50.0, 50.0, 4), None);
        assert_eq!(g.slice_at(60.0, 10.0, 4), Some(0));
    }

    #[test]
    fn slice_of_covers_the_whole_turn() {
        assert_eq!(slice_of(0.0, 3), 0);
        assert_eq!(slice_of(0.333, 3), 0);
        assert_eq!(slice_of(0.334, 3), 1);
        assert_eq!(slice_of(0.999_999, 3), 2);
        assert_eq!(slice_of(1.0, 3), 2);
        assert_eq!(slice_of(0.5, 1), 0);
    }

    #[test]
    fn edges_are_found_near_the_rim_the_hole_and_borders() {
        let g = Geometry::new(100, 100, 20);
        assert!(g.near_an_edge(50.0, 0.5, 4)); // rim, at the top
        assert!(g.near_an_edge(50.0, 40.5, 4)); // hole edge
        assert!(g.near_an_edge(50.5, 20.0, 4)); // border at 12 o'clock
        assert!(g.near_an_edge(80.0, 50.3, 4)); // border at 3 o'clock
        assert!(!g.near_an_edge(70.0, 20.0, 4)); // inside slice 0
        assert!(!g.near_an_edge(2.0, 2.0, 4)); // far outside
        assert!(!g.near_an_edge(50.0, 50.0, 4)); // middle of the hole
        // One slice has no borders.
        assert!(!g.near_an_edge(50.5, 20.0, 1));
        // Without a hole the centre is always an edge.
        assert!(Geometry::new(100, 100, 0).near_an_edge(50.2, 50.2, 4));
    }

    fn rgba(image: &Image, x: u32, y: u32) -> [u8; 4] {
        let colour = image.pixel(x, y).unwrap();
        [colour.r, colour.g, colour.b, image.alpha(x, y).unwrap()]
    }

    #[test]
    fn wheel_has_one_quarter_per_stripe_and_a_transparent_outside() {
        let image = wheel(&[RED, GREEN, BLUE, WHITE], 40, 40, 0).unwrap();
        assert_eq!((image.width(), image.height()), (40, 40));
        assert!(image.has_alpha());
        assert_eq!(image.as_bytes().len(), 40 * 40 * 4);
        assert_eq!(rgba(&image, 28, 8), [255, 0, 0, 255]);
        assert_eq!(rgba(&image, 32, 28), [0, 255, 0, 255]);
        assert_eq!(rgba(&image, 12, 32), [0, 0, 255, 255]);
        assert_eq!(rgba(&image, 8, 12), [255, 255, 255, 255]);
        assert_eq!(rgba(&image, 0, 0), [0, 0, 0, 0]);
        assert_eq!(rgba(&image, 39, 39), [0, 0, 0, 0]);
    }

    #[test]
    fn edges_are_smooth() {
        // An odd size puts the 12 o'clock border through the middle of
        // column 20.
        let image = wheel(&[RED, BLUE], 41, 41, 0).unwrap();
        // The rim pixel at 45° is partly covered.
        let alpha = image.alpha(34, 5).unwrap();
        assert!(0 < alpha && alpha < 255, "{alpha}");
        // The pixel on the border is half red, half blue, mixed in linear
        // light: 188 each, not the 128 of a plain sRGB mix.
        assert_eq!(rgba(&image, 20, 10), [188, 0, 188, 255]);
    }

    #[test]
    fn a_hole_is_transparent() {
        // A hole of radius 10.4: its edge crosses the middle of row 9.
        let image = wheel(&[RED], 40, 40, 52).unwrap();
        assert_eq!(rgba(&image, 20, 20), [0, 0, 0, 0]);
        assert_eq!(rgba(&image, 20, 3), [255, 0, 0, 255]);
        let alpha = image.alpha(20, 9).unwrap();
        assert!(0 < alpha && alpha < 255, "{alpha}");
    }

    #[test]
    fn a_wide_canvas_centres_the_wheel() {
        let image = wheel(&[RED], 60, 20, 0).unwrap();
        assert_eq!(rgba(&image, 30, 10), [255, 0, 0, 255]);
        assert_eq!(rgba(&image, 5, 10), [0, 0, 0, 0]);
        assert_eq!(rgba(&image, 55, 10), [0, 0, 0, 0]);
    }

    #[test]
    fn many_thin_slices_are_mixed_not_dropped() {
        // 1000 alternating slices on a tiny wheel: each pixel mixes several,
        // so no pixel inside is pure red or pure blue.
        let colours: Vec<Srgb8> = (0..1000)
            .map(|i| if i % 2 == 0 { RED } else { BLUE })
            .collect();
        let image = wheel(&colours, 20, 20, 0).unwrap();
        let inside = image.pixel(10, 4).unwrap();
        assert!(inside.r > 100 && inside.b > 100, "{inside:?}");
    }

    #[test]
    fn same_wheel_twice_gives_the_same_pixels() {
        let colours: Vec<Srgb8> = (0..=255).map(|i| Srgb8::new(i, 255 - i, i / 2)).collect();
        let first = wheel(&colours, 64, 48, 25).unwrap();
        let second = wheel(&colours, 64, 48, 25).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn invalid_wheels_are_refused() {
        assert!(matches!(wheel(&[], 4, 4, 0), Err(Error::NoColours)));
        assert!(matches!(
            wheel(&[RED], 0, 4, 0),
            Err(Error::InvalidSize { .. })
        ));
    }
}

//! The rings layout: one ring per stripe, like the rings of a tree, with
//! time running outward from the centre or inward from the rim.

use std::borrow::Cow;

use super::wheel::{EDGE_MARGIN, count_f64, paint, slice_of};
use super::{Error, Geometry, Image};
use crate::colour::Srgb8;

/// Where the rings sit on a `width` × `height` canvas: centred, with a
/// diameter of the shorter side (as a wheel without a hole).
fn geometry(width: u32, height: u32) -> Geometry {
    Geometry::new(width, height, 0)
}

/// Distance of the point (`x`, `y`) from the centre.
fn radius(geometry: &Geometry, x: f64, y: f64) -> f64 {
    let (dx, dy) = (x - geometry.centre_x, y - geometry.centre_y);
    (dx * dx + dy * dy).sqrt()
}

/// How far out a ring reaches, as a share of the radius, for `share` of the
/// rings inside it: the same share for rings of equal width, its square
/// root for rings of `equal_area`, since a disc's area grows with the
/// square of its radius.
pub fn ring_reach(share: f64, equal_area: bool) -> f64 {
    if equal_area { share.sqrt() } else { share }
}

/// The share of the rings inside `reach` of the radius: the inverse of
/// [`ring_reach`].
fn ring_share(reach: f64, equal_area: bool) -> f64 {
    if equal_area { reach * reach } else { reach }
}

/// The ring the point (`x`, `y`) is in, of `rings`, or `None` outside the
/// outermost one.
pub fn ring_at(
    geometry: &Geometry,
    x: f64,
    y: f64,
    rings: usize,
    equal_area: bool,
) -> Option<usize> {
    let radius = radius(geometry, x, y);
    (radius <= geometry.outer)
        .then(|| slice_of(ring_share(radius / geometry.outer, equal_area), rings))
}

/// True when a pixel centred at (`x`, `y`) may be crossed by an edge: the
/// rim or a border between rings.
fn near_an_edge(geometry: &Geometry, x: f64, y: f64, rings: usize, equal_area: bool) -> bool {
    let radius = radius(geometry, x, y);
    if (radius - geometry.outer).abs() < EDGE_MARGIN {
        return true;
    }
    if rings < 2 || radius > geometry.outer + EDGE_MARGIN {
        return false;
    }
    let count = count_f64(rings);
    // The borders on either side of the point; the nearer one counts. The
    // one beyond is the next whole border, not the position rounded up:
    // where the position is whole (at the centre, 0), rounding up would
    // give the same border again and miss the next one, which with many
    // rings can lie inside the centre pixel.
    let position = ring_share(radius / geometry.outer, equal_area) * count;
    let below = position.floor();
    let from = |border: f64| {
        // The centre is no border: the first ring is a whole disc.
        if border < 0.5_f64 {
            f64::INFINITY
        } else {
            (radius - geometry.outer * ring_reach(border / count, equal_area)).abs()
        }
    };
    from(below).min(from(below + 1.0_f64)) < EDGE_MARGIN
}

/// The stripes in the order they are drawn from the centre out: as they are,
/// or reversed when time runs `inward`, so the first stripe is the rim.
pub fn ring_order(colours: &[Srgb8], inward: bool) -> Cow<'_, [Srgb8]> {
    if inward {
        Cow::Owned(colours.iter().rev().copied().collect())
    } else {
        Cow::Borrowed(colours)
    }
}

/// Draws rings: stripe `i` of `n` fills the ring from `i / n` to
/// `(i + 1) / n` of the radius, so the first stripe is a disc in the middle
/// and the last one the outer ring, all of the same width; `inward` swaps
/// them, the first stripe the outer ring and the last the disc. With
/// `equal_area` the ring runs from `√(i / n)` to `√((i + 1) / n)` of the
/// radius instead, so every ring covers the same area and each moment of
/// the film weighs the same: the middle disc is wide, the outer rings thin. The rings are
/// centred on a `width` × `height` canvas with a diameter of the shorter
/// side; everything outside them is transparent. Edges are smoothed as in a
/// wheel, so rings thinner than a pixel are mixed, not dropped.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn rings(
    colours: &[Srgb8],
    width: u32,
    height: u32,
    inward: bool,
    equal_area: bool,
) -> Result<Image, Error> {
    let geometry = geometry(width, height);
    let colours = &*ring_order(colours, inward);
    paint(
        colours,
        width,
        height,
        |x, y| near_an_edge(&geometry, x, y, colours.len(), equal_area),
        |x, y| ring_at(&geometry, x, y, colours.len(), equal_area),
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
    const GREEN: Srgb8 = Srgb8::new(0, 255, 0);
    const BLUE: Srgb8 = Srgb8::new(0, 0, 255);

    fn rgba(image: &Image, x: u32, y: u32) -> [u8; 4] {
        let colour = image.pixel(x, y).unwrap();
        [colour.r, colour.g, colour.b, image.alpha(x, y).unwrap()]
    }

    #[test]
    fn rings_run_from_the_centre_outward_with_equal_widths() {
        let g = geometry(90, 90);
        // Radius 45, three rings 15 wide.
        assert_eq!(ring_at(&g, 45.0, 45.0, 3, false), Some(0));
        assert_eq!(ring_at(&g, 45.0, 31.0, 3, false), Some(0));
        assert_eq!(ring_at(&g, 45.0, 29.0, 3, false), Some(1));
        assert_eq!(ring_at(&g, 61.0, 45.0, 3, false), Some(1));
        assert_eq!(ring_at(&g, 45.0, 1.0, 3, false), Some(2));
        assert_eq!(ring_at(&g, 89.5, 45.0, 3, false), Some(2));
        // The rim belongs to the last ring; outside it, to none.
        assert_eq!(ring_at(&g, 90.0, 45.0, 3, false), Some(2));
        assert_eq!(ring_at(&g, 1.0, 1.0, 3, false), None);
        assert_eq!(ring_at(&g, 45.0, -0.1, 3, false), None);
    }

    #[test]
    fn edges_are_found_at_the_rim_and_between_rings() {
        let g = geometry(90, 90);
        assert!(near_an_edge(&g, 45.0, 0.5, 3, false)); // rim
        assert!(near_an_edge(&g, 45.0, 30.3, 3, false)); // between rings 0 and 1
        assert!(near_an_edge(&g, 59.6, 45.0, 3, false)); // the same, sideways
        assert!(!near_an_edge(&g, 45.0, 45.0, 3, false)); // the centre
        assert!(!near_an_edge(&g, 45.2, 45.3, 3, false)); // near it
        assert!(!near_an_edge(&g, 45.0, 22.0, 3, false)); // inside ring 1
        assert!(!near_an_edge(&g, 1.0, 1.0, 3, false)); // far outside
        // One ring has no borders, only the rim.
        assert!(!near_an_edge(&g, 45.0, 30.3, 1, false));
        assert!(near_an_edge(&g, 45.0, 0.5, 1, false));
    }

    #[test]
    fn each_stripe_is_one_ring() {
        let image = rings(&[RED, GREEN, BLUE], 90, 90, false, false).unwrap();
        assert!(image.has_alpha());
        assert_eq!(image.as_bytes().len(), 90 * 90 * 4);
        assert_eq!(rgba(&image, 45, 45), [255, 0, 0, 255]);
        assert_eq!(rgba(&image, 45, 22), [0, 255, 0, 255]);
        assert_eq!(rgba(&image, 22, 45), [0, 255, 0, 255]);
        assert_eq!(rgba(&image, 45, 5), [0, 0, 255, 255]);
        assert_eq!(rgba(&image, 85, 45), [0, 0, 255, 255]);
        assert_eq!(rgba(&image, 0, 0), [0, 0, 0, 0]);
        assert_eq!(rgba(&image, 89, 89), [0, 0, 0, 0]);
    }

    #[test]
    fn inward_rings_put_the_first_stripe_at_the_rim() {
        let image = rings(&[RED, GREEN, BLUE], 90, 90, true, false).unwrap();
        assert_eq!(rgba(&image, 45, 45), [0, 0, 255, 255]);
        assert_eq!(rgba(&image, 45, 22), [0, 255, 0, 255]);
        assert_eq!(rgba(&image, 45, 5), [255, 0, 0, 255]);
        assert_eq!(rgba(&image, 0, 0), [0, 0, 0, 0]);
        // The same as outward rings of the stripes reversed.
        assert_eq!(
            image,
            rings(&[BLUE, GREEN, RED], 90, 90, false, false).unwrap()
        );
        assert_eq!(ring_order(&[RED, BLUE], true).as_ref(), [BLUE, RED]);
        assert!(matches!(ring_order(&[RED, BLUE], false), Cow::Borrowed(_)));
    }

    #[test]
    fn edges_are_smooth() {
        // Radius 20.5, so the border between the two rings is at 10.25 from
        // the centre (20.5, 20.5): it crosses pixel row 10 straight above.
        let image = rings(&[RED, BLUE], 41, 41, false, false).unwrap();
        let [r, g, b, a] = rgba(&image, 20, 10);
        assert!(r > 0 && b > 0 && g == 0 && a == 255, "{:?}", [r, g, b, a]);
        // The rim pixel at 45° is partly covered.
        let alpha = image.alpha(34, 5).unwrap();
        assert!(0 < alpha && alpha < 255, "{alpha}");
    }

    #[test]
    fn a_wide_canvas_centres_the_rings() {
        let image = rings(&[RED, BLUE], 60, 20, false, false).unwrap();
        assert_eq!(rgba(&image, 30, 10), [255, 0, 0, 255]);
        assert_eq!(rgba(&image, 30, 1), [0, 0, 255, 255]);
        assert_eq!(rgba(&image, 5, 10), [0, 0, 0, 0]);
        assert_eq!(rgba(&image, 55, 10), [0, 0, 0, 0]);
    }

    #[test]
    fn many_thin_rings_are_mixed_not_dropped() {
        // 1000 alternating rings in a radius of 10 pixels.
        let colours: Vec<Srgb8> = (0..1000)
            .map(|i| if i % 2 == 0 { RED } else { BLUE })
            .collect();
        let image = rings(&colours, 20, 20, false, false).unwrap();
        let inside = image.pixel(10, 4).unwrap();
        assert!(inside.r > 100 && inside.b > 100, "{inside:?}");
    }

    #[test]
    fn a_border_close_to_the_centre_is_smoothed() {
        // 1000 equal-area rings on 21 × 21: the first border is
        // 10.5 · √(1/1000) ≈ 0.33 from the centre (10.5, 10.5), inside the
        // centre pixel, which must be mixed, not filled with the first ring.
        let g = geometry(21, 21);
        assert!(near_an_edge(&g, 10.5, 10.5, 1000, true));
        let colours: Vec<Srgb8> = (0..1000)
            .map(|i| if i % 2 == 0 { RED } else { BLUE })
            .collect();
        let image = rings(&colours, 21, 21, false, true).unwrap();
        let centre = image.pixel(10, 10).unwrap();
        assert!(centre.r > 100 && centre.b > 100, "{centre:?}");
        // With few rings the first border is far away: the centre is plain.
        assert!(!near_an_edge(&g, 10.5, 10.5, 3, true));
    }

    #[test]
    fn same_rings_twice_give_the_same_pixels() {
        let colours: Vec<Srgb8> = (0..=255).map(|i| Srgb8::new(i, 255 - i, i / 2)).collect();
        assert_eq!(
            rings(&colours, 64, 48, false, false).unwrap(),
            rings(&colours, 64, 48, false, false).unwrap()
        );
    }

    #[test]
    fn equal_area_rings_widen_towards_the_middle() {
        let g = geometry(90, 90);
        // Radius 45, three rings of equal area: borders at 45·√(1/3) ≈ 25.98
        // and 45·√(2/3) ≈ 36.74 from the centre.
        let ring = |y: f64| ring_at(&g, 45.0, 45.0 - y, 3, true);
        assert_eq!(ring(0.0), Some(0));
        assert_eq!(ring(25.9), Some(0));
        assert_eq!(ring(26.1), Some(1));
        assert_eq!(ring(36.6), Some(1));
        assert_eq!(ring(36.9), Some(2));
        assert_eq!(ring(45.0), Some(2));
        assert_eq!(ring_at(&g, 1.0, 1.0, 3, true), None);
        // With equal widths, borders at 15 and 30: 16 and 31 out are
        // already in the next ring.
        assert_eq!(ring_at(&g, 45.0, 45.0 - 16.0, 3, false), Some(1));
        assert_eq!(ring_at(&g, 45.0, 45.0 - 31.0, 3, false), Some(2));
        assert!((ring_reach(0.25, true) - 0.5).abs() < 1e-12);
        assert!((ring_reach(0.25, false) - 0.25).abs() < 1e-12);
    }

    #[test]
    fn equal_area_edges_are_found_at_their_own_borders() {
        let g = geometry(90, 90);
        let near = |y: f64| near_an_edge(&g, 45.0, 45.0 - y, 3, true);
        assert!(near(26.0)); // between rings 0 and 1
        assert!(near(36.7)); // between rings 1 and 2
        assert!(near(44.5)); // rim
        assert!(!near(0.0)); // the centre
        assert!(!near(15.0)); // equal width's border: no border here
        assert!(!near(31.0)); // inside ring 1
        assert!(!near(40.0)); // inside ring 2
        // Many thin rings near the rim: the nearer border counts, even when
        // it is the one further out by share.
        assert!(near_an_edge(&g, 45.0, 0.6, 1000, true));
    }

    #[test]
    fn equal_area_rings_cover_the_same_area() {
        // Two rings: the border at 45·√½ ≈ 31.8, so a point 25 out is still
        // in the middle disc, red; with equal widths it would be blue.
        let image = rings(&[RED, BLUE], 90, 90, false, true).unwrap();
        assert_eq!(rgba(&image, 45, 20), [255, 0, 0, 255]);
        assert_eq!(rgba(&image, 45, 5), [0, 0, 255, 255]);
        let even = rings(&[RED, BLUE], 90, 90, false, false).unwrap();
        assert_eq!(rgba(&even, 45, 20), [0, 0, 255, 255]);
        // Counted pixel by pixel, the two colours cover about the same area.
        let (mut red, mut blue) = (0_u32, 0_u32);
        for y in 0..90 {
            for x in 0..90 {
                match rgba(&image, x, y) {
                    [255, 0, 0, 255] => red += 1,
                    [0, 0, 255, 255] => blue += 1,
                    _ => {}
                }
            }
        }
        // Within 5%: the rim's blended pixels, all blue's, are not counted.
        // With equal widths, red would be a quarter.
        assert!(
            red.abs_diff(blue) * 20 < red + blue,
            "{red} red, {blue} blue"
        );
        // Inward: the first stripe is the outer ring, as with equal widths.
        let inward = rings(&[RED, BLUE], 90, 90, true, true).unwrap();
        assert_eq!(inward, rings(&[BLUE, RED], 90, 90, false, true).unwrap());
    }

    #[test]
    fn invalid_rings_are_refused() {
        assert!(matches!(
            rings(&[], 4, 4, true, false),
            Err(Error::NoColours)
        ));
        assert!(matches!(
            rings(&[RED], 0, 4, false, false),
            Err(Error::InvalidSize { .. })
        ));
    }
}

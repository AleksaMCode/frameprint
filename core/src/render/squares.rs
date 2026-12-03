//! The squares layout: one frame per stripe, nested like the rings but
//! square, with time running outward from the centre or inward from the
//! edge. The frames follow the canvas's shape, so they fill it edge to edge.

use super::rings::ring_order;
use super::wheel::{corners_differ, paint, slice_of};
use super::{Error, Image};
use crate::colour::Srgb8;

/// The frame the point (`x`, `y`) of a `width` × `height` canvas is in, of
/// `frames`: its distance from the centre as a fraction of the way to the
/// edge, across or up and down, whichever is further.
fn frame_at(width: f64, height: f64, x: f64, y: f64, frames: usize) -> usize {
    let (half_width, half_height) = (width / 2.0_f64, height / 2.0_f64);
    let across = (x - half_width).abs() / half_width;
    let up_or_down = (y - half_height).abs() / half_height;
    slice_of(across.max(up_or_down).min(1.0_f64), frames)
}

/// `image` without its alpha channel: for a layout that covers every pixel,
/// so it is saved as RGB like a strip.
fn opaque(mut image: Image) -> Image {
    let pixels = image.data.len() / 4;
    for pixel in 0..pixels {
        image.data.copy_within(pixel * 4..pixel * 4 + 3, pixel * 3);
    }
    image.data.truncate(pixels * 3);
    image.alpha = false;
    image
}

/// Draws squares: stripe `i` of `n` fills the frame from `i / n` to
/// `(i + 1) / n` of the way from the centre to the edge, so the first stripe
/// is a small copy of the canvas in the middle and the last one its outer
/// frame; `inward` swaps them. Each frame has the canvas's shape, so on a
/// square canvas they are squares and on a wide one wide rectangles, with
/// the side bands thicker than the top and bottom ones. Every pixel is
/// covered, so the image has no alpha channel. Pixels crossed by a border
/// are sampled as in a wheel, so frames thinner than a pixel are mixed, not
/// dropped.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn squares(colours: &[Srgb8], width: u32, height: u32, inward: bool) -> Result<Image, Error> {
    let colours = &*ring_order(colours, inward);
    let (canvas_width, canvas_height) = (f64::from(width), f64::from(height));
    paint(
        colours,
        width,
        height,
        |x, y| near_an_edge(canvas_width, canvas_height, x, y, colours.len()),
        |x, y| Some(frame_at(canvas_width, canvas_height, x, y, colours.len())),
    )
    .map(opaque)
}

/// True when the pixel centred at (`x`, `y`) may hold more than one frame.
/// Probing its centre and corners never misses a frame, however thin: a
/// point's frame only grows with its distance from the canvas's middle
/// lines, which is largest at a corner and smallest at a corner or the
/// centre, since a middle line can only run along a pixel's edge or
/// through its centre.
fn near_an_edge(width: f64, height: f64, x: f64, y: f64, frames: usize) -> bool {
    corners_differ(x, y, |x, y| Some(frame_at(width, height, x, y, frames)))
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

    fn rgb(image: &Image, x: u32, y: u32) -> [u8; 3] {
        let colour = image.pixel(x, y).unwrap();
        [colour.r, colour.g, colour.b]
    }

    #[test]
    fn no_pixel_a_frame_crosses_is_left_plain() {
        // Odd sizes put a pixel across the middle lines; many frames make
        // them thinner than a pixel.
        for (width, height, frames) in
            [(1, 1, 3), (5, 3, 9), (9, 9, 40), (31, 12, 7), (16, 16, 300)]
        {
            let (w, h) = (f64::from(width), f64::from(height));
            crate::render::wheel::assert_plain_pixels_are_whole(
                width,
                height,
                |x, y| near_an_edge(w, h, x, y, frames),
                |x, y| Some(frame_at(w, h, x, y, frames)),
            );
        }
    }

    #[test]
    fn frames_run_from_the_centre_outward_with_equal_widths() {
        let at = |x, y| frame_at(90.0, 90.0, x, y, 3);
        // Half a side of 45, three frames 15 wide.
        assert_eq!(at(45.0, 45.0), 0);
        assert_eq!(at(45.0, 31.0), 0);
        assert_eq!(at(31.0, 59.0), 0);
        assert_eq!(at(45.0, 29.0), 1);
        assert_eq!(at(61.0, 45.0), 1);
        // Square, not round: the corner of a frame is still in it.
        assert_eq!(at(16.0, 16.0), 1);
        assert_eq!(at(14.0, 16.0), 2);
        // The corners and edges of the canvas are in the last frame.
        assert_eq!(at(0.0, 0.0), 2);
        assert_eq!(at(90.0, 45.0), 2);
        assert_eq!(at(89.5, 89.5), 2);
    }

    #[test]
    fn frames_follow_the_canvas_shape() {
        // 60 × 20, two frames: the inner one is 30 × 10 in the middle.
        let at = |x, y| frame_at(60.0, 20.0, x, y, 2);
        assert_eq!(at(30.0, 10.0), 0);
        assert_eq!(at(16.0, 6.0), 0);
        assert_eq!(at(44.0, 14.0), 0);
        assert_eq!(at(14.0, 10.0), 1);
        assert_eq!(at(30.0, 4.0), 1);
        // Just outside the canvas still counts as the outer frame.
        assert_eq!(at(-1.0, 10.0), 1);
    }

    #[test]
    fn each_stripe_is_one_frame_and_every_pixel_is_covered() {
        let image = squares(&[RED, GREEN, BLUE], 90, 90, false).unwrap();
        assert!(!image.has_alpha());
        assert_eq!(image.as_bytes().len(), 90 * 90 * 3);
        assert_eq!(rgb(&image, 45, 45), [255, 0, 0]);
        assert_eq!(rgb(&image, 45, 22), [0, 255, 0]);
        assert_eq!(rgb(&image, 20, 20), [0, 255, 0]);
        assert_eq!(rgb(&image, 45, 5), [0, 0, 255]);
        assert_eq!(rgb(&image, 0, 0), [0, 0, 255]);
        assert_eq!(rgb(&image, 89, 89), [0, 0, 255]);
        assert_eq!(image.alpha(0, 0), Some(255));
    }

    #[test]
    fn inward_squares_put_the_first_stripe_at_the_edge() {
        let image = squares(&[RED, GREEN, BLUE], 90, 90, true).unwrap();
        assert_eq!(rgb(&image, 45, 45), [0, 0, 255]);
        assert_eq!(rgb(&image, 45, 22), [0, 255, 0]);
        assert_eq!(rgb(&image, 0, 0), [255, 0, 0]);
        // The same as outward squares of the stripes reversed.
        assert_eq!(image, squares(&[BLUE, GREEN, RED], 90, 90, false).unwrap());
    }

    #[test]
    fn a_wide_canvas_is_filled_with_wide_frames() {
        let image = squares(&[RED, BLUE], 60, 20, false).unwrap();
        assert_eq!(image.as_bytes().len(), 60 * 20 * 3);
        assert_eq!(rgb(&image, 30, 10), [255, 0, 0]);
        assert_eq!(rgb(&image, 20, 10), [255, 0, 0]);
        assert_eq!(rgb(&image, 30, 2), [0, 0, 255]);
        assert_eq!(rgb(&image, 5, 10), [0, 0, 255]);
        assert_eq!(rgb(&image, 0, 0), [0, 0, 255]);
    }

    #[test]
    fn borders_inside_a_pixel_are_mixed_and_those_between_pixels_are_sharp() {
        // Half a side of 20.5: the border between the two frames is 10.25
        // from the centre, inside pixel column 10.
        let image = squares(&[RED, BLUE], 41, 41, false).unwrap();
        let [r, g, b] = rgb(&image, 10, 20);
        assert!(r > 0 && b > 0 && g == 0, "{:?}", [r, g, b]);
        // On 40 × 40 it is at 10 exactly, between columns 9 and 10.
        let sharp = squares(&[RED, BLUE], 40, 40, false).unwrap();
        assert_eq!(rgb(&sharp, 9, 20), [0, 0, 255]);
        assert_eq!(rgb(&sharp, 10, 20), [255, 0, 0]);
    }

    #[test]
    fn many_thin_frames_are_mixed_not_dropped() {
        // 1000 alternating frames in a half side of 10 pixels.
        let colours: Vec<Srgb8> = (0..1000)
            .map(|i| if i % 2 == 0 { RED } else { BLUE })
            .collect();
        let image = squares(&colours, 20, 20, false).unwrap();
        let inside = image.pixel(10, 4).unwrap();
        assert!(inside.r > 100 && inside.b > 100, "{inside:?}");
    }

    #[test]
    fn invalid_squares_are_refused() {
        assert!(matches!(squares(&[], 4, 4, true), Err(Error::NoColours)));
        assert!(matches!(
            squares(&[RED], 0, 4, false),
            Err(Error::InvalidSize { .. })
        ));
    }
}

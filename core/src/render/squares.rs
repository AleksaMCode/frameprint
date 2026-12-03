//! The squares layout: one frame per stripe, nested like the rings but
//! square, with time running outward from the centre or inward from the
//! edge. The frames follow the canvas's shape, so they fill it edge to edge.

use super::rings::ring_order;
use super::wheel::{count_f64, overlap, paint_by_area, slice_of};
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

/// Draws squares: stripe `i` of `n` fills the frame from `i / n` to
/// `(i + 1) / n` of the way from the centre to the edge, so the first stripe
/// is a small copy of the canvas in the middle and the last one its outer
/// frame; `inward` swaps them. Each frame has the canvas's shape, so on a
/// square canvas they are squares and on a wide one wide rectangles, with
/// the side bands thicker than the top and bottom ones. Every pixel is
/// covered, so the image has no alpha channel.
///
/// A pixel crossed by borders mixes its frames in linear light, each by the
/// exact share of the pixel it covers, so frames thinner than a pixel are
/// mixed, never dropped or picked out by a sampling pattern; a border along
/// a pixel's edge stays sharp.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn squares(colours: &[Srgb8], width: u32, height: u32, inward: bool) -> Result<Image, Error> {
    let colours = &*ring_order(colours, inward);
    let frames = Frames {
        width: f64::from(width),
        height: f64::from(height),
        count: colours.len(),
    };
    paint_by_area(
        colours,
        width,
        height,
        |x, y| frames.near_an_edge(x, y),
        |x, y| Some(frames.at(x, y)),
        &|left, top, add| frames.cover(left, top, add),
    )
    .map(opaque)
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

/// The nested frames on a canvas, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frames {
    /// The canvas's width.
    width: f64,
    /// The canvas's height.
    height: f64,
    /// How many frames.
    count: usize,
}

impl Frames {
    /// The frame the point (`x`, `y`) is in.
    fn at(&self, x: f64, y: f64) -> usize {
        frame_at(self.width, self.height, x, y, self.count)
    }

    /// Reports each frame's share of the pixel whose top-left corner is
    /// (`left`, `top`). Everything out to a frame's outer border is a
    /// rectangle centred on the canvas, so a frame's share is the part of
    /// the pixel inside its outer border less the part inside its inner one.
    /// The first and last frame the pixel whose top-left corner is (`left`,
    /// `top`) reaches. Frames only grow outward, and a point's frame is set
    /// by its distance from the middle lines, so the pixel holds every frame
    /// from that of its nearest point to that of its farthest corner. The
    /// nearest point is a corner, the middle of an edge (where a middle line
    /// crosses the pixel) or the centre of the canvas.
    fn span(&self, left: f64, top: f64) -> (usize, usize) {
        let (right, bottom) = (left + 1.0_f64, top + 1.0_f64);
        let (half_width, half_height) = (self.width / 2.0_f64, self.height / 2.0_f64);
        let nearest =
            |low: f64, high: f64, middle: f64| (low - middle).max(middle - high).max(0.0_f64);
        let near = (nearest(left, right, half_width) / half_width)
            .max(nearest(top, bottom, half_height) / half_height);
        let first = slice_of(near.min(1.0_f64), self.count);
        let last = [(left, top), (right, top), (left, bottom), (right, bottom)]
            .into_iter()
            .map(|(x, y)| self.at(x, y))
            .max()
            .unwrap_or(first);
        (first, last)
    }

    fn cover(&self, left: f64, top: f64, add: &mut dyn FnMut(usize, f64)) {
        let (right, bottom) = (left + 1.0_f64, top + 1.0_f64);
        let (half_width, half_height) = (self.width / 2.0_f64, self.height / 2.0_f64);
        let (first, last) = self.span(left, top);
        let count = count_f64(self.count);
        // The share of the pixel within `reach` of the middle, as a fraction
        // of the way to the edge.
        let inside = |reach: f64| {
            overlap(
                left,
                right,
                half_width * (1.0_f64 - reach),
                half_width * (1.0_f64 + reach),
            ) * overlap(
                top,
                bottom,
                half_height * (1.0_f64 - reach),
                half_height * (1.0_f64 + reach),
            )
        };
        let mut below = inside(count_f64(first) / count);
        for frame in first..=last {
            // The last frame reaches the canvas's edge and on past it.
            let outer = if frame + 1 == self.count {
                1.0_f64
            } else {
                inside(count_f64(frame + 1) / count)
            };
            add(frame, outer - below);
            below = outer;
        }
    }

    /// True when the pixel centred at (`x`, `y`) may hold more than one
    /// frame: its nearest point and farthest corner (see [`Frames::span`])
    /// are in different frames. A frame that only touches the pixel's edge
    /// is reported with no share, so that edge stays sharp.
    fn near_an_edge(&self, x: f64, y: f64) -> bool {
        let (first, last) = self.span(x - 0.5_f64, y - 0.5_f64);
        first != last
    }
}

#[cfg(test)]
#[expect(
    clippy::default_numeric_fallback,
    reason = "test values; every number is used as f64, u8 or u32"
)]
mod tests {
    use super::*;
    use crate::colour::LinearRgb;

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
        // A one-pixel-wide canvas puts a middle line through every pixel's
        // centre, where a pixel's nearest point is the middle of its edge.
        for (width, height, frames) in [
            (1, 1, 3),
            (1, 3, 2),
            (3, 1, 2),
            (1, 7, 5),
            (5, 3, 9),
            (9, 9, 40),
            (31, 12, 7),
            (16, 16, 300),
        ] {
            let squares = Frames {
                width: f64::from(width),
                height: f64::from(height),
                count: frames,
            };
            crate::render::wheel::assert_plain_pixels_are_whole(
                width,
                height,
                |x, y| squares.near_an_edge(x, y),
                |x, y| Some(squares.at(x, y)),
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
    fn a_frame_reaching_only_the_middle_of_a_pixel_edge_still_shows() {
        // 1 × 3, two frames: the inner one is x 0.25 to 0.75, y 0.75 to
        // 2.25. The top pixel's centre and corners are all in the outer
        // frame, yet the inner one covers an eighth of it, along the middle
        // of its bottom edge.
        let image = squares(&[RED, BLUE], 1, 3, false).unwrap();
        let expected = LinearRgb::new(0.125, 0.0, 0.875).to_srgb8();
        assert_eq!(image.pixel(0, 0), Some(expected));
        assert_eq!(image.pixel(0, 2), Some(expected));
        // The same lying down.
        let image = squares(&[RED, BLUE], 3, 1, false).unwrap();
        assert_eq!(image.pixel(0, 0), Some(expected));
        assert_eq!(image.pixel(2, 0), Some(expected));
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
    fn frames_lined_up_with_a_sampling_pattern_are_still_mixed() {
        // 80 alternating frames in a half side of 10 pixels: each frame is
        // an eighth of a pixel wide, so a 4 × 4 sampling pattern would land
        // only on the blue ones. By area, every pixel mixes both.
        let colours: Vec<Srgb8> = (0..80)
            .map(|i| if i % 2 == 0 { RED } else { BLUE })
            .collect();
        let image = squares(&colours, 20, 20, false).unwrap();
        for y in 0..20 {
            for x in 0..20 {
                let colour = image.pixel(x, y).unwrap();
                assert!(
                    colour.r > 150 && colour.b > 150,
                    "pixel ({x}, {y}): {colour:?}"
                );
            }
        }
        // Along the middle lines, away from the diagonals, the frames run
        // straight across a pixel: exactly half each.
        let half = LinearRgb::new(0.5, 0.0, 0.5).to_srgb8();
        for far in (0..9).chain(11..20) {
            assert_eq!(image.pixel(10, far), Some(half), "pixel (10, {far})");
            assert_eq!(image.pixel(far, 10), Some(half), "pixel ({far}, 10)");
        }
    }

    #[test]
    fn shares_of_a_pixel_add_up_to_all_of_it() {
        // One colour in many frames: every mixed pixel is that colour.
        let green = squares(&[GREEN; 77], 23, 17, false).unwrap();
        for y in 0..17 {
            for x in 0..23 {
                assert_eq!(green.pixel(x, y), Some(GREEN), "pixel ({x}, {y})");
            }
        }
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

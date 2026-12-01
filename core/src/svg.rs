//! Barcodes as SVG: coloured shapes, so they print sharply at any size.
//!
//! Neighbouring stripes of the same colour become one shape, and every
//! number is written with at most three decimals, so the same barcode always
//! gives the same text.

use std::f64::consts::TAU;
use std::fmt::Write as _;

use crate::colour::Srgb8;
use crate::render::{Error, Geometry, Layout, Size, check_size};

/// Draws the stripes in `layout` as an SVG document of `size`. With a print
/// resolution the document's size is given in millimetres, otherwise in
/// pixels.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits, [`Error::InvalidDpi`] for a print resolution of 0.
pub fn draw(colours: &[Srgb8], layout: Layout, size: Size) -> Result<String, Error> {
    if colours.is_empty() {
        return Err(Error::NoColours);
    }
    check_size(size.width, size.height)?;
    // The size in millimetres divides by the resolution.
    if let Some(dpi @ 0) = size.dpi {
        return Err(Error::InvalidDpi(dpi));
    }
    Ok(match layout {
        Layout::Strip => strip(colours, size),
        Layout::Wheel { hole } => wheel(colours, size, hole),
    })
}

/// Runs of equal neighbouring colours: (first stripe, stripe count, colour).
fn runs(colours: &[Srgb8]) -> Vec<(usize, usize, Srgb8)> {
    let mut runs: Vec<(usize, usize, Srgb8)> = Vec::new();
    for (index, &colour) in colours.iter().enumerate() {
        match runs.last_mut() {
            Some((_, length, last)) if *last == colour => *length += 1,
            _ => runs.push((index, 1, colour)),
        }
    }
    runs
}

/// The opening `<svg>` tag: the document's size and the `view_box` drawn in.
fn header(size: Size, view_box: &str, extra: &str) -> String {
    let (width, height) = match size.dpi {
        Some(dpi) => (
            format!("{}mm", num(millimetres(size.width, dpi))),
            format!("{}mm", num(millimetres(size.height, dpi))),
        ),
        None => (size.width.to_string(), size.height.to_string()),
    };
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"{view_box}\"{extra}>\n"
    )
}

/// `pixels` at `dpi` dots per inch, in millimetres.
fn millimetres(pixels: u32, dpi: u32) -> f64 {
    f64::from(pixels) * 25.4_f64 / f64::from(dpi)
}

/// A number with at most three decimals and no trailing zeros, e.g. `12.5`.
fn num(value: f64) -> String {
    let text = format!("{value:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

/// A horizontal barcode. The drawing is one unit per stripe wide and one
/// unit high, stretched to the document's size, so stripe `i` covers
/// `i / n` to `(i + 1) / n` of the width, as in the PNG. Edges are kept
/// crisp so neighbouring stripes never show a hairline gap.
fn strip(colours: &[Srgb8], size: Size) -> String {
    let mut svg = header(
        size,
        &format!("0 0 {} 1", colours.len()),
        " preserveAspectRatio=\"none\" shape-rendering=\"crispEdges\"",
    );
    for (first, length, colour) in runs(colours) {
        // Writing to a String cannot fail.
        let _ = writeln!(
            svg,
            "<rect x=\"{first}\" width=\"{length}\" height=\"1\" fill=\"{colour}\"/>"
        );
    }
    svg.push_str("</svg>\n");
    svg
}

/// A wheel: stripe `i` of `n` is the slice from `i / n` to `(i + 1) / n` of
/// a turn, clockwise from 12 o'clock, as in the PNG.
///
/// Anti-aliased neighbouring shapes let the background show through a
/// hairline where they meet. To hide it, every slice also reaches back over
/// half of the slice before it, which is drawn first (the first slice
/// reaches under the last, which is drawn over it). Each border is then
/// drawn once, by the later slice, over solid colour.
fn wheel(colours: &[Srgb8], size: Size, hole: u8) -> String {
    let geometry = Geometry::new(size.width, size.height, hole);
    let mut svg = header(size, &format!("0 0 {} {}", size.width, size.height), "");
    let runs = runs(colours);
    let count = count_f64(colours.len());
    let turn = |stripe: usize| count_f64(stripe) / count;
    if let [(_, _, colour)] = runs.as_slice() {
        // One colour: a full disc or ring, which a single arc cannot draw.
        let _ = writeln!(svg, "{}", full_ring(&geometry, *colour));
    } else {
        let lengths: Vec<usize> = runs.iter().map(|&(_, length, _)| length).collect();
        for (index, &(first, length, colour)) in runs.iter().enumerate() {
            let before = lengths
                .get(index.checked_sub(1).unwrap_or(lengths.len() - 1))
                .copied()
                .unwrap_or_default();
            let start = turn(first) - turn(before) / 2.0_f64;
            let end = turn(first + length);
            let _ = writeln!(
                svg,
                "<path d=\"{}\" fill=\"{colour}\"/>",
                slice_path(&geometry, start, end)
            );
        }
    }
    svg.push_str("</svg>\n");
    svg
}

/// A count as `f64`. Counts are far below 2^52, so this is exact.
fn count_f64(count: usize) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "stripe counts are far below 2^52"
    )]
    let value = count as f64;
    value
}

/// The point at `radius` and `turn` (a fraction of a turn clockwise from 12
/// o'clock), as `x y`.
fn point(geometry: &Geometry, radius: f64, turn: f64) -> String {
    let angle = turn * TAU;
    format!(
        "{} {}",
        num(geometry.centre_x + radius * libm::sin(angle)),
        num(geometry.centre_y - radius * libm::cos(angle))
    )
}

/// The outline of the slice from `start` to `end` (fractions of a turn,
/// less than a whole turn apart): along the rim clockwise, then back along
/// the hole, or to the centre when there is no hole.
fn slice_path(geometry: &Geometry, start: f64, end: f64) -> String {
    let large = u8::from(end - start > 0.5_f64);
    let (outer, inner) = (num(geometry.outer), num(geometry.inner));
    let rim = format!(
        "M{} A{outer} {outer} 0 {large} 1 {}",
        point(geometry, geometry.outer, start),
        point(geometry, geometry.outer, end)
    );
    if geometry.inner > 0.0_f64 {
        format!(
            "{rim} L{} A{inner} {inner} 0 {large} 0 {}Z",
            point(geometry, geometry.inner, end),
            point(geometry, geometry.inner, start)
        )
    } else {
        format!(
            "{rim} L{} {}Z",
            num(geometry.centre_x),
            num(geometry.centre_y)
        )
    }
}

/// A whole disc, or a whole ring when there is a hole.
fn full_ring(geometry: &Geometry, colour: Srgb8) -> String {
    let (x, y) = (num(geometry.centre_x), num(geometry.centre_y));
    if geometry.inner <= 0.0_f64 {
        return format!(
            "<circle cx=\"{x}\" cy=\"{y}\" r=\"{}\" fill=\"{colour}\"/>",
            num(geometry.outer)
        );
    }
    // Two circles, each drawn as two half arcs; even-odd filling leaves the
    // inner one empty.
    let circle = |radius: f64| {
        let r = num(radius);
        format!(
            "M{} {y} a{r} {r} 0 1 0 {} 0 a{r} {r} 0 1 0 {} 0Z",
            num(geometry.centre_x - radius),
            num(2.0_f64 * radius),
            num(-2.0_f64 * radius)
        )
    };
    format!(
        "<path d=\"{} {}\" fill=\"{colour}\" fill-rule=\"evenodd\"/>",
        circle(geometry.outer),
        circle(geometry.inner)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Srgb8 = Srgb8::new(255, 0, 0);
    const GREEN: Srgb8 = Srgb8::new(0, 255, 0);
    const BLUE: Srgb8 = Srgb8::new(0, 0, 255);

    fn screen(width: u32, height: u32) -> Size {
        Size {
            width,
            height,
            dpi: None,
        }
    }

    #[test]
    fn numbers_have_at_most_three_decimals() {
        assert_eq!(num(12.0), "12");
        assert_eq!(num(12.5), "12.5");
        assert_eq!(num(0.123_456), "0.123");
        assert_eq!(num(2.999_95), "3");
        assert_eq!(num(-0.000_1), "0");
        assert_eq!(num(-1.25), "-1.25");
        assert_eq!(num(0.0), "0");
    }

    #[test]
    fn equal_neighbours_are_merged() {
        assert_eq!(
            runs(&[RED, RED, BLUE, RED]),
            [(0, 2, RED), (2, 1, BLUE), (3, 1, RED)]
        );
        assert_eq!(runs(&[]), []);
    }

    #[test]
    fn strip_is_one_unit_per_stripe_stretched_to_the_size() {
        let svg = draw(&[RED, RED, BLUE], Layout::Strip, screen(300, 40)).unwrap();
        assert_eq!(
            svg,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"300\" height=\"40\" \
             viewBox=\"0 0 3 1\" preserveAspectRatio=\"none\" shape-rendering=\"crispEdges\">\n\
             <rect x=\"0\" width=\"2\" height=\"1\" fill=\"#ff0000\"/>\n\
             <rect x=\"2\" width=\"1\" height=\"1\" fill=\"#0000ff\"/>\n\
             </svg>\n"
        );
    }

    #[test]
    fn print_sizes_are_in_millimetres() {
        let svg = draw(&[RED], Layout::Strip, Size::A3).unwrap();
        assert!(
            svg.contains("width=\"420.031mm\" height=\"297.011mm\""),
            "{svg}"
        );
        let custom = Size {
            dpi: Some(254),
            ..screen(1000, 500)
        };
        let svg = draw(&[RED], Layout::Strip, custom).unwrap();
        assert!(svg.contains("width=\"100mm\" height=\"50mm\""), "{svg}");
    }

    #[test]
    fn wheel_slices_go_clockwise_from_twelve_o_clock() {
        let svg = draw(
            &[RED, GREEN, BLUE, BLUE],
            Layout::Wheel { hole: 0 },
            screen(100, 100),
        )
        .unwrap();
        let lines: Vec<&str> = svg.lines().collect();
        assert_eq!(
            lines[0],
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" viewBox=\"0 0 100 100\">"
        );
        // Red: 12 to 3 o'clock, reaching back under blue by half of blue's
        // two quarters, so from 9 o'clock: exactly half a turn.
        assert_eq!(
            lines[1],
            "<path d=\"M0 50 A50 50 0 0 1 100 50 L50 50Z\" fill=\"#ff0000\"/>"
        );
        // Green: 3 to 6 o'clock, reaching back by half of red's quarter.
        assert_eq!(
            lines[2],
            "<path d=\"M85.355 14.645 A50 50 0 0 1 50 100 L50 50Z\" fill=\"#00ff00\"/>"
        );
        // Blue: 6 to 12 o'clock, a half turn plus an eighth back.
        assert_eq!(
            lines[3],
            "<path d=\"M85.355 85.355 A50 50 0 1 1 50 0 L50 50Z\" fill=\"#0000ff\"/>"
        );
        assert_eq!(lines[4], "</svg>");
        assert_eq!(lines.len(), 5);
    }

    #[test]
    fn a_holed_wheel_returns_along_the_hole() {
        let svg = draw(&[RED, BLUE], Layout::Wheel { hole: 50 }, screen(100, 100)).unwrap();
        assert!(
            svg.contains(
                "<path d=\"M0 50 A50 50 0 1 1 50 100 L50 75 A25 25 0 1 0 25 50Z\" fill=\"#ff0000\"/>"
            ),
            "{svg}"
        );
    }

    #[test]
    fn one_colour_is_a_whole_disc_or_ring() {
        let disc = draw(&[RED, RED], Layout::Wheel { hole: 0 }, screen(60, 40)).unwrap();
        assert!(
            disc.contains("<circle cx=\"30\" cy=\"20\" r=\"20\" fill=\"#ff0000\"/>"),
            "{disc}"
        );
        let ring = draw(&[BLUE], Layout::Wheel { hole: 50 }, screen(40, 40)).unwrap();
        assert!(
            ring.contains(
                "<path d=\"M0 20 a20 20 0 1 0 40 0 a20 20 0 1 0 -40 0Z M10 20 a10 10 0 1 0 20 0 a10 10 0 1 0 -20 0Z\" fill=\"#0000ff\" fill-rule=\"evenodd\"/>"
            ),
            "{ring}"
        );
    }

    #[test]
    fn invalid_input_is_refused() {
        assert!(matches!(
            draw(&[], Layout::Strip, screen(4, 4)),
            Err(Error::NoColours)
        ));
        assert!(matches!(
            draw(&[RED], Layout::Wheel { hole: 0 }, screen(0, 4)),
            Err(Error::InvalidSize { .. })
        ));
    }

    #[test]
    fn zero_dpi_is_refused() {
        let size = Size {
            dpi: Some(0),
            ..screen(100, 100)
        };
        for layout in [Layout::Strip, Layout::Wheel { hole: 0 }] {
            let err = draw(&[RED], layout, size).unwrap_err();
            assert!(matches!(err, Error::InvalidDpi(0)), "{err:?}");
            assert_eq!(
                err.to_string(),
                "invalid print resolution 0 DPI: must be at least 1"
            );
        }
        // The smallest valid resolution still works.
        let one = Size {
            dpi: Some(1),
            ..screen(1, 1)
        };
        let svg = draw(&[RED], Layout::Strip, one).unwrap();
        assert!(svg.contains("width=\"25.4mm\" height=\"25.4mm\""), "{svg}");
    }

    #[test]
    fn same_barcode_gives_the_same_text() {
        let colours: Vec<Srgb8> = (0..=255).map(|i| Srgb8::new(i, 255 - i, i / 3)).collect();
        let layout = Layout::Wheel { hole: 30 };
        assert_eq!(
            draw(&colours, layout, Size::A3).unwrap(),
            draw(&colours, layout, Size::A3).unwrap()
        );
    }
}

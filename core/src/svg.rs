//! Barcodes as SVG: coloured shapes, so they print sharply at any size.
//!
//! Neighbouring stripes of the same colour become one shape, and every
//! number is written with a fixed number of decimals (three, or more for a
//! grid whose rows or rectangles are thinner than a pixel), so the same
//! barcode always gives the same text.

use std::f64::consts::TAU;
use std::fmt::Write as _;

use crate::colour::Srgb8;
use crate::metadata::{Metadata, escape, xml_char};
use crate::render::{
    Error, Geometry, Grid, Heights, Layout, RingWidths, Size, Spiral, check_size, ring_order,
    ring_reach,
};

/// Draws the stripes of a film `duration_ms` long in `layout` as an SVG
/// document of `size`. With a print resolution the document's size is given
/// in millimetres, otherwise in pixels. Only a grid uses the duration (0 if
/// unknown).
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits, [`Error::InvalidDpi`] for a print resolution of 0.
pub fn draw(
    colours: &[Srgb8],
    duration_ms: u64,
    layout: Layout,
    size: Size,
) -> Result<String, Error> {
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
        Layout::VerticalStrip => vertical_strip(colours, size),
        Layout::Wheel { hole } => wheel(colours, size, hole),
        Layout::Rings { inward, widths } => rings(
            &ring_order(colours, inward),
            size,
            widths == RingWidths::EqualArea,
        ),
        Layout::Squares { inward } => squares(&ring_order(colours, inward), size),
        Layout::Spiral { turns } => spiral(colours, size, turns),
        Layout::Grid { row_seconds } => grid(colours, duration_ms, size, row_seconds),
        Layout::Skyline { mirrored } => skyline(colours, size, mirrored),
        Layout::Sunburst { hole } => sunburst(colours, size, hole),
    })
}

/// `svg` (from [`draw`]) with `metadata`: a comment naming the program
/// before the drawing, for whoever opens it as text, then as the first
/// elements inside it its title and description, where viewers, screen
/// readers and search tools look for them, and all the fields as XMP in
/// `<metadata>`, where tools such as ExifTool find the program too. The
/// description stays about the picture alone, as screen readers read it.
pub fn describe(svg: &str, metadata: &Metadata) -> String {
    // The opening tag is the first line (see `header`).
    let (open, rest) = svg.split_once('\n').unwrap_or((svg, ""));
    format!(
        "<!-- Made with {} -->\n{open}\n<title>{}</title>\n<desc>{}</desc>\n\
         <metadata>\n{}\n</metadata>\n{rest}",
        comment_text(&metadata.software),
        escape(&metadata.title),
        escape(&metadata.description),
        metadata.xmp_meta()
    )
}

/// `text` made fit for a comment, which may not hold `--`: a space between
/// every two hyphens in a row, so `---` becomes `- - -`. Characters XML
/// forbids become U+FFFD (see [`xml_char`]); markup characters stay as
/// they are, since a comment holds only text.
fn comment_text(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    for character in text.chars().map(xml_char) {
        if character == '-' && kept.ends_with('-') {
            kept.push(' ');
        }
        kept.push(character);
    }
    kept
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
    num_to(value, 3)
}

/// A number with at most `decimals` decimals and no trailing zeros.
fn num_to(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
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

/// A vertical barcode: as the strip turned on its side, one unit per stripe
/// down and one across, stretched to the document's size, so stripe `i`
/// covers `i / n` to `(i + 1) / n` of the height, as in the PNG.
fn vertical_strip(colours: &[Srgb8], size: Size) -> String {
    let mut svg = header(
        size,
        &format!("0 0 1 {}", colours.len()),
        " preserveAspectRatio=\"none\" shape-rendering=\"crispEdges\"",
    );
    for (first, length, colour) in runs(colours) {
        let _ = writeln!(
            svg,
            "<rect y=\"{first}\" width=\"1\" height=\"{length}\" fill=\"{colour}\"/>"
        );
    }
    svg.push_str("</svg>\n");
    svg
}

/// A skyline (or, `mirrored`, a waveform): as a strip, one unit per stripe
/// across, but the drawing is the image's height in pixels tall, so each
/// bar's height (from [`Heights`]) keeps its precision on a large print.
/// Equal colours have equal heights, so runs of equal colours are still one
/// bar. Edges are crisp, as in the strip, so neighbouring bars never show a
/// hairline gap.
fn skyline(colours: &[Srgb8], size: Size, mirrored: bool) -> String {
    let bars = Heights::new(colours).bars;
    let full = f64::from(size.height);
    let mut svg = header(
        size,
        &format!("0 0 {} {}", colours.len(), size.height),
        " preserveAspectRatio=\"none\" shape-rendering=\"crispEdges\"",
    );
    for (first, length, colour) in runs(colours) {
        let bar = bars.get(first).copied().unwrap_or(1.0_f64) * full;
        let top = if mirrored {
            (full - bar) / 2.0_f64
        } else {
            full - bar
        };
        let _ = writeln!(
            svg,
            "<rect x=\"{first}\" y=\"{}\" width=\"{length}\" height=\"{}\" fill=\"{colour}\"/>",
            num(top),
            num(bar)
        );
    }
    svg.push_str(
        "</svg>
",
    );
    svg
}

/// A wheel: stripe `i` of `n` is the slice from `i / n` to `(i + 1) / n` of
/// a turn, clockwise from 12 o'clock, as in the PNG.
///
/// Anti-aliased neighbouring shapes let the background show through a
/// hairline where they meet, so every border needs solid colour underneath
/// (see [`pieces`]).
fn wheel(colours: &[Srgb8], size: Size, hole: u8) -> String {
    let geometry = Geometry::new(size.width, size.height, hole);
    let mut svg = header(size, &format!("0 0 {} {}", size.width, size.height), "");
    if let [(_, _, colour)] = runs(colours).as_slice() {
        // One colour: a full disc or ring, which a single arc cannot draw.
        let _ = writeln!(svg, "{}", full_ring(&geometry, *colour));
    } else {
        for (start, end, colour) in pieces(colours) {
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

/// A sunburst: stripe `i` of `n` is the ray from `i / n` to `(i + 1) / n`
/// of a turn, clockwise from 12 o'clock, from the hole out to
/// [`Geometry::reach`] of its height, as in the PNG.
///
/// As in a wheel, every border needs solid colour underneath. Each run is
/// drawn exactly, then a sliver reaching forward under half of the next run,
/// only as long as the shorter of the two, so it never shows past the next
/// ray's tip; the next run is drawn after it, exactly, on top. The last
/// run's sliver passes 12 o'clock, so the first run is drawn once more.
fn sunburst(colours: &[Srgb8], size: Size, hole: u8) -> String {
    let geometry = Geometry::new(size.width, size.height, hole);
    let bars = Heights::new(colours).bars;
    let mut svg = header(size, &format!("0 0 {} {}", size.width, size.height), "");
    let runs = runs(colours);
    let ray = |reach: f64| Geometry {
        outer: reach,
        ..geometry
    };
    let reach_of = |first: usize| geometry.reach(bars.get(first).copied().unwrap_or(1.0_f64));
    if let [(_, _, colour)] = runs.as_slice() {
        // One colour: every ray is as long, a whole disc or ring.
        let _ = writeln!(svg, "{}", full_ring(&ray(reach_of(0)), *colour));
        svg.push_str(
            "</svg>
",
        );
        return svg;
    }
    let count = count_f64(colours.len());
    let turn = |stripe: usize| count_f64(stripe) / count;
    let mut path = |start: f64, end: f64, reach: f64, colour: Srgb8| {
        let _ = writeln!(
            svg,
            "<path d=\"{}\" fill=\"{colour}\"/>",
            slice_path(&ray(reach), start, end)
        );
    };
    for (&(first, length, colour), &(next_first, next_length, _)) in
        runs.iter().zip(runs.iter().cycle().skip(1))
    {
        let (start, end) = (turn(first), turn(first + length));
        let reach = reach_of(first);
        path(start, end, reach, colour);
        let under = reach.min(reach_of(next_first));
        path(end, end + turn(next_length) / 2.0_f64, under, colour);
    }
    if let Some(&(first, length, colour)) = runs.first() {
        path(turn(first), turn(first + length), reach_of(first), colour);
    }
    svg.push_str(
        "</svg>
",
    );
    svg
}

/// Rings: stripe `i` of `n` is the ring from `i / n` to `(i + 1) / n` of the
/// radius (from `√(i / n)` to `√((i + 1) / n)` for `equal_area`), from the
/// centre outward, as in the PNG (inward rings are passed in already
/// reversed, see [`ring_order`]).
///
/// Each run of equal colours is a whole disc out to its outer edge, drawn
/// from the outermost in, so every ring is the visible part of its disc and
/// each border is anti-aliased over the solid disc of the ring outside it,
/// never over the background.
fn rings(colours: &[Srgb8], size: Size, equal_area: bool) -> String {
    let geometry = Geometry::new(size.width, size.height, 0);
    let count = count_f64(colours.len());
    let (x, y) = (num(geometry.centre_x), num(geometry.centre_y));
    let mut svg = header(size, &format!("0 0 {} {}", size.width, size.height), "");
    for (first, length, colour) in runs(colours).into_iter().rev() {
        let radius = geometry.outer * ring_reach(count_f64(first + length) / count, equal_area);
        let _ = writeln!(
            svg,
            "<circle cx=\"{x}\" cy=\"{y}\" r=\"{}\" fill=\"{colour}\"/>",
            num(radius)
        );
    }
    svg.push_str("</svg>\n");
    svg
}

/// Squares: stripe `i` of `n` is the frame from `i / n` to `(i + 1) / n` of
/// the way from the centre to the edge, in the canvas's shape, from the
/// centre outward, as in the PNG (inward squares are passed in already
/// reversed, see [`ring_order`]).
///
/// As with rings, each run of equal colours is a whole rectangle out to its
/// outer edge, drawn from the outermost in, so each border is anti-aliased
/// over the solid rectangle outside it.
fn squares(colours: &[Srgb8], size: Size) -> String {
    let (width, height) = (f64::from(size.width), f64::from(size.height));
    let count = count_f64(colours.len());
    let mut svg = header(size, &format!("0 0 {} {}", size.width, size.height), "");
    for (first, length, colour) in runs(colours).into_iter().rev() {
        let share = count_f64(first + length) / count;
        let (frame_width, frame_height) = (width * share, height * share);
        let _ = writeln!(
            svg,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{colour}\"/>",
            num((width - frame_width) / 2.0_f64),
            num((height - frame_height) / 2.0_f64),
            num(frame_width),
            num(frame_height)
        );
    }
    svg.push_str("</svg>\n");
    svg
}

/// A grid: the film in rows, each run of equal colours a rectangle in every
/// row it reaches, as in the PNG. Within a row each rectangle reaches on
/// under half of the next, which is drawn after it, so borders are
/// anti-aliased over solid colour; the last one in a row stops at the row's
/// end.
fn grid(colours: &[Srgb8], duration_ms: u64, size: Size, row_seconds: u32) -> String {
    let grid = Grid::new(size.width, size.height, row_seconds, duration_ms);
    let mut svg = header(size, &format!("0 0 {} {}", size.width, size.height), "");
    let pieces = band_pieces(colours);
    // Each row's rectangles as (left, right, colour).
    let rectangles = |row: u32| {
        let (row_start, row_end) = grid.row_shares(row);
        row_pieces(&pieces, row_start, row_end)
            .iter()
            .map(move |&(start, end, colour)| {
                (
                    grid.x_of(row, start.max(row_start)),
                    grid.x_of(row, end.min(row_end)),
                    colour,
                )
            })
    };
    // Rows and rectangles are written as closely as the thinnest row and
    // the narrowest rectangle need: a short film in long rows leaves
    // rectangles far narrower than a thousandth of a pixel.
    let narrowest = (0..grid.rows)
        .flat_map(rectangles)
        .map(|(left, right, _)| right - left)
        .filter(|&width| width > 0.0_f64)
        .fold(f64::INFINITY, f64::min);
    let (down, across) = (decimals_for(grid.pitch), decimals_for(narrowest));
    let height = num_to(grid.row_height(), down);
    for row in 0..grid.rows {
        let y = num_to(grid.row_top(row), down);
        for (left, right, colour) in rectangles(row) {
            let _ = writeln!(
                svg,
                "<rect x=\"{}\" y=\"{y}\" width=\"{}\" height=\"{height}\" fill=\"{colour}\"/>",
                num_to(left, across),
                num_to(right - left, across)
            );
        }
    }
    svg.push_str("</svg>\n");
    svg
}

/// Decimals that write a drawing whose smallest length is `smallest` as
/// closely as three decimals write one of a pixel or more: three, plus one
/// for each tenfold that `smallest` falls short of 1. Many rows on a short
/// canvas are far thinner than a thousandth of a pixel, and would otherwise
/// be written 0 high, which viewers do not draw, however far they zoom in.
fn decimals_for(smallest: f64) -> usize {
    let mut decimals = 3;
    let mut scaled = smallest;
    // f64 holds about 17 significant digits; more decimals add nothing.
    while scaled > 0.0_f64 && scaled < 1.0_f64 && decimals < 20 {
        scaled *= 10.0_f64;
        decimals += 1;
    }
    decimals
}

/// The pieces (from [`band_pieces`]) a grid row from share `row_start` to
/// `row_end` draws, in order: those whose own stretch, from their start to
/// the next piece's start, reaches into the row (their reach under the next
/// piece is only needed within a row). Starts only grow, and so do the ends
/// of the own stretches, so they are one run of pieces, found by two binary
/// searches rather than a scan of every piece for every row.
fn row_pieces(pieces: &[(f64, f64, Srgb8)], row_start: f64, row_end: f64) -> &[(f64, f64, Srgb8)] {
    // A piece's own stretch ends where the next starts, so the pieces whose
    // stretch ends by the row's start are all but the last of those starting
    // by then.
    let first = pieces
        .partition_point(|&(start, _, _)| start <= row_start)
        .saturating_sub(1);
    let end = pieces.partition_point(|&(start, _, _)| start < row_end);
    pieces.get(first..end).unwrap_or_default()
}

/// Points per turn along a spiral's edges: close enough that the straight
/// lines between them stay within a few hundredths of a pixel of the curve
/// on an A2 print.
const SPIRAL_STEPS_PER_TURN: f64 = 720.0;

/// A spiral of `turns` turns: stripe `i` of `n` covers the band from share
/// `i / n` to `(i + 1) / n` of its length, as in the PNG.
///
/// As in a wheel, each run of equal colours reaches forward under half of
/// the next, which is drawn after it and starts exactly at the border, so
/// every border is anti-aliased over solid colour (see [`band_pieces`]).
fn spiral(colours: &[Srgb8], size: Size, turns: u8) -> String {
    let spiral = Spiral::new(size.width, size.height, turns);
    let mut svg = header(size, &format!("0 0 {} {}", size.width, size.height), "");
    for (start, end, colour) in band_pieces(colours) {
        let _ = writeln!(
            svg,
            "<path d=\"{}\" fill=\"{colour}\"/>",
            band_path(
                &spiral,
                spiral.turn_of_share(start),
                spiral.turn_of_share(end)
            )
        );
    }
    svg.push_str(
        "</svg>
",
    );
    svg
}

/// The pieces of a band to draw, in order, as (start, end, colour) with
/// start and end as shares of its length: each run of equal colours reaches
/// on under half of the next run, the last one ends at the end.
fn band_pieces(colours: &[Srgb8]) -> Vec<(f64, f64, Srgb8)> {
    let runs = runs(colours);
    let count = count_f64(colours.len());
    let share = |stripe: usize| count_f64(stripe) / count;
    runs.iter()
        .enumerate()
        .map(|(index, &(first, length, colour))| {
            let reach = runs
                .get(index + 1)
                .map_or(0.0_f64, |&(_, next, _)| share(next) / 2.0_f64);
            (share(first), share(first + length) + reach, colour)
        })
        .collect()
}

/// The outline of the band from turn `start` to turn `end`: along its outer
/// edge, then back along its inner edge.
fn band_path(spiral: &Spiral, start: f64, end: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive number of steps, at most a few tens of thousands"
    )]
    let steps = ((end - start) * SPIRAL_STEPS_PER_TURN).ceil().max(1.0_f64) as u32;
    let turn = |step: u32| start + (end - start) * f64::from(step) / f64::from(steps);
    let at = |turn: f64, across: f64| {
        let (x, y) = spiral.point(turn, across);
        format!("{} {}", num(x), num(y))
    };
    let mut path = format!("M{}", at(start, 1.0_f64));
    for step in 1..=steps {
        let _ = write!(path, " L{}", at(turn(step), 1.0_f64));
    }
    for step in (0..=steps).rev() {
        let _ = write!(path, " L{}", at(turn(step), 0.0_f64));
    }
    path.push('Z');
    path
}

/// The slices to draw, in order, as (start, end, colour) with start and end
/// as fractions of a turn (an end may pass 1). Needs at least two runs of
/// colours.
///
/// Each run is drawn from its own start, in order, reaching forward under
/// half of the next run. The next run is drawn after it and starts exactly
/// at the border, so each run stays visible exactly over its own slice, and
/// the border is anti-aliased over the solid colour of the reach. The last
/// run reaches past 12 o'clock over the first run, so the first run is drawn
/// once more, exactly, on top; the reach underneath also covers its border
/// with the second run.
fn pieces(colours: &[Srgb8]) -> Vec<(f64, f64, Srgb8)> {
    let runs = runs(colours);
    let count = count_f64(colours.len());
    let turn = |stripe: usize| count_f64(stripe) / count;
    let mut pieces: Vec<(f64, f64, Srgb8)> = runs
        .iter()
        .zip(runs.iter().cycle().skip(1))
        .map(|(&(first, length, colour), &(_, next, _))| {
            let end = turn(first + length);
            (turn(first), end + turn(next) / 2.0_f64, colour)
        })
        .collect();
    if let Some(&(first, length, colour)) = runs.first() {
        pieces.push((turn(first), turn(first + length), colour));
    }
    pieces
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
#[expect(
    clippy::default_numeric_fallback,
    reason = "test values; every number is used as f64 turns or u8 channels"
)]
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
        assert_eq!(num_to(0.000_249_993, 7), "0.00025");
        assert_eq!(num_to(-0.000_000_01, 7), "0");
    }

    #[test]
    fn small_lengths_get_a_decimal_for_each_tenfold_below_one() {
        assert_eq!(decimals_for(20.0), 3);
        assert_eq!(decimals_for(1.0), 3);
        assert_eq!(decimals_for(0.5), 4);
        assert_eq!(decimals_for(0.1), 4);
        assert_eq!(decimals_for(0.099), 5);
        // An hour in one-second rows, one pixel high.
        assert_eq!(decimals_for(1.0 / 3599.9), 7);
        // Nothing to scale, and no end of decimals for the vanishingly small.
        assert_eq!(decimals_for(0.0), 3);
        assert_eq!(decimals_for(1e-300), 20);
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
        let svg = draw(&[RED, RED, BLUE], 0, Layout::Strip, screen(300, 40)).unwrap();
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
    fn a_skyline_is_bars_of_scaled_heights_standing_on_the_bottom() {
        let black = Srgb8::new(0, 0, 0);
        let white = Srgb8::new(255, 255, 255);
        let svg = draw(
            &[black, black, white],
            0,
            Layout::Skyline { mirrored: false },
            screen(300, 200),
        )
        .unwrap();
        assert!(
            svg.contains("viewBox=\"0 0 3 200\" preserveAspectRatio=\"none\""),
            "{svg}"
        );
        let rects: Vec<&str> = svg.lines().filter(|l| l.starts_with("<rect ")).collect();
        // Black at the floor (3% of 200), merged into one bar; white full.
        assert_eq!(
            rects,
            [
                "<rect x=\"0\" y=\"194\" width=\"2\" height=\"6\" fill=\"#000000\"/>",
                "<rect x=\"2\" y=\"0\" width=\"1\" height=\"200\" fill=\"#ffffff\"/>",
            ]
        );
        let waveform = draw(
            &[black, white],
            0,
            Layout::Skyline { mirrored: true },
            screen(300, 200),
        )
        .unwrap();
        assert!(
            waveform.contains("<rect x=\"0\" y=\"97\" width=\"1\" height=\"6\" fill=\"#000000\"/>"),
            "{waveform}"
        );
        assert!(
            waveform
                .contains("<rect x=\"1\" y=\"0\" width=\"1\" height=\"200\" fill=\"#ffffff\"/>")
        );
    }

    #[test]
    fn a_dark_outlier_among_equally_light_stripes_is_a_floor_bar() {
        // One black stripe and 99 white: both percentiles are white.
        let mut colours = vec![Srgb8::new(0, 0, 0)];
        colours.extend([Srgb8::new(255, 255, 255); 99]);
        let svg = draw(
            &colours,
            0,
            Layout::Skyline { mirrored: false },
            screen(300, 200),
        )
        .unwrap();
        let rects: Vec<&str> = svg.lines().filter(|l| l.starts_with("<rect ")).collect();
        assert_eq!(
            rects,
            [
                "<rect x=\"0\" y=\"194\" width=\"1\" height=\"6\" fill=\"#000000\"/>",
                "<rect x=\"1\" y=\"0\" width=\"99\" height=\"200\" fill=\"#ffffff\"/>",
            ]
        );
    }

    #[test]
    fn a_sunburst_is_rays_with_slivers_under_their_neighbours() {
        let black = Srgb8::new(0, 0, 0);
        let white = Srgb8::new(255, 255, 255);
        let svg = draw(
            &[white, black],
            0,
            Layout::Sunburst { hole: 20 },
            screen(200, 200),
        )
        .unwrap();
        let paths: Vec<&str> = svg.lines().filter(|l| l.starts_with("<path ")).collect();
        // White to the rim (100) on the right half; a sliver under black's
        // first half only as long as black (22.4); black from 6 o'clock to
        // 12 at 22.4; its sliver under white's first half, 22.4 long too;
        // white once more on top.
        assert_eq!(
            paths,
            [
                "<path d=\"M100 0 A100 100 0 0 1 100 200 L100 120 A20 20 0 0 0 100 80Z\" fill=\"#ffffff\"/>",
                "<path d=\"M100 122.4 A22.4 22.4 0 0 1 77.6 100 L80 100 A20 20 0 0 0 100 120Z\" fill=\"#ffffff\"/>",
                "<path d=\"M100 122.4 A22.4 22.4 0 0 1 100 77.6 L100 80 A20 20 0 0 0 100 120Z\" fill=\"#000000\"/>",
                "<path d=\"M100 77.6 A22.4 22.4 0 0 1 122.4 100 L120 100 A20 20 0 0 0 100 80Z\" fill=\"#000000\"/>",
                "<path d=\"M100 0 A100 100 0 0 1 100 200 L100 120 A20 20 0 0 0 100 80Z\" fill=\"#ffffff\"/>",
            ]
        );
        // One colour: a whole ring, every ray full length.
        let ring = draw(
            &[black, black],
            0,
            Layout::Sunburst { hole: 20 },
            screen(40, 40),
        )
        .unwrap();
        assert!(ring.contains("fill-rule=\"evenodd\""), "{ring}");
    }

    #[test]
    fn a_vertical_strip_is_one_unit_per_stripe_down() {
        let svg = draw(&[RED, RED, BLUE], 0, Layout::VerticalStrip, screen(40, 300)).unwrap();
        assert!(
            svg.contains("viewBox=\"0 0 1 3\" preserveAspectRatio=\"none\""),
            "{svg}"
        );
        let rects: Vec<&str> = svg.lines().filter(|l| l.starts_with("<rect ")).collect();
        assert_eq!(
            rects,
            [
                "<rect y=\"0\" width=\"1\" height=\"2\" fill=\"#ff0000\"/>",
                "<rect y=\"2\" width=\"1\" height=\"1\" fill=\"#0000ff\"/>",
            ]
        );
    }

    #[test]
    fn print_sizes_are_in_millimetres() {
        let svg = draw(&[RED], 0, Layout::Strip, Size::A3).unwrap();
        assert!(
            svg.contains("width=\"420.031mm\" height=\"297.011mm\""),
            "{svg}"
        );
        let custom = Size {
            dpi: Some(254),
            ..screen(1000, 500)
        };
        let svg = draw(&[RED], 0, Layout::Strip, custom).unwrap();
        assert!(svg.contains("width=\"100mm\" height=\"50mm\""), "{svg}");
    }

    #[test]
    fn wheel_slices_go_clockwise_from_twelve_o_clock() {
        let svg = draw(
            &[RED, GREEN, BLUE, BLUE],
            0,
            Layout::Wheel { hole: 0 },
            screen(100, 100),
        )
        .unwrap();
        let lines: Vec<&str> = svg.lines().collect();
        assert_eq!(
            lines[0],
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" viewBox=\"0 0 100 100\">"
        );
        // Red: 12 to 3 o'clock, reaching on under half of green's quarter.
        assert_eq!(
            lines[1],
            "<path d=\"M50 0 A50 50 0 0 1 85.355 85.355 L50 50Z\" fill=\"#ff0000\"/>"
        );
        // Green: 3 to 6 o'clock, reaching on under half of blue's half turn.
        assert_eq!(
            lines[2],
            "<path d=\"M100 50 A50 50 0 0 1 0 50 L50 50Z\" fill=\"#00ff00\"/>"
        );
        // Blue: 6 to 12 o'clock, reaching past 12 under half of red.
        assert_eq!(
            lines[3],
            "<path d=\"M50 100 A50 50 0 1 1 85.355 14.645 L50 50Z\" fill=\"#0000ff\"/>"
        );
        // Red again, exactly, over blue's reach.
        assert_eq!(
            lines[4],
            "<path d=\"M50 0 A50 50 0 0 1 100 50 L50 50Z\" fill=\"#ff0000\"/>"
        );
        assert_eq!(lines[5], "</svg>");
        assert_eq!(lines.len(), 6);
    }

    /// The colour seen at `turn` when `pieces` are painted in order: the
    /// last piece that covers it (pieces may run past a whole turn).
    fn visible(pieces: &[(f64, f64, Srgb8)], turn: f64) -> Option<Srgb8> {
        pieces
            .iter()
            .rev()
            .find(|&&(start, end, _)| {
                [turn - 1.0, turn, turn + 1.0]
                    .iter()
                    .any(|&t| start < t && t < end)
            })
            .map(|&(_, _, colour)| colour)
    }

    /// Colour sequences with one, two and many runs, even and uneven.
    fn sequences() -> Vec<Vec<Srgb8>> {
        let mut uneven = vec![RED; 9];
        uneven.push(BLUE);
        let mixed: Vec<Srgb8> = (0..50_u8)
            .map(|i| [RED, GREEN, BLUE][usize::from(i / 3 % 3)])
            .collect();
        vec![
            vec![RED, BLUE],
            vec![RED, GREEN, BLUE, BLUE],
            vec![BLUE, RED, RED, RED, RED],
            uneven,
            mixed,
        ]
    }

    #[test]
    fn every_stripe_is_visible_exactly_over_its_own_slice() {
        for colours in sequences() {
            let pieces = pieces(&colours);
            let n = colours.len();
            // Sample every slice at many points, avoiding exact borders.
            let samples = n * 40;
            for j in 0..samples {
                let turn = (count_f64(j) + 0.5) / count_f64(samples);
                let expected = colours[j * n / samples];
                assert_eq!(
                    visible(&pieces, turn),
                    Some(expected),
                    "{colours:?} at turn {turn}"
                );
            }
        }
    }

    #[test]
    fn every_border_has_solid_colour_underneath() {
        // Anti-aliasing a border lets whatever is below show through, so
        // each border must lie strictly inside a piece drawn before the
        // top piece there.
        for colours in sequences() {
            let pieces = pieces(&colours);
            let n = count_f64(colours.len());
            for (first, _, _) in runs(&colours) {
                let border = count_f64(first) / n;
                let covered = |&&(start, end, _): &&(f64, f64, Srgb8)| {
                    [border - 1.0, border, border + 1.0]
                        .iter()
                        .any(|&t| start < t && t < end)
                };
                let top = pieces
                    .iter()
                    .rposition(|&(start, end, _)| {
                        [border, border + 1.0]
                            .iter()
                            .any(|&t| (start - t).abs() < 1e-12 || (end - t).abs() < 1e-12)
                    })
                    .unwrap();
                assert!(
                    pieces[..top].iter().any(|p| covered(&p)),
                    "{colours:?}: nothing under the border at {border}"
                );
            }
        }
    }

    #[test]
    fn a_holed_wheel_returns_along_the_hole() {
        let svg = draw(
            &[RED, BLUE],
            0,
            Layout::Wheel { hole: 50 },
            screen(100, 100),
        )
        .unwrap();
        let lines: Vec<&str> = svg.lines().collect();
        assert_eq!(
            lines[1..4],
            [
                "<path d=\"M50 0 A50 50 0 1 1 0 50 L25 50 A25 25 0 1 0 50 25Z\" fill=\"#ff0000\"/>",
                "<path d=\"M50 100 A50 50 0 1 1 100 50 L75 50 A25 25 0 1 0 50 75Z\" fill=\"#0000ff\"/>",
                "<path d=\"M50 0 A50 50 0 0 1 50 100 L50 75 A25 25 0 0 0 50 25Z\" fill=\"#ff0000\"/>",
            ]
        );
    }

    #[test]
    fn one_colour_is_a_whole_disc_or_ring() {
        let disc = draw(&[RED, RED], 0, Layout::Wheel { hole: 0 }, screen(60, 40)).unwrap();
        assert!(
            disc.contains("<circle cx=\"30\" cy=\"20\" r=\"20\" fill=\"#ff0000\"/>"),
            "{disc}"
        );
        let ring = draw(&[BLUE], 0, Layout::Wheel { hole: 50 }, screen(40, 40)).unwrap();
        assert!(
            ring.contains(
                "<path d=\"M0 20 a20 20 0 1 0 40 0 a20 20 0 1 0 -40 0Z M10 20 a10 10 0 1 0 20 0 a10 10 0 1 0 -20 0Z\" fill=\"#0000ff\" fill-rule=\"evenodd\"/>"
            ),
            "{ring}"
        );
    }

    #[test]
    fn rings_are_discs_drawn_from_the_outside_in() {
        let svg = draw(
            &[RED, GREEN, GREEN, BLUE],
            0,
            Layout::Rings {
                inward: false,
                widths: RingWidths::Equal,
            },
            screen(120, 100),
        )
        .unwrap();
        assert_eq!(
            svg,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"100\" \
             viewBox=\"0 0 120 100\">\n\
             <circle cx=\"60\" cy=\"50\" r=\"50\" fill=\"#0000ff\"/>\n\
             <circle cx=\"60\" cy=\"50\" r=\"37.5\" fill=\"#00ff00\"/>\n\
             <circle cx=\"60\" cy=\"50\" r=\"12.5\" fill=\"#ff0000\"/>\n\
             </svg>\n"
        );
        // Of equal area, the discs reach √¾ and √¼ of the radius.
        let equal_area = draw(
            &[RED, GREEN, GREEN, BLUE],
            0,
            Layout::Rings {
                inward: false,
                widths: RingWidths::EqualArea,
            },
            screen(120, 100),
        )
        .unwrap();
        assert_eq!(
            equal_area,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"100\" \
             viewBox=\"0 0 120 100\">\n\
             <circle cx=\"60\" cy=\"50\" r=\"50\" fill=\"#0000ff\"/>\n\
             <circle cx=\"60\" cy=\"50\" r=\"43.301\" fill=\"#00ff00\"/>\n\
             <circle cx=\"60\" cy=\"50\" r=\"25\" fill=\"#ff0000\"/>\n\
             </svg>\n"
        );
        // Inward, the first stripe is the outer ring.
        let inward = draw(
            &[RED, GREEN, GREEN, BLUE],
            0,
            Layout::Rings {
                inward: true,
                widths: RingWidths::Equal,
            },
            screen(120, 100),
        )
        .unwrap();
        let fills: Vec<&str> = inward
            .lines()
            .filter_map(|l| l.split("fill=\"").nth(1))
            .collect();
        assert_eq!(fills, ["#ff0000\"/>", "#00ff00\"/>", "#0000ff\"/>"]);
        assert!(inward.contains("r=\"50\" fill=\"#ff0000\""), "{inward}");
        assert!(inward.contains("r=\"12.5\" fill=\"#0000ff\""), "{inward}");
        // One colour is one disc.
        let one = draw(
            &[RED, RED],
            0,
            Layout::Rings {
                inward: false,
                widths: RingWidths::Equal,
            },
            screen(40, 40),
        )
        .unwrap();
        assert_eq!(one.matches("<circle").count(), 1, "{one}");
        assert!(one.contains("r=\"20\" fill=\"#ff0000\""), "{one}");
    }

    #[test]
    fn squares_are_rectangles_in_the_canvas_shape_drawn_from_the_outside_in() {
        let svg = draw(
            &[RED, GREEN, GREEN, BLUE],
            0,
            Layout::Squares { inward: false },
            screen(120, 100),
        )
        .unwrap();
        assert_eq!(
            svg,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"100\" \
             viewBox=\"0 0 120 100\">\n\
             <rect x=\"0\" y=\"0\" width=\"120\" height=\"100\" fill=\"#0000ff\"/>\n\
             <rect x=\"15\" y=\"12.5\" width=\"90\" height=\"75\" fill=\"#00ff00\"/>\n\
             <rect x=\"45\" y=\"37.5\" width=\"30\" height=\"25\" fill=\"#ff0000\"/>\n\
             </svg>\n"
        );
        // Inward, the first stripe is the outer frame.
        let inward = draw(
            &[RED, GREEN, GREEN, BLUE],
            0,
            Layout::Squares { inward: true },
            screen(120, 100),
        )
        .unwrap();
        assert!(
            inward
                .contains("<rect x=\"0\" y=\"0\" width=\"120\" height=\"100\" fill=\"#ff0000\"/>"),
            "{inward}"
        );
        assert!(
            inward.contains(
                "<rect x=\"45\" y=\"37.5\" width=\"30\" height=\"25\" fill=\"#0000ff\"/>"
            ),
            "{inward}"
        );
        // One colour is one rectangle, the whole canvas.
        let one = draw(
            &[RED, RED],
            0,
            Layout::Squares { inward: false },
            screen(40, 30),
        )
        .unwrap();
        assert_eq!(one.matches("<rect").count(), 1, "{one}");
        assert!(
            one.contains("width=\"40\" height=\"30\" fill=\"#ff0000\""),
            "{one}"
        );
    }

    #[test]
    fn every_ring_is_visible_exactly_over_its_own_width() {
        // The colour at a fraction of the radius is that of the last disc
        // drawn that reaches past it, as the PNG's ring there.
        for colours in sequences() {
            let svg = draw(
                &colours,
                0,
                Layout::Rings {
                    inward: false,
                    widths: RingWidths::Equal,
                },
                screen(2000, 2000),
            )
            .unwrap();
            let discs: Vec<(f64, &str)> = svg
                .lines()
                .filter_map(|line| {
                    let r = line.split("r=\"").nth(1)?.split('"').next()?;
                    let fill = line.split("fill=\"").nth(1)?.split('"').next()?;
                    Some((r.parse().ok()?, fill))
                })
                .collect();
            let n = colours.len();
            for j in 0..n * 10 {
                let radius = 1000.0 * (count_f64(j) + 0.5) / count_f64(n * 10);
                let seen = discs.iter().rev().find(|&&(r, _)| radius < r).unwrap().1;
                assert_eq!(seen, colours[j / 10].to_string(), "{colours:?} at {radius}");
            }
        }
    }

    #[test]
    fn a_spiral_band_reaches_under_the_next_piece() {
        // Shares: red 0–0.25, green 0.25–0.75, blue 0.75–1.
        assert_eq!(
            band_pieces(&[RED, GREEN, GREEN, BLUE]),
            [(0.0, 0.5, RED), (0.25, 0.875, GREEN), (0.75, 1.0, BLUE)]
        );
        assert_eq!(band_pieces(&[RED, RED]), [(0.0, 1.0, RED)]);
    }

    #[test]
    fn every_stripe_is_visible_exactly_over_its_own_length_of_band() {
        for colours in sequences() {
            let pieces = band_pieces(&colours);
            let n = colours.len();
            let samples = n * 40;
            for j in 0..samples {
                let share = (count_f64(j) + 0.5) / count_f64(samples);
                let seen = pieces
                    .iter()
                    .rev()
                    .find(|&&(start, end, _)| start < share && share < end)
                    .map(|&(_, _, colour)| colour);
                assert_eq!(
                    seen,
                    Some(colours[j * n / samples]),
                    "{colours:?} at {share}"
                );
            }
        }
    }

    #[test]
    fn a_grid_is_rows_of_rectangles_read_like_text() {
        // A 3.5-second film in 1-second rows on 100 × 78: four rows 18 high,
        // 20 apart. Red is the first half (to 1.75 s, x = 75 in row 1),
        // green a quarter, blue the last quarter (from 2.625 s).
        let svg = draw(
            &[RED, RED, GREEN, BLUE],
            3_500,
            Layout::Grid { row_seconds: 1 },
            screen(100, 78),
        )
        .unwrap();
        let rects: Vec<&str> = svg.lines().filter(|l| l.starts_with("<rect ")).collect();
        let rect = |x: &str, y: &str, width: &str, colour: &str| {
            format!("<rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"18\" fill=\"{colour}\"/>")
        };
        assert_eq!(
            rects,
            [
                // Row 0: all red.
                rect("0", "0", "100", "#ff0000"),
                // Row 1: red reaching under half of green, then green.
                rect("0", "20", "100", "#ff0000"),
                rect("75", "20", "25", "#00ff00"),
                // Row 2: green's end and its reach under blue, then blue.
                rect("0", "40", "100", "#00ff00"),
                rect("62.5", "40", "37.5", "#0000ff"),
                // Row 3: blue, ending with the film at x = 50.
                rect("0", "60", "50", "#0000ff"),
            ]
        );
        assert!(svg.starts_with(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"78\" viewBox=\"0 0 100 78\">"
        ));
        // Of unknown length, the film fills one row.
        let one = draw(&[RED], 0, Layout::Grid { row_seconds: 60 }, screen(10, 5)).unwrap();
        assert!(
            one.contains("<rect x=\"0\" y=\"0\" width=\"10\" height=\"5\" fill=\"#ff0000\"/>"),
            "{one}"
        );
    }

    #[test]
    fn rows_thinner_than_a_thousandth_keep_their_height_and_place() {
        // An hour in one-second rows on 100 × 1: 3600 rows, each a pitch of
        // 1 / 3599.9 apart and nine tenths of that high (about 0.00025).
        let svg = draw(
            &[RED, BLUE],
            3_600_000,
            Layout::Grid { row_seconds: 1 },
            screen(100, 1),
        )
        .unwrap();
        let grid = Grid::new(100, 1, 1, 3_600_000);
        let attribute = |line: &str, name: &str| -> f64 {
            line.split(&format!(" {name}=\""))
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap()
                .parse()
                .unwrap()
        };
        let rects: Vec<&str> = svg.lines().filter(|l| l.starts_with("<rect ")).collect();
        assert_eq!(rects.len(), 3600, "a rect per row");
        for line in &rects {
            let height = attribute(line, "height");
            assert!(
                (height - grid.row_height()).abs() < grid.row_height() / 1000.0,
                "{line}"
            );
        }
        // Every row starts where the PNG's does, to within a thousandth of
        // its height.
        let mut row = 0;
        for line in rects.iter().filter(|l| l.ends_with("#ff0000\"/>")) {
            let top = attribute(line, "y");
            assert!(
                (top - grid.row_top(row)).abs() < grid.row_height() / 1000.0,
                "row {row}: {line}"
            );
            row += 1;
        }
        assert_eq!(row, 1800, "red fills the first half hour");
    }

    #[test]
    fn rectangles_narrower_than_a_thousandth_keep_their_width_and_place() {
        // Two seconds in an hour-long row on 1 × 100: red the first second,
        // blue the next, each 1 / 3600 of the width (about 0.00028), while
        // the rows are 100 high and need no more than three decimals.
        let size = screen(1, 100);
        let svg = draw(
            &[RED, BLUE],
            2_000,
            Layout::Grid { row_seconds: 3600 },
            size,
        )
        .unwrap();
        let grid = Grid::new(1, 100, 3600, 2_000);
        let attribute = |line: &str, name: &str| -> f64 {
            line.split(&format!(" {name}=\""))
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap()
                .parse()
                .unwrap()
        };
        let rects: Vec<&str> = svg.lines().filter(|l| l.starts_with("<rect ")).collect();
        assert_eq!(rects.len(), 2, "{svg}");
        let second = 1.0 / 3600.0;
        // Red reaches on under half of blue; blue ends with the film.
        for (line, left, width) in [(rects[0], 0.0, 1.5 * second), (rects[1], second, second)] {
            assert!(
                (attribute(line, "x") - left).abs() < second / 1000.0,
                "{line}"
            );
            assert!(
                (attribute(line, "width") - width).abs() < second / 1000.0,
                "{line}"
            );
        }
        assert!(
            (grid.x_of(0, 0.5) - second).abs() < 1e-12,
            "the film's middle is a second in"
        );
        // Rows keep the precision their own pitch needs.
        assert!(rects[0].contains(" y=\"0\" "), "{}", rects[0]);
        assert!(rects[0].contains(" height=\"100\" "), "{}", rects[0]);
    }

    #[test]
    fn each_row_finds_the_pieces_a_full_scan_would() {
        // The plain way: every piece whose own stretch (to the next piece's
        // start) reaches into the row.
        let scan = |pieces: &[(f64, f64, Srgb8)], row_start: f64, row_end: f64| {
            let own_end = |index: usize| pieces.get(index + 1).map_or(1.0, |&(next, _, _)| next);
            pieces
                .iter()
                .enumerate()
                .filter(|&(index, &(start, _, _))| start < row_end && own_end(index) > row_start)
                .map(|(_, &piece)| piece)
                .collect::<Vec<_>>()
        };
        let mut many = sequences();
        many.push(
            (0..1000_u32)
                .map(|i| [RED, GREEN, BLUE][(i * i % 7 % 3) as usize])
                .collect(),
        );
        many.push(vec![RED]);
        for colours in many {
            let pieces = band_pieces(&colours);
            // Rows that end on piece borders, inside pieces, and longer or
            // shorter than the film.
            for (film_rows, rows) in [
                (0.5, 1),
                (1.0, 1),
                (2.0, 2),
                (3.5, 4),
                (4.0, 4),
                (7.3, 8),
                (50.0, 50),
                (1000.0, 1000),
            ] {
                for row in 0..rows {
                    let start = f64::from(row) / film_rows;
                    let end = ((f64::from(row) + 1.0) / film_rows).min(1.0);
                    assert_eq!(
                        row_pieces(&pieces, start, end),
                        scan(&pieces, start, end),
                        "{} colours, {film_rows} rows, row {row}",
                        colours.len()
                    );
                }
            }
        }
    }

    #[test]
    fn a_spiral_is_a_path_per_run_along_the_band() {
        let svg = draw(
            &[RED, BLUE],
            0,
            Layout::Spiral { turns: 4 },
            screen(100, 100),
        )
        .unwrap();
        let paths: Vec<&str> = svg.lines().filter(|l| l.starts_with("<path ")).collect();
        assert_eq!(paths.len(), 2, "{svg}");
        assert!(paths[0].ends_with("fill=\"#ff0000\"/>"), "{}", paths[0]);
        assert!(paths[1].ends_with("fill=\"#0000ff\"/>"), "{}", paths[1]);
        // Pitch 10: red starts at 12 o'clock on its outer edge (radius 9.5)
        // and returns along its inner edge to its start (radius 0.5).
        assert!(paths[0].starts_with("<path d=\"M50 40.5 L"), "{}", paths[0]);
        assert!(paths[0].contains(" L50 49.5Z\""), "{}", paths[0]);
        // Blue ends at the band's end, 12 o'clock after four turns, at
        // radii 49.5 (outer) and 40.5 (inner).
        assert!(paths[1].contains(" L50 0.5 L"), "{}", paths[1]);
        // Within a step, so the drawing stays close to the curve.
        let points = paths[1].matches(" L").count();
        let turns = 4.0 - Spiral::new(100, 100, 4).turn_of_share(0.5);
        assert!(f64::from(u32::try_from(points).unwrap()) > turns * 2.0 * SPIRAL_STEPS_PER_TURN);
    }

    #[test]
    fn invalid_input_is_refused() {
        assert!(matches!(
            draw(&[], 0, Layout::Strip, screen(4, 4)),
            Err(Error::NoColours)
        ));
        assert!(matches!(
            draw(&[RED], 0, Layout::Wheel { hole: 0 }, screen(0, 4)),
            Err(Error::InvalidSize { .. })
        ));
    }

    #[test]
    fn zero_dpi_is_refused() {
        let size = Size {
            dpi: Some(0),
            ..screen(100, 100)
        };
        for layout in [
            Layout::Strip,
            Layout::Wheel { hole: 0 },
            Layout::Rings {
                inward: false,
                widths: RingWidths::Equal,
            },
            Layout::Rings {
                inward: true,
                widths: RingWidths::Equal,
            },
            Layout::Squares { inward: false },
            Layout::Squares { inward: true },
            Layout::Spiral { turns: 5 },
            Layout::Grid { row_seconds: 60 },
        ] {
            let err = draw(&[RED], 0, layout, size).unwrap_err();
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
        let svg = draw(&[RED], 0, Layout::Strip, one).unwrap();
        assert!(svg.contains("width=\"25.4mm\" height=\"25.4mm\""), "{svg}");
    }

    #[test]
    fn the_program_s_comment_never_holds_two_hyphens_in_a_row() {
        let commented = |software: &str| {
            let metadata = Metadata {
                title: "film".to_owned(),
                software: software.to_owned(),
                description: "a barcode".to_owned(),
            };
            let svg = describe(
                "<svg xmlns=\"http://www.w3.org/2000/svg\">\n</svg>\n",
                &metadata,
            );
            assert!(roxmltree::Document::parse(&svg).is_ok(), "{svg}");
            svg.strip_prefix("<!-- Made with ")
                .and_then(|rest| rest.split_once(" -->\n"))
                .map(|(comment, _)| comment.to_owned())
                .unwrap()
        };
        assert_eq!(commented("tool --- build"), "tool - - - build");
        assert_eq!(commented("a--b"), "a- -b");
        assert_eq!(commented("----"), "- - - -");
        assert_eq!(commented("-x-"), "-x-");
        // Ordinary names are kept as they are.
        assert_eq!(commented("frameprint 1.0.0"), "frameprint 1.0.0");
        assert_eq!(commented("frameprint 1.0.0-rc.1"), "frameprint 1.0.0-rc.1");
    }

    #[test]
    fn characters_xml_forbids_are_replaced_in_the_program_s_comment() {
        let commented = |software: &str| {
            let metadata = Metadata {
                title: "film".to_owned(),
                software: software.to_owned(),
                description: "a barcode".to_owned(),
            };
            let svg = describe(
                "<svg xmlns=\"http://www.w3.org/2000/svg\">\n</svg>\n",
                &metadata,
            );
            assert!(roxmltree::Document::parse(&svg).is_ok(), "{svg:?}");
            let document = roxmltree::Document::parse(&svg).unwrap();
            document
                .root()
                .children()
                .find_map(|node| node.is_comment().then(|| node.text()).flatten())
                .unwrap()
                .to_owned()
        };
        assert_eq!(
            commented("tool\u{0}\u{1}\u{1f}\u{fffe}\u{ffff} 1"),
            " Made with tool\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd} 1 "
        );
        // Tabs and line breaks are allowed; a comment holds markup as text.
        assert_eq!(
            commented("a\tb\nc & <d> é 🎬"),
            " Made with a\tb\nc & <d> é 🎬 "
        );
    }

    #[test]
    fn same_barcode_gives_the_same_text() {
        let colours: Vec<Srgb8> = (0..=255).map(|i| Srgb8::new(i, 255 - i, i / 3)).collect();
        let layout = Layout::Wheel { hole: 30 };
        assert_eq!(
            draw(&colours, 0, layout, Size::A3).unwrap(),
            draw(&colours, 0, layout, Size::A3).unwrap()
        );
    }
}

//! The grid layout: the film in rows of a fixed length of time, read like
//! text, left to right and top to bottom, with a thin gap between rows. The
//! number of rows shows how long the film is; the last row ends where the
//! film does.

use super::wheel::{count_f64, overlap, paint_by_area, slice_of};
use super::{Error, Image};
use crate::colour::Srgb8;

/// The length of a row unless told otherwise: five minutes.
pub const DEFAULT_ROW_SECONDS: u32 = 300;
/// The longest row accepted: an hour.
pub const MAX_ROW_SECONDS: u32 = 3600;

/// The gap between rows, as a fraction of the distance from one row to the
/// next.
pub const GAP: f64 = 0.1;

/// Where a grid's rows sit on a `width` × `height` canvas, in pixels. Rows
/// fill the height exactly: the gaps are only between rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    /// Width of a row.
    pub width: f64,
    /// Height of the canvas: the last row's bottom.
    pub height: f64,
    /// The distance from the top of one row to the top of the next.
    pub pitch: f64,
    /// Number of rows, the last one possibly partly filled.
    pub rows: u32,
    /// The film's length in rows: `rows` or a little less.
    pub film_rows: f64,
}

impl Grid {
    /// The grid for a film of `duration_ms` in rows of `row_seconds` (1 to
    /// [`MAX_ROW_SECONDS`]) on a `width` × `height` canvas. A film of
    /// unknown length (0) fills one row.
    pub fn new(width: u32, height: u32, row_seconds: u32, duration_ms: u64) -> Self {
        let row_ms = f64::from(row_seconds.clamp(1, MAX_ROW_SECONDS)) * 1000.0_f64;
        #[expect(
            clippy::cast_precision_loss,
            reason = "durations in milliseconds are far below 2^52"
        )]
        let film_rows = if duration_ms == 0 {
            1.0_f64
        } else {
            duration_ms as f64 / row_ms
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a positive whole number of rows, far below u32::MAX"
        )]
        let rows = film_rows.ceil().max(1.0_f64) as u32;
        Self {
            width: f64::from(width),
            height: f64::from(height),
            pitch: f64::from(height) / (f64::from(rows) - GAP),
            rows,
            film_rows,
        }
    }

    /// Where the point (`x`, `y`) is in the film, as a share from 0 to 1,
    /// or `None` off the rows (in a gap, outside the canvas or past the end).
    pub fn share_at(&self, x: f64, y: f64) -> Option<f64> {
        // Off the canvas, its right and bottom edges included. The last
        // row's bottom is the bottom edge, which the row check below alone
        // would let through.
        if x < 0.0_f64 || x >= self.width || y < 0.0_f64 || y >= self.height {
            return None;
        }
        let position = y / self.pitch;
        let row = position.floor();
        if row >= f64::from(self.rows) || position - row > 1.0_f64 - GAP {
            return None;
        }
        let share = (row + x / self.width) / self.film_rows;
        (share < 1.0_f64).then_some(share)
    }

    /// The stripe at the point (`x`, `y`), of `stripes`, or `None` off the
    /// rows.
    pub fn stripe_at(&self, x: f64, y: f64, stripes: usize) -> Option<usize> {
        self.share_at(x, y).map(|share| slice_of(share, stripes))
    }

    /// True when the pixel centred at (`x`, `y`) may hold more than one
    /// stripe or an edge of a row, so it is sampled finely. Never false for
    /// a pixel that is partly on a row and partly off it, or across two
    /// stripes, however thin the rows: only a pixel wholly in one gap, or
    /// wholly in one row within one stripe, is plain.
    fn near_an_edge(&self, x: f64, y: f64, stripes: usize) -> bool {
        // Rounding must not hide an edge on the pixel's border.
        let slack = 1e-9_f64;
        let (left, right) = (x - 0.5_f64 - slack, x + 0.5_f64 + slack);
        // Where a position down the rows falls: the row, and whether on it
        // or in the gap below it. The canvas's top and bottom edges are the
        // first row's top and the last row's bottom, not edges inside it.
        let last_bottom = f64::from(self.rows) - GAP;
        let piece = |y: f64| {
            let position = (y / self.pitch).clamp(0.0_f64, last_bottom);
            let row = position.floor();
            (row, position - row <= 1.0_f64 - GAP)
        };
        let top = piece(y - 0.5_f64 - slack);
        if top != piece(y + 0.5_f64 + slack) {
            return true;
        }
        let (row, on_row) = top;
        // Across one row the share only grows with x, so the pixel's left
        // and right edges tell whether it stays in one stripe.
        let y = (row + (1.0_f64 - GAP) / 2.0_f64) * self.pitch;
        on_row
            && row < f64::from(self.rows)
            && self.stripe_at(left.max(0.0_f64), y, stripes)
                != self.stripe_at(right.min(self.width - slack), y, stripes)
    }

    /// Reports each stripe's share of the pixel whose top-left corner is
    /// (`left`, `top`), of `stripes`: in every row crossing the pixel, the
    /// part of its height the row covers times the part of its width the
    /// stripe fills there.
    ///
    /// Rows far thinner than a pixel can number thousands in one, so a run
    /// of rows wholly inside the pixel whose part of it lies in one stripe
    /// is added at once (see [`Grid::whole_rows_in`]); rows the pixel's
    /// edge cuts, or a stripe border crosses, are measured one by one.
    fn cover(&self, left: f64, top: f64, stripes: usize, add: &mut dyn FnMut(usize, f64)) {
        let (right, bottom) = (left + 1.0_f64, top + 1.0_f64);
        let count = count_f64(stripes);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a row number: not negative, and rows past the last are skipped"
        )]
        let mut row = (top / self.pitch).floor().max(0.0_f64) as u32;
        while row < self.rows {
            let row_top = self.row_top(row);
            if row_top >= bottom {
                break;
            }
            if let Some((stripe, rows)) =
                self.whole_rows_in(row, (left, top, right, bottom), stripes)
            {
                add(stripe, (right - left) * self.row_height() * f64::from(rows));
                row += rows;
                continue;
            }
            let down = overlap(top, bottom, row_top, row_top + self.row_height());
            let (row_start, row_end) = self.row_shares(row);
            let share_at = |x: f64| (f64::from(row) + x / self.width) / self.film_rows;
            let (from, to) = (share_at(left).max(row_start), share_at(right).min(row_end));
            if down > 0.0_f64 && to > from {
                for stripe in slice_of(from, stripes)..=slice_of(to, stripes) {
                    let start = count_f64(stripe) / count;
                    let end = (count_f64(stripe + 1) / count).min(row_end);
                    let across = overlap(left, right, self.x_of(row, start), self.x_of(row, end));
                    add(stripe, across * down);
                }
            }
            row += 1;
        }
    }

    /// The stripe and number of rows, from `row` on, that each lie wholly
    /// inside the pixel `(left, top, right, bottom)` with their whole part
    /// of it in that one stripe, before the film ends: each such row covers
    /// the pixel's width times its own height, all of it that stripe's.
    /// `None` when `row` itself is not one.
    fn whole_rows_in(
        &self,
        row: u32,
        (left, top, right, bottom): (f64, f64, f64, f64),
        stripes: usize,
    ) -> Option<(usize, u32)> {
        let count = count_f64(stripes);
        let share_at = |row: u32, x: f64| (f64::from(row) + x / self.width) / self.film_rows;
        let stripe = slice_of(share_at(row, left), stripes);
        let stripe_end = count_f64(stripe + 1) / count;
        // Row `row` is whole when it is inside the pixel from top to bottom
        // and its part of the pixel ends by the stripe's end and the film's.
        let whole = |row: u32| {
            let row_top = self.row_top(row);
            let to = share_at(row, right);
            row < self.rows
                && row_top >= top
                && row_top + self.row_height() <= bottom
                && to <= stripe_end
                && to <= self.row_shares(row).1
        };
        if !whole(row) {
            return None;
        }
        // Each condition gives a last row; the rows up to the nearest one
        // all meet them all, as both ends of a row's part only move later
        // from one row to the next. Rounding may put an estimate a row too
        // far, so the last one is checked as the first was.
        let along = right / self.width;
        let last = [
            f64::from(self.rows - 1),
            (bottom - self.row_height()) / self.pitch,
            stripe_end * self.film_rows - along,
            self.film_rows - along,
        ]
        .into_iter()
        .fold(f64::INFINITY, f64::min)
        .floor();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to the rows that exist"
        )]
        let mut last = last.clamp(f64::from(row), f64::from(self.rows - 1)) as u32;
        while last > row && !whole(last) {
            last -= 1;
        }
        Some((stripe, last - row + 1))
    }

    /// The top of row `row`.
    pub fn row_top(&self, row: u32) -> f64 {
        f64::from(row) * self.pitch
    }

    /// The height of a row, without its gap.
    pub fn row_height(&self) -> f64 {
        self.pitch * (1.0_f64 - GAP)
    }

    /// The shares of the film that row `row` starts and ends at; the last
    /// row may end at 1, before its right edge.
    pub fn row_shares(&self, row: u32) -> (f64, f64) {
        let start = f64::from(row) / self.film_rows;
        let end = (f64::from(row) + 1.0_f64) / self.film_rows;
        (start, end.min(1.0_f64))
    }

    /// The x position of `share` in row `row`.
    pub fn x_of(&self, row: u32, share: f64) -> f64 {
        (share * self.film_rows - f64::from(row)) * self.width
    }
}

/// Draws a grid: the film in rows of `row_seconds` each, left to right and
/// top to bottom, filling the `width` × `height` canvas with a thin gap
/// between rows. Stripes are equal slices of the film's `duration_ms`, so a
/// stripe can run on from the end of one row to the start of the next. The
/// gaps and the rest of the last row are transparent. A pixel crossed by an
/// edge mixes its stripes by the exact share of the pixel each covers, which
/// is also its opacity, so edges are smooth and stripes or rows thinner than
/// a pixel all count.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn grid(
    colours: &[Srgb8],
    duration_ms: u64,
    width: u32,
    height: u32,
    row_seconds: u32,
) -> Result<Image, Error> {
    let grid = Grid::new(width, height, row_seconds, duration_ms);
    paint_by_area(
        colours,
        width,
        height,
        |x, y| grid.near_an_edge(x, y, colours.len()),
        |x, y| grid.stripe_at(x, y, colours.len()),
        &|left, top, add| grid.cover(left, top, colours.len(), add),
    )
}

/// Reads a row length such as `5m`, `90s`, `1m30s` or `5` (minutes), in
/// seconds: 1 second to [`MAX_ROW_SECONDS`].
///
/// # Errors
///
/// A message for anything else.
pub fn parse_row_length(text: &str) -> Result<u32, String> {
    let invalid = || format!("expected a row length such as 5m, 90s or 1m30s, got {text:?}");
    let trimmed = text.trim().to_ascii_lowercase();
    let number = |part: &str| part.parse::<u32>().map_err(|_| invalid());
    let seconds = if let Ok(minutes) = trimmed.parse::<u32>() {
        minutes.checked_mul(60).ok_or_else(invalid)?
    } else if let Some((minutes, rest)) = trimmed.split_once('m') {
        let seconds = match rest {
            "" => 0,
            rest => number(rest.strip_suffix('s').ok_or_else(invalid)?)?,
        };
        number(minutes)?
            .checked_mul(60)
            .and_then(|minutes| minutes.checked_add(seconds))
            .ok_or_else(invalid)?
    } else {
        number(trimmed.strip_suffix('s').ok_or_else(invalid)?)?
    };
    if (1..=MAX_ROW_SECONDS).contains(&seconds) {
        Ok(seconds)
    } else {
        Err(format!(
            "a row must be 1 second to 60 minutes long, got {text:?}"
        ))
    }
}

/// A row length as words, e.g. `5-minute`, `90-second`.
pub fn describe_row_length(seconds: u32) -> String {
    if seconds.is_multiple_of(60) {
        format!("{}-minute", seconds / 60)
    } else {
        format!("{seconds}-second")
    }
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
    fn rows_follow_the_film_length() {
        // A 2-hour film in 5-minute rows: 24 rows, all full.
        let g = Grid::new(1920, 1080, 300, 7_200_000);
        assert_eq!(g.rows, 24);
        assert!(close(g.film_rows, 24.0));
        // 23 gaps between them, each a tenth of the pitch.
        assert!(close(g.pitch * 23.9, 1080.0));
        // A minute longer: a 25th row, a fifth filled.
        let g = Grid::new(1920, 1080, 300, 7_260_000);
        assert_eq!(g.rows, 25);
        assert!(close(g.film_rows, 24.2));
        // Unknown length, or shorter than a row: one row, the full height.
        for duration in [0, 1_000] {
            let g = Grid::new(100, 90, 300, duration);
            assert_eq!(g.rows, 1);
            assert!(close(g.row_height(), 90.0));
        }
        // Row lengths are kept between 1 second and an hour.
        assert_eq!(Grid::new(100, 100, 0, 3_000).rows, 3);
        assert_eq!(Grid::new(100, 100, 99_999, 7_200_000).rows, 2);
    }

    #[test]
    fn the_film_reads_like_text() {
        // Four 1-second rows of a 3.5-second film on 100 × 78 (pitch 20).
        let g = Grid::new(100, 78, 1, 3_500);
        assert_eq!(g.rows, 4);
        assert!(close(g.pitch, 20.0));
        assert!(close(g.share_at(0.0, 5.0).unwrap(), 0.0));
        assert!(close(g.share_at(50.0, 5.0).unwrap(), 0.5 / 3.5));
        assert!(close(g.share_at(50.0, 25.0).unwrap(), 1.5 / 3.5));
        assert!(close(g.share_at(25.0, 65.0).unwrap(), 3.25 / 3.5));
        // The gap below a row, and the end of the last row, are empty.
        assert_eq!(g.share_at(50.0, 19.0), None);
        assert_eq!(g.share_at(75.0, 65.0), None);
        // So is everything off the canvas.
        assert_eq!(g.share_at(-0.1, 5.0), None);
        assert_eq!(g.share_at(100.0, 5.0), None);
        assert_eq!(g.share_at(5.0, -0.1), None);
        assert_eq!(g.share_at(5.0, 80.0), None);
        assert_eq!(g.stripe_at(50.0, 25.0, 7), Some(3));
    }

    #[test]
    fn the_canvas_ends_at_its_bottom_edge_as_at_its_right() {
        // One row filling 100 × 90: its bottom is the canvas's, at 0.9 of a
        // pitch of 100, so the row check alone would let y = 90 through.
        let g = Grid::new(100, 90, 1, 1_000);
        assert!(close(g.share_at(50.0, 89.5).unwrap(), 0.5));
        assert_eq!(g.share_at(50.0, 90.0), None);
        assert_eq!(g.share_at(50.0, 90.5), None);
        assert_eq!(g.stripe_at(50.0, 90.0, 2), None);
        // As x = 100 is off it on the right.
        assert_eq!(g.share_at(100.0, 45.0), None);
        // Several rows: the last one's bottom is the canvas's too.
        let g = Grid::new(100, 78, 1, 3_500);
        assert!(g.share_at(10.0, 77.9).is_some());
        assert_eq!(g.share_at(10.0, 78.0), None);
    }

    #[test]
    fn rows_know_their_shares_and_positions() {
        let g = Grid::new(100, 78, 1, 3_500);
        assert_eq!(g.row_shares(0), (0.0, 1.0 / 3.5));
        assert_eq!(g.row_shares(3), (3.0 / 3.5, 1.0));
        assert!(close(g.x_of(1, 1.5 / 3.5), 50.0));
        assert!(close(g.row_top(2), 40.0));
        assert!(close(g.row_height(), 18.0));
    }

    fn rgba(image: &Image, x: u32, y: u32) -> [u8; 4] {
        let colour = image.pixel(x, y).unwrap();
        [colour.r, colour.g, colour.b, image.alpha(x, y).unwrap()]
    }

    #[test]
    fn a_grid_draws_its_rows_and_leaves_the_gaps_clear() {
        // Two stripes of a 3.5-second film in 1-second rows: red to 1.75 s,
        // in the middle of the second row.
        let image = grid(&[RED, BLUE], 3_500, 100, 78, 1).unwrap();
        assert!(image.has_alpha());
        assert_eq!(rgba(&image, 50, 5), [255, 0, 0, 255]);
        assert_eq!(rgba(&image, 60, 25), [255, 0, 0, 255]);
        assert_eq!(rgba(&image, 80, 25), [0, 0, 255, 255]);
        assert_eq!(rgba(&image, 10, 65), [0, 0, 255, 255]);
        // The gaps and the end of the last row are clear.
        assert_eq!(rgba(&image, 50, 19), [0, 0, 0, 0]);
        assert_eq!(rgba(&image, 90, 65), [0, 0, 0, 0]);
        // A border inside a pixel is smoothed: on a canvas 101 wide the
        // stripes meet at x = 75.75 in the second row.
        let wider = grid(&[RED, BLUE], 3_500, 101, 78, 1).unwrap();
        let [r, _, b, a] = rgba(&wider, 75, 25);
        assert!(r > 0 && b > 0 && a == 255, "{r} {b} {a}");
    }

    #[test]
    fn no_pixel_a_row_reaches_is_left_plain() {
        // Wherever a pixel is not sampled finely, a fine grid of points in
        // it all fall where its centre does: on one stripe, or off the rows.
        // Rows thinner than a pixel, and borders on pixel edges, included.
        for (width, height, row_seconds, duration_ms, stripes) in [
            (1, 1, 1, 1_000, 1),
            (7, 5, 1, 3_500, 2),
            (100, 78, 1, 3_500, 2),
            (101, 78, 1, 3_500, 7),
            (64, 27, 1, 54_000, 300),
            (40, 30, 1, 2_160_000, 1000),
            (33, 17, 300, 7_260_000, 5),
        ] {
            let g = Grid::new(width, height, row_seconds, duration_ms);
            crate::render::wheel::assert_plain_pixels_are_whole(
                width,
                height,
                |x, y| g.near_an_edge(x, y, stripes),
                |x, y| g.stripe_at(x, y, stripes),
            );
        }
    }

    #[test]
    fn rows_thinner_than_a_pixel_still_show() {
        // A 36-minute film in 1-second rows on 1920 × 1080: 2160 rows half a
        // pixel apart. At pixel (100, 1) the centre and corners are all in
        // gaps, yet rows cross it.
        let g = Grid::new(1920, 1080, 1, 2_160_000);
        assert!(g.share_at(100.5, 1.5).is_none());
        assert!(g.near_an_edge(100.5, 1.5, 1));
        let image = grid(&[RED], 2_160_000, 1920, 1080, 1).unwrap();
        for y in 0..1080 {
            let alpha = image.alpha(100, y).unwrap();
            assert!(alpha > 0, "row {y}: {alpha}");
        }
        // A pixel wholly inside a row, or wholly in a gap, stays plain.
        let g = Grid::new(100, 78, 1, 3_500);
        assert!(!g.near_an_edge(10.5, 5.5, 2));
        assert!(!g.near_an_edge(10.5, 0.5, 2));
        assert!(!g.near_an_edge(10.5, 77.5, 2));
        assert!(g.near_an_edge(10.5, 18.5, 2));
    }

    /// [`Grid::cover`] the plain way: every row crossing the pixel on its
    /// own, each stripe in it by its exact overlap.
    fn cover_row_by_row(g: &Grid, left: f64, top: f64, stripes: usize) -> Vec<f64> {
        let mut shares = vec![0.0; stripes];
        let (right, bottom) = (left + 1.0, top + 1.0);
        let count = count_f64(stripes);
        for row in 0..g.rows {
            let row_top = g.row_top(row);
            let down = overlap(top, bottom, row_top, row_top + g.row_height());
            let (row_start, row_end) = g.row_shares(row);
            let share_at = |x: f64| (f64::from(row) + x / g.width) / g.film_rows;
            let (from, to) = (share_at(left).max(row_start), share_at(right).min(row_end));
            if down <= 0.0 || to <= from {
                continue;
            }
            for stripe in slice_of(from, stripes)..=slice_of(to, stripes) {
                let start = count_f64(stripe) / count;
                let end = (count_f64(stripe + 1) / count).min(row_end);
                let across = overlap(left, right, g.x_of(row, start), g.x_of(row, end));
                *shares.get_mut(stripe).unwrap() += across * down;
            }
        }
        shares
    }

    #[test]
    fn whole_rows_in_one_stripe_are_added_together() {
        // Four hours in one-second rows on 32768 × 1: 14 400 rows inside
        // every pixel, all in the one stripe. They are reported together,
        // not one by one; a row the pixel's bottom cuts may be on its own.
        let g = Grid::new(32_768, 1, 1, 14_400_000);
        let mut reports = 0;
        let mut total = 0.0;
        g.cover(100.0, 0.0, 1, &mut |stripe, share| {
            assert_eq!(stripe, 0);
            reports += 1;
            total += share;
        });
        assert!(reports <= 2, "{reports} reports");
        // Nine tenths of every pitch is row: 14 400 × 0.9 / 14 399.9.
        assert!(close(total, 14_400.0 * 0.9 / 14_399.9), "{total}");
    }

    #[test]
    fn adding_rows_together_changes_no_share() {
        // Rows thinner than a pixel, with stripe borders inside a pixel's
        // rows, between them, and the film ending part way along a row.
        for (width, height, row_seconds, duration_ms, stripes) in [
            (1, 1, 1, 1_000, 1),
            (7, 5, 1, 3_500, 2),
            (40, 30, 1, 2_160_000, 1000),
            (40, 30, 1, 2_160_500, 7),
            (64, 3, 1, 54_000, 300),
            (5, 2, 1, 7_200_250, 3),
            (3, 1, 1, 100_000, 100),
            (3, 1, 1, 100_000, 33),
            (33, 17, 300, 7_260_000, 5),
        ] {
            let g = Grid::new(width, height, row_seconds, duration_ms);
            for y in 0..height {
                for x in 0..width {
                    let (left, top) = (f64::from(x), f64::from(y));
                    let mut shares = vec![0.0; stripes];
                    g.cover(left, top, stripes, &mut |stripe, share| {
                        shares[stripe] += share;
                    });
                    let expected = cover_row_by_row(&g, left, top, stripes);
                    for (stripe, (share, expected)) in shares.iter().zip(&expected).enumerate() {
                        assert!(
                            (share - expected).abs() < 1e-9,
                            "{width}×{height}, {duration_ms} ms, {stripes} stripes, \
                             pixel ({x}, {y}), stripe {stripe}: {share} but {expected}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn stripes_lined_up_with_a_sampling_pattern_are_all_counted() {
        // 160 alternating stripes in one row 20 pixels wide: 8 to a pixel,
        // so a 4 × 4 sampling pattern would only ever land on the blue ones.
        // By area, every pixel is exactly half each, and fully covered.
        let colours: Vec<Srgb8> = (0..160)
            .map(|i| if i % 2 == 0 { RED } else { BLUE })
            .collect();
        let image = grid(&colours, 1_000, 20, 10, 1).unwrap();
        let half = crate::colour::LinearRgb::new(0.5, 0.0, 0.5).to_srgb8();
        for y in 0..10 {
            for x in 0..20 {
                assert_eq!(image.pixel(x, y), Some(half), "pixel ({x}, {y})");
                assert_eq!(image.alpha(x, y), Some(255), "pixel ({x}, {y})");
            }
        }
    }

    #[test]
    fn invalid_grids_are_refused() {
        assert!(matches!(grid(&[], 1, 4, 4, 5), Err(Error::NoColours)));
        assert!(matches!(
            grid(&[RED], 1, 0, 4, 5),
            Err(Error::InvalidSize { .. })
        ));
    }

    #[test]
    fn row_lengths_are_read_and_described() {
        for (text, seconds) in [
            ("5m", 300),
            ("5", 300),
            (" 90S ", 90),
            ("1m30s", 90),
            ("60m", 3600),
            ("1s", 1),
            ("0m1s", 1),
        ] {
            assert_eq!(parse_row_length(text), Ok(seconds), "{text}");
        }
        for bad in ["", "m", "5h", "1m30", "-5m", "1.5m", "s", "4294967295"] {
            let err = parse_row_length(bad).unwrap_err();
            assert!(err.starts_with("expected a row length"), "{bad}: {err}");
        }
        for out_of_range in ["0", "0s", "61m", "60m1s"] {
            let err = parse_row_length(out_of_range).unwrap_err();
            assert!(err.starts_with("a row must be 1 second"), "{err}");
        }
        assert_eq!(describe_row_length(300), "5-minute");
        assert_eq!(describe_row_length(90), "90-second");
    }
}

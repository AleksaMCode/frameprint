//! Barcode data as JSON: the time span, colour and lightness of every
//! stripe, for use in other tools.
//!
//! The text is written by hand rather than through a generic serialiser so
//! each stripe takes one line and every number has a fixed number of
//! decimals: the same barcode always gives the same text, and a diff between
//! two files shows which stripes changed.
//!
//! ```json
//! {
//!   "format": "frameprint-stripes",
//!   "version": 1,
//!   "input": "film.mkv",
//!   "duration": 7200.500,
//!   "trim": {"start": 12.000, "end": 7212.500},
//!   "mode": "full",
//!   "method": "average",
//!   "crop": {"width": 1920, "height": 800, "x": 0, "y": 140},
//!   "stripes": [
//!     {"start": 0.000, "end": 3.750, "colour": "#1b2a3c", "lightness": 0.2871},
//!     ...
//!   ]
//! }
//! ```

use std::fmt::Write as _;
use std::path::Path;

use crate::barcode::{Barcode, Method, Options};

/// Name of the format, written in every file.
pub const FORMAT: &str = "frameprint-stripes";
/// Version of the format, raised whenever its meaning changes.
pub const VERSION: u32 = 1;

/// The barcode as JSON. Stripe `i` of `n` covers `i / n` to `(i + 1) / n`
/// of the duration, in seconds with millisecond precision; `lightness` is
/// the Oklab lightness of its colour, from 0 (black) to 1 (white).
///
/// For a trimmed video, `duration` is the length of the part used, `trim`
/// gives where it starts and ends in the video, and stripe times are times
/// in the video, so they start at the trim's start. Without trimming there
/// is no `trim`.
///
/// Only the input's file name is written, not the folder it is in, so the
/// file can be shared without revealing where the video is kept.
pub fn stripes(barcode: &Barcode, options: &Options, input: &Path) -> String {
    let name = input
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let mut json = String::from("{\n");
    // Writing to a String cannot fail.
    let _ = writeln!(json, "  \"format\": \"{FORMAT}\",");
    let _ = writeln!(json, "  \"version\": {VERSION},");
    let _ = writeln!(json, "  \"input\": {},", string(&name));
    let _ = writeln!(json, "  \"duration\": {},", seconds(barcode.duration_ms));
    if let Some((start, end)) = barcode.trim {
        let _ = writeln!(
            json,
            "  \"trim\": {{\"start\": {}, \"end\": {}}},",
            seconds(start),
            seconds(end)
        );
    }
    let _ = writeln!(json, "  \"mode\": \"{}\",", options.mode);
    let _ = writeln!(json, "  \"method\": \"{}\",", options.method);
    if options.method == Method::Dominant {
        let _ = writeln!(
            json,
            "  \"dominant\": {{\"k\": {}, \"vibrance\": {}}},",
            options.dominant.k,
            serde_json::to_string(&options.dominant.vibrance).unwrap_or_else(|_| "null".into())
        );
    }
    let crop = barcode.crop.map_or_else(
        || "null".to_owned(),
        |c| {
            format!(
                "{{\"width\": {}, \"height\": {}, \"x\": {}, \"y\": {}}}",
                c.width, c.height, c.x, c.y
            )
        },
    );
    let _ = writeln!(json, "  \"crop\": {crop},");
    json.push_str("  \"stripes\": [\n");
    let count = barcode.colours.len();
    let start = barcode.start_ms();
    for (index, colour) in barcode.colours.iter().enumerate() {
        let comma = if index + 1 < count { "," } else { "" };
        let _ = writeln!(
            json,
            "    {{\"start\": {}, \"end\": {}, \"colour\": \"{colour}\", \"lightness\": {:.4}}}{comma}",
            seconds(start + share(barcode.duration_ms, index, count)),
            seconds(start + share(barcode.duration_ms, index + 1, count)),
            colour.to_oklab().l.clamp(0.0_f64, 1.0_f64)
        );
    }
    json.push_str("  ]\n}\n");
    json
}

/// `part / whole` of `total` milliseconds, rounded to the nearest.
fn share(total: u64, part: usize, whole: usize) -> u64 {
    let whole = u128::try_from(whole).unwrap_or(u128::MAX).max(1);
    let part = u128::try_from(part).unwrap_or(u128::MAX);
    let value = (u128::from(total) * part + whole / 2) / whole;
    u64::try_from(value).unwrap_or(u64::MAX)
}

/// Milliseconds as seconds with exactly three decimals, e.g. `83.045`.
fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// `text` as a JSON string, quoted and escaped.
fn string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned())
}

#[cfg(test)]
#[expect(
    clippy::default_numeric_fallback,
    reason = "test values; every number is compared with a JSON number"
)]
mod tests {
    use super::*;
    use crate::barcode::Mode;
    use crate::colour::Srgb8;
    use crate::dominant;
    use crate::video::Crop;

    fn barcode() -> Barcode {
        Barcode {
            colours: vec![
                Srgb8::new(255, 0, 0),
                Srgb8::new(0, 0, 0),
                Srgb8::new(255, 255, 255),
            ],
            crop: None,
            duration_ms: 2000,
            trim: None,
        }
    }

    #[test]
    fn whole_document() {
        let json = stripes(&barcode(), &Options::new(3), Path::new("films/red.mkv"));
        assert_eq!(
            json,
            r##"{
  "format": "frameprint-stripes",
  "version": 1,
  "input": "red.mkv",
  "duration": 2.000,
  "mode": "full",
  "method": "average",
  "crop": null,
  "stripes": [
    {"start": 0.000, "end": 0.667, "colour": "#ff0000", "lightness": 0.6280},
    {"start": 0.667, "end": 1.333, "colour": "#000000", "lightness": 0.0000},
    {"start": 1.333, "end": 2.000, "colour": "#ffffff", "lightness": 1.0000}
  ]
}
"##
        );
    }

    #[test]
    fn it_is_valid_json() {
        let options = Options {
            method: Method::Dominant,
            mode: Mode::Quick,
            dominant: dominant::Settings {
                k: 4,
                vibrance: 0.5,
            },
            ..Options::new(3)
        };
        let with_crop = Barcode {
            crop: Some(Crop {
                width: 1920,
                height: 800,
                x: 0,
                y: 140,
            }),
            ..barcode()
        };
        let json = stripes(&with_crop, &options, Path::new("a \"quoted\" name.mp4"));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["format"], FORMAT);
        assert_eq!(value["version"], 1);
        assert_eq!(value["input"], "a \"quoted\" name.mp4");
        assert_eq!(value["duration"], 2.0);
        assert_eq!(value["mode"], "quick");
        assert_eq!(value["method"], "dominant");
        assert_eq!(value["dominant"]["k"], 4);
        assert_eq!(value["dominant"]["vibrance"], 0.5);
        assert_eq!(value["crop"]["width"], 1920);
        assert_eq!(value["crop"]["y"], 140);
        let stripes = value["stripes"].as_array().unwrap();
        assert_eq!(stripes.len(), 3);
        assert_eq!(stripes[2]["end"], 2.0);
        assert_eq!(stripes[0]["colour"], "#ff0000");
    }

    #[test]
    fn a_trimmed_barcode_gives_times_in_the_video() {
        let trimmed = Barcode {
            duration_ms: 2000,
            trim: Some((10_000, 12_000)),
            ..barcode()
        };
        let json = stripes(&trimmed, &Options::new(3), Path::new("red.mkv"));
        assert!(
            json.contains(
                "  \"duration\": 2.000,
  \"trim\": {\"start\": 10.000, \"end\": 12.000},
"
            ),
            "{json}"
        );
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let stripes = value["stripes"].as_array().unwrap();
        assert_eq!(stripes[0]["start"], 10.0);
        assert_eq!(stripes[1]["start"], 10.667);
        assert_eq!(stripes[2]["end"], 12.0);
        // Untrimmed, there is no trim at all.
        assert!(!stripes_text().contains("trim"));
    }

    fn stripes_text() -> String {
        stripes(&barcode(), &Options::new(3), Path::new("red.mkv"))
    }

    #[test]
    fn stripe_times_cover_the_duration_exactly() {
        assert_eq!(share(1000, 0, 3), 0);
        assert_eq!(share(1000, 1, 3), 333);
        assert_eq!(share(1000, 2, 3), 667);
        assert_eq!(share(1000, 3, 3), 1000);
        assert_eq!(share(7_200_500, 1920, 1920), 7_200_500);
        assert_eq!(share(u64::MAX, 1, 1), u64::MAX);
        assert_eq!(share(5, 1, 0), 5);
        assert_eq!(seconds(83_045), "83.045");
        assert_eq!(seconds(5), "0.005");
    }

    #[test]
    fn a_path_without_a_file_name_gives_an_empty_name() {
        let json = stripes(&barcode(), &Options::new(3), Path::new(""));
        assert!(json.contains("\"input\": \"\","), "{json}");
    }
}

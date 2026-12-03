//! What the window sends to the app and gets back, as JSON. Field names are
//! camelCase to match the TypeScript side.

use std::path::PathBuf;

use frameprint_core::barcode::{self, Barcode, CropMode, Method, Mode, Options};
use frameprint_core::dominant;
use frameprint_core::render::{
    Layout, MAX_HOLE, MAX_ROW_SECONDS, MAX_TURNS, RingWidths, Size, SizeChoice,
};
use frameprint_core::trim::{TimePoint, Trim};
use frameprint_core::video::Progress;
use serde::{Deserialize, Serialize};

/// How much of the video to decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RenderMode {
    /// Keyframes only: a fast preview.
    Quick,
    /// Every frame.
    Full,
}

impl From<Mode> for RenderMode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Quick => Self::Quick,
            Mode::Full => Self::Full,
        }
    }
}

impl From<RenderMode> for Mode {
    fn from(mode: RenderMode) -> Self {
        match mode {
            RenderMode::Quick => Self::Quick,
            RenderMode::Full => Self::Full,
        }
    }
}

/// How each stripe's colour is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColourMethod {
    /// The average colour, in linear light.
    Average,
    /// The dominant colour.
    Dominant,
}

/// What to do about black bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CropChoice {
    /// Detect and crop them.
    Auto,
    /// Keep the whole frame.
    Off,
}

/// A request to compute a barcode.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderRequest {
    /// The video file.
    pub input: PathBuf,
    /// How much of it to decode.
    pub mode: RenderMode,
    /// Number of stripes.
    pub stripes: u32,
    /// How each stripe's colour is chosen.
    pub method: ColourMethod,
    /// Clusters for the dominant colour.
    pub k: u8,
    /// How much the dominant colour favours saturated colours.
    pub vibrance: f64,
    /// What to do about black bars.
    pub crop: CropChoice,
    /// Where to start, as typed (see [`TimePoint`]); empty for the beginning.
    #[serde(default)]
    pub start: String,
    /// Where to stop, as typed; empty for the end.
    #[serde(default)]
    pub end: String,
}

/// `text` as a time, `None` if it is empty.
fn time(name: &str, text: &str) -> Result<Option<TimePoint>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse()
        .map(Some)
        .map_err(|err| format!("the {name}: {err}"))
}

impl RenderRequest {
    /// The core options for this request.
    ///
    /// # Errors
    ///
    /// A message for a stripe count outside 1 to
    /// [`barcode::MAX_STRIPES`], invalid dominant-colour settings, or a
    /// start or end that is not a time.
    pub fn options(&self) -> Result<Options, String> {
        if !(1..=barcode::MAX_STRIPES).contains(&self.stripes) {
            return Err(format!(
                "the number of stripes must be 1 to {}, not {}",
                barcode::MAX_STRIPES,
                self.stripes
            ));
        }
        let dominant = dominant::Settings {
            k: usize::from(self.k),
            vibrance: self.vibrance,
        };
        let method = match self.method {
            ColourMethod::Average => Method::Average,
            ColourMethod::Dominant => {
                dominant.validate()?;
                Method::Dominant
            }
        };
        Ok(Options {
            stripes: self.stripes,
            crop: match self.crop {
                CropChoice::Auto => CropMode::Auto,
                CropChoice::Off => CropMode::Off,
            },
            method,
            dominant,
            mode: self.mode.into(),
            trim: Trim {
                start: time("start", &self.start)?,
                end: time("end", &self.end)?,
            },
        })
    }
}

/// A finished barcode, as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderResult {
    /// One `#rrggbb` colour per stripe.
    pub colours: Vec<String>,
    /// The crop applied, as `W:H:X:Y`, if any.
    pub crop: Option<String>,
    /// Length of the part of the video used, in milliseconds.
    pub duration_ms: u64,
    /// Where that part starts and ends in the video, in milliseconds, when
    /// it was trimmed.
    pub trim: Option<[u64; 2]>,
    /// How much of the video was decoded.
    pub mode: RenderMode,
}

impl RenderResult {
    /// The result for `barcode`, computed in `mode`.
    pub fn new(barcode: &Barcode, mode: RenderMode) -> Self {
        Self {
            colours: barcode.colours.iter().map(ToString::to_string).collect(),
            crop: barcode.crop.map(|crop| crop.to_string()),
            duration_ms: barcode.duration_ms,
            trim: barcode.trim.map(|(start, end)| [start, end]),
            mode,
        }
    }
}

/// Why a render did not finish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "lowercase")]
pub enum RenderError {
    /// A newer render or a cancel replaced it.
    Cancelled,
    /// It failed; the message says why.
    Failed(String),
}

/// How far decoding has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
    /// Frames decoded so far.
    pub frames_done: u64,
    /// Frames expected in total.
    pub frames_expected: u64,
}

impl From<Progress> for ProgressEvent {
    fn from(progress: Progress) -> Self {
        Self {
            frames_done: progress.frames_done,
            frames_expected: progress.frames_expected,
        }
    }
}

/// How the stripes are arranged when saving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutChoice {
    /// Side by side.
    Strip,
    /// One above the other, on an upright image.
    StripVertical,
    /// Slices of a circle.
    Wheel,
    /// Rings from the centre outward.
    Rings,
    /// Rings from the edge inward.
    RingsIn,
    /// Nested frames from the centre outward.
    Squares,
    /// Nested frames from the edge inward.
    SquaresIn,
    /// The strip coiled into a spiral.
    Spiral,
    /// Rows of a fixed length of time.
    Grid,
    /// Bars as tall as each stripe is light, on the bottom edge.
    Skyline,
    /// The skyline mirrored about the middle.
    Waveform,
    /// The skyline bent around a circle.
    Sunburst,
}

/// A request to save the latest barcode.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRequest {
    /// The file to write; its extension picks the format.
    pub path: PathBuf,
    /// How the stripes are arranged.
    pub layout: LayoutChoice,
    /// The wheel's or sunburst's hole, as a percentage of its diameter
    /// (ignored for the other layouts).
    pub hole: u8,
    /// Whether every ring covers the same area rather than being as wide
    /// (ignored for the other layouts; equal widths when left out).
    #[serde(default)]
    pub equal_area: bool,
    /// How many times the spiral goes round (ignored for the other
    /// layouts).
    pub turns: u8,
    /// How long a grid's row is, in seconds (ignored for the other
    /// layouts).
    pub row_seconds: u32,
    /// Image size: `hd`, `4k`, `a3`, `a2` or `WIDTHxHEIGHT` (a custom size,
    /// used exactly).
    pub size: String,
}

/// What was saved: told to the window, which may have moved on meanwhile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    /// The format's extension: `png`, `svg` or `json`.
    pub format: String,
    /// How much of the video the saved barcode was made from.
    pub mode: RenderMode,
}

impl SaveRequest {
    /// The rings' widths: of equal area when asked, else equal.
    const fn ring_widths(&self) -> RingWidths {
        if self.equal_area {
            RingWidths::EqualArea
        } else {
            RingWidths::Equal
        }
    }

    /// The layout and size to draw (a vertical strip turns a landscape preset
    /// upright; a custom size is used exactly).
    ///
    /// # Errors
    ///
    /// A message for an unknown size or, for the layouts that use them, a
    /// hole above [`MAX_HOLE`], turns outside 1 to [`MAX_TURNS`] or a row
    /// outside 1 second to [`MAX_ROW_SECONDS`]. Settings a layout ignores
    /// are not checked.
    pub fn style(&self) -> Result<(Layout, Size), String> {
        let hole = || {
            if self.hole > MAX_HOLE {
                return Err(format!(
                    "the hole must be 0 to {MAX_HOLE}%, not {}%",
                    self.hole
                ));
            }
            Ok(self.hole)
        };
        let layout = match self.layout {
            LayoutChoice::Strip => Layout::Strip,
            LayoutChoice::StripVertical => Layout::VerticalStrip,
            LayoutChoice::Wheel => Layout::Wheel { hole: hole()? },
            LayoutChoice::Rings => Layout::Rings {
                inward: false,
                widths: self.ring_widths(),
            },
            LayoutChoice::RingsIn => Layout::Rings {
                inward: true,
                widths: self.ring_widths(),
            },
            LayoutChoice::Squares => Layout::Squares { inward: false },
            LayoutChoice::SquaresIn => Layout::Squares { inward: true },
            LayoutChoice::Spiral => {
                if !(1..=MAX_TURNS).contains(&self.turns) {
                    return Err(format!(
                        "the spiral must have 1 to {MAX_TURNS} turns, not {}",
                        self.turns
                    ));
                }
                Layout::Spiral { turns: self.turns }
            }
            LayoutChoice::Grid => {
                if !(1..=MAX_ROW_SECONDS).contains(&self.row_seconds) {
                    return Err(format!(
                        "a row must be 1 to {MAX_ROW_SECONDS} seconds long, not {}",
                        self.row_seconds
                    ));
                }
                Layout::Grid {
                    row_seconds: self.row_seconds,
                }
            }
            LayoutChoice::Skyline => Layout::Skyline { mirrored: false },
            LayoutChoice::Waveform => Layout::Skyline { mirrored: true },
            LayoutChoice::Sunburst => Layout::Sunburst { hole: hole()? },
        };
        let size: SizeChoice = self.size.parse()?;
        Ok((layout, size.for_layout(layout)))
    }
}

#[cfg(test)]
#[expect(
    clippy::default_numeric_fallback,
    reason = "test values; every number is a stripe count, k or vibrance"
)]
mod tests {
    use super::*;
    use frameprint_core::colour::Srgb8;
    use frameprint_core::video::Crop;
    use serde_json::json;

    fn request(value: serde_json::Value) -> RenderRequest {
        serde_json::from_value(value).unwrap()
    }

    fn average() -> serde_json::Value {
        json!({
            "input": "C:/films/film.mkv",
            "mode": "quick",
            "stripes": 1920,
            "method": "average",
            "k": 5,
            "vibrance": 1.0,
            "crop": "auto"
        })
    }

    #[test]
    fn render_requests_become_core_options() {
        let options = request(average()).options().unwrap();
        assert_eq!(
            options,
            Options {
                mode: Mode::Quick,
                ..Options::new(1920)
            }
        );
        let mut dominant = average();
        dominant["mode"] = json!("full");
        dominant["method"] = json!("dominant");
        dominant["k"] = json!(8);
        dominant["vibrance"] = json!(0.0);
        dominant["crop"] = json!("off");
        let options = request(dominant).options().unwrap();
        assert_eq!(options.mode, Mode::Full);
        assert_eq!(options.method, Method::Dominant);
        assert_eq!(options.crop, CropMode::Off);
        assert_eq!(
            options.dominant,
            dominant::Settings {
                k: 8,
                vibrance: 0.0
            }
        );
    }

    #[test]
    fn start_and_end_become_a_trim() {
        // Not given, or empty: the whole video.
        assert!(request(average()).options().unwrap().trim.is_whole());
        let mut value = average();
        value["start"] = json!("");
        value["end"] = json!("  ");
        assert!(request(value.clone()).options().unwrap().trim.is_whole());
        value["start"] = json!(" 1:30 ");
        value["end"] = json!("-5s");
        assert_eq!(
            request(value.clone()).options().unwrap().trim,
            Trim {
                start: Some(TimePoint::FromStart(90_000)),
                end: Some(TimePoint::FromEnd(5000)),
            }
        );
        value["end"] = json!("later");
        assert_eq!(
            request(value.clone()).options().unwrap_err(),
            "the end: expected a time such as 1:23:45, 90s or -5s, got \"later\""
        );
        value["start"] = json!("1:2:3:4");
        assert!(
            request(value)
                .options()
                .unwrap_err()
                .starts_with("the start: "),
        );
    }

    #[test]
    fn bad_render_requests_are_explained() {
        for stripes in [0, barcode::MAX_STRIPES + 1] {
            let mut value = average();
            value["stripes"] = json!(stripes);
            let err = request(value).options().unwrap_err();
            assert!(
                err.contains("number of stripes must be 1 to 100000"),
                "{err}"
            );
        }
        let mut value = average();
        value["method"] = json!("dominant");
        value["k"] = json!(2);
        assert!(request(value.clone()).options().unwrap_err().contains('k'));
        // Dominant settings are ignored for the average.
        value["method"] = json!("average");
        assert!(request(value).options().is_ok());
        let mut unknown = average();
        unknown["method"] = json!("median");
        assert!(serde_json::from_value::<RenderRequest>(unknown).is_err());
    }

    #[test]
    fn results_and_errors_serialise_for_the_window() {
        let barcode = Barcode {
            colours: vec![Srgb8::new(255, 0, 0), Srgb8::new(0, 0, 255)],
            crop: Some(Crop {
                width: 1920,
                height: 800,
                x: 0,
                y: 140,
            }),
            duration_ms: 2000,
            trim: None,
        };
        let result = RenderResult::new(&barcode, RenderMode::Full);
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            json!({
                "colours": ["#ff0000", "#0000ff"],
                "crop": "1920:800:0:140",
                "durationMs": 2000,
                "trim": null,
                "mode": "full"
            })
        );
        let trimmed = Barcode {
            trim: Some((12_000, 14_000)),
            ..barcode
        };
        assert_eq!(
            serde_json::to_value(RenderResult::new(&trimmed, RenderMode::Quick)).unwrap()["trim"],
            json!([12_000, 14_000])
        );
        assert_eq!(
            serde_json::to_value(RenderError::Cancelled).unwrap(),
            json!({"kind": "cancelled"})
        );
        assert_eq!(
            serde_json::to_value(RenderError::Failed("no ffmpeg".into())).unwrap(),
            json!({"kind": "failed", "message": "no ffmpeg"})
        );
        assert_eq!(
            serde_json::to_value(SaveResult {
                format: "png".into(),
                mode: RenderMode::Quick,
            })
            .unwrap(),
            json!({"format": "png", "mode": "quick"})
        );
        for mode in [RenderMode::Quick, RenderMode::Full] {
            assert_eq!(RenderMode::from(Mode::from(mode)), mode);
        }
        let progress = ProgressEvent::from(Progress {
            frames_done: 3,
            frames_expected: 10,
        });
        assert_eq!(
            serde_json::to_value(progress).unwrap(),
            json!({"framesDone": 3, "framesExpected": 10})
        );
    }

    #[test]
    fn a_vertical_strip_is_saved_upright() {
        let save =
            |value: serde_json::Value| -> SaveRequest { serde_json::from_value(value).unwrap() };
        let vertical = save(
            json!({"path": "a.png", "layout": "strip-vertical", "hole": 0, "turns": 5, "rowSeconds": 300, "size": "hd"}),
        );
        let (layout, size) = vertical.style().unwrap();
        assert_eq!(layout, Layout::VerticalStrip);
        assert_eq!((size.width, size.height), (1080, 1920));
        let square = save(
            json!({"path": "a.png", "layout": "strip-vertical", "hole": 0, "turns": 5, "rowSeconds": 300, "size": "3000x3000"}),
        );
        assert_eq!(square.style().unwrap().1.width, 3000);
        // A custom landscape size stays landscape.
        let custom = save(
            json!({"path": "a.png", "layout": "strip-vertical", "hole": 0, "turns": 5, "rowSeconds": 300, "size": "1920x1080"}),
        );
        assert_eq!(custom.style().unwrap().1, Size::HD);
    }

    #[test]
    fn save_requests_give_the_lightness_layouts() {
        let save =
            |value: serde_json::Value| -> SaveRequest { serde_json::from_value(value).unwrap() };
        for (name, mirrored) in [("skyline", false), ("waveform", true)] {
            let skyline = save(
                json!({"path": "a.png", "layout": name, "hole": 0, "turns": 5, "rowSeconds": 300, "size": "hd"}),
            );
            assert_eq!(
                skyline.style().unwrap(),
                (Layout::Skyline { mirrored }, Size::HD)
            );
        }
        let sunburst = save(
            json!({"path": "a.png", "layout": "sunburst", "hole": 35, "turns": 5, "rowSeconds": 300, "size": "hd"}),
        );
        assert_eq!(
            sunburst.style().unwrap(),
            (Layout::Sunburst { hole: 35 }, Size::HD)
        );
    }

    #[test]
    fn save_requests_give_rings_of_equal_area_when_asked() {
        let save =
            |value: serde_json::Value| -> SaveRequest { serde_json::from_value(value).unwrap() };
        for (name, inward) in [("rings", false), ("rings-in", true)] {
            let area = save(
                json!({"path": "a.png", "layout": name, "hole": 0, "equalArea": true, "turns": 5, "rowSeconds": 300, "size": "hd"}),
            );
            assert_eq!(
                area.style().unwrap().0,
                Layout::Rings {
                    inward,
                    widths: RingWidths::EqualArea
                }
            );
        }
        // Left out, the rings are of equal width; other layouts ignore it.
        let width = save(
            json!({"path": "a.png", "layout": "rings", "hole": 0, "turns": 5, "rowSeconds": 300, "size": "hd"}),
        );
        assert!(!width.equal_area);
        let strip = save(
            json!({"path": "a.png", "layout": "strip", "hole": 0, "equalArea": true, "turns": 5, "rowSeconds": 300, "size": "hd"}),
        );
        assert_eq!(strip.style().unwrap().0, Layout::Strip);
    }

    #[test]
    fn settings_a_layout_ignores_are_not_checked() {
        let save =
            |value: serde_json::Value| -> SaveRequest { serde_json::from_value(value).unwrap() };
        // A hole, turns and row length all out of range: only the layout
        // that uses one refuses it.
        let style = |layout: &str| {
            save(json!({"path": "a.png", "layout": layout, "hole": 91, "turns": 0, "rowSeconds": 0, "size": "hd"}))
                .style()
        };
        for layout in [
            "strip",
            "strip-vertical",
            "rings",
            "rings-in",
            "squares",
            "squares-in",
            "skyline",
            "waveform",
        ] {
            assert!(style(layout).is_ok(), "{layout}");
        }
        for (layout, message) in [
            ("wheel", "the hole must be 0 to 90%, not 91%"),
            ("sunburst", "the hole must be 0 to 90%, not 91%"),
            ("spiral", "the spiral must have 1 to 50 turns, not 0"),
            ("grid", "a row must be 1 to 3600 seconds long, not 0"),
        ] {
            assert_eq!(style(layout).unwrap_err(), message, "{layout}");
        }
    }

    #[test]
    fn save_requests_give_a_layout_and_size() {
        let save =
            |value: serde_json::Value| -> SaveRequest { serde_json::from_value(value).unwrap() };
        let wheel = save(
            json!({"path": "a.png", "layout": "wheel", "hole": 30, "turns": 5, "rowSeconds": 300, "size": "a3"}),
        );
        assert_eq!(
            wheel.style().unwrap(),
            (Layout::Wheel { hole: 30 }, Size::A3)
        );
        let strip = save(
            json!({"path": "a.svg", "layout": "strip", "hole": 30, "turns": 5, "rowSeconds": 300, "size": "800x200"}),
        );
        assert_eq!(
            strip.style().unwrap(),
            (
                Layout::Strip,
                Size {
                    width: 800,
                    height: 200,
                    dpi: None
                }
            )
        );
        // Rings have no hole: the wheel's setting is kept but not used.
        let rings = save(
            json!({"path": "a.png", "layout": "rings", "hole": 30, "turns": 5, "rowSeconds": 300, "size": "4k"}),
        );
        assert_eq!(
            rings.style().unwrap(),
            (
                Layout::Rings {
                    inward: false,
                    widths: RingWidths::Equal
                },
                Size::UHD_4K
            )
        );
        let inward = save(
            json!({"path": "a.png", "layout": "rings-in", "hole": 0, "turns": 5, "rowSeconds": 300, "size": "hd"}),
        );
        assert_eq!(
            inward.style().unwrap(),
            (
                Layout::Rings {
                    inward: true,
                    widths: RingWidths::Equal
                },
                Size::HD
            )
        );
        for (name, inward) in [("squares", false), ("squares-in", true)] {
            let squares = save(
                json!({"path": "a.png", "layout": name, "hole": 0, "turns": 5, "rowSeconds": 300, "size": "a3"}),
            );
            assert_eq!(
                squares.style().unwrap(),
                (Layout::Squares { inward }, Size::A3)
            );
        }
        let spiral = save(
            json!({"path": "a.svg", "layout": "spiral", "hole": 20, "turns": 12, "rowSeconds": 300, "size": "a2"}),
        );
        assert_eq!(
            spiral.style().unwrap(),
            (Layout::Spiral { turns: 12 }, Size::A2)
        );
        for turns in [0, 51] {
            let bad = save(
                json!({"path": "a.png", "layout": "spiral", "hole": 0, "turns": turns, "rowSeconds": 300, "size": "hd"}),
            );
            assert_eq!(
                bad.style().unwrap_err(),
                format!("the spiral must have 1 to 50 turns, not {turns}")
            );
        }
        let grid = save(
            json!({"path": "a.png", "layout": "grid", "hole": 0, "turns": 5, "rowSeconds": 60, "size": "hd"}),
        );
        assert_eq!(
            grid.style().unwrap(),
            (Layout::Grid { row_seconds: 60 }, Size::HD)
        );
        for seconds in [0, 3601] {
            let bad = save(
                json!({"path": "a.png", "layout": "grid", "hole": 0, "turns": 5, "rowSeconds": seconds, "size": "hd"}),
            );
            assert_eq!(
                bad.style().unwrap_err(),
                format!("a row must be 1 to 3600 seconds long, not {seconds}")
            );
        }
        let holey = save(
            json!({"path": "a.png", "layout": "wheel", "hole": 91, "turns": 5, "rowSeconds": 300, "size": "hd"}),
        );
        assert!(holey.style().unwrap_err().contains("hole must be 0 to 90%"));
        let huge = save(
            json!({"path": "a.png", "layout": "strip", "hole": 0, "turns": 5, "rowSeconds": 300, "size": "giant"}),
        );
        assert!(huge.style().unwrap_err().contains("expected hd, 4k"));
    }
}

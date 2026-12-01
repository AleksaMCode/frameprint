//! Colour spaces and conversions: 8-bit sRGB, linear-light RGB and Oklab.
//!
//! - [`Srgb8`] is what video frames and images store. Its values are
//!   gamma-encoded, so they are not proportional to light.
//! - [`LinearRgb`] is proportional to light. Colours must be averaged here:
//!   averaging gamma-encoded values makes results too dark and grey (black and
//!   white average to `#bcbcbc` in linear light, not `#808080`).
//! - [`Oklab`] is a perceptual space: distances match how different colours
//!   look, which is what clustering and saturation weighting need.
//!
//! All conversions give the same result on every platform. `pow` and `cbrt`
//! come from the pure-Rust `libm` crate instead of the operating system's maths
//! library, and 8-bit sRGB is decoded through a fixed lookup table.

use std::fmt;
use std::sync::LazyLock;

/// A colour with 8-bit gamma-encoded sRGB channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Srgb8 {
    /// Red, 0 to 255.
    pub r: u8,
    /// Green, 0 to 255.
    pub g: u8,
    /// Blue, 0 to 255.
    pub b: u8,
}

/// A colour in linear-light sRGB. Channels are nominally 0.0 to 1.0, but may
/// fall outside that range for colours the sRGB gamut cannot show.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LinearRgb {
    /// Red.
    pub r: f64,
    /// Green.
    pub g: f64,
    /// Blue.
    pub b: f64,
}

/// A colour in the Oklab perceptual colour space.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Oklab {
    /// Perceived lightness, 0.0 (black) to 1.0 (white).
    pub l: f64,
    /// Green (negative) to red (positive).
    pub a: f64,
    /// Blue (negative) to yellow (positive).
    pub b: f64,
}

impl Srgb8 {
    /// A colour from its channels.
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Decodes to linear light.
    pub fn to_linear(self) -> LinearRgb {
        let table = &*DECODE;
        LinearRgb {
            r: table[usize::from(self.r)],
            g: table[usize::from(self.g)],
            b: table[usize::from(self.b)],
        }
    }

    /// Converts to Oklab.
    pub fn to_oklab(self) -> Oklab {
        self.to_linear().to_oklab()
    }
}

impl fmt::Display for Srgb8 {
    /// Formats as a hex colour, e.g. `#ff8000`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl LinearRgb {
    /// A colour from its channels.
    pub const fn new(r: f64, g: f64, b: f64) -> Self {
        Self { r, g, b }
    }

    /// Encodes to 8-bit sRGB, clamping each channel to the displayable range.
    /// A NaN channel becomes 0.
    pub fn to_srgb8(self) -> Srgb8 {
        Srgb8 {
            r: encode_channel(self.r),
            g: encode_channel(self.g),
            b: encode_channel(self.b),
        }
    }

    /// Converts to Oklab.
    pub fn to_oklab(self) -> Oklab {
        let lms = mul(&LINEAR_TO_LMS, [self.r, self.g, self.b]).map(libm::cbrt);
        let [l, a, b] = mul(&LMS_TO_OKLAB, lms);
        Oklab { l, a, b }
    }
}

impl Oklab {
    /// A colour from its components.
    pub const fn new(l: f64, a: f64, b: f64) -> Self {
        Self { l, a, b }
    }

    /// Converts to linear-light sRGB. Colours outside the sRGB gamut give
    /// channels outside 0.0 to 1.0.
    pub fn to_linear(self) -> LinearRgb {
        let lms = mul(&OKLAB_TO_LMS, [self.l, self.a, self.b]).map(|v| v * v * v);
        let [r, g, b] = mul(&LMS_TO_LINEAR, lms);
        LinearRgb { r, g, b }
    }

    /// Converts to 8-bit sRGB, clamping colours outside the gamut.
    pub fn to_srgb8(self) -> Srgb8 {
        self.to_linear().to_srgb8()
    }

    /// Chroma: how colourful the colour is. 0.0 for greys; about 0.26 for
    /// pure sRGB red.
    pub fn chroma(self) -> f64 {
        (self.a * self.a + self.b * self.b).sqrt()
    }

    /// Perceptual difference between two colours (Euclidean distance in
    /// Oklab, often written `ΔE_ok`).
    pub fn distance(self, other: Self) -> f64 {
        let (dl, da, db) = (self.l - other.l, self.a - other.a, self.b - other.b);
        (dl * dl + da * da + db * db).sqrt()
    }
}

/// Running mean of colours in linear light.
///
/// Sums are kept in `f64`. Adding the same colours in the same order always
/// gives the same result; adding them in a different order may differ in the
/// last bits, so callers that need byte-identical output add in a fixed order.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LinearMean {
    sum: LinearRgb,
    count: u64,
}

impl LinearMean {
    /// An empty mean.
    pub const fn new() -> Self {
        Self {
            sum: LinearRgb::new(0.0, 0.0, 0.0),
            count: 0,
        }
    }

    /// Adds a linear-light colour.
    pub fn add(&mut self, colour: LinearRgb) {
        self.sum.r += colour.r;
        self.sum.g += colour.g;
        self.sum.b += colour.b;
        self.count += 1;
    }

    /// Adds an 8-bit sRGB colour, decoding it to linear light first.
    pub fn add_srgb8(&mut self, colour: Srgb8) {
        self.add(colour.to_linear());
    }

    /// Number of colours added.
    pub const fn count(&self) -> u64 {
        self.count
    }

    /// The mean, or `None` if nothing was added.
    pub fn mean(&self) -> Option<LinearRgb> {
        if self.count == 0 {
            return None;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "exact for up to 2^53 colours, far more than any chunk holds"
        )]
        let count = self.count as f64;
        Some(LinearRgb::new(
            self.sum.r / count,
            self.sum.g / count,
            self.sum.b / count,
        ))
    }
}

/// Averages 8-bit sRGB colours in linear light. `None` if there are none.
pub fn average_srgb8(colours: impl IntoIterator<Item = Srgb8>) -> Option<Srgb8> {
    let mut mean = LinearMean::new();
    for colour in colours {
        mean.add_srgb8(colour);
    }
    mean.mean().map(LinearRgb::to_srgb8)
}

// sRGB transfer function constants (IEC 61966-2-1).
const DECODE_THRESHOLD: f64 = 0.040_45;
const ENCODE_THRESHOLD: f64 = 0.003_130_8;
const LINEAR_SLOPE: f64 = 12.92;
const OFFSET: f64 = 0.055;
const GAMMA: f64 = 2.4;
const CHANNEL_MAX: f64 = 255.0;

// Oklab matrices, as published by Björn Ottosson
// (https://bottosson.github.io/posts/oklab/).
const LINEAR_TO_LMS: [[f64; 3]; 3] = [
    [0.412_221_470_8, 0.536_332_536_3, 0.051_445_992_9],
    [0.211_903_498_2, 0.680_699_545_1, 0.107_396_956_6],
    [0.088_302_461_9, 0.281_718_837_6, 0.629_978_700_5],
];
const LMS_TO_OKLAB: [[f64; 3]; 3] = [
    [0.210_454_255_3, 0.793_617_785_0, -0.004_072_046_8],
    [1.977_998_495_1, -2.428_592_205_0, 0.450_593_709_9],
    [0.025_904_037_1, 0.782_771_766_2, -0.808_675_766_0],
];
const OKLAB_TO_LMS: [[f64; 3]; 3] = [
    [1.0, 0.396_337_777_4, 0.215_803_757_3],
    [1.0, -0.105_561_345_8, -0.063_854_172_8],
    [1.0, -0.089_484_177_5, -1.291_485_548_0],
];
const LMS_TO_LINEAR: [[f64; 3]; 3] = [
    [4.076_741_662_1, -3.307_711_591_3, 0.230_969_929_2],
    [-1.268_438_004_6, 2.609_757_401_1, -0.341_319_396_5],
    [-0.004_196_086_3, -0.703_418_614_7, 1.707_614_701_0],
];

/// Linear-light value of every 8-bit sRGB channel value.
static DECODE: LazyLock<[f64; 256]> = LazyLock::new(|| {
    let mut table = [0.0_f64; 256];
    for value in 0..=u8::MAX {
        table[usize::from(value)] = decode(f64::from(value) / CHANNEL_MAX);
    }
    table
});

/// sRGB transfer function: gamma-encoded 0..=1 to linear 0..=1.
fn decode(encoded: f64) -> f64 {
    if encoded <= DECODE_THRESHOLD {
        encoded / LINEAR_SLOPE
    } else {
        libm::pow((encoded + OFFSET) / (1.0 + OFFSET), GAMMA)
    }
}

/// Inverse sRGB transfer function: linear 0..=1 to gamma-encoded 0..=1.
fn encode(linear: f64) -> f64 {
    if linear <= ENCODE_THRESHOLD {
        linear * LINEAR_SLOPE
    } else {
        (1.0 + OFFSET) * libm::pow(linear, 1.0 / GAMMA) - OFFSET
    }
}

/// Row-by-column product of a 3x3 matrix and a vector, always summed left to
/// right so the result is the same everywhere.
fn mul(matrix: &[[f64; 3]; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    matrix.map(|[a, b, c]| a * x + b * y + c * z)
}

fn encode_channel(linear: f64) -> u8 {
    if linear.is_nan() {
        return 0;
    }
    let scaled = (encode(linear.clamp(0.0, 1.0)) * CHANNEL_MAX).round();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0.0..=1.0 and scaled, so the value is 0.0..=255.0"
    )]
    let channel = scaled as u8;
    channel
}

#[cfg(test)]
#[expect(
    clippy::default_numeric_fallback,
    reason = "tables of reference values; every number is used as f64 or u8"
)]
mod tests {
    use super::*;

    /// Asserts `actual` is within `tolerance` of `expected`.
    fn close(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} is not within {tolerance} of {expected}"
        );
    }

    fn close_lab(actual: Oklab, expected: (f64, f64, f64), tolerance: f64) {
        close(actual.l, expected.0, tolerance);
        close(actual.a, expected.1, tolerance);
        close(actual.b, expected.2, tolerance);
    }

    fn all_channel_values() -> impl Iterator<Item = u8> {
        0..=u8::MAX
    }

    /// Reference values computed independently with 50-digit decimal
    /// arithmetic from the sRGB specification's formula.
    #[test]
    fn decodes_reference_values() {
        let cases = [
            (0, 0.0),
            (1, 0.000_303_526_983_548_837_5),
            (10, 0.003_035_269_835_488_375),
            (11, 0.003_346_535_763_899_158_6),
            (128, 0.215_860_500_113_899_15),
            (188, 0.502_886_458_032_568_4),
            (255, 1.0),
        ];
        for (value, expected) in cases {
            close(Srgb8::new(value, 0, 0).to_linear().r, expected, 1e-15);
        }
    }

    #[test]
    fn lookup_table_matches_formula_and_increases() {
        let mut previous = -1.0;
        for value in all_channel_values() {
            let decoded = DECODE[usize::from(value)];
            assert_eq!(
                decoded.to_bits(),
                decode(f64::from(value) / 255.0).to_bits()
            );
            assert!(decoded > previous, "not increasing at {value}");
            previous = decoded;
        }
    }

    #[test]
    fn each_channel_uses_its_own_value() {
        let linear = Srgb8::new(0, 128, 255).to_linear();
        assert_eq!(linear.r, 0.0);
        close(linear.g, 0.215_860_500_113_899_15, 1e-15);
        assert_eq!(linear.b, 1.0);
    }

    #[test]
    fn every_8_bit_value_survives_decode_and_encode() {
        for value in all_channel_values() {
            let colour = Srgb8::new(value, value, value);
            assert_eq!(colour.to_linear().to_srgb8(), colour, "value {value}");
        }
    }

    #[test]
    fn encodes_reference_value() {
        // encode(0.5) = 0.735356983..., times 255 = 187.516, rounds to 188.
        close(encode(0.5), 0.735_356_983_052_449_5, 1e-15);
        assert_eq!(
            LinearRgb::new(0.5, 0.5, 0.5).to_srgb8(),
            Srgb8::new(188, 188, 188)
        );
    }

    #[test]
    fn encoding_clamps_out_of_range_and_nan() {
        assert_eq!(
            LinearRgb::new(-0.5, 1.5, f64::NAN).to_srgb8(),
            Srgb8::new(0, 255, 0)
        );
        assert_eq!(
            LinearRgb::new(f64::NEG_INFINITY, f64::INFINITY, 0.0).to_srgb8(),
            Srgb8::new(0, 255, 0)
        );
    }

    #[test]
    fn linear_branch_near_black() {
        // Below the threshold both directions are straight lines.
        close(decode(0.04), 0.04 / 12.92, 1e-18);
        close(encode(0.003), 0.003 * 12.92, 1e-18);
    }

    /// Reference values computed independently with 50-digit decimal
    /// arithmetic from Björn Ottosson's published sRGB-to-Oklab matrices.
    #[test]
    fn oklab_reference_values() {
        let cases = [
            (
                Srgb8::new(255, 0, 0),
                (
                    0.627_955_360_614_552,
                    0.224_863_061_065_974,
                    0.125_846_298_530_735,
                ),
            ),
            (
                Srgb8::new(0, 255, 0),
                (
                    0.866_439_611_535_669,
                    -0.233_887_574_187_908,
                    0.179_498_479_896_730,
                ),
            ),
            (
                Srgb8::new(0, 0, 255),
                (
                    0.452_013_718_385_343,
                    -0.032_456_984_168_763_8,
                    -0.311_528_147_678_375,
                ),
            ),
            (Srgb8::new(255, 255, 255), (1.0, 0.0, 0.0)),
            (Srgb8::new(0, 0, 0), (0.0, 0.0, 0.0)),
        ];
        for (colour, expected) in cases {
            close_lab(colour.to_oklab(), expected, 1e-7);
        }
        close_lab(
            LinearRgb::new(0.5, 0.5, 0.5).to_oklab(),
            (0.793_700_520_804_050, 0.0, 0.0),
            1e-7,
        );
    }

    /// Ottosson's published table gives Oklab for CIE XYZ inputs (rounded to
    /// three decimals). Converting XYZ to linear sRGB with the standard D65
    /// matrix and then using our conversion must land on the same values,
    /// which checks the matrices against a source independent of them.
    #[test]
    fn oklab_matches_ottossons_xyz_table() {
        let xyz_to_linear = |x: f64, y: f64, z: f64| {
            LinearRgb::new(
                3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z,
                -0.969_266_0 * x + 1.876_010_8 * y + 0.041_556_0 * z,
                0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z,
            )
        };
        let table = [
            ((0.950, 1.000, 1.089), (1.000, 0.000, 0.000)),
            ((1.000, 0.000, 0.000), (0.450, 1.236, -0.019)),
            ((0.000, 1.000, 0.000), (0.922, -0.671, 0.263)),
            ((0.000, 0.000, 1.000), (0.153, -1.415, -0.449)),
        ];
        for ((x, y, z), expected) in table {
            close_lab(xyz_to_linear(x, y, z).to_oklab(), expected, 2e-3);
        }
    }

    #[test]
    fn oklab_round_trips_across_the_srgb_cube() {
        let steps: Vec<u8> = (0..=255).step_by(15).collect();
        for &r in &steps {
            for &g in &steps {
                for &b in &steps {
                    let colour = Srgb8::new(r, g, b);
                    assert_eq!(colour.to_oklab().to_srgb8(), colour, "{colour}");
                    let linear = colour.to_linear();
                    let back = linear.to_oklab().to_linear();
                    close(back.r, linear.r, 1e-6);
                    close(back.g, linear.g, 1e-6);
                    close(back.b, linear.b, 1e-6);
                }
            }
        }
    }

    #[test]
    fn out_of_gamut_oklab_is_clamped() {
        // Very high chroma green: no sRGB colour is that saturated.
        let linear = Oklab::new(0.8, -0.5, 0.2).to_linear();
        assert!(linear.r < 0.0, "{linear:?}");
        let srgb = Oklab::new(0.8, -0.5, 0.2).to_srgb8();
        assert_eq!(srgb.r, 0);
    }

    #[test]
    fn chroma_and_distance() {
        close(Srgb8::new(128, 128, 128).to_oklab().chroma(), 0.0, 1e-7);
        // Published Oklch chroma of sRGB red.
        close(
            Srgb8::new(255, 0, 0).to_oklab().chroma(),
            0.257_683_307_736,
            1e-7,
        );
        close(Oklab::new(0.0, 3.0, 4.0).chroma(), 5.0, 0.0);

        let a = Oklab::new(0.5, 0.1, -0.1);
        let b = Oklab::new(0.7, -0.1, 0.0);
        assert_eq!(a.distance(a), 0.0);
        assert_eq!(a.distance(b).to_bits(), b.distance(a).to_bits());
        close(a.distance(b), 0.3, 1e-15);
    }

    #[test]
    fn black_and_white_average_to_bcbcbc_not_808080() {
        let average = average_srgb8([Srgb8::new(0, 0, 0), Srgb8::new(255, 255, 255)]).unwrap();
        assert_eq!(average, Srgb8::new(188, 188, 188));
        assert_eq!(average.to_string(), "#bcbcbc");
    }

    #[test]
    fn averages_each_channel_separately() {
        let average = average_srgb8([Srgb8::new(255, 0, 0), Srgb8::new(0, 0, 255)]).unwrap();
        assert_eq!(average, Srgb8::new(188, 0, 188));
    }

    #[test]
    fn average_of_one_colour_is_that_colour() {
        for value in all_channel_values() {
            let colour = Srgb8::new(value, 255 - value, value / 2);
            assert_eq!(average_srgb8([colour]), Some(colour));
        }
    }

    #[test]
    fn empty_average_is_none() {
        assert_eq!(average_srgb8([]), None);
        let mean = LinearMean::new();
        assert_eq!(mean.mean(), None);
        assert_eq!(mean.count(), 0);
        assert_eq!(LinearMean::default(), mean);
    }

    #[test]
    fn mean_counts_and_averages_linear_values() {
        let mut mean = LinearMean::new();
        mean.add(LinearRgb::new(0.2, 0.4, 0.6));
        mean.add(LinearRgb::new(0.4, 0.0, 0.2));
        assert_eq!(mean.count(), 2);
        let result = mean.mean().unwrap();
        close(result.r, 0.3, 1e-15);
        close(result.g, 0.2, 1e-15);
        close(result.b, 0.4, 1e-15);
    }

    #[test]
    fn same_inputs_in_same_order_give_identical_bits() {
        let colours: Vec<Srgb8> = (0..=255_u8)
            .map(|v| Srgb8::new(v, v.wrapping_mul(7), v.wrapping_mul(13)))
            .collect();
        let run = || {
            let mut mean = LinearMean::new();
            for &colour in &colours {
                mean.add_srgb8(colour);
            }
            let m = mean.mean().unwrap();
            let lab = m.to_oklab();
            [m.r, m.g, m.b, lab.l, lab.a, lab.b].map(f64::to_bits)
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn hex_display() {
        assert_eq!(Srgb8::new(255, 128, 0).to_string(), "#ff8000");
        assert_eq!(Srgb8::default().to_string(), "#000000");
        assert_eq!(Oklab::default(), Oklab::new(0.0, 0.0, 0.0));
        assert_eq!(LinearRgb::default(), LinearRgb::new(0.0, 0.0, 0.0));
    }
}

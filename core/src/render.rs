//! Drawing barcodes as images and writing files.

mod grid;
mod rings;
mod skyline;
mod spiral;
mod squares;
mod sunburst;
mod wheel;

use std::fmt;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use crate::colour::Srgb8;
use crate::metadata::{Metadata, XMP_KEYWORD};

pub use grid::{
    DEFAULT_ROW_SECONDS, Grid, MAX_ROW_SECONDS, describe_row_length, grid, parse_row_length,
};
pub use rings::{ring_order, ring_reach, rings};
pub use skyline::{FLOOR, Heights, skyline};
pub use spiral::{DEFAULT_TURNS, MAX_TURNS, Spiral, spiral};
pub use squares::squares;
pub use sunburst::{DEFAULT_SUNBURST_HOLE, sunburst};
pub use wheel::{Geometry, MAX_HOLE, wheel};

/// Largest accepted image side, in pixels (A2 at 300 DPI is 7016).
pub const MAX_SIDE: u32 = 32_768;
/// Largest accepted image area, in pixels (about 300 MB of RGB data).
pub const MAX_PIXELS: u64 = 100_000_000;

/// Temporary files are named `.frameprint-<random>.part`. The name is short
/// and fixed rather than based on the output's name, so any output name the
/// filesystem accepts (up to 255 bytes on most) still leaves room for it.
const TEMP_PREFIX: &str = ".frameprint-";
const TEMP_SUFFIX: &str = ".part";

/// Errors from drawing or saving an image.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The requested image size is not allowed.
    #[error("invalid image size {width}×{height}: {reason}")]
    InvalidSize {
        /// Requested width.
        width: u32,
        /// Requested height.
        height: u32,
        /// Why it was refused.
        reason: String,
    },
    /// The print resolution is not allowed.
    #[error("invalid print resolution {0} DPI: must be at least 1")]
    InvalidDpi(u32),
    /// There were no stripe colours to draw.
    #[error("no stripe colours to draw")]
    NoColours,
    /// PNG encoding failed.
    #[error("could not encode PNG")]
    Png(#[from] png::EncodingError),
    /// Writing the file failed.
    #[error("could not write {path:?}")]
    Write {
        /// The output file.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
}

/// How wide each of the rings is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RingWidths {
    /// All as wide, like a tree's: the outer rings cover more of the image.
    #[default]
    Equal,
    /// Each covering the same area, so every moment of the film weighs the
    /// same: thick in the middle, thin at the rim.
    EqualArea,
}

impl FromStr for RingWidths {
    type Err = String;

    /// `equal` or `area`, in any case.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().to_ascii_lowercase().as_str() {
            "equal" => Ok(Self::Equal),
            "area" => Ok(Self::EqualArea),
            _ => Err(format!("expected equal or area, not {text:?}")),
        }
    }
}

impl fmt::Display for RingWidths {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Equal => "equal",
            Self::EqualArea => "area",
        })
    }
}

/// How the stripes are arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// Side by side, left to right: the classic barcode.
    #[default]
    Strip,
    /// The strip turned on its side: one above the other, top to bottom, on
    /// an upright image (see [`Layout::upright`]).
    VerticalStrip,
    /// Slices of a circle, clockwise from 12 o'clock.
    Wheel {
        /// Size of the hole in the middle, as a percentage of the diameter
        /// (0 to [`MAX_HOLE`]).
        hole: u8,
    },
    /// Rings like a tree's: the first stripe in the middle and the last at
    /// the rim, or the other way round when `inward`. Of equal width, or of
    /// equal area so every stripe covers as much of the image.
    Rings {
        /// Time runs from the rim in to the centre.
        inward: bool,
        /// How wide each ring is.
        widths: RingWidths,
    },
    /// Nested frames of equal width, like the rings but square and
    /// following the canvas's shape: the first stripe in the middle and the
    /// last at the edge, or the other way round when `inward`.
    Squares {
        /// Time runs from the edge in to the centre.
        inward: bool,
    },
    /// The strip coiled into a spiral, from the middle at 12 o'clock
    /// clockwise outward.
    Spiral {
        /// How many times the band goes round (1 to [`MAX_TURNS`]).
        turns: u8,
    },
    /// Rows of a fixed length of time, read like text, so the number of
    /// rows shows how long the film is.
    Grid {
        /// How long a row is, in seconds (1 to [`MAX_ROW_SECONDS`]).
        row_seconds: u32,
    },
    /// The strip with each stripe a bar whose height follows its lightness,
    /// scaled to the film (see [`Heights`]): standing on the bottom edge
    /// like a city skyline, or `mirrored` about the middle like an audio
    /// waveform.
    Skyline {
        /// Bars are centred on the middle line (a waveform).
        mirrored: bool,
    },
    /// The skyline bent around a circle: a ray per stripe, clockwise from 12
    /// o'clock, reaching from the hole as far as the stripe is light.
    Sunburst {
        /// Size of the hole in the middle, as a percentage of the diameter
        /// (0 to [`MAX_HOLE`]).
        hole: u8,
    },
}

impl Layout {
    /// True for the layouts drawn in a circle (a wheel, rings, a spiral or a
    /// sunburst),
    /// which default to a square image.
    pub const fn is_round(self) -> bool {
        !matches!(
            self,
            Self::Strip
                | Self::VerticalStrip
                | Self::Squares { .. }
                | Self::Grid { .. }
                | Self::Skyline { .. }
        )
    }

    /// `size` turned upright for this layout: a vertical strip turns a
    /// landscape size upright (1920 × 1080 becomes 1080 × 1920, keeping its
    /// print resolution); other layouts and sizes are unchanged. Only for
    /// presets: a size typed as `WIDTHxHEIGHT` is used as given (see
    /// [`SizeChoice::for_layout`]).
    #[must_use]
    pub const fn upright(self, size: Size) -> Size {
        if matches!(self, Self::VerticalStrip) && size.width > size.height {
            Size {
                width: size.height,
                height: size.width,
                dpi: size.dpi,
            }
        } else {
            size
        }
    }
}

impl FromStr for Layout {
    type Err = String;

    /// Parses `strip`, `strip-vertical`, `wheel` (without a hole), `rings` (from the centre
    /// outward), `rings-in` (from the rim inward), `squares` and
    /// `squares-in` (the same, square), `spiral` (of
    /// [`DEFAULT_TURNS`] turns), `grid` (in rows of
    /// [`DEFAULT_ROW_SECONDS`]), `skyline`, `waveform` or `sunburst` (with a
    /// hole of [`DEFAULT_SUNBURST_HOLE`]), in any case.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.trim().to_ascii_lowercase().as_str() {
            "strip" => Ok(Self::Strip),
            "strip-vertical" => Ok(Self::VerticalStrip),
            "wheel" => Ok(Self::Wheel { hole: 0 }),
            "rings" => Ok(Self::Rings {
                inward: false,
                widths: RingWidths::Equal,
            }),
            "rings-in" => Ok(Self::Rings {
                inward: true,
                widths: RingWidths::Equal,
            }),
            "squares" => Ok(Self::Squares { inward: false }),
            "squares-in" => Ok(Self::Squares { inward: true }),
            "spiral" => Ok(Self::Spiral {
                turns: DEFAULT_TURNS,
            }),
            "grid" => Ok(Self::Grid {
                row_seconds: DEFAULT_ROW_SECONDS,
            }),
            "skyline" => Ok(Self::Skyline { mirrored: false }),
            "waveform" => Ok(Self::Skyline { mirrored: true }),
            "sunburst" => Ok(Self::Sunburst {
                hole: DEFAULT_SUNBURST_HOLE,
            }),
            _ => Err(format!(
                "expected strip, strip-vertical, wheel, rings, rings-in, squares, squares-in, spiral, grid, skyline, waveform or sunburst, got {text:?}"
            )),
        }
    }
}

impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Strip => f.write_str("strip"),
            Self::VerticalStrip => f.write_str("strip-vertical"),
            Self::Wheel { .. } => f.write_str("wheel"),
            Self::Rings { inward: false, .. } => f.write_str("rings"),
            Self::Rings { inward: true, .. } => f.write_str("rings-in"),
            Self::Squares { inward: false } => f.write_str("squares"),
            Self::Squares { inward: true } => f.write_str("squares-in"),
            Self::Spiral { .. } => f.write_str("spiral"),
            Self::Grid { .. } => f.write_str("grid"),
            Self::Skyline { mirrored: false } => f.write_str("skyline"),
            Self::Skyline { mirrored: true } => f.write_str("waveform"),
            Self::Sunburst { .. } => f.write_str("sunburst"),
        }
    }
}

/// An output size, with a print resolution for print sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Print resolution in dots per inch, stored in the PNG, if any.
    pub dpi: Option<u32>,
}

impl Size {
    /// Full HD screen, 1920×1080.
    pub const HD: Self = Self::screen(1920, 1080);
    /// 4K UHD screen, 3840×2160.
    pub const UHD_4K: Self = Self::screen(3840, 2160);
    /// A3 landscape at 300 DPI (420 × 297 mm).
    pub const A3: Self = Self::print(4961, 3508);
    /// A2 landscape at 300 DPI (594 × 420 mm).
    pub const A2: Self = Self::print(7016, 4961);

    const fn screen(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            dpi: None,
        }
    }

    const fn print(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            dpi: Some(300),
        }
    }

    /// The preset named `name` (`hd`, `4k`, `a3`, `a2`, any case), if any.
    pub fn preset(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "hd" => Some(Self::HD),
            "4k" => Some(Self::UHD_4K),
            "a3" => Some(Self::A3),
            "a2" => Some(Self::A2),
            _ => None,
        }
    }
}

impl Default for Size {
    fn default() -> Self {
        Self::HD
    }
}

impl FromStr for Size {
    type Err = String;

    /// Parses a preset (`hd`, `4k`, `a3`, `a2`, any case) or `WIDTHxHEIGHT`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        if let Some(preset) = Self::preset(text) {
            return Ok(preset);
        }
        let invalid = || format!("expected hd, 4k, a3, a2 or WIDTHxHEIGHT, got {text:?}");
        let (width, height) = text.split_once(['x', 'X', '×']).ok_or_else(invalid)?;
        let width: u32 = width.trim().parse().map_err(|_| invalid())?;
        let height: u32 = height.trim().parse().map_err(|_| invalid())?;
        Ok(Self::screen(width, height))
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)?;
        if let Some(dpi) = self.dpi {
            write!(f, " at {dpi} DPI")?;
        }
        Ok(())
    }
}

/// A size as it was asked for: a preset by name (`hd`, `4k`, `a3`, `a2`) or
/// typed as `WIDTHxHEIGHT`. A typed size is used exactly; a preset may be
/// turned upright for the layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeChoice {
    /// The size.
    pub size: Size,
    /// True when it was a preset's name.
    pub preset: bool,
}

impl SizeChoice {
    /// The size to draw `layout` at: a preset turned upright for a vertical
    /// strip (see [`Layout::upright`]), a typed size exactly as given.
    #[must_use]
    pub const fn for_layout(self, layout: Layout) -> Size {
        if self.preset {
            layout.upright(self.size)
        } else {
            self.size
        }
    }
}

impl FromStr for SizeChoice {
    type Err = String;

    /// Parses as [`Size`] does, remembering whether it was a preset.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(Self {
            size: text.parse()?,
            preset: Size::preset(text).is_some(),
        })
    }
}

/// Pixels per metre for `dpi` dots per inch, rounded (300 DPI is 11811).
pub fn pixels_per_metre(dpi: u32) -> u32 {
    let ppm = (u64::from(dpi) * 10_000 + 127) / 254;
    u32::try_from(ppm).unwrap_or(u32::MAX)
}

/// An 8-bit RGB image, with or without an alpha channel, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    data: Vec<u8>,
    dpi: Option<u32>,
    alpha: bool,
    metadata: Option<Metadata>,
}

impl Image {
    /// Width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Raw bytes, row by row: RGB (3 per pixel), or RGBA (4 per pixel,
    /// not premultiplied) when the image has an alpha channel.
    pub fn as_bytes(&self) -> &[u8] {
        &self.data
    }

    /// True when the image has an alpha channel (see [`Image::alpha`]).
    pub const fn has_alpha(&self) -> bool {
        self.alpha
    }

    /// Bytes per pixel.
    const fn channels(&self) -> u64 {
        if self.alpha { 4 } else { 3 }
    }

    /// Print resolution stored with the image, if any.
    pub const fn dpi(&self) -> Option<u32> {
        self.dpi
    }

    /// The same image, marked for printing at `dpi` dots per inch (or
    /// unmarked for `None`). The resolution is stored in the PNG.
    #[must_use]
    pub fn with_dpi(self, dpi: Option<u32>) -> Self {
        Self { dpi, ..self }
    }

    /// The same image, with `metadata` stored in the PNG as text chunks.
    #[must_use]
    pub fn with_metadata(self, metadata: Metadata) -> Self {
        Self {
            metadata: Some(metadata),
            ..self
        }
    }

    /// The colour of the pixel at (`x`, `y`), or `None` outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<Srgb8> {
        match *self.bytes_at(x, y)? {
            [red, green, blue, ..] => Some(Srgb8::new(red, green, blue)),
            _ => None,
        }
    }

    /// The opacity of the pixel at (`x`, `y`), from 0 (transparent) to 255
    /// (opaque, as every pixel of an image without alpha), or `None` outside
    /// the image.
    pub fn alpha(&self, x: u32, y: u32) -> Option<u8> {
        let bytes = self.bytes_at(x, y)?;
        Some(if self.alpha { *bytes.get(3)? } else { u8::MAX })
    }

    /// The bytes of the pixel at (`x`, `y`).
    fn bytes_at(&self, x: u32, y: u32) -> Option<&[u8]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let channels = self.channels();
        let index = (u64::from(y) * u64::from(self.width) + u64::from(x)) * channels;
        let start = usize::try_from(index).ok()?;
        let end = start.checked_add(usize::try_from(channels).ok()?)?;
        self.data.get(start..end)
    }

    /// Encodes as PNG. The compression and filter settings are fixed so the
    /// same image always gives the same bytes.
    ///
    /// `Compression::Fast` uses png's own `fdeflate` compressor. The other
    /// levels go through `flate2`, whose backend (and so the output bytes)
    /// changes with Cargo features enabled elsewhere in the build: the same
    /// barcode came out with different bytes depending on whether the whole
    /// workspace was built. Barcodes are mostly repeated rows, so the faster
    /// compressor costs almost nothing in size.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidDpi`] for a print resolution of 0, checked before
    /// anything is written; [`Error::Png`] if encoding or writing to `writer`
    /// fails.
    pub fn encode_png(&self, writer: impl Write) -> Result<(), Error> {
        if let Some(dpi @ 0) = self.dpi {
            return Err(Error::InvalidDpi(dpi));
        }
        let mut encoder = png::Encoder::new(writer, self.width, self.height);
        encoder.set_color(if self.alpha {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        });
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.set_filter(png::Filter::Adaptive);
        if let Some(dpi) = self.dpi {
            let ppm = pixels_per_metre(dpi);
            encoder.set_pixel_dims(Some(png::PixelDimensions {
                xppu: ppm,
                yppu: ppm,
                unit: png::Unit::Meter,
            }));
        }
        if let Some(metadata) = &self.metadata {
            for (keyword, text) in metadata.keywords() {
                // No text chunk may hold NUL.
                let text = text.replace('\0', "\u{fffd}");
                // tEXt, which every reader knows, holds only printable
                // Latin-1 and line feeds; anything else (another script, a
                // control character a file name may hold) goes in an iTXt
                // chunk (UTF-8) instead.
                if text.chars().all(fits_text_chunk) {
                    encoder.add_text_chunk(keyword.to_owned(), text)?;
                } else {
                    encoder.add_itxt_chunk(keyword.to_owned(), text)?;
                }
            }
            // The same again as XMP, the form Windows shows in a file's
            // properties; stored uncompressed, as XMP requires.
            encoder.add_itxt_chunk(XMP_KEYWORD.to_owned(), metadata.xmp())?;
        }
        let mut png = encoder.write_header()?;
        png.write_image_data(&self.data)?;
        png.finish()?;
        Ok(())
    }

    /// Writes a PNG file, safely (see [`save_with`]).
    ///
    /// # Errors
    ///
    /// [`Error::Write`] if the file cannot be written, [`Error::Png`] if
    /// encoding fails, [`Error::InvalidDpi`] for a print resolution of 0 (the
    /// file is then left untouched).
    pub fn save_png(&self, path: &Path) -> Result<(), Error> {
        save_with(path, |writer| self.encode_png(writer))
    }
}

/// True for a character a PNG `tEXt` chunk may hold: printable Latin-1
/// (U+0020 to U+007E and U+00A1 to U+00FF) or a line feed.
const fn fits_text_chunk(character: char) -> bool {
    matches!(character, '\n' | ' '..='~' | '\u{a1}'..='\u{ff}')
}

/// Writes `text` to a file, safely (see [`save_with`]).
///
/// # Errors
///
/// [`Error::Write`] if the file cannot be written.
pub fn save_text(path: &Path, text: &str) -> Result<(), Error> {
    save_with(path, |writer| {
        writer
            .write_all(text.as_bytes())
            .map_err(|source| Error::Write {
                path: path.to_path_buf(),
                source,
            })
    })
}

/// Writes a file with `write`, so that it is either complete or untouched.
///
/// The content is first written to a new temporary file in the same folder,
/// created exclusively under a random name, so it can never overwrite or
/// delete a file this call did not create. Only after writing, flushing and
/// syncing succeed is it renamed over `path`, so an interrupted save never
/// leaves a broken file and never damages an existing one. On failure the
/// temporary file is removed.
///
/// # Errors
///
/// [`Error::Write`] if the file cannot be written, or the error `write`
/// returns.
pub fn save_with(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> Result<(), Error>,
) -> Result<(), Error> {
    let write_error = |source| Error::Write {
        path: path.to_path_buf(),
        source,
    };
    // Dropping `temp` on any early return deletes it, and only it.
    let mut temp = tempfile::Builder::new()
        .prefix(TEMP_PREFIX)
        .suffix(TEMP_SUFFIX)
        .tempfile_in(folder_of(path))
        .map_err(write_error)?;
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        write(&mut writer)?;
        writer.flush().map_err(write_error)?;
    }
    temp.as_file().sync_all().map_err(write_error)?;

    // Close the file and mark it as a normal file (on Windows, tempfile
    // creates it with the "temporary" attribute). If this fails, the
    // returned error still owns the temporary path and deletes it.
    let kept = temp
        .into_temp_path()
        .keep()
        .map_err(|err| write_error(err.error))?;
    // `std::fs::rename` rather than tempfile's `persist`: it replaces an
    // existing file atomically on both platforms and also handles paths
    // longer than Windows' traditional 260-character limit.
    if let Err(source) = std::fs::rename(&kept, path) {
        // Best effort: the rename error below matters more.
        let _ = std::fs::remove_file(&kept);
        return Err(write_error(source));
    }
    Ok(())
}

/// The folder `path` is in. A bare file name such as `out.png` has an empty
/// parent, which means the current folder.
fn folder_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// Checks that a `width` × `height` image can be drawn: each side 1 to
/// [`MAX_SIDE`] and at most [`MAX_PIXELS`] in total. Callers can check this
/// before doing any expensive work.
///
/// # Errors
///
/// [`Error::InvalidSize`] explaining which limit is broken.
pub fn check_size(width: u32, height: u32) -> Result<(), Error> {
    checked_bytes(width, height, 4).map(|_| ())
}

/// Checks an image size against [`MAX_SIDE`] and [`MAX_PIXELS`] and returns
/// its byte length with `channels` bytes per pixel.
fn checked_bytes(width: u32, height: u32, channels: u64) -> Result<usize, Error> {
    let refuse = |reason: String| Error::InvalidSize {
        width,
        height,
        reason,
    };
    if width == 0 || height == 0 {
        return Err(refuse("sides must be at least 1".to_owned()));
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(refuse(format!("sides must be at most {MAX_SIDE}")));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(refuse(format!("at most {MAX_PIXELS} pixels")));
    }
    usize::try_from(pixels * channels).map_err(|_| refuse("too large for this machine".to_owned()))
}

/// Draws the stripes of a film `duration_ms` long in `layout` on a `width`
/// × `height` image. Only a grid uses the duration (0 if unknown), to know
/// how many rows the film fills.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn draw(
    colours: &[Srgb8],
    duration_ms: u64,
    layout: Layout,
    width: u32,
    height: u32,
) -> Result<Image, Error> {
    match layout {
        Layout::Strip => strip(colours, width, height),
        Layout::VerticalStrip => vertical_strip(colours, width, height),
        Layout::Wheel { hole } => wheel(colours, width, height, hole),
        Layout::Rings { inward, widths } => rings(
            colours,
            width,
            height,
            inward,
            widths == RingWidths::EqualArea,
        ),
        Layout::Squares { inward } => squares(colours, width, height, inward),
        Layout::Spiral { turns } => spiral(colours, width, height, turns),
        Layout::Grid { row_seconds } => grid(colours, duration_ms, width, height, row_seconds),
        Layout::Skyline { mirrored } => skyline(colours, width, height, mirrored),
        Layout::Sunburst { hole } => sunburst(colours, width, height, hole),
    }
}

/// Draws a horizontal barcode: the stripes side by side, stretched to
/// `width` (column `x` shows stripe `floor(x × stripes / width)`), each the
/// full `height`.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn strip(colours: &[Srgb8], width: u32, height: u32) -> Result<Image, Error> {
    if colours.is_empty() {
        return Err(Error::NoColours);
    }
    let bytes = checked_bytes(width, height, 3)?;
    let stripes = u64::try_from(colours.len()).unwrap_or(u64::MAX);
    let row: Vec<u8> = (0..u64::from(width))
        .flat_map(|x| {
            let stripe = usize::try_from(x * stripes / u64::from(width)).unwrap_or(usize::MAX);
            let colour = colours.get(stripe).copied().unwrap_or_default();
            [colour.r, colour.g, colour.b]
        })
        .collect();
    let mut data = Vec::with_capacity(bytes);
    for _ in 0..height {
        data.extend_from_slice(&row);
    }
    Ok(Image {
        width,
        height,
        data,
        dpi: None,
        alpha: false,
        metadata: None,
    })
}

/// Draws a vertical barcode: the stripes one above the other, stretched to
/// `height` (row `y` shows stripe `floor(y × stripes / height)`), each the
/// full `width`.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn vertical_strip(colours: &[Srgb8], width: u32, height: u32) -> Result<Image, Error> {
    if colours.is_empty() {
        return Err(Error::NoColours);
    }
    let bytes = checked_bytes(width, height, 3)?;
    let stripes = u64::try_from(colours.len()).unwrap_or(u64::MAX);
    let mut data = Vec::with_capacity(bytes);
    for y in 0..u64::from(height) {
        let stripe = usize::try_from(y * stripes / u64::from(height)).unwrap_or(usize::MAX);
        let colour = colours.get(stripe).copied().unwrap_or_default();
        for _ in 0..width {
            data.extend_from_slice(&[colour.r, colour.g, colour.b]);
        }
    }
    Ok(Image {
        width,
        height,
        data,
        dpi: None,
        alpha: false,
        metadata: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    const RED: Srgb8 = Srgb8::new(255, 0, 0);
    const GREEN: Srgb8 = Srgb8::new(0, 255, 0);
    const BLUE: Srgb8 = Srgb8::new(0, 0, 255);

    fn columns(image: &Image, y: u32) -> Vec<Srgb8> {
        (0..image.width())
            .map(|x| image.pixel(x, y).unwrap())
            .collect()
    }

    fn decode(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buffer).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgb);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        buffer.truncate(info.buffer_size());
        (info.width, info.height, buffer)
    }

    #[test]
    fn one_column_per_stripe() {
        let image = strip(&[RED, GREEN, BLUE], 3, 2).unwrap();
        assert_eq!((image.width(), image.height()), (3, 2));
        assert_eq!(columns(&image, 0), [RED, GREEN, BLUE]);
        assert_eq!(columns(&image, 1), [RED, GREEN, BLUE]);
        assert_eq!(image.as_bytes().len(), 3 * 2 * 3);
    }

    #[test]
    fn a_vertical_strip_runs_top_to_bottom_stretched_to_the_height() {
        let image = vertical_strip(&[RED, GREEN, BLUE], 2, 7).unwrap();
        assert!(!image.has_alpha());
        // Rows y pick stripe floor(y × 3 / 7): 0 0 0 1 1 2 2.
        let rows: Vec<Srgb8> = (0..7).map(|y| image.pixel(0, y).unwrap()).collect();
        assert_eq!(rows, [RED, RED, RED, GREEN, GREEN, BLUE, BLUE]);
        assert_eq!(columns(&image, 4), [GREEN, GREEN]);
        // The strip turned on its side.
        let strip_image = strip(&[RED, GREEN, BLUE], 7, 2).unwrap();
        for (x, y) in [(0, 0), (3, 1), (6, 0)] {
            assert_eq!(strip_image.pixel(x, y), image.pixel(y, x));
        }
        assert!(matches!(vertical_strip(&[], 2, 2), Err(Error::NoColours)));
        assert!(matches!(
            vertical_strip(&[RED], 0, 2),
            Err(Error::InvalidSize { .. })
        ));
    }

    #[test]
    fn a_vertical_strip_turns_landscape_sizes_upright() {
        assert_eq!(
            Layout::VerticalStrip.upright(Size::HD),
            Size {
                width: 1080,
                height: 1920,
                dpi: None
            }
        );
        let a3 = Layout::VerticalStrip.upright(Size::A3);
        assert_eq!((a3.width, a3.height, a3.dpi), (3508, 4961, Some(300)));
        let square = "1080x1080".parse().unwrap();
        assert_eq!(Layout::VerticalStrip.upright(square), square);
        let tall = "600x900".parse().unwrap();
        assert_eq!(Layout::VerticalStrip.upright(tall), tall);
        assert_eq!(Layout::Strip.upright(Size::HD), Size::HD);
        // Presets turn upright; typed sizes are used exactly, even one the
        // same as a preset.
        let choice = |text: &str| text.parse::<SizeChoice>().unwrap();
        assert_eq!(
            choice("hd").for_layout(Layout::VerticalStrip),
            Layout::VerticalStrip.upright(Size::HD)
        );
        assert_eq!(choice("A2").for_layout(Layout::VerticalStrip).width, 4961);
        assert_eq!(
            choice("1920x1080").for_layout(Layout::VerticalStrip),
            Size::HD
        );
        assert_eq!(choice("hd").for_layout(Layout::Strip), Size::HD);
        assert!(choice("hd").preset && !choice("10x10").preset);
        assert!("big".parse::<SizeChoice>().is_err());
        assert_eq!(
            "Strip-Vertical".parse::<Layout>(),
            Ok(Layout::VerticalStrip)
        );
        assert!(!Layout::VerticalStrip.is_round());
    }

    #[test]
    fn stripes_are_stretched_to_the_width() {
        let image = strip(&[RED, BLUE], 8, 1).unwrap();
        assert_eq!(
            columns(&image, 0),
            [RED, RED, RED, RED, BLUE, BLUE, BLUE, BLUE]
        );
        let uneven = strip(&[RED, GREEN, BLUE], 7, 1).unwrap();
        // Columns x pick stripe floor(x × 3 / 7): 0 0 0 1 1 2 2.
        assert_eq!(
            columns(&uneven, 0),
            [RED, RED, RED, GREEN, GREEN, BLUE, BLUE]
        );
    }

    #[test]
    fn more_stripes_than_columns_samples_them_evenly() {
        let colours = [RED, GREEN, BLUE, RED, GREEN, BLUE];
        let image = strip(&colours, 3, 1).unwrap();
        assert_eq!(columns(&image, 0), [RED, BLUE, GREEN]);
    }

    #[test]
    fn pixel_outside_the_image_is_none() {
        let image = strip(&[RED], 2, 2).unwrap();
        assert_eq!(image.pixel(1, 1), Some(RED));
        assert_eq!(image.pixel(2, 0), None);
        assert_eq!(image.pixel(0, 2), None);
        assert_eq!(image.alpha(1, 1), Some(255));
        assert_eq!(image.alpha(2, 0), None);
        assert!(!image.has_alpha());
    }

    #[test]
    fn ring_widths_parse_and_print() {
        assert_eq!("equal".parse(), Ok(RingWidths::Equal));
        assert_eq!(" Area ".parse(), Ok(RingWidths::EqualArea));
        assert_eq!(RingWidths::default(), RingWidths::Equal);
        assert!(
            "width"
                .parse::<RingWidths>()
                .unwrap_err()
                .contains("equal or area")
        );
        for widths in [RingWidths::Equal, RingWidths::EqualArea] {
            assert_eq!(widths.to_string().parse(), Ok(widths));
        }
        // Rings named by layout have equal widths; the name ignores them.
        assert_eq!(
            "rings".parse(),
            Ok(Layout::Rings {
                inward: false,
                widths: RingWidths::Equal
            })
        );
        assert_eq!(
            Layout::Rings {
                inward: true,
                widths: RingWidths::EqualArea
            }
            .to_string(),
            "rings-in"
        );
    }

    #[test]
    fn layouts_parse_and_print() {
        assert_eq!("strip".parse::<Layout>(), Ok(Layout::Strip));
        assert_eq!(" Wheel ".parse::<Layout>(), Ok(Layout::Wheel { hole: 0 }));
        assert_eq!(
            "RINGS".parse::<Layout>(),
            Ok(Layout::Rings {
                inward: false,
                widths: RingWidths::Equal
            })
        );
        assert_eq!(
            "rings-In".parse::<Layout>(),
            Ok(Layout::Rings {
                inward: true,
                widths: RingWidths::Equal
            })
        );
        assert_eq!("Spiral".parse::<Layout>(), Ok(Layout::Spiral { turns: 5 }));
        assert_eq!(
            "GRID".parse::<Layout>(),
            Ok(Layout::Grid { row_seconds: 300 })
        );
        assert_eq!(
            "Squares-IN".parse::<Layout>(),
            Ok(Layout::Squares { inward: true })
        );
        assert_eq!(Layout::Squares { inward: false }.to_string(), "squares");
        assert_eq!(Layout::Squares { inward: true }.to_string(), "squares-in");
        assert!(!Layout::Squares { inward: false }.is_round());
        assert_eq!(Layout::Grid { row_seconds: 60 }.to_string(), "grid");
        assert!(!Layout::Grid { row_seconds: 60 }.is_round());
        let err = "hexagon".parse::<Layout>().unwrap_err();
        assert_eq!(
            err,
            "expected strip, strip-vertical, wheel, rings, rings-in, squares, squares-in, spiral, grid, skyline, waveform or sunburst, got \"hexagon\""
        );
        assert_eq!(Layout::Spiral { turns: 9 }.to_string(), "spiral");
        assert!(Layout::Spiral { turns: 9 }.is_round());
        assert_eq!(Layout::Strip.to_string(), "strip");
        assert_eq!(Layout::Wheel { hole: 30 }.to_string(), "wheel");
        assert_eq!(
            Layout::Rings {
                inward: false,
                widths: RingWidths::Equal
            }
            .to_string(),
            "rings"
        );
        assert_eq!(
            Layout::Rings {
                inward: true,
                widths: RingWidths::Equal
            }
            .to_string(),
            "rings-in"
        );
        // Every layout reads back from its name, a wheel without its hole.
        for layout in [
            Layout::Strip,
            Layout::VerticalStrip,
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
            Layout::Grid { row_seconds: 300 },
            Layout::Skyline { mirrored: false },
            Layout::Skyline { mirrored: true },
            Layout::Sunburst { hole: 20 },
        ] {
            assert_eq!(layout.to_string().parse::<Layout>(), Ok(layout));
        }
        assert_eq!(Layout::default(), Layout::Strip);
        assert!(!Layout::Strip.is_round());
        assert!(Layout::Wheel { hole: 0 }.is_round());
        assert!(
            Layout::Rings {
                inward: true,
                widths: RingWidths::Equal
            }
            .is_round()
        );
        assert_eq!(
            " SkyLine".parse::<Layout>(),
            Ok(Layout::Skyline { mirrored: false })
        );
        assert_eq!(
            "WAVEFORM".parse::<Layout>(),
            Ok(Layout::Skyline { mirrored: true })
        );
        assert!(!Layout::Skyline { mirrored: true }.is_round());
        assert!(Layout::Sunburst { hole: 0 }.is_round());
        assert_eq!(Layout::Sunburst { hole: 45 }.to_string(), "sunburst");
    }

    #[test]
    fn draw_uses_the_layout() {
        let colours = [RED, BLUE];
        assert_eq!(
            draw(&colours, 0, Layout::Strip, 4, 2).unwrap(),
            strip(&colours, 4, 2).unwrap()
        );
        assert_eq!(
            draw(&colours, 0, Layout::VerticalStrip, 2, 4).unwrap(),
            vertical_strip(&colours, 2, 4).unwrap()
        );
        let wheel_image = draw(&colours, 0, Layout::Wheel { hole: 20 }, 9, 9).unwrap();
        assert_eq!(wheel_image, wheel(&colours, 9, 9, 20).unwrap());
        assert!(wheel_image.has_alpha());
        let rings_image = draw(
            &colours,
            0,
            Layout::Rings {
                inward: false,
                widths: RingWidths::Equal,
            },
            9,
            9,
        )
        .unwrap();
        assert_eq!(rings_image, rings(&colours, 9, 9, false, false).unwrap());
        assert_eq!(
            draw(
                &colours,
                0,
                Layout::Rings {
                    inward: true,
                    widths: RingWidths::Equal
                },
                9,
                9
            )
            .unwrap(),
            rings(&colours, 9, 9, true, false).unwrap()
        );
        assert_eq!(
            draw(&colours, 0, Layout::Squares { inward: true }, 9, 5).unwrap(),
            squares(&colours, 9, 5, true).unwrap()
        );
        assert_eq!(
            draw(&colours, 0, Layout::Spiral { turns: 2 }, 30, 30).unwrap(),
            spiral(&colours, 30, 30, 2).unwrap()
        );
        assert_eq!(
            draw(&colours, 90_000, Layout::Grid { row_seconds: 60 }, 30, 20).unwrap(),
            grid(&colours, 90_000, 30, 20, 60).unwrap()
        );
        assert!(rings_image.has_alpha());
        assert_eq!(
            draw(&colours, 0, Layout::Skyline { mirrored: true }, 8, 6).unwrap(),
            skyline(&colours, 8, 6, true).unwrap()
        );
        assert_eq!(
            draw(&colours, 0, Layout::Sunburst { hole: 30 }, 20, 20).unwrap(),
            sunburst(&colours, 20, 20, 30).unwrap()
        );
    }

    #[test]
    fn wheel_png_keeps_its_transparency() {
        let image = wheel(&[RED, BLUE], 16, 16, 0).unwrap();
        let mut bytes = Vec::new();
        image.encode_png(&mut bytes).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(&bytes))
            .read_info()
            .unwrap();
        let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buffer).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        buffer.truncate(info.buffer_size());
        assert_eq!(buffer, image.as_bytes());
    }

    #[test]
    fn save_text_writes_the_whole_text() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("stripes.json");
        fs::write(&path, b"old").unwrap();
        save_text(&path, "{\"stripes\": []}\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"stripes\": []}\n");
        assert_eq!(files_in(dir.path()), ["stripes.json"]);
        let missing = dir.path().join("missing").join("out.svg");
        assert!(matches!(save_text(&missing, "x"), Err(Error::Write { .. })));
    }

    #[test]
    fn a_failing_writer_leaves_no_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("out.svg");
        let err = save_with(&path, |_| Err(Error::NoColours)).unwrap_err();
        assert!(matches!(err, Error::NoColours), "{err:?}");
        assert_eq!(files_in(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn invalid_sizes_and_no_colours_are_refused() {
        assert!(matches!(strip(&[], 4, 4), Err(Error::NoColours)));
        for (width, height, reason) in [
            (0, 4, "at least 1"),
            (4, 0, "at least 1"),
            (MAX_SIDE + 1, 4, "at most 32768"),
            (4, MAX_SIDE + 1, "at most 32768"),
            (MAX_SIDE, MAX_SIDE, "at most 100000000 pixels"),
        ] {
            let err = strip(&[RED], width, height).unwrap_err();
            assert!(err.to_string().contains(reason), "{err}");
        }
        assert!(strip(&[RED], 10_000, 10_000).is_ok());
    }

    #[test]
    fn check_size_accepts_the_exact_pixel_limit() {
        assert!(check_size(1, 1).is_ok());
        assert!(check_size(10_000, 10_000).is_ok());
        assert!(check_size(MAX_SIDE, 3051).is_ok()); // 99,975,168 pixels
        let err = check_size(MAX_SIDE, 3052).unwrap_err(); // 100,007,936
        assert_eq!(
            err.to_string(),
            "invalid image size 32768×3052: at most 100000000 pixels"
        );
        assert!(check_size(20_000, 6_000).is_err());
        assert!(check_size(0, 1).is_err());
        assert!(check_size(1, MAX_SIDE + 1).is_err());
    }

    #[test]
    fn presets_have_the_documented_sizes() {
        assert_eq!(
            Size::HD,
            Size {
                width: 1920,
                height: 1080,
                dpi: None
            }
        );
        assert_eq!(
            Size::UHD_4K,
            Size {
                width: 3840,
                height: 2160,
                dpi: None
            }
        );
        assert_eq!(
            Size::A3,
            Size {
                width: 4961,
                height: 3508,
                dpi: Some(300)
            }
        );
        assert_eq!(
            Size::A2,
            Size {
                width: 7016,
                height: 4961,
                dpi: Some(300)
            }
        );
        assert_eq!(Size::default(), Size::HD);
        // A3 and A2 in millimetres at 300 DPI, rounded to whole pixels.
        let px = |mm: f64| (mm / 25.4_f64 * 300.0_f64).round();
        let half = 0.5_f64;
        assert!((f64::from(Size::A3.width) - px(420.0_f64)).abs() < half);
        assert!((f64::from(Size::A3.height) - px(297.0_f64)).abs() < half);
        assert!((f64::from(Size::A2.width) - px(594.0_f64)).abs() < half);
        assert!((f64::from(Size::A2.height) - px(420.0_f64)).abs() < half);
        // Every preset can be drawn.
        for size in [Size::HD, Size::UHD_4K, Size::A3, Size::A2] {
            assert!(check_size(size.width, size.height).is_ok(), "{size}");
        }
    }

    #[test]
    fn size_text() {
        assert_eq!("hd".parse::<Size>(), Ok(Size::HD));
        assert_eq!("4K".parse::<Size>(), Ok(Size::UHD_4K));
        assert_eq!(" A3 ".parse::<Size>(), Ok(Size::A3));
        assert_eq!("a2".parse::<Size>(), Ok(Size::A2));
        let custom = Size {
            width: 1200,
            height: 300,
            dpi: None,
        };
        assert_eq!("1200x300".parse::<Size>(), Ok(custom));
        assert_eq!("1200X300".parse::<Size>(), Ok(custom));
        assert_eq!("1200×300".parse::<Size>(), Ok(custom));
        for bad in ["", "big", "1200", "1200x", "x300", "-1x300", "12.5x3"] {
            let err = bad.parse::<Size>().unwrap_err();
            assert!(
                err.starts_with("expected hd, 4k, a3, a2 or WIDTHxHEIGHT"),
                "{bad:?}: {err}"
            );
        }
        assert_eq!(Size::HD.to_string(), "1920x1080");
        assert_eq!(Size::preset(" 4K"), Some(Size::UHD_4K));
        assert_eq!(Size::preset("1920x1080"), None);
        assert_eq!(Size::A3.to_string(), "4961x3508 at 300 DPI");
    }

    #[test]
    fn dpi_conversion() {
        assert_eq!(pixels_per_metre(300), 11_811);
        assert_eq!(pixels_per_metre(72), 2835);
        assert_eq!(pixels_per_metre(96), 3780);
        assert_eq!(pixels_per_metre(0), 0);
        assert_eq!(pixels_per_metre(u32::MAX), u32::MAX);
    }

    /// The pHYs chunk of a PNG, if any.
    fn pixel_dims(bytes: &[u8]) -> Option<png::PixelDimensions> {
        let reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        reader.info().pixel_dims
    }

    #[test]
    fn zero_dpi_is_refused_before_anything_is_written() {
        let image = strip(&[RED, BLUE], 4, 2).unwrap().with_dpi(Some(0));
        let mut bytes = Vec::new();
        let err = image.encode_png(&mut bytes).unwrap_err();
        assert!(matches!(err, Error::InvalidDpi(0)), "{err:?}");
        assert!(bytes.is_empty(), "{} bytes written", bytes.len());

        let dir = TempDir::new().unwrap();
        let path = dir.path().join("barcode.png");
        fs::write(&path, b"old").unwrap();
        let err = image.save_png(&path).unwrap_err();
        assert!(matches!(err, Error::InvalidDpi(0)), "{err:?}");
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(files_in(dir.path()), ["barcode.png"]);

        // The smallest valid resolution is stored (1 DPI is 39 px/m).
        let mut one = Vec::new();
        image.with_dpi(Some(1)).encode_png(&mut one).unwrap();
        assert_eq!(pixel_dims(&one).unwrap().xppu, 39);
    }

    #[test]
    fn dpi_is_stored_in_the_png_only_when_set() {
        let image = strip(&[RED, BLUE], 4, 2).unwrap();
        assert_eq!(image.dpi(), None);
        let mut plain = Vec::new();
        image.encode_png(&mut plain).unwrap();
        assert!(pixel_dims(&plain).is_none());

        let print = image.with_dpi(Some(300));
        assert_eq!(print.dpi(), Some(300));
        let mut marked = Vec::new();
        print.encode_png(&mut marked).unwrap();
        let dims = pixel_dims(&marked).unwrap();
        assert_eq!((dims.xppu, dims.yppu), (11_811, 11_811));
        assert_eq!(dims.unit, png::Unit::Meter);
        // The pixels are unchanged.
        assert_eq!(decode(&marked).2, decode(&plain).2);
    }

    /// A PNG's text chunks other than XMP, as (keyword, text, true when
    /// UTF-8 `iTXt`), sorted by keyword.
    fn text_chunks(bytes: &[u8]) -> Vec<(String, String, bool)> {
        let reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let info = reader.info();
        let latin1 = info
            .uncompressed_latin1_text
            .iter()
            .map(|chunk| (chunk.keyword.clone(), chunk.text.clone(), false));
        let utf8 = info
            .utf8_text
            .iter()
            .filter(|chunk| chunk.keyword != XMP_KEYWORD)
            .map(|chunk| (chunk.keyword.clone(), chunk.get_text().unwrap(), true));
        let mut all: Vec<_> = latin1.chain(utf8).collect();
        all.sort();
        all
    }

    #[test]
    fn text_chunks_hold_only_what_png_allows_in_them() {
        let image = strip(&[RED], 1, 1).unwrap().with_metadata(Metadata {
            // NUL is allowed in no text chunk: it becomes U+FFFD, which only
            // iTXt can hold.
            title: "A\0B".to_owned(),
            // A control character (a Linux file name may hold one) is not
            // printable Latin-1, so it needs iTXt; so do a tab and a
            // no-break space (U+00A0, not among tEXt's printable ones).
            software: "frameprint\u{1}x\tnbsp\u{a0}".to_owned(),
            // Printable Latin-1 and line feeds stay in tEXt.
            description: "Caf\u{e9} ~ \u{a1}\u{ff}\nnext line".to_owned(),
        });
        let mut bytes = Vec::new();
        image.encode_png(&mut bytes).unwrap();
        assert_eq!(
            text_chunks(&bytes),
            [
                (
                    "Description".to_owned(),
                    "Caf\u{e9} ~ \u{a1}\u{ff}\nnext line".to_owned(),
                    false
                ),
                (
                    "Software".to_owned(),
                    "frameprint\u{1}x\tnbsp\u{a0}".to_owned(),
                    true
                ),
                ("Title".to_owned(), "A\u{fffd}B".to_owned(), true),
            ]
        );
        // No NUL anywhere a chunk's text is stored.
        let text = |name: &[u8]| {
            let at = bytes.windows(4).position(|window| window == name).unwrap();
            let length = u32::from_be_bytes(bytes[at - 4..at].try_into().unwrap());
            (at, usize::try_from(length).unwrap())
        };
        for name in [b"tEXt", b"iTXt"] {
            let (at, length) = text(name);
            let data = &bytes[at + 4..at + 4 + length];
            let keyword_end = data.iter().position(|&b| b == 0).unwrap();
            let after = if name == b"iTXt" {
                // Compression flag and method, then language and translated
                // keyword, each ended by a NUL.
                let rest = &data[keyword_end + 3..];
                let language_end = rest.iter().position(|&b| b == 0).unwrap();
                let rest = &rest[language_end + 1..];
                &rest[rest.iter().position(|&b| b == 0).unwrap() + 1..]
            } else {
                &data[keyword_end + 1..]
            };
            assert!(!after.contains(&0), "{name:?}: {after:?}");
        }
    }

    #[test]
    fn png_round_trips() {
        let image = strip(&[RED, GREEN, BLUE], 6, 4).unwrap();
        let mut bytes = Vec::new();
        image.encode_png(&mut bytes).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let (width, height, data) = decode(&bytes);
        assert_eq!((width, height), (6, 4));
        assert_eq!(data, image.as_bytes());
    }

    #[test]
    fn same_image_gives_identical_png_bytes() {
        let image = strip(&[RED, GREEN, BLUE], 300, 20).unwrap();
        let encode = || {
            let mut bytes = Vec::new();
            image.encode_png(&mut bytes).unwrap();
            bytes
        };
        assert_eq!(encode(), encode());
    }

    /// Names of the files in `dir`, sorted.
    fn files_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn save_png_replaces_the_file_and_leaves_nothing_else() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("barcode.png");
        fs::write(&path, b"old").unwrap();
        let image = strip(&[RED, BLUE], 4, 2).unwrap();
        image.save_png(&path).unwrap();
        let (width, height, data) = decode(&fs::read(&path).unwrap());
        assert_eq!((width, height), (4, 2));
        assert_eq!(data, image.as_bytes());
        assert_eq!(files_in(dir.path()), ["barcode.png"]);
    }

    #[test]
    fn save_png_never_touches_a_sibling_named_like_a_temporary_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("barcode.png");
        let sibling = dir.path().join("barcode.png.part");
        fs::write(&sibling, b"someone else's file").unwrap();
        strip(&[RED], 2, 1).unwrap().save_png(&path).unwrap();
        assert_eq!(fs::read(&sibling).unwrap(), b"someone else's file");
        assert_eq!(files_in(dir.path()), ["barcode.png", "barcode.png.part"]);
    }

    #[test]
    fn failed_save_removes_only_its_own_temporary_file() {
        let dir = TempDir::new().unwrap();
        // The output path is a folder, so the final rename fails after the
        // temporary file was written.
        let path = dir.path().join("barcode.png");
        fs::create_dir(&path).unwrap();
        let sibling = dir.path().join("barcode.png.part");
        fs::write(&sibling, b"keep me").unwrap();
        let err = strip(&[RED], 2, 1).unwrap().save_png(&path).unwrap_err();
        assert!(matches!(err, Error::Write { .. }), "{err:?}");
        assert!(path.is_dir());
        assert_eq!(fs::read(&sibling).unwrap(), b"keep me");
        assert_eq!(files_in(dir.path()), ["barcode.png", "barcode.png.part"]);
    }

    #[test]
    fn a_long_output_name_still_leaves_room_for_the_temporary_file() {
        // 248 bytes is a valid name almost everywhere (the usual limit is
        // 255); a temporary name built from it would not be.
        let dir = TempDir::new().unwrap();
        let name = format!("{}.png", "a".repeat(244));
        assert_eq!(name.len(), 248);
        let path = dir.path().join(&name);
        let image = strip(&[RED, BLUE], 4, 2).unwrap();
        image.save_png(&path).unwrap();
        assert_eq!(decode(&fs::read(&path).unwrap()).2, image.as_bytes());
        assert_eq!(files_in(dir.path()), [name]);
    }

    #[cfg(windows)]
    #[test]
    fn saved_png_is_a_normal_file_on_windows() {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("barcode.png");
        strip(&[RED], 2, 1).unwrap().save_png(&path).unwrap();
        let attributes = fs::metadata(&path).unwrap().file_attributes();
        assert_eq!(attributes & FILE_ATTRIBUTE_TEMPORARY, 0, "{attributes:#x}");
    }

    #[test]
    fn temporary_names_are_short_and_hidden() {
        let dir = TempDir::new().unwrap();
        let temp = tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .suffix(TEMP_SUFFIX)
            .tempfile_in(dir.path())
            .unwrap();
        let name = temp
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with(".frameprint-"), "{name}");
        assert_eq!(
            Path::new(&name).extension().and_then(|e| e.to_str()),
            Some("part")
        );
        assert!(name.len() <= 32, "{name}");
    }

    #[test]
    fn save_png_reports_an_unwritable_path() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("missing-folder").join("barcode.png");
        let err = strip(&[RED], 1, 1).unwrap().save_png(&path).unwrap_err();
        assert!(matches!(err, Error::Write { .. }), "{err:?}");
        assert!(err.to_string().contains("barcode.png"), "{err}");
    }

    #[test]
    fn temporary_files_go_next_to_the_output() {
        assert_eq!(folder_of(Path::new("out.png")), Path::new("."));
        assert_eq!(
            folder_of(Path::new("renders/out.png")),
            Path::new("renders")
        );
        let absolute = std::env::temp_dir().join("out.png");
        assert_eq!(folder_of(&absolute), std::env::temp_dir());
    }

    struct FailingWriter;

    impl Write for FailingWriter {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("disk full"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn encode_png_reports_write_failures() {
        let err = strip(&[RED], 1, 1)
            .unwrap()
            .encode_png(FailingWriter)
            .unwrap_err();
        assert!(matches!(err, Error::Png(_)), "{err:?}");
    }
}

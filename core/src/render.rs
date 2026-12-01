//! Drawing barcodes and writing them as PNG.

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::colour::Srgb8;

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

/// An 8-bit RGB image, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbImage {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl RgbImage {
    /// Width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Raw RGB bytes, 3 per pixel, row by row.
    pub fn as_bytes(&self) -> &[u8] {
        &self.data
    }

    /// The pixel at (`x`, `y`), or `None` outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> Option<Srgb8> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let index = (u64::from(y) * u64::from(self.width) + u64::from(x)) * 3;
        let start = usize::try_from(index).ok()?;
        match *self.data.get(start..start.checked_add(3)?)? {
            [red, green, blue] => Some(Srgb8::new(red, green, blue)),
            _ => None,
        }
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
    /// [`Error::Png`] if encoding or writing to `writer` fails.
    pub fn encode_png(&self, writer: impl Write) -> Result<(), Error> {
        let mut encoder = png::Encoder::new(writer, self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.set_filter(png::Filter::Adaptive);
        let mut png = encoder.write_header()?;
        png.write_image_data(&self.data)?;
        png.finish()?;
        Ok(())
    }

    /// Writes a PNG file.
    ///
    /// The image is first written to a new temporary file in the same folder,
    /// created exclusively under a random name, so it can never overwrite or
    /// delete a file this call did not create. Only after encoding, flushing
    /// and syncing succeed is it renamed over `path`, so an interrupted save
    /// never leaves a broken PNG and never damages an existing one. On failure
    /// the temporary file is removed.
    ///
    /// # Errors
    ///
    /// [`Error::Write`] if the file cannot be written, [`Error::Png`] if
    /// encoding fails.
    pub fn save_png(&self, path: &Path) -> Result<(), Error> {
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
            self.encode_png(&mut writer)?;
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
    checked_bytes(width, height).map(|_| ())
}

/// Checks an image size against [`MAX_SIDE`] and [`MAX_PIXELS`] and returns
/// its byte length.
fn checked_bytes(width: u32, height: u32) -> Result<usize, Error> {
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
    usize::try_from(pixels * 3).map_err(|_| refuse("too large for this machine".to_owned()))
}

/// Draws a horizontal barcode: the stripes side by side, stretched to
/// `width` (column `x` shows stripe `floor(x × stripes / width)`), each the
/// full `height`.
///
/// # Errors
///
/// [`Error::NoColours`] for no stripes, [`Error::InvalidSize`] for a size
/// outside the limits.
pub fn strip(colours: &[Srgb8], width: u32, height: u32) -> Result<RgbImage, Error> {
    if colours.is_empty() {
        return Err(Error::NoColours);
    }
    let bytes = checked_bytes(width, height)?;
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
    Ok(RgbImage {
        width,
        height,
        data,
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

    fn columns(image: &RgbImage, y: u32) -> Vec<Srgb8> {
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

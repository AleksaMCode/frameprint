//! Writing a computed barcode to a file, in the format its extension names.

use std::path::{Path, PathBuf};

use crate::barcode::{Barcode, Options};
use crate::render::{self, Layout, Size};
use crate::{json, svg};

/// Errors from writing an output file.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file's extension names no supported format.
    #[error("cannot tell the format of {0:?}: use a .png, .svg or .json file")]
    UnknownFormat(PathBuf),
    /// Drawing or writing failed.
    #[error(transparent)]
    Render(#[from] render::Error),
}

/// A file format for a barcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// The barcode as a PNG image.
    Png,
    /// The barcode as an SVG drawing.
    Svg,
    /// The stripe data as JSON.
    Json,
}

impl Format {
    /// Every format, in the order they are usually offered.
    pub const ALL: [Self; 3] = [Self::Png, Self::Svg, Self::Json];

    /// The format named by `path`'s extension, in any case.
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|format| format.extension() == extension)
    }

    /// The usual file extension, without the dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Json => "json",
        }
    }
}

/// Writes `barcode` to `path`, in the format its extension names: a PNG or
/// SVG drawn in `layout` at `size`, or the stripe data as JSON (which uses
/// `options` and the `input` file's name). The file is written safely: it
/// is either complete or left as it was.
///
/// # Errors
///
/// [`Error::UnknownFormat`] for an unsupported extension (checked before
/// anything is written), or [`Error::Render`] if drawing or writing fails.
pub fn write(
    path: &Path,
    barcode: &Barcode,
    options: &Options,
    input: &Path,
    layout: Layout,
    size: Size,
) -> Result<Format, Error> {
    let format = Format::of(path).ok_or_else(|| Error::UnknownFormat(path.to_path_buf()))?;
    match format {
        Format::Png => render::draw(&barcode.colours, layout, size.width, size.height)?
            .with_dpi(size.dpi)
            .save_png(path)?,
        Format::Svg => render::save_text(path, &svg::draw(&barcode.colours, layout, size)?)?,
        Format::Json => render::save_text(path, &json::stripes(barcode, options, input))?,
    }
    log::info!("saved {}", path.display());
    Ok(format)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colour::Srgb8;
    use tempfile::TempDir;

    fn barcode() -> Barcode {
        Barcode {
            colours: vec![Srgb8::new(255, 0, 0), Srgb8::new(0, 0, 255)],
            crop: None,
            duration_ms: 1000,
        }
    }

    const SIZE: Size = Size {
        width: 8,
        height: 8,
        dpi: None,
    };

    #[test]
    fn formats_come_from_the_extension() {
        assert_eq!(Format::of(Path::new("a/b.PnG")), Some(Format::Png));
        assert_eq!(Format::of(Path::new("b.svg")), Some(Format::Svg));
        assert_eq!(Format::of(Path::new("b.json")), Some(Format::Json));
        for none in ["b.svgz", "b", ".png", "b.png.bak"] {
            assert_eq!(Format::of(Path::new(none)), None, "{none}");
        }
        let extensions: Vec<&str> = Format::ALL.iter().map(|f| f.extension()).collect();
        assert_eq!(extensions, ["png", "svg", "json"]);
    }

    #[test]
    fn writes_each_format() {
        let dir = TempDir::new().unwrap();
        let options = Options::new(2);
        let input = Path::new("film.mkv");
        for (name, format) in [
            ("a.png", Format::Png),
            ("a.svg", Format::Svg),
            ("a.json", Format::Json),
        ] {
            let path = dir.path().join(name);
            let written = write(&path, &barcode(), &options, input, Layout::Strip, SIZE).unwrap();
            assert_eq!(written, format);
        }
        let png = std::fs::read(dir.path().join("a.png")).unwrap();
        assert_eq!(&png[..4], b"\x89PNG");
        let svg = std::fs::read_to_string(dir.path().join("a.svg")).unwrap();
        assert_eq!(
            svg,
            svg::draw(&barcode().colours, Layout::Strip, SIZE).unwrap()
        );
        let json = std::fs::read_to_string(dir.path().join("a.json")).unwrap();
        assert_eq!(json, json::stripes(&barcode(), &options, input));
    }

    #[test]
    fn the_layout_and_size_are_used() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("wheel.png");
        let size = Size {
            dpi: Some(300),
            ..SIZE
        };
        let layout = Layout::Wheel { hole: 20 };
        write(
            &path,
            &barcode(),
            &Options::new(2),
            Path::new("f"),
            layout,
            size,
        )
        .unwrap();
        let mut expected = Vec::new();
        render::draw(&barcode().colours, layout, 8, 8)
            .unwrap()
            .with_dpi(Some(300))
            .encode_png(&mut expected)
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected);
    }

    #[test]
    fn unknown_formats_and_failures_are_errors() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("out.jpg");
        let err = write(
            &path,
            &barcode(),
            &Options::new(2),
            Path::new("f"),
            Layout::Strip,
            SIZE,
        )
        .unwrap_err();
        assert!(matches!(err, Error::UnknownFormat(_)), "{err:?}");
        assert!(
            err.to_string().contains("use a .png, .svg or .json file"),
            "{err}"
        );
        assert!(!path.exists());

        let empty = Barcode {
            colours: Vec::new(),
            ..barcode()
        };
        let err = write(
            &dir.path().join("out.svg"),
            &empty,
            &Options::new(2),
            Path::new("f"),
            Layout::Strip,
            SIZE,
        )
        .unwrap_err();
        assert!(
            matches!(err, Error::Render(render::Error::NoColours)),
            "{err:?}"
        );
    }
}

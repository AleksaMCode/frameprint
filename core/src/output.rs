//! Writing a computed barcode to a file, in the format its extension names.

use std::path::{Path, PathBuf};

use crate::barcode::{Barcode, Options};
use crate::metadata::Metadata;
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
/// SVG drawn in `layout` at `size`, with its [`Metadata`] (title, program
/// and description), or the stripe data as JSON. Both use `options` and the
/// `input` file's name, never its folder. The file is written safely: it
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
    let metadata = || Metadata::new(barcode, options, input, layout);
    match format {
        Format::Png => render::draw(
            &barcode.colours,
            barcode.duration_ms,
            layout,
            size.width,
            size.height,
        )?
        .with_dpi(size.dpi)
        .with_metadata(metadata())
        .save_png(path)?,
        Format::Svg => render::save_text(
            path,
            &svg::describe(
                &svg::draw(&barcode.colours, barcode.duration_ms, layout, size)?,
                &metadata(),
            ),
        )?,
        Format::Json => render::save_text(path, &json::stripes(barcode, options, input))?,
    }
    log::info!("saved {}", path.display());
    Ok(format)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colour::Srgb8;
    use crate::metadata::XMP_KEYWORD;
    use tempfile::TempDir;

    fn barcode() -> Barcode {
        Barcode {
            colours: vec![Srgb8::new(255, 0, 0), Srgb8::new(0, 0, 255)],
            crop: None,
            duration_ms: 1000,
            trim: None,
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
        let metadata = Metadata::new(&barcode(), &options, input, Layout::Strip);
        let png = std::fs::read(dir.path().join("a.png")).unwrap();
        assert_eq!(&png[..4], b"\x89PNG");
        let latin1 = |(keyword, text): (&str, &str)| (keyword.to_owned(), text.to_owned(), false);
        assert_eq!(png_text(&png), metadata.keywords().map(latin1));
        let svg = std::fs::read_to_string(dir.path().join("a.svg")).unwrap();
        assert_eq!(
            svg,
            svg::describe(
                &svg::draw(
                    &barcode().colours,
                    barcode().duration_ms,
                    Layout::Strip,
                    SIZE
                )
                .unwrap(),
                &metadata
            )
        );
        assert!(svg.starts_with(&format!("<!-- Made with {} -->\n<svg ", metadata.software)));
        assert!(svg.contains("\n<title>film</title>\n<desc>A movie barcode of film.mkv"));
        // The program is named in the XMP too, where tools look for it.
        assert!(svg.contains(&format!(
            "\n<metadata>\n{}\n</metadata>\n",
            metadata.xmp_meta()
        )));
        assert!(svg.contains(&format!(
            "<xmp:CreatorTool>{}</xmp:CreatorTool>",
            metadata.software
        )));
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
        render::draw(&barcode().colours, barcode().duration_ms, layout, 8, 8)
            .unwrap()
            .with_dpi(Some(300))
            .with_metadata(Metadata::new(
                &barcode(),
                &Options::new(2),
                Path::new("f"),
                layout,
            ))
            .encode_png(&mut expected)
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), expected);
    }

    /// A PNG's text chunks as (keyword, text, true when UTF-8 `iTXt`), in
    /// the order Title, Software, Description.
    fn png_text(bytes: &[u8]) -> Vec<(String, String, bool)> {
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
        let order = ["Title", "Software", "Description"];
        all.sort_by_key(|(keyword, ..)| order.iter().position(|k| k == keyword));
        all
    }

    /// A PNG's XMP packets, uncompressed as XMP requires.
    fn png_xmp(bytes: &[u8]) -> Vec<String> {
        let reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        reader
            .info()
            .utf8_text
            .iter()
            .filter(|chunk| chunk.keyword == XMP_KEYWORD)
            .inspect(|chunk| assert!(!chunk.compressed))
            .map(|chunk| chunk.get_text().unwrap())
            .collect()
    }

    #[test]
    fn pngs_also_carry_the_metadata_as_xmp() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.png");
        let options = Options::new(2);
        let input = Path::new("film.mkv");
        write(&path, &barcode(), &options, input, Layout::Strip, SIZE).unwrap();
        let metadata = Metadata::new(&barcode(), &options, input, Layout::Strip);
        assert_eq!(png_xmp(&std::fs::read(&path).unwrap()), [metadata.xmp()]);
    }

    #[test]
    fn titles_in_any_script_are_kept_whole() {
        let dir = TempDir::new().unwrap();
        let input = Path::new("films/千と千尋の神隠し (2001) & <more>.mkv");
        let options = Options::new(2);
        let metadata = Metadata::new(&barcode(), &options, input, Layout::Strip);
        let png = dir.path().join("barcode.png");
        write(&png, &barcode(), &options, input, Layout::Strip, SIZE).unwrap();
        // Latin-1 text in tEXt, which every reader knows; the rest in iTXt.
        assert_eq!(
            png_text(&std::fs::read(&png).unwrap()),
            [
                ("Title".to_owned(), metadata.title.clone(), true),
                ("Software".to_owned(), metadata.software.clone(), false),
                ("Description".to_owned(), metadata.description.clone(), true),
            ]
        );
        assert_eq!(metadata.title, "千と千尋の神隠し (2001) & <more>");
        // In SVG the text is escaped, so the file stays valid XML.
        let svg = dir.path().join("barcode.svg");
        write(&svg, &barcode(), &options, input, Layout::Strip, SIZE).unwrap();
        let svg = std::fs::read_to_string(&svg).unwrap();
        assert!(
            svg.contains("<title>千と千尋の神隠し (2001) &amp; &lt;more&gt;</title>"),
            "{svg}"
        );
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

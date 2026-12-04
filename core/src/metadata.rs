//! What a saved barcode says about itself: a title, the program that made
//! it, and a description of how it was made. PNG files carry them twice
//! (see [`crate::render::Image::with_metadata`]): as text chunks with the
//! standard keywords `Title`, `Software` and `Description`, which most image
//! tools read, and as an XMP packet ([`Metadata::xmp`]), the only form
//! Windows shows in a file's properties. SVG files carry them as `<title>`,
//! `<desc>`, the same XMP in `<metadata>` (where the program is named), and
//! a comment naming the program for whoever opens the file as text (see
//! [`crate::svg::describe`]).
//!
//! Nothing in them changes from one save to the next (no date), so the same
//! video and settings still give the same bytes. Only the video's file name
//! is used, never its folder, as in the JSON export.

use std::fmt::Write as _;
use std::path::Path;

use crate::barcode::{Barcode, Method, Mode, Options};
use crate::render::{Layout, RingWidths};

/// A saved barcode's title, program and description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    /// The video's file name without its extension, e.g. `Metropolis (1927)`.
    pub title: String,
    /// The program and its version, e.g. `frameprint 1.0.0`.
    pub software: String,
    /// How the barcode was made, in a sentence.
    pub description: String,
}

impl Metadata {
    /// The metadata of `barcode`, made from `input` with `options` and drawn
    /// in `layout`.
    pub fn new(barcode: &Barcode, options: &Options, input: &Path, layout: Layout) -> Self {
        let name = |part: Option<&std::ffi::OsStr>| {
            part.map(|part| part.to_string_lossy().into_owned())
                .filter(|part| !part.is_empty())
        };
        let file = name(input.file_name()).unwrap_or_else(|| "a video".to_owned());
        Self {
            title: name(input.file_stem()).unwrap_or_else(|| file.clone()),
            software: format!("{} {}", crate::about::NAME, crate::about::VERSION),
            description: describe(barcode, options, &file, layout),
        }
    }

    /// The fields as PNG text keywords and their text, in the order written.
    pub fn keywords(&self) -> [(&'static str, &str); 3] {
        [
            ("Title", &self.title),
            ("Software", &self.software),
            ("Description", &self.description),
        ]
    }

    /// The fields as an XMP packet, stored in a PNG's `iTXt` chunk with the
    /// keyword [`XMP_KEYWORD`]: [`Metadata::xmp_meta`] in the wrapper XMP
    /// readers look for in a file.
    pub fn xmp(&self) -> String {
        format!(
            "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n{}\n\
             <?xpacket end=\"w\"?>",
            self.xmp_meta()
        )
    }

    /// The fields as an XMP `x:xmpmeta` element, as an SVG's `<metadata>`
    /// holds it. Windows' file properties show `dc:title` as Title,
    /// `exif:UserComment` as Comments and `xmp:CreatorTool` as Program name;
    /// other tools (Lightroom, ExifTool) read `dc:description` as the
    /// description. No dates, as elsewhere.
    pub fn xmp_meta(&self) -> String {
        let alt = |text: &str| {
            format!(
                "<rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt>",
                escape(text)
            )
        };
        format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n \
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
             <rdf:Description rdf:about=\"\"\n    \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n    \
             xmlns:exif=\"http://ns.adobe.com/exif/1.0/\"\n    \
             xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">\n   \
             <dc:title>{}</dc:title>\n   \
             <dc:description>{}</dc:description>\n   \
             <exif:UserComment>{}</exif:UserComment>\n   \
             <xmp:CreatorTool>{}</xmp:CreatorTool>\n  \
             </rdf:Description>\n \
             </rdf:RDF>\n\
             </x:xmpmeta>",
            alt(&self.title),
            alt(&self.description),
            alt(&self.description),
            escape(&self.software),
        )
    }
}

/// The keyword of the PNG `iTXt` chunk that holds an XMP packet.
pub const XMP_KEYWORD: &str = "XML:com.adobe.xmp";

/// `text` safe inside an XML element. Characters XML 1.0 forbids, even as
/// character references (most control characters, which a Linux file name
/// may hold, and U+FFFE and U+FFFF), become U+FFFD, the replacement
/// character; tabs, line breaks and all other Unicode stay as they are.
pub(crate) fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(xml_char(character)),
        }
    }
    escaped
}

/// `character`, or U+FFFD, the replacement character, for one XML 1.0
/// forbids anywhere, even as a character reference: most control
/// characters, U+FFFE and U+FFFF. Tabs and line breaks are allowed.
pub(crate) const fn xml_char(character: char) -> char {
    match character {
        '\t' | '\n' | '\r' => character,
        '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => char::REPLACEMENT_CHARACTER,
        _ => character,
    }
}

/// E.g. `A movie barcode of film.mkv (2:00:00): 1920 stripes in a strip,
/// each the average colour of its frames, from every frame, cropped to
/// 1920:800:0:140.`
fn describe(barcode: &Barcode, options: &Options, file: &str, layout: Layout) -> String {
    let stripes = barcode.colours.len();
    let part = match barcode.trim {
        Some((start, end)) => format!(
            "from {} to {} ({})",
            crate::trim::clock_text(start),
            crate::trim::clock_text(end),
            duration(barcode.duration_ms)
        ),
        None => format!("({})", duration(barcode.duration_ms)),
    };
    let mut text = format!(
        "A movie barcode of {file} {part}: {stripes} {}",
        if stripes == 1 { "stripe" } else { "stripes" }
    );
    // Writing to a String cannot fail.
    let _ = match layout {
        Layout::Strip => write!(text, " in a strip"),
        Layout::VerticalStrip => write!(text, " in a vertical strip, top to bottom"),
        Layout::Wheel { hole: 0 } => write!(text, " in a wheel"),
        Layout::Wheel { hole } => write!(text, " in a wheel with a {hole}% hole"),
        Layout::Rings { inward, widths } => write!(
            text,
            " in rings{} from the {}",
            match widths {
                RingWidths::Equal => "",
                RingWidths::EqualArea => " of equal area",
            },
            if inward {
                "edge inward"
            } else {
                "centre outward"
            }
        ),
        Layout::Squares { inward: false } => write!(text, " in squares from the centre outward"),
        Layout::Squares { inward: true } => write!(text, " in squares from the edge inward"),
        Layout::Spiral { turns: 1 } => write!(text, " in a spiral of 1 turn"),
        Layout::Spiral { turns } => write!(text, " in a spiral of {turns} turns"),
        Layout::Grid { row_seconds } => write!(
            text,
            " in a grid of {} rows",
            crate::render::describe_row_length(row_seconds)
        ),
        Layout::Skyline { .. } | Layout::Sunburst { .. } => {
            let heights = crate::render::Heights::new(&barcode.colours);
            let shape = match layout {
                Layout::Skyline { mirrored: false } => "a skyline".to_owned(),
                Layout::Skyline { mirrored: true } => "a waveform".to_owned(),
                Layout::Sunburst { hole: 0 } => "a sunburst".to_owned(),
                Layout::Sunburst { hole } => format!("a sunburst with a {hole}% hole"),
                _ => String::new(),
            };
            write!(
                text,
                " in {shape}, heights scaled to the film's lightness ({:.2} to {:.2})",
                heights.darkest, heights.brightest
            )
        }
    };
    let _ = match options.method {
        Method::Average => write!(text, ", each the average colour of its frames"),
        Method::Dominant => write!(
            text,
            ", each the dominant colour of its frames (k {}, vibrance {})",
            options.dominant.k, options.dominant.vibrance
        ),
    };
    text.push_str(match options.mode {
        Mode::Full => ", from every frame",
        Mode::Quick => ", from keyframes only (quick preview)",
    });
    let _ = match barcode.crop {
        Some(crop) => write!(text, ", cropped to {crop}."),
        None => write!(text, ", not cropped."),
    };
    text
}

/// `h:mm:ss`, or `m:ss` under an hour, as the app shows durations.
fn duration(ms: u64) -> String {
    let total = (ms + 500) / 1000;
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colour::Srgb8;
    use crate::dominant;

    fn barcode(stripes: usize, duration_ms: u64, crop: Option<&str>) -> Barcode {
        Barcode {
            colours: vec![Srgb8::new(1, 2, 3); stripes],
            crop: crop.map(|crop| crop.parse().unwrap()),
            duration_ms,
            trim: None,
        }
    }

    #[test]
    fn a_trimmed_barcode_says_which_part() {
        let trimmed = Barcode {
            trim: Some((12_000, 8_879_000)),
            ..barcode(10, 8_867_000, None)
        };
        let metadata = Metadata::new(
            &trimmed,
            &Options::new(10),
            Path::new("Inception.mkv"),
            Layout::Strip,
        );
        assert!(
            metadata.description.starts_with(
                "A movie barcode of Inception.mkv from 0:12 to 2:27:59 (2:27:47): 10 stripes"
            ),
            "{}",
            metadata.description
        );
    }

    #[test]
    fn a_full_average_strip_is_described() {
        let metadata = Metadata::new(
            &barcode(1920, 7_200_400, Some("1920:800:0:140")),
            &Options::new(1920),
            Path::new("/films/Metropolis (1927).mkv"),
            Layout::Strip,
        );
        assert_eq!(metadata.title, "Metropolis (1927)");
        assert_eq!(metadata.software, format!("frameprint {}", crate::VERSION));
        assert_eq!(
            metadata.description,
            "A movie barcode of Metropolis (1927).mkv (2:00:00): 1920 stripes in a strip, \
             each the average colour of its frames, from every frame, cropped to 1920:800:0:140."
        );
        assert_eq!(
            metadata.keywords().map(|(keyword, _)| keyword),
            ["Title", "Software", "Description"]
        );
    }

    #[test]
    fn dominant_quick_wheels_are_described() {
        let options = Options {
            method: Method::Dominant,
            dominant: dominant::Settings {
                k: 6,
                vibrance: 1.5,
            },
            mode: Mode::Quick,
            ..Options::new(1)
        };
        let describe = |layout| {
            Metadata::new(
                &barcode(1, 59_499, None),
                &options,
                Path::new("a.mp4"),
                layout,
            )
            .description
        };
        assert_eq!(
            describe(Layout::Wheel { hole: 20 }),
            "A movie barcode of a.mp4 (0:59): 1 stripe in a wheel with a 20% hole, \
             each the dominant colour of its frames (k 6, vibrance 1.5), \
             from keyframes only (quick preview), not cropped."
        );
        assert!(describe(Layout::Wheel { hole: 0 }).contains(" in a wheel, "));
        assert!(
            describe(Layout::Rings {
                inward: false,
                widths: RingWidths::Equal
            })
            .contains("1 stripe in rings from the centre outward, each")
        );
        assert!(
            describe(Layout::Rings {
                inward: true,
                widths: RingWidths::Equal
            })
            .contains("1 stripe in rings from the edge inward, each")
        );
        assert!(
            describe(Layout::Rings {
                inward: true,
                widths: RingWidths::EqualArea
            })
            .contains("1 stripe in rings of equal area from the edge inward, each")
        );
        assert!(
            describe(Layout::Squares { inward: false })
                .contains("1 stripe in squares from the centre outward, each")
        );
        assert!(
            describe(Layout::Squares { inward: true })
                .contains("1 stripe in squares from the edge inward, each")
        );
        assert!(describe(Layout::Spiral { turns: 5 }).contains(" in a spiral of 5 turns, each"));
        assert!(
            describe(Layout::VerticalStrip)
                .contains("1 stripe in a vertical strip, top to bottom, each")
        );
        // The colour is #010203, lightness about 0.08.
        assert!(
            describe(Layout::Skyline { mirrored: false }).contains(
                "1 stripe in a skyline, heights scaled to the film's lightness (0.08 to 0.08), each"
            ),
            "{}",
            describe(Layout::Skyline { mirrored: false })
        );
        assert!(
            describe(Layout::Skyline { mirrored: true })
                .contains(" in a waveform, heights scaled to the film's lightness (")
        );
        assert!(describe(Layout::Sunburst { hole: 20 }).contains(
            "1 stripe in a sunburst with a 20% hole, heights scaled to the film's lightness (0.08 to 0.08), each"
        ));
        assert!(
            describe(Layout::Sunburst { hole: 0 })
                .contains(" in a sunburst, heights scaled to the film's lightness (")
        );
        assert!(describe(Layout::Spiral { turns: 1 }).contains(" in a spiral of 1 turn, each"));
        assert!(
            describe(Layout::Grid { row_seconds: 300 })
                .contains(" in a grid of 5-minute rows, each")
        );
    }

    #[test]
    fn only_the_file_name_is_used_in_any_script() {
        let metadata = Metadata::new(
            &barcode(4, 1000, None),
            &Options::new(4),
            Path::new("/home/alice/films/千と千尋の神隠し.mkv"),
            Layout::Strip,
        );
        assert_eq!(metadata.title, "千と千尋の神隠し");
        assert!(
            metadata
                .description
                .contains("of 千と千尋の神隠し.mkv (0:01)")
        );
        assert!(!metadata.description.contains("alice"));
        // No extension, or no name at all.
        let title = |path| {
            Metadata::new(
                &barcode(4, 1000, None),
                &Options::new(4),
                Path::new(path),
                Layout::Strip,
            )
            .title
        };
        assert_eq!(title("films/film"), "film");
        assert_eq!(title(".hidden"), ".hidden");
        assert_eq!(title(""), "a video");
    }

    #[test]
    fn the_xmp_packet_holds_every_field_escaped() {
        let metadata = Metadata {
            title: "Tom & Jerry <1940>".to_owned(),
            software: "frameprint 9.9.9".to_owned(),
            description: "A movie barcode of Tom & Jerry <1940>.mkv.".to_owned(),
        };
        let xmp = metadata.xmp();
        let alt = |text: &str| {
            format!("<rdf:Alt><rdf:li xml:lang=\"x-default\">{text}</rdf:li></rdf:Alt>")
        };
        let description = alt("A movie barcode of Tom &amp; Jerry &lt;1940&gt;.mkv.");
        for element in [
            format!(
                "<dc:title>{}</dc:title>",
                alt("Tom &amp; Jerry &lt;1940&gt;")
            ),
            format!("<dc:description>{description}</dc:description>"),
            format!("<exif:UserComment>{description}</exif:UserComment>"),
            "<xmp:CreatorTool>frameprint 9.9.9</xmp:CreatorTool>".to_owned(),
        ] {
            assert!(xmp.contains(&element), "{element}\n{xmp}");
        }
        // A packet: the wrapper XMP readers look for, with a byte-order
        // mark, and nothing that changes from one save to the next.
        assert!(xmp.starts_with("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>"));
        assert!(xmp.ends_with("</x:xmpmeta>\n<?xpacket end=\"w\"?>"));
        assert!(xmp.contains(&format!("?>\n{}\n<?", metadata.xmp_meta())));
        assert!(metadata.xmp_meta().starts_with("<x:xmpmeta "));
        assert!(!xmp.contains("Date"));
        assert_eq!(xmp.matches('<').count(), xmp.matches('>').count());
        assert_eq!(escape("a & b < c > d"), "a &amp; b &lt; c &gt; d");
    }

    #[test]
    fn characters_xml_forbids_are_replaced_so_the_xml_parses() {
        // A Linux file name may hold any byte but `/` and NUL.
        let metadata = Metadata::new(
            &barcode(4, 1000, None),
            &Options::new(4),
            Path::new("film\u{1}\u{1f}\u{ffff} & <tab>\tline\nend é 千 🎬.mkv"),
            Layout::Strip,
        );
        assert!(metadata.title.contains('\u{1}'));
        let kept = "film\u{fffd}\u{fffd}\u{fffd} & <tab>\tline\nend é 千 🎬";

        let xmp = metadata.xmp();
        let document = roxmltree::Document::parse(&xmp).unwrap();
        let text = |name: &str| {
            document
                .descendants()
                .find(|node| node.tag_name().name() == name)
                .and_then(|node| node.descendants().find_map(|node| node.text()))
                .unwrap()
                .to_owned()
        };
        assert_eq!(text("title"), kept);
        assert!(text("description").contains(&format!("of {kept}.mkv (0:01)")));

        let svg = crate::svg::describe(
            "<svg xmlns=\"http://www.w3.org/2000/svg\">\n</svg>\n",
            &metadata,
        );
        let document = roxmltree::Document::parse(&svg).unwrap();
        let title = document
            .descendants()
            .find(|node| node.has_tag_name("title"))
            .and_then(|node| node.text());
        assert_eq!(title, Some(kept));

        // The parser does refuse them, raw or as references.
        assert!(roxmltree::Document::parse("<a>\u{1}</a>").is_err());
        assert!(roxmltree::Document::parse("<a>&#1;</a>").is_err());
        assert_eq!(
            escape("\u{0}\u{b}\u{c}\r\u{fffe}\u{fffd}"),
            "\u{fffd}\u{fffd}\u{fffd}\r\u{fffd}\u{fffd}"
        );
    }

    #[test]
    fn durations_round_to_the_second() {
        assert_eq!(duration(0), "0:00");
        assert_eq!(duration(499), "0:00");
        assert_eq!(duration(500), "0:01");
        assert_eq!(duration(3_599_400), "59:59");
        assert_eq!(duration(3_600_000), "1:00:00");
        assert_eq!(duration(36_061_000), "10:01:01");
    }
}

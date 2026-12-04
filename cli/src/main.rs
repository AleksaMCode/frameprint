//! `frameprint-cli`: turns a video into a movie barcode (PNG or SVG), and
//! its stripe data (JSON).

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::error::ErrorKind;
use clap::{CommandFactory, FromArgMatches, Parser};
use frameprint_core::about;
use frameprint_core::barcode::{self, CropMode, Method, Mode, Options, Tools};
use frameprint_core::dominant;
use frameprint_core::ffmpeg::{Search, Tool};
use frameprint_core::logging;
use frameprint_core::output::{self, Format};
use frameprint_core::render::{self, Layout, RingWidths, Size, SizeChoice};
use frameprint_core::trim::{self, TimePoint, Trim};
use frameprint_core::video::{self, Progress};
use log::LevelFilter;

/// Turns a video into a movie barcode: every slice of time becomes one
/// stripe, coloured with the average or the dominant colour of its frames.
#[derive(Debug, Parser)]
#[command(name = "frameprint-cli", bin_name = "frameprint-cli", version)]
struct Args {
    /// Video file to read.
    input: PathBuf,

    /// File to write: .png or .svg for the barcode, .json for its stripe
    /// data. Repeat to write several from one decoding.
    #[arg(short, long, value_name = "FILE", required = true)]
    output: Vec<PathBuf>,

    /// How the stripes are arranged: side by side (strip), one above the
    /// other on an upright image (strip-vertical), as slices of a
    /// circle, clockwise from 12 o'clock (wheel), as rings of equal width
    /// like a tree's, from the centre outward (rings) or from the edge inward
    /// (rings-in), as nested frames in the image's shape, outward (squares)
    /// or inward (squares-in), coiled from the middle outward (spiral), in
    /// rows of a fixed length of time, read like text (grid), or as bars as
    /// tall as each stripe is light, scaled to the film, standing on the
    /// bottom (skyline) or mirrored about the middle (waveform), or as rays
    /// around a circle reaching as far (sunburst).
    #[arg(
        long,
        default_value_t = Layout::Strip,
        value_name = "strip|strip-vertical|wheel|rings|rings-in|squares|squares-in|spiral|grid|skyline|waveform|sunburst"
    )]
    layout: Layout,

    /// Size of the hole in the middle of a wheel or sunburst, as a percentage
    /// of its diameter [default: 0 for a wheel, 20 for a sunburst]
    #[arg(long, value_name = "0-90", value_parser = clap::value_parser!(u8).range(0..=i64::from(render::MAX_HOLE)))]
    hole: Option<u8>,

    /// How wide each ring is: all as wide, like a tree's (equal), or each
    /// covering the same area, so every moment of the film weighs the same
    /// and the outer rings don't take up most of the image (area)
    /// [default: equal]
    #[arg(long, value_name = "equal|area")]
    ring_width: Option<RingWidths>,

    /// How many times a spiral goes round [default: 5]
    #[arg(long, value_name = "1-50", value_parser = clap::value_parser!(u8).range(1..=i64::from(render::MAX_TURNS)))]
    turns: Option<u8>,

    /// How much of the film one row of a grid holds, e.g. 5m, 90s or 1m30s
    /// (1s to 60m) [default: 5m]
    #[arg(long, value_name = "LENGTH", value_parser = render::parse_row_length)]
    row_length: Option<u32>,

    #[arg(
        long,
        value_name = "PRESET|WxH",
        conflicts_with_all = ["width", "height"],
        help = "Image size: hd (1920x1080), 4k (3840x2160), a3 or a2 (landscape at 300 DPI, for print), or WIDTHxHEIGHT; a wheel or rings are centred, as large as fits, and a vertical strip turns a landscape preset upright (WIDTHxHEIGHT is used as given) [default: hd, 1080x1920 for a vertical strip, or 1080x1080 for a wheel or rings]"
    )]
    size: Option<SizeChoice>,

    /// Image width in pixels, instead of --size [default: 1920, or 1080 for
    /// a wheel or rings]
    #[arg(long, value_parser = side())]
    width: Option<u32>,

    /// Image height in pixels, instead of --size [default: 1080]
    #[arg(long, value_parser = side())]
    height: Option<u32>,

    /// Number of stripes, each one slice of time; they are stretched or
    /// sampled to fit the width [default: the image width, or one stripe
    /// per pixel of radius for rings]
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=i64::from(barcode::MAX_STRIPES)))]
    stripes: Option<u32>,

    /// Print resolution, in dots per inch: stored in a PNG, and sets an SVG's
    /// size in millimetres [default: 300 for a3 and a2, none otherwise]
    #[arg(long, value_name = "DPI", value_parser = clap::value_parser!(u32).range(1..=10_000))]
    dpi: Option<u32>,

    /// Quick preview: decode keyframes only, one per stripe. Much faster, but
    /// each stripe shows a single frame.
    #[arg(long)]
    quick: bool,

    #[arg(
        long,
        value_name = "PATH",
        help = "ffmpeg to use [default: $FRAMEPRINT_FFMPEG, next to this program, or PATH]"
    )]
    ffmpeg: Option<PathBuf>,

    #[arg(
        long,
        value_name = "PATH",
        help = "ffprobe to use [default: $FRAMEPRINT_FFPROBE, next to this program, or PATH]"
    )]
    ffprobe: Option<PathBuf>,

    /// Stripe colour: the average of all pixels in linear light, or the
    /// dominant colour found by clustering.
    #[arg(long, default_value_t = Method::Average, value_name = "average|dominant")]
    method: Method,

    /// Number of colour clusters for --method dominant [default: 5]
    #[arg(long, value_name = "3-8", value_parser = clap::value_parser!(u8).range(3..=8))]
    k: Option<u8>,

    /// How much saturated colours are favoured with --method dominant; 0
    /// picks the largest cluster [default: 1]
    #[arg(long, value_name = "NUMBER", allow_negative_numbers = true)]
    vibrance: Option<f64>,

    /// Black bars: detect and crop them (auto), keep the whole frame (off), or
    /// crop to WIDTH:HEIGHT:X:Y in source pixels (as stored, before any
    /// rotation the file asks players to apply).
    #[arg(long, default_value_t = CropMode::Auto, value_name = "auto|off|W:H:X:Y")]
    crop: CropMode,

    /// Start this far into the video, e.g. 1:30, 90s or 2m, to skip logos
    /// before the film. With a minus, a time before the end: -10m.
    #[arg(long, value_name = "TIME", allow_hyphen_values = true)]
    start: Option<TimePoint>,

    /// Stop at this time, e.g. 2:27:59, or with a minus this long before
    /// the end, e.g. -5s to skip a card after the credits.
    #[arg(long, value_name = "TIME", allow_hyphen_values = true)]
    end: Option<TimePoint>,

    /// Don't print progress. Errors and the final summary are still printed.
    #[arg(short, long)]
    quiet: bool,

    #[arg(
        short,
        long,
        action = clap::ArgAction::Count,
        help = "Say what is being done, on stderr: -v for each step, -vv also the FFmpeg commands, -vvv everything [default: $FRAMEPRINT_LOG, or warnings only]"
    )]
    verbose: u8,
}

/// Default side of the square image of a wheel or rings.
const ROUND_SIDE: u32 = 1080;

/// Accepted image sides: 1 to the renderer's limit.
fn side() -> clap::builder::RangedI64ValueParser<u32> {
    clap::value_parser!(u32).range(1..=i64::from(render::MAX_SIDE))
}

/// Parses the command line and checks values that clap cannot check one by
/// one, such as the total image size, so a bad combination is a usage error
/// reported before any video is read.
///
/// # Errors
///
/// The clap error to print, including `--help` and `--version` output.
/// `-V` prints the version alone; `--version` also the author, licence,
/// links and the FFmpeg in use (looked up only then, as it runs FFmpeg).
fn parse_args(
    args: impl IntoIterator<Item = impl Into<OsString> + Clone>,
) -> Result<Args, clap::Error> {
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    let mut command = Args::command();
    if args.iter().skip(1).any(|arg| arg == "--version") {
        command = command.long_version(long_version());
    }
    let parsed = Args::from_arg_matches(&command.try_get_matches_from(args)?)?;
    for (index, path) in parsed.output.iter().enumerate() {
        if Format::of(path).is_none() {
            return Err(Args::command().error(
                ErrorKind::ValueValidation,
                format!(
                    "cannot tell the format of {}: use a .png, .svg or .json file",
                    path.display()
                ),
            ));
        }
        if parsed
            .output
            .get(..index)
            .is_some_and(|before| before.contains(path))
        {
            return Err(Args::command().error(
                ErrorKind::ArgumentConflict,
                format!("{} is given more than once", path.display()),
            ));
        }
    }
    if parsed.hole.is_some()
        && !matches!(
            parsed.layout,
            Layout::Wheel { .. } | Layout::Sunburst { .. }
        )
    {
        return Err(Args::command().error(
            ErrorKind::ArgumentConflict,
            "--hole only applies to --layout wheel or sunburst",
        ));
    }
    if parsed.ring_width.is_some() && !matches!(parsed.layout, Layout::Rings { .. }) {
        return Err(Args::command().error(
            ErrorKind::ArgumentConflict,
            "--ring-width only applies to --layout rings or rings-in",
        ));
    }
    if parsed.turns.is_some() && !matches!(parsed.layout, Layout::Spiral { .. }) {
        return Err(Args::command().error(
            ErrorKind::ArgumentConflict,
            "--turns only applies to --layout spiral",
        ));
    }
    if parsed.row_length.is_some() && !matches!(parsed.layout, Layout::Grid { .. }) {
        return Err(Args::command().error(
            ErrorKind::ArgumentConflict,
            "--row-length only applies to --layout grid",
        ));
    }
    let size = parsed.image_size();
    render::check_size(size.width, size.height)
        .map_err(|err| Args::command().error(ErrorKind::ValueValidation, err))?;
    if parsed.method != Method::Dominant && (parsed.k.is_some() || parsed.vibrance.is_some()) {
        return Err(Args::command().error(
            ErrorKind::ArgumentConflict,
            "--k and --vibrance only apply to --method dominant",
        ));
    }
    parsed
        .dominant_settings()
        .validate()
        .map_err(|err| Args::command().error(ErrorKind::ValueValidation, err))?;
    Ok(parsed)
}

/// What `--version` prints after the program name: the version and
/// everything else from [`about::details`], with the FFmpeg found the way a
/// run without `--ffmpeg` would find it.
fn long_version() -> String {
    let found = Search::from_environment(Tool::Ffmpeg, None)
        .locate(Tool::Ffmpeg)
        .and_then(|path| about::ffmpeg(&path))
        .map_err(|err| format!("{:#}", anyhow::Error::from(err)));
    about::details(found.as_ref().map_err(String::as_str))
}

impl Args {
    /// The image size: --size, or --width and --height (each defaulting to
    /// HD, or to a 1080-pixel square for a wheel or rings), with --dpi
    /// overriding the preset's print resolution. Only presets turn upright
    /// for a vertical strip; sizes in pixels are used exactly.
    fn image_size(&self) -> Size {
        let (width, height) = if self.layout.is_round() {
            (ROUND_SIDE, ROUND_SIDE)
        } else if self.layout == Layout::VerticalStrip {
            (Size::HD.height, Size::HD.width)
        } else {
            (Size::HD.width, Size::HD.height)
        };
        let size = self.size.map_or(
            Size {
                width: self.width.unwrap_or(width),
                height: self.height.unwrap_or(height),
                dpi: None,
            },
            |choice| choice.for_layout(self.layout),
        );
        Size {
            dpi: self.dpi.or(size.dpi),
            ..size
        }
    }

    /// The layout, with the wheel's and sunburst's hole from --hole, the
    /// rings' widths from --ring-width, the spiral's turns from --turns and
    /// the grid's rows from --row-length.
    fn layout(&self) -> Layout {
        match self.layout {
            Layout::Rings { inward, .. } => Layout::Rings {
                inward,
                widths: self.ring_width.unwrap_or_default(),
            },
            Layout::Wheel { .. } => Layout::Wheel {
                hole: self.hole.unwrap_or(0),
            },
            Layout::Sunburst { .. } => Layout::Sunburst {
                hole: self.hole.unwrap_or(render::DEFAULT_SUNBURST_HOLE),
            },
            Layout::Spiral { .. } => Layout::Spiral {
                turns: self.turns.unwrap_or(render::DEFAULT_TURNS),
            },
            Layout::Grid { .. } => Layout::Grid {
                row_seconds: self.row_length.unwrap_or(render::DEFAULT_ROW_SECONDS),
            },
            layout => layout,
        }
    }

    /// Number of stripes: --stripes, or one per pixel of width (of height
    /// for a vertical strip); for rings
    /// and squares, one per pixel of radius (half the shorter side), as
    /// thinner rings would only blend together. (A grid's default depends
    /// on the film's length: see [`Args::grid_stripes`].)
    fn stripe_count(&self) -> u32 {
        let size = self.image_size();
        self.stripes.unwrap_or(match self.layout {
            Layout::Rings { .. } | Layout::Squares { .. } => {
                (size.width.min(size.height) / 2).max(1)
            }
            Layout::VerticalStrip => size.height,
            _ => size.width,
        })
    }

    /// Number of stripes for a grid of a film `duration_ms` long: --stripes,
    /// or one per pixel of every row, so each row is as sharp as a strip (at
    /// most [`barcode::MAX_STRIPES`]).
    fn grid_stripes(&self, row_seconds: u32, duration_ms: u64) -> u32 {
        let size = self.image_size();
        self.stripes.unwrap_or_else(|| {
            let rows = render::Grid::new(size.width, size.height, row_seconds, duration_ms).rows;
            size.width.saturating_mul(rows).min(barcode::MAX_STRIPES)
        })
    }

    /// The part of the video to use, from --start and --end.
    const fn trim(&self) -> Trim {
        Trim {
            start: self.start,
            end: self.end,
        }
    }

    /// The dominant-colour settings, with defaults for options not given.
    fn dominant_settings(&self) -> dominant::Settings {
        dominant::Settings {
            k: self.k.map_or(dominant::DEFAULT_K, usize::from),
            vibrance: self.vibrance.unwrap_or(dominant::DEFAULT_VIBRANCE),
        }
    }
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args_os()) {
        Ok(args) => args,
        Err(err) => {
            // Help and version go to stdout with code 0, errors to stderr
            // with code 2.
            let _ = err.print();
            return ExitCode::from(u8::try_from(err.exit_code()).unwrap_or(2));
        }
    };
    let level = log_level(
        args.verbose,
        std::env::var(logging::LEVEL_VAR).ok().as_deref(),
    );
    if log::set_logger(&STDERR_LOGGER).is_ok() {
        log::set_max_level(level);
    }
    match run(&args, &mut std::io::stderr()) {
        Ok(summary) => {
            println!("{summary}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

/// How much is logged: one step more per `-v`, starting from warnings;
/// without `-v`, the level `FRAMEPRINT_LOG` names, or warnings.
fn log_level(verbose: u8, environment: Option<&str>) -> LevelFilter {
    match verbose {
        0 => logging::level(environment, LevelFilter::Warn),
        1 => LevelFilter::Info,
        2 => LevelFilter::Debug,
        _ => LevelFilter::Trace,
    }
}

/// Writes frameprint's log lines to stderr, next to the progress.
#[derive(Debug)]
struct StderrLogger;

static STDERR_LOGGER: StderrLogger = StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("frameprint")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            // A closed stderr must not stop the work.
            let _ = writeln!(std::io::stderr(), "{}", log_line(record));
        }
    }

    fn flush(&self) {
        let _ = std::io::stderr().flush();
    }
}

/// One log line: `info: reading ~/film.mkv`, with the home folder as `~`.
fn log_line(record: &log::Record<'_>) -> String {
    format!(
        "{}: {}",
        record.level().as_str().to_ascii_lowercase(),
        logging::hide_home(&record.args().to_string())
    )
}

/// Makes the barcode, writes every output and returns a one-line summary.
/// Progress goes to `log` unless `--quiet` was given.
fn run(args: &Args, log: &mut impl Write) -> Result<String> {
    let locate = |tool: Tool, explicit: &Option<PathBuf>| {
        Search::from_environment(tool, explicit.clone()).locate(tool)
    };
    let tools = Tools {
        ffmpeg: locate(Tool::Ffmpeg, &args.ffmpeg)?,
        ffprobe: locate(Tool::Ffprobe, &args.ffprobe)?,
    };

    let mut shown = 0;
    let size = args.image_size();
    let layout = args.layout();
    let stripes = match layout {
        // A grid's default stripe count follows the film's length.
        Layout::Grid { row_seconds } if args.stripes.is_none() => {
            let info = video::probe(&tools.ffprobe, &args.input)
                .with_context(|| format!("could not read {}", args.input.display()))?;
            // Only the part used is laid out in rows.
            let whole = info.duration_ms();
            let used = args
                .trim()
                .span(whole)
                .map_or(whole, |(start, end)| end - start);
            args.grid_stripes(row_seconds, used)
        }
        _ => args.stripe_count(),
    };
    let options = Options {
        crop: args.crop,
        method: args.method,
        dominant: args.dominant_settings(),
        mode: if args.quick { Mode::Quick } else { Mode::Full },
        trim: args.trim(),
        ..Options::new(stripes)
    };
    let barcode = barcode::compute(&tools, &args.input, &options, &mut |progress| {
        let step = tenths(progress);
        if step > shown && !args.quiet {
            shown = step;
            // Progress is informational; a closed stderr must not stop the work.
            let _ = writeln!(log, "{}%", step * 10);
        }
    })
    .with_context(|| format!("could not read {}", args.input.display()))?;

    for path in &args.output {
        output::write(path, &barcode, &options, &args.input, layout, size)?;
    }
    let crop = barcode
        .crop
        .map_or_else(|| "no crop".to_owned(), |crop| format!("crop {crop}"));
    let dpi = size
        .dpi
        .map_or_else(String::new, |dpi| format!(", {dpi} DPI"));
    let quick = if args.quick { ", quick preview" } else { "" };
    let part = barcode.trim.map_or_else(String::new, |(start, end)| {
        format!(", {} to {}", trim::clock_text(start), trim::clock_text(end))
    });
    let shape = match layout {
        Layout::Strip => String::new(),
        round => format!("{round}, "),
    };
    let outputs: Vec<String> = args
        .output
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    Ok(format!(
        "Wrote {} ({shape}{}x{}{dpi}, {} stripes{part}, {crop}{quick})",
        outputs.join(", "),
        size.width,
        size.height,
        barcode.colours.len()
    ))
}

/// Which 10% step decoding has reached (0 to 10).
fn tenths(progress: Progress) -> u64 {
    progress
        .frames_done
        .saturating_mul(10)
        .checked_div(progress.frames_expected)
        .map_or(10, |step| step.min(10))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, clap::Error> {
        parse_args(std::iter::once("frameprint-cli").chain(args.iter().copied()))
    }

    #[test]
    fn each_v_logs_one_level_more() {
        let verbose = |args: &[&str]| {
            let mut all = vec!["film.mkv", "-o", "out.png"];
            all.extend(args);
            parse(&all).unwrap().verbose
        };
        assert_eq!(verbose(&[]), 0);
        assert_eq!(verbose(&["-v"]), 1);
        assert_eq!(verbose(&["-vv"]), 2);
        assert_eq!(verbose(&["--verbose", "-vv"]), 3);

        assert_eq!(log_level(0, None), LevelFilter::Warn);
        assert_eq!(log_level(1, None), LevelFilter::Info);
        assert_eq!(log_level(2, None), LevelFilter::Debug);
        assert_eq!(log_level(3, None), LevelFilter::Trace);
        assert_eq!(log_level(9, None), LevelFilter::Trace);
        // FRAMEPRINT_LOG counts only without -v.
        assert_eq!(log_level(0, Some("debug")), LevelFilter::Debug);
        assert_eq!(log_level(0, Some("nonsense")), LevelFilter::Warn);
        assert_eq!(log_level(1, Some("off")), LevelFilter::Info);
    }

    #[test]
    fn log_lines_name_the_level_and_hide_the_home_folder() {
        use log::Log;

        let line = |level, message: &str| {
            log_line(
                &log::Record::builder()
                    .level(level)
                    .target("frameprint_core::barcode")
                    .args(format_args!("{message}"))
                    .build(),
            )
        };
        assert_eq!(line(log::Level::Info, "done"), "info: done");
        assert_eq!(line(log::Level::Debug, "running x"), "debug: running x");
        if let Some(home) = std::env::home_dir() {
            let message = format!("reading {}", home.join("film.mkv").display());
            let shown = line(log::Level::Info, &message);
            assert!(shown.starts_with("info: reading ~"), "{shown}");
        }

        // Only frameprint's own lines, not those of the libraries it uses.
        let metadata = |target| log::Metadata::builder().target(target).build();
        assert!(STDERR_LOGGER.enabled(&metadata("frameprint_core::video")));
        assert!(!STDERR_LOGGER.enabled(&metadata("rayon")));
    }

    #[test]
    fn defaults_are_hd() {
        let args = parse(&["film.mkv", "-o", "out.png"]).unwrap();
        assert_eq!(args.input, PathBuf::from("film.mkv"));
        assert_eq!(args.output, [PathBuf::from("out.png")]);
        assert_eq!(args.layout(), Layout::Strip);
        assert_eq!(args.image_size(), Size::HD);
        assert_eq!(args.stripe_count(), 1920);
        assert!(!args.quick);
        assert_eq!((args.ffmpeg, args.ffprobe), (None, None));
        assert!(!args.quiet);
        assert_eq!(args.crop, CropMode::Auto);
        assert_eq!(args.method, Method::Average);
    }

    #[test]
    fn k_and_vibrance_options() {
        let dominant = |extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png", "--method", "dominant"];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let defaults = dominant(&[]).unwrap().dominant_settings();
        assert_eq!(defaults, dominant::Settings::default());

        let set = dominant(&["--k", "8", "--vibrance", "0"]).unwrap();
        assert_eq!(
            set.dominant_settings(),
            dominant::Settings {
                k: 8,
                vibrance: 0.0
            }
        );
        assert_eq!(dominant(&["--k", "3"]).unwrap().dominant_settings().k, 3);

        for bad in [["--k", "2"], ["--k", "9"], ["--k", "five"]] {
            assert_eq!(
                dominant(&bad).unwrap_err().kind(),
                ErrorKind::ValueValidation,
                "{bad:?}"
            );
        }
        for bad in ["-1", "NaN", "inf"] {
            let err = dominant(&["--vibrance", bad]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::ValueValidation, "{bad}");
        }
        let err = dominant(&["--vibrance", "-1"]).unwrap_err();
        assert!(err.to_string().contains("vibrance must be"), "{err}");
    }

    #[test]
    fn k_and_vibrance_need_the_dominant_method() {
        for extra in [["--k", "5"], ["--vibrance", "1"]] {
            let mut args = vec!["film.mkv", "-o", "out.png"];
            args.extend_from_slice(&extra);
            let err = parse(&args).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::ArgumentConflict, "{extra:?}");
            assert!(
                err.to_string().contains("only apply to --method dominant"),
                "{err}"
            );
        }
    }

    #[test]
    fn method_option() {
        let method = |value: &str| parse(&["film.mkv", "-o", "out.png", "--method", value]);
        assert_eq!(method("dominant").unwrap().method, Method::Dominant);
        assert_eq!(method("average").unwrap().method, Method::Average);
        let err = method("median").unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ValueValidation);
    }

    #[test]
    fn crop_option() {
        let crop = |value: &str| parse(&["film.mkv", "-o", "out.png", "--crop", value]);
        assert_eq!(crop("off").unwrap().crop, CropMode::Off);
        assert_eq!(crop("auto").unwrap().crop, CropMode::Auto);
        assert_eq!(
            crop("1920:800:0:140").unwrap().crop,
            "1920:800:0:140".parse().unwrap()
        );
        for bad in ["sometimes", "1920:800", "0:800:0:0"] {
            let err = crop(bad).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::ValueValidation, "{bad}");
        }
    }

    #[test]
    fn all_options() {
        let args = parse(&[
            "film.mkv",
            "--output",
            "out.png",
            "--width",
            "3840",
            "--height",
            "200",
            "--ffmpeg",
            "/opt/ffmpeg",
            "--ffprobe",
            "/opt/ffprobe",
        ])
        .unwrap();
        assert_eq!(
            args.image_size(),
            Size {
                width: 3840,
                height: 200,
                dpi: None
            }
        );
        assert_eq!(args.ffmpeg, Some(PathBuf::from("/opt/ffmpeg")));
        assert_eq!(args.ffprobe, Some(PathBuf::from("/opt/ffprobe")));
    }

    #[test]
    fn size_presets_and_custom_sizes() {
        let size = |extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png"];
            args.extend_from_slice(extra);
            parse(&args).map(|a| (a.image_size(), a.stripe_count()))
        };
        assert_eq!(size(&["--size", "4k"]).unwrap(), (Size::UHD_4K, 3840));
        assert_eq!(size(&["--size", "a3"]).unwrap(), (Size::A3, 4961));
        assert_eq!(size(&["--size", "A2"]).unwrap(), (Size::A2, 7016));
        let custom = Size {
            width: 1200,
            height: 300,
            dpi: None,
        };
        assert_eq!(size(&["--size", "1200x300"]).unwrap(), (custom, 1200));
        // --width alone keeps the default height, and the other way round.
        assert_eq!(size(&["--width", "800"]).unwrap().0.height, 1080);
        assert_eq!(size(&["--height", "200"]).unwrap().0.width, 1920);
        // --dpi sets or overrides the print resolution.
        assert_eq!(
            size(&["--size", "a3", "--dpi", "150"]).unwrap().0.dpi,
            Some(150)
        );
        assert_eq!(size(&["--dpi", "300"]).unwrap().0.dpi, Some(300));
        // A custom size that is too large is caught after parsing.
        let err = size(&["--size", "20000x6000"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ValueValidation);
        for bad in [["--size", "huge"], ["--dpi", "0"], ["--stripes", "0"]] {
            assert_eq!(
                size(&bad).unwrap_err().kind(),
                ErrorKind::ValueValidation,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn size_conflicts_with_width_and_height() {
        for extra in [["--width", "800"], ["--height", "200"]] {
            let mut args = vec!["film.mkv", "-o", "out.png", "--size", "4k"];
            args.extend_from_slice(&extra);
            assert_eq!(
                parse(&args).unwrap_err().kind(),
                ErrorKind::ArgumentConflict,
                "{extra:?}"
            );
        }
    }

    #[test]
    fn stripes_are_separate_from_width() {
        let args = parse(&[
            "film.mkv",
            "-o",
            "out.png",
            "--stripes",
            "240",
            "--size",
            "a2",
        ])
        .unwrap();
        assert_eq!(args.stripe_count(), 240);
        assert_eq!(args.image_size().width, 7016);
        assert!(parse(&["f", "-o", "o.png", "--stripes", "100000"]).is_ok());
        assert!(parse(&["f", "-o", "o.png", "--stripes", "100001"]).is_err());
    }

    #[test]
    fn several_outputs_in_any_supported_format() {
        let args = parse(&[
            "film.mkv", "-o", "a.png", "--output", "b.SVG", "-o", "c.json",
        ])
        .unwrap();
        let formats: Vec<_> = args.output.iter().map(|p| Format::of(p)).collect();
        assert_eq!(
            formats,
            [Some(Format::Png), Some(Format::Svg), Some(Format::Json)]
        );
        for bad in ["out.jpg", "out", "out.png.bak", ".png"] {
            let err = parse(&["film.mkv", "-o", bad]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::ValueValidation, "{bad}");
            assert!(
                err.to_string().contains("use a .png, .svg or .json file"),
                "{err}"
            );
        }
        let err = parse(&["film.mkv", "-o", "a.png", "-o", "b.json", "-o", "a.png"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ArgumentConflict);
        assert!(
            err.to_string().contains("a.png is given more than once"),
            "{err}"
        );
    }

    #[test]
    fn wheel_layout_defaults_to_a_square() {
        let wheel = |extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png", "--layout", "wheel"];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let args = wheel(&[]).unwrap();
        assert_eq!(args.layout(), Layout::Wheel { hole: 0 });
        assert_eq!(
            args.image_size(),
            Size {
                width: 1080,
                height: 1080,
                dpi: None
            }
        );
        assert_eq!(args.stripe_count(), 1080);
        assert_eq!(
            wheel(&["--width", "500"]).unwrap().image_size().height,
            1080
        );
        assert_eq!(wheel(&["--size", "a3"]).unwrap().image_size(), Size::A3);
        assert_eq!(
            wheel(&["--hole", "40"]).unwrap().layout(),
            Layout::Wheel { hole: 40 }
        );
        assert_eq!(
            wheel(&["--hole", "91"]).unwrap_err().kind(),
            ErrorKind::ValueValidation
        );
        let err = parse(&["film.mkv", "-o", "out.png", "--hole", "20"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ArgumentConflict);
        assert!(
            err.to_string()
                .contains("only applies to --layout wheel or sunburst"),
            "{err}"
        );
        let err = parse(&["film.mkv", "-o", "out.png", "--layout", "hexagon"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ValueValidation);
    }

    #[test]
    fn start_and_end_take_times_from_either_end() {
        let args = parse(&[
            "film.mkv", "-o", "out.png", "--start", "1:30", "--end", "-5s",
        ])
        .unwrap();
        assert_eq!(
            args.trim(),
            Trim {
                start: Some(TimePoint::FromStart(90_000)),
                end: Some(TimePoint::FromEnd(5000)),
            }
        );
        // A leading minus is a value, not an option, in either form.
        let args = parse(&["film.mkv", "-o", "out.png", "--start=-10m"]).unwrap();
        assert_eq!(args.trim().start, Some(TimePoint::FromEnd(600_000)));
        assert_eq!(args.trim().end, None);
        assert!(
            parse(&["film.mkv", "-o", "out.png"])
                .unwrap()
                .trim()
                .is_whole()
        );
        let err = parse(&["film.mkv", "-o", "out.png", "--end", "soon"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ValueValidation);
        assert!(
            err.to_string()
                .contains("expected a time such as 1:23:45, 90s or -5s"),
            "{err}"
        );
    }

    #[test]
    fn grids_have_rows_of_five_minutes_and_a_stripe_per_pixel_of_row() {
        let grid = |extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png", "--layout", "grid"];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let args = grid(&[]).unwrap();
        assert_eq!(args.layout(), Layout::Grid { row_seconds: 300 });
        // The strip's sizes: a grid fills any shape.
        assert_eq!(args.image_size(), Size::HD);
        // A 2-hour film: 24 rows of 1920 stripes.
        assert_eq!(args.grid_stripes(300, 7_200_000), 46_080);
        // At most the stripe limit.
        assert_eq!(args.grid_stripes(1, 7_200_000), barcode::MAX_STRIPES);
        assert_eq!(
            grid(&["--stripes", "500"])
                .unwrap()
                .grid_stripes(300, 7_200_000),
            500
        );
        for (length, seconds) in [("90s", 90), ("1m30s", 90), ("10", 600), ("60m", 3600)] {
            assert_eq!(
                grid(&["--row-length", length]).unwrap().layout(),
                Layout::Grid {
                    row_seconds: seconds
                },
                "{length}"
            );
        }
        for bad in ["0", "61m", "5h", "soon"] {
            let err = grid(&["--row-length", bad]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::ValueValidation, "{bad}");
        }
        let err = parse(&["film.mkv", "-o", "out.png", "--row-length", "5m"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ArgumentConflict);
        assert!(
            err.to_string().contains("only applies to --layout grid"),
            "{err}"
        );
        assert_eq!(
            grid(&["--turns", "3"]).unwrap_err().kind(),
            ErrorKind::ArgumentConflict
        );
    }

    #[test]
    fn spirals_default_to_a_square_of_five_turns() {
        let spiral = |extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png", "--layout", "spiral"];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let args = spiral(&[]).unwrap();
        assert_eq!(args.layout(), Layout::Spiral { turns: 5 });
        assert_eq!(
            (args.image_size().width, args.image_size().height),
            (1080, 1080)
        );
        assert_eq!(args.stripe_count(), 1080);
        assert_eq!(
            spiral(&["--turns", "12"]).unwrap().layout(),
            Layout::Spiral { turns: 12 }
        );
        for bad in ["0", "51"] {
            assert_eq!(
                spiral(&["--turns", bad]).unwrap_err().kind(),
                ErrorKind::ValueValidation,
                "{bad}"
            );
        }
        assert_eq!(
            spiral(&["--hole", "10"]).unwrap_err().kind(),
            ErrorKind::ArgumentConflict
        );
        let err = parse(&["film.mkv", "-o", "out.png", "--turns", "3"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ArgumentConflict);
    }

    #[test]
    fn a_vertical_strip_is_upright_with_one_stripe_per_pixel_of_height() {
        let vertical = |extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png", "--layout", "strip-vertical"];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let args = vertical(&[]).unwrap();
        assert_eq!(args.layout(), Layout::VerticalStrip);
        let upright = |args: &Args| (args.image_size().width, args.image_size().height);
        assert_eq!(upright(&args), (1080, 1920));
        assert_eq!(args.stripe_count(), 1920);
        // Landscape presets are turned upright, keeping their resolution.
        let a3 = vertical(&["--size", "a3"]).unwrap();
        assert_eq!(upright(&a3), (3508, 4961));
        assert_eq!(a3.image_size().dpi, Some(300));
        assert_eq!(upright(&vertical(&["--size", "4k"]).unwrap()), (2160, 3840));
        assert_eq!(
            upright(&vertical(&["--width", "500"]).unwrap()),
            (500, 1920)
        );
        assert_eq!(
            upright(&vertical(&["--size", "600x600"]).unwrap()),
            (600, 600)
        );
        // Sizes in pixels are used exactly as given, even landscape ones.
        assert_eq!(
            upright(&vertical(&["--size", "1920x1080"]).unwrap()),
            (1920, 1080)
        );
        assert_eq!(
            upright(&vertical(&["--width", "2000"]).unwrap()),
            (2000, 1920)
        );
        assert_eq!(
            upright(&vertical(&["--width", "3000", "--height", "100"]).unwrap()),
            (3000, 100)
        );
        assert_eq!(vertical(&["--stripes", "90"]).unwrap().stripe_count(), 90);
        for extra in [["--hole", "10"], ["--turns", "3"], ["--row-length", "5m"]] {
            assert_eq!(
                vertical(&extra).unwrap_err().kind(),
                ErrorKind::ArgumentConflict,
                "{extra:?}"
            );
        }
    }

    #[test]
    fn a_sunburst_is_square_with_a_hole_of_20_by_default() {
        let sunburst = |extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png", "--layout", "sunburst"];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let args = sunburst(&[]).unwrap();
        assert_eq!(args.layout(), Layout::Sunburst { hole: 20 });
        assert_eq!(args.image_size().width, 1080);
        assert_eq!(args.image_size().height, 1080);
        assert_eq!(args.stripe_count(), 1080);
        assert_eq!(
            sunburst(&["--hole", "0"]).unwrap().layout(),
            Layout::Sunburst { hole: 0 }
        );
        for extra in [["--turns", "3"], ["--row-length", "5m"]] {
            assert_eq!(
                sunburst(&extra).unwrap_err().kind(),
                ErrorKind::ArgumentConflict,
                "{extra:?}"
            );
        }
    }

    #[test]
    fn skylines_take_the_strips_size_and_stripe_count() {
        let skyline = |layout: &str, extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png", "--layout", layout];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let args = skyline("skyline", &[]).unwrap();
        assert_eq!(args.layout(), Layout::Skyline { mirrored: false });
        assert_eq!(args.image_size(), Size::HD);
        // One stripe per pixel of width, as for the strip.
        assert_eq!(args.stripe_count(), 1920);
        let waveform = skyline("waveform", &["--size", "120x40"]).unwrap();
        assert_eq!(waveform.layout(), Layout::Skyline { mirrored: true });
        assert_eq!(waveform.stripe_count(), 120);
        assert_eq!(
            skyline("skyline", &["--stripes", "200"])
                .unwrap()
                .stripe_count(),
            200
        );
        for extra in [["--hole", "10"], ["--turns", "3"], ["--row-length", "5m"]] {
            assert_eq!(
                skyline("waveform", &extra).unwrap_err().kind(),
                ErrorKind::ArgumentConflict,
                "{extra:?}"
            );
        }
    }

    #[test]
    fn squares_take_the_strips_size_with_one_frame_per_pixel_of_the_shorter_half() {
        let squares = |layout: &str, extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png", "--layout", layout];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let args = squares("squares", &[]).unwrap();
        assert_eq!(args.layout(), Layout::Squares { inward: false });
        // They fill any shape, so they default to the strip's size.
        assert_eq!(args.image_size(), Size::HD);
        assert_eq!(args.stripe_count(), 540);
        assert_eq!(
            squares("squares", &["--size", "a3"])
                .unwrap()
                .stripe_count(),
            1754
        );
        assert_eq!(
            squares("squares", &["--stripes", "90"])
                .unwrap()
                .stripe_count(),
            90
        );
        let inward = squares("squares-in", &[]).unwrap();
        assert_eq!(inward.layout(), Layout::Squares { inward: true });
        assert_eq!(inward.stripe_count(), 540);
        // No hole, turns or row length.
        for extra in [["--hole", "10"], ["--turns", "3"], ["--row-length", "5m"]] {
            assert_eq!(
                squares("squares-in", &extra).unwrap_err().kind(),
                ErrorKind::ArgumentConflict,
                "{extra:?}"
            );
        }
    }

    #[test]
    fn rings_default_to_a_square_with_one_ring_per_pixel_of_radius() {
        let rings = |extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png", "--layout", "rings"];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let args = rings(&[]).unwrap();
        assert_eq!(
            args.layout(),
            Layout::Rings {
                inward: false,
                widths: RingWidths::Equal
            }
        );
        assert_eq!(
            args.image_size(),
            Size {
                width: 1080,
                height: 1080,
                dpi: None
            }
        );
        assert_eq!(args.stripe_count(), 540);
        // Half the shorter side, whichever it is.
        assert_eq!(rings(&["--size", "hd"]).unwrap().stripe_count(), 540);
        assert_eq!(rings(&["--size", "a3"]).unwrap().stripe_count(), 1754);
        assert_eq!(rings(&["--size", "1x1"]).unwrap().stripe_count(), 1);
        assert_eq!(rings(&["--stripes", "2000"]).unwrap().stripe_count(), 2000);
        // Inward rings are the same size, with the same default stripes.
        let mut inward = vec!["film.mkv", "-o", "out.png", "--layout", "rings-in"];
        let args = parse(&inward).unwrap();
        assert_eq!(
            args.layout(),
            Layout::Rings {
                inward: true,
                widths: RingWidths::Equal
            }
        );
        assert_eq!(args.stripe_count(), 540);
        inward.extend_from_slice(&["--hole", "10"]);
        assert_eq!(
            parse(&inward).unwrap_err().kind(),
            ErrorKind::ArgumentConflict
        );
        // Rings have no hole and no turns.
        let err = rings(&["--turns", "3"]).unwrap_err();
        assert!(
            err.to_string().contains("only applies to --layout spiral"),
            "{err}"
        );
        let err = rings(&["--hole", "20"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ArgumentConflict);
        assert!(
            err.to_string()
                .contains("only applies to --layout wheel or sunburst"),
            "{err}"
        );
    }

    #[test]
    fn rings_can_cover_equal_areas() {
        let rings = |layout: &str, extra: &[&str]| {
            let mut args = vec!["film.mkv", "-o", "out.png", "--layout", layout];
            args.extend_from_slice(extra);
            parse(&args).map(|args| args.layout())
        };
        let area = |inward| Layout::Rings {
            inward,
            widths: RingWidths::EqualArea,
        };
        assert_eq!(
            rings("rings", &["--ring-width", "area"]).unwrap(),
            area(false)
        );
        assert_eq!(
            rings("rings-in", &["--ring-width", "area"]).unwrap(),
            area(true)
        );
        assert_eq!(
            rings("rings", &["--ring-width", "equal"]).unwrap(),
            Layout::Rings {
                inward: false,
                widths: RingWidths::Equal
            }
        );
        assert_eq!(
            rings("rings", &["--ring-width", "volume"])
                .unwrap_err()
                .kind(),
            ErrorKind::ValueValidation
        );
        // Only rings have ring widths.
        for layout in ["strip", "wheel", "squares", "sunburst"] {
            let err = rings(layout, &["--ring-width", "area"]).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::ArgumentConflict, "{layout}");
            assert!(
                err.to_string()
                    .contains("--ring-width only applies to --layout rings or rings-in"),
                "{err}"
            );
        }
    }

    #[test]
    fn quick_flag() {
        assert!(
            parse(&["film.mkv", "-o", "out.png", "--quick"])
                .unwrap()
                .quick
        );
    }

    #[test]
    fn quiet_has_a_short_and_a_long_form() {
        assert!(parse(&["film.mkv", "-o", "out.png", "-q"]).unwrap().quiet);
        assert!(
            parse(&["film.mkv", "-o", "out.png", "--quiet"])
                .unwrap()
                .quiet
        );
    }

    #[test]
    fn input_and_output_are_required() {
        assert!(parse(&[]).is_err());
        assert!(parse(&["film.mkv"]).is_err());
        assert!(parse(&["-o", "out.png"]).is_err());
    }

    #[test]
    fn sizes_must_be_in_range() {
        for bad in ["0", "32769", "-5", "wide"] {
            assert!(
                parse(&["f", "-o", "o.png", "--width", bad]).is_err(),
                "{bad}"
            );
            assert!(
                parse(&["f", "-o", "o.png", "--height", bad]).is_err(),
                "{bad}"
            );
        }
        assert!(parse(&["f", "-o", "o.png", "--width", "32768"]).is_ok());
    }

    #[test]
    fn total_size_is_checked_right_after_parsing() {
        let err = parse(&["f", "-o", "o.png", "--width", "20000", "--height", "6000"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ValueValidation);
        assert_eq!(err.exit_code(), 2_i32);
        let message = err.to_string();
        assert!(message.contains("20000×6000"), "{message}");
        assert!(message.contains("at most 100000000 pixels"), "{message}");

        // Exactly at the limit is fine; one row more is not.
        assert!(parse(&["f", "-o", "o.png", "--width", "10000", "--height", "10000"]).is_ok());
        assert!(parse(&["f", "-o", "o.png", "--width", "32768", "--height", "3051"]).is_ok());
        assert!(parse(&["f", "-o", "o.png", "--width", "32768", "--height", "3052"]).is_err());
    }

    #[test]
    fn help_and_version_are_not_failures() {
        for flag in ["--help", "-V", "--version"] {
            let err = parse(&[flag]).unwrap_err();
            assert_eq!(err.exit_code(), 0_i32, "{flag}");
        }
    }

    /// "a" followed by a byte sequence that is not valid Unicode on this OS.
    #[cfg(unix)]
    fn invalid_unicode() -> OsString {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(vec![b'a', 0xFF])
    }

    /// "a" followed by an unpaired UTF-16 surrogate.
    #[cfg(windows)]
    fn invalid_unicode() -> OsString {
        use std::os::windows::ffi::OsStringExt;
        OsString::from_wide(&[u16::from(b'a'), 0xD800])
    }

    #[test]
    fn paths_need_not_be_unicode() {
        let args = parse_args([
            OsString::from("frameprint-cli"),
            invalid_unicode(),
            OsString::from("-o"),
            {
                let mut output = invalid_unicode();
                output.push(".png");
                output
            },
        ])
        .unwrap();
        assert_eq!(args.input.as_os_str(), invalid_unicode());
        assert_eq!(Format::of(&args.output[0]), Some(Format::Png));
    }

    #[test]
    fn non_unicode_option_values_are_an_error_not_a_panic() {
        let result = parse_args([
            OsString::from("frameprint-cli"),
            OsString::from("film.mkv"),
            OsString::from("-o"),
            OsString::from("out.png"),
            OsString::from("--width"),
            invalid_unicode(),
        ]);
        assert!(result.is_err());
    }

    #[test]
    fn progress_steps() {
        let step = |done, expected| {
            tenths(Progress {
                frames_done: done,
                frames_expected: expected,
            })
        };
        assert_eq!(step(0, 100), 0);
        assert_eq!(step(19, 100), 1);
        assert_eq!(step(100, 100), 10);
        assert_eq!(step(120, 100), 10);
        assert_eq!(step(5, 0), 10);
    }

    #[test]
    fn run_reports_a_missing_ffmpeg() {
        let dir = tempfile::TempDir::new().unwrap();
        let args = Args {
            input: dir.path().join("film.mkv"),
            output: vec![dir.path().join("out.png")],
            layout: Layout::Strip,
            hole: None,
            ring_width: None,
            turns: None,
            row_length: None,
            size: None,
            width: Some(8),
            height: Some(2),
            stripes: None,
            dpi: None,
            quick: false,
            ffmpeg: Some(dir.path().join("no-ffmpeg")),
            ffprobe: Some(dir.path().join("no-ffprobe")),
            method: Method::Average,
            k: None,
            vibrance: None,
            crop: CropMode::Auto,
            start: None,
            end: None,
            quiet: false,
            verbose: 0,
        };
        let mut log = Vec::new();
        let err = run(&args, &mut log).unwrap_err();
        assert!(format!("{err:#}").contains("ffmpeg was set to"), "{err:#}");
        assert!(!args.output[0].exists());
    }
}

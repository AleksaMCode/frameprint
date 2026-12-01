//! `frameprint-cli`: turns a video into a movie barcode PNG.

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::error::ErrorKind;
use clap::{CommandFactory, Parser};
use frameprint_core::barcode::{self, CropMode, Method, Options, Tools};
use frameprint_core::dominant;
use frameprint_core::ffmpeg::{Search, Tool};
use frameprint_core::render;
use frameprint_core::video::Progress;

/// Turns a video into a movie barcode: every slice of time becomes one
/// stripe, coloured with the average or the dominant colour of its frames.
#[derive(Debug, Parser)]
#[command(name = "frameprint-cli", bin_name = "frameprint-cli", version)]
struct Args {
    /// Video file to read.
    input: PathBuf,

    /// PNG file to write.
    #[arg(short, long, value_name = "PNG")]
    output: PathBuf,

    /// Image width in pixels; also the number of stripes.
    #[arg(long, default_value_t = 1920, value_parser = side())]
    width: u32,

    /// Image height in pixels.
    #[arg(long, default_value_t = 1080, value_parser = side())]
    height: u32,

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

    /// Don't print progress. Errors and the final summary are still printed.
    #[arg(short, long)]
    quiet: bool,
}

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
fn parse_args(
    args: impl IntoIterator<Item = impl Into<OsString> + Clone>,
) -> Result<Args, clap::Error> {
    let parsed = Args::try_parse_from(args)?;
    render::check_size(parsed.width, parsed.height)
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

impl Args {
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

/// Makes the barcode and returns a one-line summary. Progress goes to `log`
/// unless `--quiet` was given.
fn run(args: &Args, log: &mut impl Write) -> Result<String> {
    let locate = |tool: Tool, explicit: &Option<PathBuf>| {
        Search::from_environment(tool, explicit.clone()).locate(tool)
    };
    let tools = Tools {
        ffmpeg: locate(Tool::Ffmpeg, &args.ffmpeg)?,
        ffprobe: locate(Tool::Ffprobe, &args.ffprobe)?,
    };

    let mut shown = 0;
    let options = Options {
        crop: args.crop,
        method: args.method,
        dominant: args.dominant_settings(),
        ..Options::new(args.width)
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

    let image = render::strip(&barcode.colours, args.width, args.height)?;
    image.save_png(&args.output)?;
    let crop = barcode
        .crop
        .map_or_else(|| "no crop".to_owned(), |crop| format!("crop {crop}"));
    Ok(format!(
        "Wrote {} ({}x{}, {} stripes, {crop})",
        args.output.display(),
        args.width,
        args.height,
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
    fn defaults_are_hd() {
        let args = parse(&["film.mkv", "-o", "out.png"]).unwrap();
        assert_eq!(args.input, PathBuf::from("film.mkv"));
        assert_eq!(args.output, PathBuf::from("out.png"));
        assert_eq!((args.width, args.height), (1920, 1080));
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
        assert_eq!((args.width, args.height), (3840, 200));
        assert_eq!(args.ffmpeg, Some(PathBuf::from("/opt/ffmpeg")));
        assert_eq!(args.ffprobe, Some(PathBuf::from("/opt/ffprobe")));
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
            assert!(parse(&["f", "-o", "o", "--width", bad]).is_err(), "{bad}");
            assert!(parse(&["f", "-o", "o", "--height", bad]).is_err(), "{bad}");
        }
        assert!(parse(&["f", "-o", "o", "--width", "32768"]).is_ok());
    }

    #[test]
    fn total_size_is_checked_right_after_parsing() {
        let err = parse(&["f", "-o", "o", "--width", "20000", "--height", "6000"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ValueValidation);
        assert_eq!(err.exit_code(), 2_i32);
        let message = err.to_string();
        assert!(message.contains("20000×6000"), "{message}");
        assert!(message.contains("at most 100000000 pixels"), "{message}");

        // Exactly at the limit is fine; one row more is not.
        assert!(parse(&["f", "-o", "o", "--width", "10000", "--height", "10000"]).is_ok());
        assert!(parse(&["f", "-o", "o", "--width", "32768", "--height", "3051"]).is_ok());
        assert!(parse(&["f", "-o", "o", "--width", "32768", "--height", "3052"]).is_err());
    }

    #[test]
    fn help_and_version_are_not_failures() {
        for flag in ["--help", "--version"] {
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
            invalid_unicode(),
        ])
        .unwrap();
        assert_eq!(args.input.as_os_str(), invalid_unicode());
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
            output: dir.path().join("out.png"),
            width: 8,
            height: 2,
            ffmpeg: Some(dir.path().join("no-ffmpeg")),
            ffprobe: Some(dir.path().join("no-ffprobe")),
            method: Method::Average,
            k: None,
            vibrance: None,
            crop: CropMode::Auto,
            quiet: false,
        };
        let mut log = Vec::new();
        let err = run(&args, &mut log).unwrap_err();
        assert!(format!("{err:#}").contains("ffmpeg was set to"), "{err:#}");
        assert!(!args.output.exists());
    }
}

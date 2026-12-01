//! `frameprint-cli`: command-line front end for frameprint.
//!
//! Currently supports `--help` and `--version`.

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    match to_strings(std::env::args_os().skip(1)).and_then(|args| run(&args)) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!("{}", usage());
            ExitCode::FAILURE
        }
    }
}

/// Converts raw arguments to strings, rejecting any that are not valid Unicode
/// instead of panicking like `std::env::args()` does.
fn to_strings(args: impl IntoIterator<Item = OsString>) -> Result<Vec<String>, String> {
    args.into_iter()
        .map(|arg| {
            arg.into_string()
                .map_err(|raw| format!("argument {:?} is not valid Unicode", raw.to_string_lossy()))
        })
        .collect()
}

/// Handles the arguments and returns the text to print, or an error message.
fn run(args: &[String]) -> Result<String, String> {
    match args {
        [] => Ok(usage()),
        [flag] if flag == "-h" || flag == "--help" => Ok(usage()),
        [flag] if flag == "-V" || flag == "--version" => Ok(version()),
        [other, ..] => Err(format!("unknown argument {other:?}")),
    }
}

fn version() -> String {
    format!("frameprint-cli {}", frameprint_core::VERSION)
}

fn usage() -> String {
    "Usage: frameprint-cli [--help | --version]\n\
     \n\
     Rendering is not implemented yet."
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn no_arguments_prints_usage() {
        assert_eq!(run(&args(&[])), Ok(usage()));
    }

    #[test]
    fn help_flags_print_usage() {
        assert_eq!(run(&args(&["--help"])), Ok(usage()));
        assert_eq!(run(&args(&["-h"])), Ok(usage()));
    }

    #[test]
    fn version_flags_print_core_version() {
        let expected = format!("frameprint-cli {}", frameprint_core::VERSION);
        assert_eq!(run(&args(&["--version"])), Ok(expected.clone()));
        assert_eq!(run(&args(&["-V"])), Ok(expected));
    }

    #[test]
    fn unknown_argument_is_an_error() {
        let err = run(&args(&["--bogus"])).unwrap_err();
        assert!(err.contains("--bogus"), "{err}");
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
    fn valid_arguments_convert_unchanged() {
        let raw = vec![OsString::from("--version"), OsString::from("ünïcödé")];
        assert_eq!(to_strings(raw), Ok(args(&["--version", "ünïcödé"])));
    }

    #[test]
    fn no_arguments_convert_to_empty() {
        assert_eq!(to_strings(Vec::new()), Ok(Vec::new()));
    }

    #[test]
    fn non_unicode_argument_is_an_error_not_a_panic() {
        let raw = vec![OsString::from("--version"), invalid_unicode()];
        let err = to_strings(raw).unwrap_err();
        assert_eq!(err, "argument \"a\u{FFFD}\" is not valid Unicode");
    }
}

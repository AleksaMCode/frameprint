//! `frameprint-cli`: command-line front end for frameprint.
//!
//! Currently supports `--help` and `--version`.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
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
}

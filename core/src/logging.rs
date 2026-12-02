//! What the CLI and the app share about logging.
//!
//! The library only records what it does, with the [`log`] crate's macros;
//! the program using it decides where the lines go and how many of them.
//! It logs at these levels:
//!
//! - `info`: each render (what is read, the crop, how it ended) and each
//!   saved file.
//! - `debug`: the FFmpeg commands run, the video's size and frame rate, and
//!   where FFmpeg was found.

use log::LevelFilter;

/// The environment variable that sets how much is logged: `off`, `error`,
/// `warn`, `info`, `debug` or `trace`.
pub const LEVEL_VAR: &str = "FRAMEPRINT_LOG";

/// The target this library logs under, for filtering by source.
pub const TARGET: &str = "frameprint_core";

/// The level named by `value` (any case, surrounding spaces ignored), or
/// `default` when it is missing or names no level.
pub fn level(value: Option<&str>, default: LevelFilter) -> LevelFilter {
    value
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(default)
}

/// The level set by [`LEVEL_VAR`], or `default`.
pub fn level_from_environment(default: LevelFilter) -> LevelFilter {
    level(std::env::var(LEVEL_VAR).ok().as_deref(), default)
}

/// `text` with the home folder written as `~`, so a log that is shared, for
/// example in a bug report, does not give away the user's account name.
pub fn hide_home(text: &str) -> String {
    crate::about::shorten_home_in(text, std::env::home_dir().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_read_in_any_case() {
        let level = |value| level(value, LevelFilter::Info);
        assert_eq!(level(Some("debug")), LevelFilter::Debug);
        assert_eq!(level(Some(" TRACE ")), LevelFilter::Trace);
        assert_eq!(level(Some("Warn")), LevelFilter::Warn);
        assert_eq!(level(Some("off")), LevelFilter::Off);
        for unknown in [Some(""), Some("loud"), Some("3"), None] {
            assert_eq!(level(unknown), LevelFilter::Info, "{unknown:?}");
        }
    }

    #[test]
    fn the_home_folder_is_hidden() {
        let Some(home) = std::env::home_dir() else {
            return;
        };
        let line = format!("reading {}", home.join("film.mkv").display());
        let hidden = hide_home(&line);
        assert!(!hidden.contains(&home.display().to_string()), "{hidden}");
        assert!(hidden.starts_with("reading ~"), "{hidden}");
        assert_eq!(hide_home("no paths here"), "no paths here");
    }

    #[test]
    fn the_target_is_this_crate() {
        assert_eq!(Some(TARGET), module_path!().split("::").next());
    }
}

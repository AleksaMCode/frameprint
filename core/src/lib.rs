//! frameprint core library.
//!
//! Turns a video into a movie barcode: every slice of time becomes one
//! coloured stripe. All the real logic (colour maths, chunking, k-means,
//! layouts, FFmpeg handling) lives here so the CLI and the desktop app stay
//! thin.

// Core-only lints: every public item is documented, and a library returns
// data instead of printing (the CLI and xtask may print).
#![warn(missing_docs)]
#![warn(clippy::print_stdout, clippy::print_stderr)]

pub mod about;
pub mod barcode;
pub mod colour;
pub mod dominant;
pub mod ffmpeg;
pub mod json;
pub mod logging;
pub mod metadata;
pub mod output;
pub mod render;
pub mod svg;
pub mod trim;
pub mod video;

/// Version of the frameprint core library, as set in `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_semver_like() {
        let parts: Vec<&str> = VERSION.split('.').collect();
        assert_eq!(parts.len(), 3, "expected MAJOR.MINOR.PATCH, got {VERSION}");
        for part in parts {
            assert!(
                part.parse::<u32>().is_ok(),
                "non-numeric version part {part:?}"
            );
        }
    }
}

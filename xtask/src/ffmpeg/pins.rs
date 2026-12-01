//! The pinned FFmpeg builds in `xtask/ffmpeg.toml`.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::archive::ArchiveKind;

/// Where BtbN publishes its builds.
const DOWNLOAD_BASE: &str = "https://github.com/BtbN/FFmpeg-Builds/releases/download";

/// All pinned builds from one release.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pins {
    /// Release tag, e.g. `autobuild-2026-11-30-12-45`.
    pub release: String,
    /// FFmpeg version in that release, e.g. `n9.1-7-gb19b76de55`.
    pub version: String,
    /// One build per target triple.
    #[serde(rename = "target", default)]
    pub targets: Vec<Build>,
}

/// The build for one target.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    /// Rust target triple, e.g. `x86_64-pc-windows-msvc`.
    pub triple: String,
    /// Release asset file name.
    pub asset: String,
    /// Expected SHA-256 of the asset, lowercase hex.
    pub sha256: String,
}

impl Build {
    /// Archive format, known from the file name (checked when loading).
    pub fn kind(&self) -> ArchiveKind {
        ArchiveKind::from_file_name(&self.asset).unwrap_or(ArchiveKind::Zip)
    }
}

impl Pins {
    /// Reads and validates the pins file.
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("invalid {}", path.display()))
    }

    /// Parses and validates pins from TOML text.
    pub fn parse(text: &str) -> Result<Self> {
        let pins: Self = toml::from_str(text)?;
        if pins.release.trim().is_empty() || pins.version.trim().is_empty() {
            bail!("release and version must not be empty");
        }
        if pins.targets.is_empty() {
            bail!("no [[target]] entries");
        }
        let mut triples = BTreeSet::new();
        for build in &pins.targets {
            if !triples.insert(build.triple.as_str()) {
                bail!("target {} is listed more than once", build.triple);
            }
            if ArchiveKind::from_file_name(&build.asset).is_none() {
                bail!(
                    "asset {} for {} must end in .zip or .tar.xz",
                    build.asset,
                    build.triple
                );
            }
            if build.asset.contains(['/', '\\']) {
                bail!("asset {} must be a plain file name", build.asset);
            }
            let hex = build.sha256.as_bytes();
            if hex.len() != 64 || !hex.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                bail!(
                    "sha256 for {} must be 64 lowercase hex characters",
                    build.triple
                );
            }
        }
        Ok(pins)
    }

    /// The build for `triple`.
    pub fn for_triple(&self, triple: &str) -> Result<&Build> {
        self.targets
            .iter()
            .find(|build| build.triple == triple)
            .with_context(|| {
                let supported: Vec<&str> = self.targets.iter().map(|b| b.triple.as_str()).collect();
                format!(
                    "no pinned FFmpeg build for {triple}; supported: {}",
                    supported.join(", ")
                )
            })
    }

    /// Download URL of a build's asset.
    pub fn url(&self, build: &Build) -> String {
        format!("{DOWNLOAD_BASE}/{}/{}", self.release, build.asset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "b6542fbb6d391bab3c52f77210e2403b3804b90241c3099f8497d8f4ca772536";

    fn pins_with(target: &str) -> String {
        format!("release = \"r1\"\nversion = \"v1\"\n{target}")
    }

    fn target(triple: &str, asset: &str, sha: &str) -> String {
        format!("[[target]]\ntriple = \"{triple}\"\nasset = \"{asset}\"\nsha256 = \"{sha}\"\n")
    }

    fn parse_err(text: &str) -> String {
        format!("{:#}", Pins::parse(text).unwrap_err())
    }

    #[test]
    fn real_pins_file_is_valid_and_covers_supported_platforms() {
        let pins = Pins::parse(include_str!("../../ffmpeg.toml")).unwrap();
        assert!(pins.release.starts_with("autobuild-"), "{}", pins.release);
        for triple in [
            "x86_64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
        ] {
            let build = pins.for_triple(triple).unwrap();
            assert!(build.asset.contains(&pins.version), "{}", build.asset);
            assert!(build.asset.contains("-lgpl"), "{}", build.asset);
            assert!(!build.asset.contains("shared"), "{}", build.asset);
        }
    }

    #[test]
    fn parses_a_valid_file() {
        let text = pins_with(&target("t-windows", "a.zip", SHA));
        let pins = Pins::parse(&text).unwrap();
        assert_eq!(pins.release, "r1");
        assert_eq!(pins.version, "v1");
        let build = pins.for_triple("t-windows").unwrap();
        assert_eq!(build.asset, "a.zip");
        assert_eq!(build.kind(), ArchiveKind::Zip);
        assert_eq!(
            pins.url(build),
            "https://github.com/BtbN/FFmpeg-Builds/releases/download/r1/a.zip"
        );
    }

    #[test]
    fn archive_kind_comes_from_the_asset_name() {
        let text = pins_with(&target("t", "a.tar.xz", SHA));
        let pins = Pins::parse(&text).unwrap();
        assert_eq!(pins.targets[0].kind(), ArchiveKind::TarXz);
    }

    #[test]
    fn unknown_triple_lists_supported_ones() {
        let text = pins_with(&(target("a", "a.zip", SHA) + &target("b", "b.zip", SHA)));
        let pins = Pins::parse(&text).unwrap();
        let err = format!("{:#}", pins.for_triple("c").unwrap_err());
        assert_eq!(err, "no pinned FFmpeg build for c; supported: a, b");
    }

    #[test]
    fn rejects_invalid_files() {
        let cases = [
            (pins_with(""), "no [[target]] entries"),
            (
                "release = \"\"\nversion = \"v\"\n".to_owned() + &target("t", "a.zip", SHA),
                "must not be empty",
            ),
            (
                pins_with(&(target("t", "a.zip", SHA) + &target("t", "b.zip", SHA))),
                "listed more than once",
            ),
            (
                pins_with(&target("t", "a.7z", SHA)),
                "must end in .zip or .tar.xz",
            ),
            (pins_with(&target("t", "../a.zip", SHA)), "plain file name"),
            (pins_with(&target("t", "a.zip", "abc")), "64 lowercase hex"),
            (
                pins_with(&target("t", "a.zip", &SHA.to_uppercase())),
                "64 lowercase hex",
            ),
            (pins_with("extra = 1\n"), "unknown field"),
        ];
        for (text, expected) in cases {
            let err = parse_err(&text);
            assert!(err.contains(expected), "expected {expected:?} in {err:?}");
        }
    }

    #[test]
    fn load_reports_missing_and_invalid_files() {
        let dir = tempfile::TempDir::new().unwrap();
        let missing = dir.path().join("missing.toml");
        let err = format!("{:#}", Pins::load(&missing).unwrap_err());
        assert!(err.starts_with("could not read"), "{err}");

        let bad = dir.path().join("bad.toml");
        std::fs::write(&bad, "release = 1").unwrap();
        let err = format!("{:#}", Pins::load(&bad).unwrap_err());
        assert!(err.starts_with("invalid"), "{err}");

        let good = dir.path().join("good.toml");
        std::fs::write(&good, pins_with(&target("t", "a.zip", SHA))).unwrap();
        assert_eq!(Pins::load(&good).unwrap().targets.len(), 1);
    }
}

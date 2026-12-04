//! `cargo xtask ffmpeg-sources`: downloads what the FFmpeg source mirror
//! release holds into `release/ffmpeg-<version>/`: the pinned builds (their
//! SHA-256 checked), FFmpeg's source at the pinned commit, and the
//! BtbN/FFmpeg-Builds scripts at the pinned release, which name every library
//! compiled into the builds and its version.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::ffmpeg::pins::Pins;
use crate::ffmpeg::{Opener, PINS_FILE, checksum, under};

use super::archive;
use super::licences::{mirror_tag, mirror_url};

/// Downloads larger than this are refused.
const MAX_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// One file to download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    /// Where it comes from.
    pub url: String,
    /// Its name in the mirror.
    pub name: String,
    /// Its SHA-256, when it is pinned.
    pub sha256: Option<String>,
}

/// Everything the mirror holds.
///
/// # Errors
///
/// When the pinned version names no commit or release tag.
pub fn downloads(pins: &Pins) -> Result<Vec<Download>> {
    let mut list: Vec<Download> = pins
        .targets
        .iter()
        .map(|build| Download {
            url: pins.url(build),
            name: build.asset.clone(),
            sha256: Some(build.sha256.clone()),
        })
        .collect();
    list.push(Download {
        url: ffmpeg_source_url(&pins.version)?,
        name: format!("ffmpeg-{}-source.tar.gz", pins.version),
        sha256: None,
    });
    list.push(Download {
        url: format!(
            "https://github.com/BtbN/FFmpeg-Builds/archive/refs/tags/{}.tar.gz",
            pins.release
        ),
        name: format!("FFmpeg-Builds-{}.tar.gz", pins.release),
        sha256: None,
    });
    Ok(list)
}

/// The source archive of FFmpeg `version`: the commit a git build names
/// (`n9.1-7-gb19b76de55`), else the release tag (`n9.1`).
///
/// # Errors
///
/// When `version` names neither.
pub fn ffmpeg_source_url(version: &str) -> Result<String> {
    let base = "https://github.com/FFmpeg/FFmpeg/archive";
    let commit = version.split('-').skip(1).find_map(|part| {
        let hash = part.strip_prefix('g')?;
        (hash.len() >= 7 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hash)
    });
    if let Some(hash) = commit {
        return Ok(format!("{base}/{hash}.tar.gz"));
    }
    let release = version.strip_prefix('n').unwrap_or(version);
    if !release.is_empty()
        && release
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Ok(format!("{base}/refs/tags/n{release}.tar.gz"));
    }
    bail!("cannot tell FFmpeg's source from the version {version:?}")
}

/// What the mirror's README says.
pub fn readme(pins: &Pins) -> String {
    format!(
        "FFmpeg {version} as shipped with frameprint\n\
         \n\
         frameprint ships static LGPL builds of FFmpeg from BtbN/FFmpeg-Builds,\n\
         release {release}. This release keeps a copy of:\n\
         \n\
         - the builds themselves (ffmpeg-*-lgpl-*.zip / .tar.xz),\n\
         - FFmpeg's source code at that version (ffmpeg-{version}-source.tar.gz),\n\
         - the scripts the builds were made with (FFmpeg-Builds-{release}.tar.gz),\n  \
           which name every library compiled into FFmpeg and its version.\n\
         \n\
         SHA256SUMS lists the files' checksums.\n\
         Tag: {tag}\n\
         Page: {url}\n",
        version = pins.version,
        release = pins.release,
        tag = mirror_tag(pins),
        url = mirror_url(pins),
    )
}

/// Downloads the mirror's files for the workspace at `root` with `open`.
/// A pinned file already there and still matching its pin is kept without
/// asking for it again, so a build that has since gone from its release
/// page does not stop the run; any other file is downloaded.
///
/// # Errors
///
/// When a download fails or is larger than 2 GiB, a pinned checksum does not
/// match, or a file already there cannot be read.
pub fn run_with(root: &Path, open: &mut Opener<'_>) -> Result<PathBuf> {
    run_limited(root, open, MAX_DOWNLOAD_BYTES)
}

/// [`run_with`], with downloads of at most `limit` bytes.
fn run_limited(root: &Path, open: &mut Opener<'_>, limit: u64) -> Result<PathBuf> {
    let pins = Pins::load(&under(root, PINS_FILE))?;
    let dest = under(root, &["release", &mirror_tag(&pins)]);
    fs::create_dir_all(&dest).with_context(|| format!("could not create {}", dest.display()))?;
    for download in downloads(&pins)? {
        let path = dest.join(&download.name);
        if let Some(sha256) = &download.sha256
            && checksum::file_matches(&path, sha256)?
        {
            println!("Keeping {}, which matches its pin", download.name);
            continue;
        }
        println!("Downloading {}", download.url);
        let reader = open(&download.url)?;
        match &download.sha256 {
            // Cut off at the limit, a build cannot match its pin.
            Some(sha256) => {
                checksum::save_verified(reader.take(limit), &path, sha256)?;
            }
            None => save(reader, &path, limit)?,
        }
    }
    fs::write(dest.join("README.txt"), readme(&pins))?;
    archive::write_checksums(&dest)?;
    println!("The FFmpeg source mirror is in {}", dest.display());
    Ok(dest)
}

/// Saves `reader` at `path` if it holds at most `limit` bytes. A larger or
/// failed download is an error and leaves no file behind, so no cut-off copy
/// can be listed in `SHA256SUMS`.
fn save(reader: impl Read, path: &Path, limit: u64) -> Result<()> {
    let result = save_at_most(reader, path, limit);
    if result.is_err() {
        // Best effort: the error matters more than a failed cleanup.
        let _ = fs::remove_file(path);
    }
    result
}

fn save_at_most(reader: impl Read, path: &Path, limit: u64) -> Result<()> {
    let mut file =
        File::create(path).with_context(|| format!("could not create {}", path.display()))?;
    // One byte past the limit tells a larger download from one that ends
    // exactly there.
    let copied = io::copy(&mut reader.take(limit.saturating_add(1)), &mut file)
        .with_context(|| format!("could not write {}", path.display()))?;
    if copied > limit {
        bail!(
            "{} is larger than {limit} bytes; not keeping a cut-off copy",
            path.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::Cursor;
    use tempfile::TempDir;

    fn pins_text(sha: &str) -> String {
        format!(
            r#"
release = "autobuild-2026-11-30-12-45"
version = "n9.1-7-gb19b76de55"

[[target]]
triple = "x86_64-pc-windows-msvc"
asset = "ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-9.1.zip"
sha256 = "{sha}"
"#
        )
    }

    #[test]
    fn the_mirror_holds_the_builds_the_source_and_the_build_scripts() {
        let sha = "b6542fbb6d391bab3c52f77210e2403b3804b90241c3099f8497d8f4ca772536";
        let pins = Pins::parse(&pins_text(sha)).unwrap();
        assert_eq!(
            downloads(&pins).unwrap(),
            [
                Download {
                    url: "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-9.1.zip".to_owned(),
                    name: "ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-9.1.zip".to_owned(),
                    sha256: Some(sha.to_owned()),
                },
                Download {
                    url: "https://github.com/FFmpeg/FFmpeg/archive/b19b76de55.tar.gz".to_owned(),
                    name: "ffmpeg-n9.1-7-gb19b76de55-source.tar.gz".to_owned(),
                    sha256: None,
                },
                Download {
                    url: "https://github.com/BtbN/FFmpeg-Builds/archive/refs/tags/autobuild-2026-11-30-12-45.tar.gz".to_owned(),
                    name: "FFmpeg-Builds-autobuild-2026-11-30-12-45.tar.gz".to_owned(),
                    sha256: None,
                },
            ]
        );
    }

    #[test]
    fn the_source_is_found_from_a_commit_or_a_release() {
        assert_eq!(
            ffmpeg_source_url("n9.1-7-gb19b76de55").unwrap(),
            "https://github.com/FFmpeg/FFmpeg/archive/b19b76de55.tar.gz"
        );
        assert_eq!(
            ffmpeg_source_url("n9.1").unwrap(),
            "https://github.com/FFmpeg/FFmpeg/archive/refs/tags/n9.1.tar.gz"
        );
        assert_eq!(
            ffmpeg_source_url("9.1").unwrap(),
            "https://github.com/FFmpeg/FFmpeg/archive/refs/tags/n9.1.tar.gz"
        );
        assert!(ffmpeg_source_url("N-12345-gxyz").is_err());
        assert!(ffmpeg_source_url("").is_err());
    }

    #[test]
    fn the_readme_names_the_version_and_the_page() {
        let pins = Pins::parse(&pins_text(&"0".repeat(64))).unwrap();
        let text = readme(&pins);
        assert!(text.starts_with("FFmpeg n9.1-7-gb19b76de55 as shipped with frameprint\n"));
        assert!(text.contains(
            "https://github.com/AleksaMCode/frameprint/releases/tag/ffmpeg-n9.1-7-gb19b76de55"
        ));
    }

    /// A workspace with only a pins file whose build is `build`.
    fn workspace(build: &[u8]) -> TempDir {
        let root = TempDir::new().unwrap();
        let sha = hex::encode(Sha256::digest(build));
        let pins = under(root.path(), PINS_FILE);
        fs::create_dir_all(pins.parent().unwrap()).unwrap();
        fs::write(pins, pins_text(&sha)).unwrap();
        root
    }

    #[test]
    fn running_downloads_every_file_and_writes_checksums() {
        let root = workspace(b"build");
        let mut asked = Vec::new();
        let mut open = |url: &str| -> Result<Box<dyn Read>> {
            asked.push(url.to_owned());
            let body: &[u8] = if url.contains("/releases/download/") {
                b"build"
            } else {
                b"source"
            };
            Ok(Box::new(Cursor::new(body)))
        };
        let dest = run_with(root.path(), &mut open).unwrap();
        assert_eq!(asked.len(), 3);
        assert!(dest.ends_with(Path::new("release").join("ffmpeg-n9.1-7-gb19b76de55")));
        let mut names: Vec<String> = fs::read_dir(&dest)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "FFmpeg-Builds-autobuild-2026-11-30-12-45.tar.gz",
                "README.txt",
                "SHA256SUMS",
                "ffmpeg-n9.1-7-gb19b76de55-source.tar.gz",
                "ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-9.1.zip",
            ]
        );
        let sums = fs::read_to_string(dest.join("SHA256SUMS")).unwrap();
        assert_eq!(sums.lines().count(), 4);
        assert!(sums.contains("  README.txt\n"));
    }

    #[test]
    fn a_pinned_build_already_there_is_kept_without_asking_for_it() {
        let root = workspace(b"build");
        let dest = under(root.path(), &["release", "ffmpeg-n9.1-7-gb19b76de55"]);
        fs::create_dir_all(&dest).unwrap();
        let build = dest.join("ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-9.1.zip");
        fs::write(&build, b"build").unwrap();
        // The build's page is gone; the source archives are still there.
        let mut asked = Vec::new();
        let mut open = |url: &str| -> Result<Box<dyn Read>> {
            asked.push(url.to_owned());
            if url.contains("/releases/download/") {
                bail!("404 for {url}");
            }
            Ok(Box::new(Cursor::new(b"source")))
        };
        run_with(root.path(), &mut open).unwrap();
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert!(asked.iter().all(|url| !url.contains("/releases/download/")));
        assert_eq!(fs::read(&build).unwrap(), b"build");
        let sums = fs::read_to_string(dest.join("SHA256SUMS")).unwrap();
        assert!(sums.contains("  ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-9.1.zip\n"));

        // A changed copy is downloaded again, and then must match.
        fs::write(&build, b"tampered").unwrap();
        let mut open = |_: &str| -> Result<Box<dyn Read>> { Ok(Box::new(Cursor::new(b"build"))) };
        run_with(root.path(), &mut open).unwrap();
        assert_eq!(fs::read(&build).unwrap(), b"build");
    }

    #[test]
    fn a_build_that_does_not_match_its_pin_stops_the_run() {
        let root = workspace(b"build");
        let mut open = |_: &str| -> Result<Box<dyn Read>> { Ok(Box::new(Cursor::new(b"other"))) };
        let err = run_with(root.path(), &mut open).unwrap_err();
        assert!(err.to_string().contains("checksum mismatch"), "{err}");
    }

    #[test]
    fn a_source_larger_than_the_limit_stops_the_run_and_is_not_kept() {
        // The sources are "source", 6 bytes: at the limit they are kept.
        let root = workspace(b"build");
        let body = |source: &'static [u8]| {
            move |url: &str| -> Result<Box<dyn Read>> {
                let body: &[u8] = if url.contains("/releases/download/") {
                    b"build"
                } else {
                    source
                };
                Ok(Box::new(Cursor::new(body)))
            }
        };
        let dest = run_limited(root.path(), &mut body(b"source"), 6).unwrap();
        let source = dest.join("ffmpeg-n9.1-7-gb19b76de55-source.tar.gz");
        assert_eq!(fs::read(&source).unwrap(), b"source");
        fs::remove_file(dest.join("SHA256SUMS")).unwrap();

        // One byte more is refused, not cut off, and nothing is listed.
        let err = run_limited(root.path(), &mut body(b"source!"), 6).unwrap_err();
        assert!(err.to_string().contains("larger than 6 bytes"), "{err:#}");
        assert!(!source.exists(), "the cut-off copy is removed");
        assert!(!dest.join("SHA256SUMS").exists());
    }

    #[test]
    fn a_failed_download_stops_the_run() {
        let root = workspace(b"build");
        let mut open = |_: &str| -> Result<Box<dyn Read>> { bail!("offline") };
        assert_eq!(
            run_with(root.path(), &mut open).unwrap_err().to_string(),
            "offline"
        );
    }
}

//! The licence files shipped with the app and the CLI: the third-party list
//! (Rust crates from cargo-about, JavaScript packages from Vite) and the
//! FFmpeg notice.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use anyhow::{Context, Result, bail};
use frameprint_core::about::{self, Ffmpeg};
use serde::Deserialize;

use crate::ffmpeg::pins::Pins;

/// The only FFmpeg licence whose text `licenses/` holds.
const SHIPPED_FFMPEG_LICENCE: &str = "LGPL 3.0 or later";

/// Lines in the files are wrapped to this width where frameprint writes them.
const WIDTH: usize = 78;

/// One licence text and who uses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Licence {
    /// Its name and SPDX id, e.g. `Apache License 2.0 (Apache-2.0)`.
    pub title: String,
    /// Its full text, as the crates ship it (with their copyright lines).
    pub text: String,
    /// The crates under it, as `name version`, sorted.
    pub users: BTreeSet<String>,
}

#[derive(Debug, Deserialize)]
struct AboutOutput {
    licenses: Vec<AboutLicence>,
}

#[derive(Debug, Deserialize)]
struct AboutLicence {
    name: String,
    id: String,
    text: String,
    used_by: Vec<UsedBy>,
}

#[derive(Debug, Deserialize)]
struct UsedBy {
    #[serde(rename = "crate")]
    krate: Crate,
}

#[derive(Debug, Deserialize)]
struct Crate {
    name: String,
    version: String,
}

/// A JavaScript package bundled into the window, as Vite lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NpmPackage {
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: String,
    /// Its SPDX licence expression, if it gives one.
    pub identifier: Option<String>,
    /// Its licence file, if it has one.
    pub text: Option<String>,
}

/// Reads the licences from cargo-about's JSON output (`--format json`),
/// leaving out frameprint's own crates. Licences with the same name and
/// text are merged.
///
/// # Errors
///
/// When `outputs` are not cargo-about's JSON.
pub fn rust_licences(outputs: &[&str]) -> Result<Vec<Licence>> {
    let mut merged: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for output in outputs {
        let parsed: AboutOutput =
            serde_json::from_str(output).context("could not read cargo-about's output")?;
        for licence in parsed.licenses {
            let users: BTreeSet<String> = licence
                .used_by
                .into_iter()
                .map(|used| used.krate)
                .filter(|krate| !krate.name.starts_with("frameprint"))
                .map(|krate| format!("{} {}", krate.name, krate.version))
                .collect();
            if users.is_empty() {
                continue;
            }
            let title = format!("{} ({})", licence.name, licence.id);
            merged
                .entry((title, licence.text.trim().to_owned()))
                .or_default()
                .extend(users);
        }
    }
    Ok(merged
        .into_iter()
        .map(|((title, text), users)| Licence { title, text, users })
        .collect())
}

/// Reads Vite's licence list (`build.license` with a `.json` file name).
///
/// # Errors
///
/// When `json` is not that list.
pub fn npm_packages(json: &str) -> Result<Vec<NpmPackage>> {
    serde_json::from_str(json).context("could not read Vite's licence list")
}

/// The third-party licence file: every Rust licence once with the crates
/// under it, then every JavaScript package with its licence.
pub fn third_party(version: &str, rust: &[Licence], npm: &[NpmPackage]) -> String {
    let mut out = String::new();
    heading(
        &mut out,
        &format!("Third-party licences for frameprint {version}"),
        '=',
    );
    let what = if npm.is_empty() {
        "the Rust crates listed below"
    } else {
        "the Rust crates and JavaScript packages listed below"
    };
    paragraph(
        &mut out,
        &format!(
            "frameprint is built with {what}. Each licence is given once, \
             followed by the crates it covers. FFmpeg, which frameprint runs \
             as a separate program, is described in FFmpeg.txt."
        ),
    );

    heading(&mut out, "Rust crates", '=');
    for licence in rust {
        heading(&mut out, &licence.title, '-');
        let users: Vec<&str> = licence.users.iter().map(String::as_str).collect();
        paragraph(&mut out, &format!("Used by: {}", users.join(", ")));
        out.push_str(&licence.text);
        out.push_str("\n\n");
    }

    if !npm.is_empty() {
        heading(&mut out, "JavaScript packages", '=');
        for package in npm {
            let identifier = package
                .identifier
                .as_deref()
                .unwrap_or("licence not stated");
            heading(
                &mut out,
                &format!("{} {} ({identifier})", package.name, package.version),
                '-',
            );
            match package.text.as_deref().map(str::trim) {
                Some(text) if !text.is_empty() => {
                    out.push_str(text);
                    out.push_str("\n\n");
                }
                _ => paragraph(&mut out, "The package includes no licence text."),
            }
        }
    }
    out.truncate(out.trim_end().len());
    out.push('\n');
    out
}

/// The FFmpeg notice: which build is shipped, its licence, where its source
/// is, and what it was configured with.
///
/// # Errors
///
/// When the build is not under the licence whose text `licenses/` holds.
pub fn ffmpeg_notice(ffmpeg: &Ffmpeg, configuration: &str, pins: &Pins) -> Result<String> {
    if ffmpeg.licence.name != SHIPPED_FFMPEG_LICENCE {
        bail!(
            "the FFmpeg build is under the {}, but licenses/ only has the text of the {}; \
             add the right licence text and update the notice first",
            ffmpeg.licence.name,
            SHIPPED_FFMPEG_LICENCE
        );
    }
    let mut out = String::new();
    heading(&mut out, "FFmpeg", '=');
    paragraph(
        &mut out,
        &format!(
            "frameprint reads videos with ffmpeg and ffprobe, programs by the \
             FFmpeg developers (https://ffmpeg.org). frameprint runs them as \
             separate programs and does not change them. This is FFmpeg {}, a \
             static build from BtbN/FFmpeg-Builds (release {}), licensed under \
             the {}. Its text is in LGPL-3.0.txt, which adds to the GPL in \
             GPL-3.0.txt.",
            ffmpeg.version, pins.release, ffmpeg.licence.name
        ),
    );
    heading(&mut out, "Source code", '-');
    paragraph(
        &mut out,
        &format!(
            "The source code of this exact FFmpeg version: {}",
            ffmpeg.source_url()
        ),
    );
    paragraph(
        &mut out,
        &format!(
            "A copy of that source, the build scripts it was built with (which \
             name every library below and its version) and the builds frameprint \
             ships: {}",
            mirror_url(pins)
        ),
    );
    heading(&mut out, "Using your own FFmpeg", '-');
    paragraph(
        &mut out,
        "You may replace ffmpeg and ffprobe next to frameprint with your own \
         build of FFmpeg; frameprint uses whatever is there.",
    );
    heading(&mut out, "Built with", '-');
    paragraph(
        &mut out,
        "FFmpeg was configured with the options below. The libraries they          enable are compiled into FFmpeg, each under its own licence:",
    );
    for flag in configuration
        .split_whitespace()
        .filter(|flag| flag.starts_with("--enable-"))
    {
        out.push_str("  ");
        out.push_str(flag);
        out.push('\n');
    }
    Ok(out)
}

/// The frameprint release that mirrors the pinned FFmpeg's source and builds.
pub fn mirror_url(pins: &Pins) -> String {
    format!("{}/releases/tag/{}", about::REPOSITORY, mirror_tag(pins))
}

/// The tag of that release.
pub fn mirror_tag(pins: &Pins) -> String {
    format!("ffmpeg-{}", pins.version)
}

fn heading(out: &mut String, title: &str, underline: char) {
    out.push_str(title);
    out.push('\n');
    out.extend(std::iter::repeat_n(underline, title.chars().count()));
    out.push_str("\n\n");
}

/// Adds `text` wrapped to [`WIDTH`], then a blank line.
fn paragraph(out: &mut String, text: &str) {
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > WIDTH {
            let _ = writeln!(out, "{line}");
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    let _ = writeln!(out, "{line}\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use frameprint_core::ffmpeg::BuildInfo;
    use std::path::PathBuf;

    /// A licence as cargo-about lists it: name, id, text and the crates
    /// (name, version) using it.
    type AboutEntry<'a> = (&'a str, &'a str, &'a str, &'a [(&'a str, &'a str)]);

    fn about_json(entries: &[AboutEntry<'_>]) -> String {
        let licenses: Vec<serde_json::Value> = entries
            .iter()
            .map(|(name, id, text, users)| {
                serde_json::json!({
                    "name": name,
                    "id": id,
                    "first_of_kind": true,
                    "text": text,
                    "source_path": null,
                    "used_by": users
                        .iter()
                        .map(|(n, v)| serde_json::json!({"crate": {"name": n, "version": v}, "path": null}))
                        .collect::<Vec<_>>(),
                })
            })
            .collect();
        serde_json::json!({"overview": [], "licenses": licenses, "crates": []}).to_string()
    }

    fn pins() -> Pins {
        Pins::parse(
            r#"
release = "autobuild-2026-11-30-12-45"
version = "n9.1-7-gb19b76de55"

[[target]]
triple = "x86_64-pc-windows-msvc"
asset = "ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-9.1.zip"
sha256 = "b6542fbb6d391bab3c52f77210e2403b3804b90241c3099f8497d8f4ca772536"
"#,
        )
        .unwrap()
    }

    fn ffmpeg(configuration: &str) -> Ffmpeg {
        Ffmpeg::new(
            PathBuf::from("ffmpeg"),
            &BuildInfo {
                version: "n9.1-7-gb19b76de55-20261130".to_owned(),
                configuration: configuration.to_owned(),
            },
            true,
        )
    }

    #[test]
    fn licences_are_merged_across_programs_without_frameprints_own_crates() {
        let app = about_json(&[
            (
                "MIT License",
                "MIT",
                "MIT text\n",
                &[("serde", "1.0.0"), ("frameprint-core", "1.0.0")],
            ),
            (
                "Apache License 2.0",
                "Apache-2.0",
                "Apache text",
                &[("tauri", "2.13.0")],
            ),
        ]);
        let cli = about_json(&[
            (
                "MIT License",
                "MIT",
                "MIT text",
                &[("clap", "4.6.10"), ("serde", "1.0.0")],
            ),
            (
                "MIT License",
                "MIT",
                "MIT text with another copyright",
                &[("log", "0.4.35")],
            ),
            ("MIT License", "MIT", "ours", &[("frameprint-cli", "1.0.0")]),
        ]);
        let licences = rust_licences(&[&app, &cli]).unwrap();
        let summary: Vec<(&str, &str, Vec<&str>)> = licences
            .iter()
            .map(|l| {
                (
                    l.title.as_str(),
                    l.text.as_str(),
                    l.users.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                (
                    "Apache License 2.0 (Apache-2.0)",
                    "Apache text",
                    vec!["tauri 2.13.0"]
                ),
                (
                    "MIT License (MIT)",
                    "MIT text",
                    vec!["clap 4.6.10", "serde 1.0.0"]
                ),
                (
                    "MIT License (MIT)",
                    "MIT text with another copyright",
                    vec!["log 0.4.35"]
                ),
            ]
        );
    }

    #[test]
    fn output_that_is_not_cargo_abouts_is_an_error() {
        assert!(rust_licences(&["{}"]).is_err());
        assert!(npm_packages("{}").is_err());
    }

    #[test]
    fn the_third_party_file_lists_crates_then_packages() {
        let rust = rust_licences(&[&about_json(&[(
            "MIT License",
            "MIT",
            "  Copyright (c) the authors\n",
            &[("serde", "1.0.0"), ("clap", "4.6.10")],
        )])])
        .unwrap();
        let npm = npm_packages(
            r#"[
                {"name": "svelte", "version": "5.59.2", "identifier": "MIT", "text": "Svelte's MIT text\n"},
                {"name": "odd", "version": "1.0.0", "identifier": null, "text": null}
            ]"#,
        )
        .unwrap();
        let text = third_party("1.0.0", &rust, &npm);
        assert!(text.starts_with(
            "Third-party licences for frameprint 1.0.0\n\
             =========================================\n\n\
             frameprint is built with the Rust crates and JavaScript packages listed below."
        ));
        assert!(text.contains(
            "Rust crates\n===========\n\n\
             MIT License (MIT)\n-----------------\n\n\
             Used by: clap 4.6.10, serde 1.0.0\n\n\
             Copyright (c) the authors\n\n"
        ));
        assert!(text.contains(
            "JavaScript packages\n===================\n\n\
             svelte 5.59.2 (MIT)\n-------------------\n\n\
             Svelte's MIT text\n\n\
             odd 1.0.0 (licence not stated)\n------------------------------\n\n\
             The package includes no licence text.\n"
        ));
        assert!(text.ends_with("no licence text.\n"));
        assert!(fits(&text), "{text}");
    }

    #[test]
    fn the_cli_file_has_no_javascript_section() {
        let rust = rust_licences(&[&about_json(&[(
            "MIT License",
            "MIT",
            "MIT text",
            &[("clap", "4.6.10")],
        )])])
        .unwrap();
        let text = third_party("1.0.0", &rust, &[]);
        assert!(text.contains("built with the Rust crates listed below."));
        assert!(!text.contains("JavaScript"));
        assert!(text.ends_with("MIT text\n"));
    }

    #[test]
    fn the_ffmpeg_notice_names_the_build_its_licence_and_sources() {
        let configuration = "--prefix=/ffbuild/prefix --enable-version3 --disable-debug --enable-libdav1d --enable-zlib";
        let text = ffmpeg_notice(&ffmpeg(configuration), configuration, &pins()).unwrap();
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        for expected in [
            "This is FFmpeg n9.1-7-gb19b76de55-20261130, a static build from BtbN/FFmpeg-Builds (release autobuild-2026-11-30-12-45), licensed under the LGPL 3.0 or later.",
            "Its text is in LGPL-3.0.txt, which adds to the GPL in GPL-3.0.txt.",
            "https://github.com/FFmpeg/FFmpeg/tree/b19b76de55",
            "https://github.com/AleksaMCode/frameprint/releases/tag/ffmpeg-n9.1-7-gb19b76de55",
            "You may replace ffmpeg and ffprobe",
        ] {
            assert!(flat.contains(expected), "{expected} not in\n{text}");
        }
        assert!(text.ends_with("  --enable-version3\n  --enable-libdav1d\n  --enable-zlib\n"));
        assert!(!text.contains("--disable-debug"));
        assert!(fits(&text), "{text}");
    }

    #[test]
    fn an_ffmpeg_under_another_licence_is_refused() {
        let err = ffmpeg_notice(&ffmpeg("--disable-debug"), "", &pins()).unwrap_err();
        assert!(err.to_string().contains("LGPL 2.1 or later"), "{err}");
    }

    /// Every line fits in [`WIDTH`], unless it is one long word (a link).
    fn fits(text: &str) -> bool {
        text.lines()
            .all(|line| line.chars().count() <= WIDTH || !line.contains(' '))
    }

    #[test]
    fn long_words_are_not_split() {
        let mut out = String::new();
        let word = "x".repeat(WIDTH + 5);
        paragraph(&mut out, &format!("a {word} b"));
        assert_eq!(out, format!("a\n{word}\nb\n\n"));
    }
}

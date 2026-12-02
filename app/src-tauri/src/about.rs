//! What the About panel shows, and the links it may open.

use frameprint_core::about::{self, Ffmpeg};
use frameprint_core::ffmpeg::{Search, Tool};
use serde::{Deserialize, Serialize};

use crate::session::describe;

/// Everything the About panel shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AboutInfo {
    /// The program's name.
    pub name: String,
    /// Its version.
    pub version: String,
    /// The git commit it was built from, if known.
    pub commit: Option<String>,
    /// Its authors, each as `Name <email>`.
    pub authors: Vec<String>,
    /// Its licence's SPDX name.
    pub licence: String,
    /// The full licence text.
    pub licence_text: String,
    /// The source code repository.
    pub repository: String,
    /// The operating system and processor.
    pub system: String,
    /// The FFmpeg in use, or why none was found.
    pub ffmpeg: Result<FfmpegInfo, String>,
    /// All of the above as plain text, for bug reports.
    pub details: String,
}

/// The FFmpeg in use, as the About panel shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegInfo {
    /// Its version.
    pub version: String,
    /// Where it is.
    pub path: String,
    /// True when it is the copy shipped with the app.
    pub bundled: bool,
    /// Its licence, e.g. `LGPL 3.0 or later`.
    pub licence: String,
}

impl From<&Ffmpeg> for FfmpegInfo {
    fn from(ffmpeg: &Ffmpeg) -> Self {
        Self {
            version: ffmpeg.version.clone(),
            path: ffmpeg.path.display().to_string(),
            bundled: ffmpeg.bundled,
            licence: ffmpeg.licence.name.to_owned(),
        }
    }
}

impl AboutInfo {
    /// The About panel's contents, with `ffmpeg` the FFmpeg in use or why
    /// none was found.
    pub fn new(ffmpeg: Result<&Ffmpeg, &str>) -> Self {
        Self {
            name: about::NAME.to_owned(),
            version: about::VERSION.to_owned(),
            commit: about::COMMIT.map(str::to_owned),
            authors: about::authors().map(str::to_owned).collect(),
            licence: about::LICENCE.to_owned(),
            licence_text: about::LICENCE_TEXT.to_owned(),
            repository: about::REPOSITORY.to_owned(),
            system: about::system(),
            ffmpeg: ffmpeg.map(FfmpegInfo::from).map_err(str::to_owned),
            details: format!("{} {}", about::NAME, about::details(ffmpeg)),
        }
    }
}

/// The FFmpeg the app uses, found as for a render, or why none was found.
///
/// # Errors
///
/// A message when FFmpeg cannot be found or run.
pub fn find_ffmpeg() -> Result<Ffmpeg, String> {
    Search::from_environment(Tool::Ffmpeg, None)
        .locate(Tool::Ffmpeg)
        .and_then(|path| about::ffmpeg(&path))
        .map_err(|err| describe(&err))
}

/// A web page the About panel may open. The window names a page, never a
/// URL, so it cannot be made to open anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Link {
    /// The source code repository.
    Repository,
    /// Where to report a problem.
    Issues,
    /// The source code of the FFmpeg in use.
    FfmpegSource,
    /// The licence of the FFmpeg in use.
    FfmpegLicence,
}

impl Link {
    /// The page's address; the FFmpeg pages need the FFmpeg in use.
    ///
    /// # Errors
    ///
    /// A message for an FFmpeg page when no FFmpeg was found.
    pub fn url(self, ffmpeg: impl FnOnce() -> Result<Ffmpeg, String>) -> Result<String, String> {
        match self {
            Self::Repository => Ok(about::REPOSITORY.to_owned()),
            Self::Issues => Ok(about::ISSUES.to_owned()),
            Self::FfmpegSource => Ok(ffmpeg()?.source_url()),
            Self::FfmpegLicence => Ok(ffmpeg()?.licence.url.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frameprint_core::ffmpeg::BuildInfo;
    use serde_json::json;
    use std::path::PathBuf;

    fn ffmpeg() -> Ffmpeg {
        Ffmpeg::new(
            PathBuf::from("ffmpeg"),
            &BuildInfo {
                version: "n9.1-7-gb19b76de55-20261130".into(),
                configuration: "--enable-version3".into(),
            },
            true,
        )
    }

    #[test]
    fn the_panel_gets_everything_as_camel_case_json() {
        let ffmpeg = ffmpeg();
        let value = serde_json::to_value(AboutInfo::new(Ok(&ffmpeg))).unwrap();
        assert_eq!(value["name"], "frameprint");
        assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(
            value["authors"],
            json!(["Aleksa Majkić <aleksamcode@gmail.com>"])
        );
        assert_eq!(value["licence"], "MIT");
        assert!(
            value["licenceText"]
                .as_str()
                .unwrap()
                .starts_with("MIT License")
        );
        assert_eq!(
            value["repository"],
            "https://github.com/AleksaMCode/frameprint"
        );
        assert_eq!(
            value["ffmpeg"],
            json!({"Ok": {
                "version": "n9.1-7-gb19b76de55-20261130",
                "path": "ffmpeg",
                "bundled": true,
                "licence": "LGPL 3.0 or later"
            }})
        );
        let details = value["details"].as_str().unwrap();
        assert!(details.starts_with(&format!("frameprint {}", env!("CARGO_PKG_VERSION"))));
        assert!(
            details.contains("FFmpeg source: https://github.com/FFmpeg/FFmpeg/tree/b19b76de55")
        );

        let missing = serde_json::to_value(AboutInfo::new(Err("not found"))).unwrap();
        assert_eq!(missing["ffmpeg"], json!({"Err": "not found"}));
        assert!(
            missing["details"]
                .as_str()
                .unwrap()
                .ends_with("FFmpeg: not found: not found")
        );
    }

    #[test]
    fn links_are_named_not_given() {
        let link = |name: &str| serde_json::from_value::<Link>(json!(name));
        let found = || Ok(ffmpeg());
        assert_eq!(
            link("repository").unwrap().url(found).unwrap(),
            "https://github.com/AleksaMCode/frameprint"
        );
        assert_eq!(
            link("issues").unwrap().url(found).unwrap(),
            "https://github.com/AleksaMCode/frameprint/issues"
        );
        assert_eq!(
            link("ffmpegSource").unwrap().url(found).unwrap(),
            "https://github.com/FFmpeg/FFmpeg/tree/b19b76de55"
        );
        assert_eq!(
            link("ffmpegLicence").unwrap().url(found).unwrap(),
            "https://www.gnu.org/licenses/lgpl-3.0.html"
        );
        // FFmpeg pages need an FFmpeg; the others do not ask for one.
        let missing = || Err("no ffmpeg".to_owned());
        assert_eq!(
            link("ffmpegSource").unwrap().url(missing).unwrap_err(),
            "no ffmpeg"
        );
        assert!(link("issues").unwrap().url(missing).is_ok());
        // Anything else, such as a URL, is refused.
        assert!(link("https://example.com").is_err());
    }
}

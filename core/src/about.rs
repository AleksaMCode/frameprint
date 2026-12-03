//! What the program says about itself: name, version, author, licence and
//! links, and which FFmpeg it uses under which licence. The CLI's
//! `--version` and the app's About panel both show this.

use std::path::{Path, PathBuf};

use crate::ffmpeg::{self, BuildInfo, Tool};

/// The program's name.
pub const NAME: &str = "frameprint";

/// The version, from the workspace `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The git commit the program was built from, when it was built from a git
/// checkout.
pub const COMMIT: Option<&str> = option_env!("FRAMEPRINT_COMMIT");

/// The licence's SPDX name.
pub const LICENCE: &str = env!("CARGO_PKG_LICENSE");

/// The full licence text.
pub const LICENCE_TEXT: &str = include_str!("../../LICENSE");

/// The source code repository.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// Where to report a problem.
pub const ISSUES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");

/// Where FFmpeg's licensing is explained.
const FFMPEG_LEGAL: &str = "https://ffmpeg.org/legal.html";

/// FFmpeg's source code, when the exact version is not known.
const FFMPEG_DOWNLOAD: &str = "https://ffmpeg.org/download.html";

/// FFmpeg's git repository, for links to an exact version.
const FFMPEG_GIT: &str = "https://github.com/FFmpeg/FFmpeg/tree";

/// The authors, each as `Name <email>`.
pub fn authors() -> impl Iterator<Item = &'static str> {
    env!("CARGO_PKG_AUTHORS")
        .split(':')
        .filter(|author| !author.is_empty())
}

/// The version, with the commit when known: `1.0.0 (commit 0a54604f1c2e)`.
pub fn version_line() -> String {
    match COMMIT {
        Some(commit) => format!("{VERSION} (commit {commit})"),
        None => VERSION.to_owned(),
    }
}

/// The operating system and processor, e.g. `windows x86_64`.
pub fn system() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

/// The licence an FFmpeg build is under, from the flags it was built with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Licence {
    /// Its name, e.g. `LGPL 2.1 or later`.
    pub name: &'static str,
    /// Its text.
    pub url: &'static str,
}

impl Licence {
    /// The licence of the build described by `info`.
    pub fn of(info: &BuildInfo) -> Self {
        let flags: Vec<&str> = info.configuration.split_whitespace().collect();
        let has = |flag: &str| flags.contains(&flag);
        if has("--enable-nonfree") {
            return Self {
                name: "non-free, not redistributable",
                url: FFMPEG_LEGAL,
            };
        }
        match (has("--enable-gpl"), has("--enable-version3")) {
            (true, true) => Self {
                name: "GPL 3.0 or later",
                url: "https://www.gnu.org/licenses/gpl-3.0.html",
            },
            (true, false) => Self {
                name: "GPL 2.0 or later",
                url: "https://www.gnu.org/licenses/old-licenses/gpl-2.0.html",
            },
            (false, true) => Self {
                name: "LGPL 3.0 or later",
                url: "https://www.gnu.org/licenses/lgpl-3.0.html",
            },
            (false, false) => Self {
                name: "LGPL 2.1 or later",
                url: "https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html",
            },
        }
    }
}

/// The FFmpeg in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ffmpeg {
    /// Where it is.
    pub path: PathBuf,
    /// Its version, e.g. `n9.1-7-gb19b76de55`.
    pub version: String,
    /// True when it is the copy shipped next to the program.
    pub bundled: bool,
    /// Its licence.
    pub licence: Licence,
}

impl Ffmpeg {
    /// The FFmpeg at `path`, described by `info`.
    pub fn new(path: PathBuf, info: &BuildInfo, bundled: bool) -> Self {
        Self {
            path,
            version: info.version.clone(),
            bundled,
            licence: Licence::of(info),
        }
    }

    /// Where the source code of this exact version is: the commit named in
    /// the version (`…-g<hash>`), the release tag (`9.1` or `n9.1`), or
    /// FFmpeg's download page when neither can be told.
    pub fn source_url(&self) -> String {
        source_url(&self.version)
    }
}

fn source_url(version: &str) -> String {
    // Git builds name their commit as a `g<hash>` part, e.g.
    // `n9.1-7-gb19b76de55-20261130`.
    let commit = version.split('-').skip(1).find_map(|part| {
        let hash = part.strip_prefix('g')?;
        (hash.len() >= 7 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hash)
    });
    if let Some(hash) = commit {
        return format!("{FFMPEG_GIT}/{hash}");
    }
    let release = version.strip_prefix('n').unwrap_or(version);
    if !release.is_empty()
        && release
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return format!("{FFMPEG_GIT}/n{release}");
    }
    FFMPEG_DOWNLOAD.to_owned()
}

/// Finds out which FFmpeg is at `path` and whether it is the bundled copy.
///
/// # Errors
///
/// As for [`ffmpeg::build_info`].
pub fn ffmpeg(path: &Path) -> Result<Ffmpeg, ffmpeg::Error> {
    let info = ffmpeg::build_info(Tool::Ffmpeg, path)?;
    let bundled = std::env::current_exe().is_ok_and(|exe| same_directory(&exe, path));
    Ok(Ffmpeg::new(path.to_path_buf(), &info, bundled))
}

/// True when `a` and `b` are in the same directory.
fn same_directory(a: &Path, b: &Path) -> bool {
    let dir = |path: &Path| {
        let parent = path.parent()?;
        Some(
            parent
                .canonicalize()
                .unwrap_or_else(|_| parent.to_path_buf()),
        )
    };
    dir(a).is_some_and(|a| dir(b).is_some_and(|b| a == b))
}

/// `path` with the home folder written as `~`, so text that may be shared,
/// such as a bug report, does not give away the user's account name.
fn shorten_home(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

/// `text` with the home folder written as `~` wherever a path in it starts
/// with it. Error messages give paths as typed or quoted (`"C:\\Users\\x"`),
/// so each way of spelling the folder is looked for, and, as in
/// [`shorten_home`], only as a whole folder: not `/home/someone2` for
/// `/home/someone`.
pub(crate) fn shorten_home_in(text: &str, home: Option<&Path>) -> String {
    let Some(home) = home else {
        return text.to_owned();
    };
    let shown = home.display().to_string();
    let quoted = format!("{shown:?}");
    let spellings = [
        shown.clone(),
        // As inside a quoted path: backslashes doubled.
        quoted
            .strip_prefix('"')
            .and_then(|q| q.strip_suffix('"'))
            .unwrap_or(&quoted)
            .to_owned(),
        // With forward slashes, which Windows also accepts.
        shown.replace('\\', "/"),
    ];
    // `:` also starts one, for the `file:<path>` form FFmpeg's inputs are
    // given in.
    let starts_path = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '(' | '=' | ':');
    let ends_folder = |c: char| c.is_whitespace() || matches!(c, '/' | '\\' | '"' | '\'' | ')');
    let mut text = text.to_owned();
    for spelling in spellings.iter().filter(|spelling| !spelling.is_empty()) {
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(at) = rest.find(spelling.as_str()) {
            let before = rest.get(..at).and_then(|b| b.chars().next_back());
            let after_at = at + spelling.len();
            let after = rest.get(after_at..).and_then(|a| a.chars().next());
            let whole = before.is_none_or(starts_path) && after.is_none_or(ends_folder);
            out.push_str(rest.get(..at).unwrap_or_default());
            out.push_str(if whole { "~" } else { spelling });
            rest = rest.get(after_at..).unwrap_or_default();
        }
        out.push_str(rest);
        text = out;
    }
    text
}

/// Everything above as plain text, for `--version`: the [`report`] with the
/// author, licence and links after its first line.
pub fn details(ffmpeg: Result<&Ffmpeg, &str>) -> String {
    let report = report(ffmpeg);
    let (version, rest) = report.split_once('\n').unwrap_or((&report, ""));
    let mut lines = vec![version.to_owned()];
    lines.extend(authors().map(|author| format!("Author: {author}")));
    lines.push(format!("Licence: {LICENCE}"));
    lines.push(format!("Repository: {REPOSITORY}"));
    lines.push(format!("Report a problem: {ISSUES}"));
    lines.push(rest.to_owned());
    lines.join("\n")
}

/// What a bug report needs, as plain text: the version (the first line),
/// the system and `ffmpeg`, the FFmpeg in use or why none could be found.
/// Not the author, licence or links, which the report's reader already has.
/// Paths in the home folder start with `~`, in the FFmpeg path and in the
/// reason it could not be used alike.
pub fn report(ffmpeg: Result<&Ffmpeg, &str>) -> String {
    let mut lines = vec![version_line()];
    lines.push(format!("System: {}", system()));
    match ffmpeg {
        Ok(ffmpeg) => {
            let copy = if ffmpeg.bundled { "bundled" } else { "system" };
            lines.push(format!(
                "FFmpeg: {} ({copy}, {}) at {}",
                ffmpeg.version,
                ffmpeg.licence.name,
                shorten_home(&ffmpeg.path, std::env::home_dir().as_deref())
            ));
            lines.push(format!("FFmpeg source: {}", ffmpeg.source_url()));
        }
        Err(reason) => lines.push(format!(
            "FFmpeg: not found: {}",
            shorten_home_in(reason, std::env::home_dir().as_deref())
        )),
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(version: &str, configuration: &str) -> BuildInfo {
        BuildInfo {
            version: version.to_owned(),
            configuration: configuration.to_owned(),
        }
    }

    #[test]
    fn the_program_describes_itself() {
        assert_eq!(VERSION, crate::VERSION);
        assert_eq!(LICENCE, "MIT");
        assert!(LICENCE_TEXT.starts_with("MIT License"));
        assert_eq!(REPOSITORY, "https://github.com/AleksaMCode/frameprint");
        assert_eq!(ISSUES, "https://github.com/AleksaMCode/frameprint/issues");
        assert_eq!(
            authors().collect::<Vec<_>>(),
            ["Aleksa Majkić <aleksamcode@gmail.com>"]
        );
        assert!(version_line().starts_with(VERSION));
        if let Some(commit) = COMMIT {
            assert!(commit.bytes().all(|b| b.is_ascii_hexdigit()), "{commit}");
            assert!(version_line().ends_with(&format!("(commit {commit})")));
        }
        assert!(system().contains(std::env::consts::OS));
    }

    #[test]
    fn the_licence_follows_the_build_flags() {
        let licence = |configuration| Licence::of(&info("9.1", configuration)).name;
        assert_eq!(licence("--enable-shared"), "LGPL 2.1 or later");
        assert_eq!(licence("--enable-version3"), "LGPL 3.0 or later");
        assert_eq!(licence("--enable-gpl"), "GPL 2.0 or later");
        assert_eq!(
            licence("--enable-gpl --enable-version3"),
            "GPL 3.0 or later"
        );
        assert_eq!(
            licence("--enable-gpl --enable-nonfree"),
            "non-free, not redistributable"
        );
        // Flags are matched whole.
        assert_eq!(licence("--enable-gpl-ish"), "LGPL 2.1 or later");
    }

    #[test]
    fn the_source_link_names_the_exact_version_when_it_can() {
        let cases = [
            (
                "n9.1-7-gb19b76de55",
                "https://github.com/FFmpeg/FFmpeg/tree/b19b76de55",
            ),
            (
                "n9.1-7-gb19b76de55-20261130",
                "https://github.com/FFmpeg/FFmpeg/tree/b19b76de55",
            ),
            (
                "N-121234-g0123abcd",
                "https://github.com/FFmpeg/FFmpeg/tree/0123abcd",
            ),
            ("9.1", "https://github.com/FFmpeg/FFmpeg/tree/n9.1"),
            ("n8.0.1", "https://github.com/FFmpeg/FFmpeg/tree/n8.0.1"),
            // A distribution's own version, a short or odd hash, nothing.
            ("6.1.1-3ubuntu5", FFMPEG_DOWNLOAD),
            ("n9.1-7-gb19", FFMPEG_DOWNLOAD),
            ("n9.1-7-gnothex", FFMPEG_DOWNLOAD),
            ("gb19b76de55", FFMPEG_DOWNLOAD),
            ("9..1", FFMPEG_DOWNLOAD),
            ("n", FFMPEG_DOWNLOAD),
            ("", FFMPEG_DOWNLOAD),
        ];
        for (version, url) in cases {
            assert_eq!(source_url(version), url, "{version}");
        }
    }

    #[test]
    fn details_list_everything_on_its_own_line() {
        let ffmpeg = Ffmpeg::new(
            PathBuf::from("bin/ffmpeg"),
            &info("n9.1-7-gb19b76de55", "--enable-version3"),
            true,
        );
        let text = details(Ok(&ffmpeg));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.first().copied(), Some(version_line().as_str()));
        for expected in [
            "Author: Aleksa Majkić <aleksamcode@gmail.com>",
            "Licence: MIT",
            "Repository: https://github.com/AleksaMCode/frameprint",
            "Report a problem: https://github.com/AleksaMCode/frameprint/issues",
            &format!("System: {}", system()),
            &format!(
                "FFmpeg: n9.1-7-gb19b76de55 (bundled, LGPL 3.0 or later) at {}",
                Path::new("bin/ffmpeg").display()
            ),
            "FFmpeg source: https://github.com/FFmpeg/FFmpeg/tree/b19b76de55",
        ] {
            assert!(lines.contains(&expected), "{expected:?} missing in\n{text}");
        }
        let system_copy = Ffmpeg {
            bundled: false,
            ..ffmpeg
        };
        assert!(details(Ok(&system_copy)).contains("(system, LGPL 3.0 or later)"));
        let missing = details(Err("ffmpeg not found next to the program or on PATH"));
        assert!(
            missing.ends_with("FFmpeg: not found: ffmpeg not found next to the program or on PATH")
        );
        assert!(!missing.contains("FFmpeg source"));
    }

    #[test]
    fn a_report_leaves_out_the_author_licence_and_links() {
        let ffmpeg = Ffmpeg::new(
            PathBuf::from("bin/ffmpeg"),
            &info("n9.1-7-gb19b76de55", "--enable-version3"),
            true,
        );
        let text = report(Ok(&ffmpeg));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                version_line().as_str(),
                &format!("System: {}", system()),
                &format!(
                    "FFmpeg: n9.1-7-gb19b76de55 (bundled, LGPL 3.0 or later) at {}",
                    Path::new("bin/ffmpeg").display()
                ),
                "FFmpeg source: https://github.com/FFmpeg/FFmpeg/tree/b19b76de55",
            ]
        );
        // `--version` adds them after the version, keeping the rest in order.
        let details = details(Ok(&ffmpeg));
        let (version, rest) = text.split_once('\n').unwrap();
        assert!(
            details.starts_with(&format!("{version}\nAuthor: ")),
            "{details}"
        );
        assert!(details.ends_with(&format!("/issues\n{rest}")), "{details}");
        assert_eq!(
            report(Err("none")).lines().last(),
            Some("FFmpeg: not found: none")
        );
    }

    #[test]
    fn the_home_folder_is_not_spelled_out() {
        let home = Path::new("home").join("someone");
        let inside = home.join("bin").join("ffmpeg");
        assert_eq!(
            shorten_home(&inside, Some(&home)),
            Path::new("~")
                .join("bin")
                .join("ffmpeg")
                .display()
                .to_string()
        );
        let outside = Path::new("opt").join("ffmpeg");
        assert_eq!(
            shorten_home(&outside, Some(&home)),
            outside.display().to_string()
        );
        assert_eq!(shorten_home(&inside, None), inside.display().to_string());
        // Only whole folder names count: /home/someone2 is not inside.
        let similar = Path::new("home").join("someone2").join("ffmpeg");
        assert_eq!(
            shorten_home(&similar, Some(&home)),
            similar.display().to_string()
        );
    }

    #[test]
    fn the_home_folder_is_not_spelled_out_in_error_text() {
        let home = Path::new("home").join("someone");
        let inside = home.join("tools").join("ffmpeg");
        let tilde = |path: &Path| {
            path.strip_prefix(&home)
                .map(|rest| Path::new("~").join(rest))
        };
        let short = tilde(&inside).unwrap();
        // As the FFmpeg errors write paths: quoted (debug), or as given.
        let quoted = format!("ffmpeg was set to {inside:?} (from FRAMEPRINT_FFMPEG)");
        assert_eq!(
            shorten_home_in(&quoted, Some(&home)),
            format!("ffmpeg was set to {short:?} (from FRAMEPRINT_FFMPEG)")
        );
        let plain = format!("could not run {}: denied", inside.display());
        assert_eq!(
            shorten_home_in(&plain, Some(&home)),
            format!("could not run {}: denied", short.display())
        );
        // Forward slashes, the home folder alone, and several paths.
        let slashed = format!("{}/x and {}", home.display(), home.display()).replace('\\', "/");
        assert_eq!(shorten_home_in(&slashed, Some(&home)), "~/x and ~");
        // Not part of another folder's name, at either end.
        for other in [
            format!("{}2/ffmpeg", home.display()),
            format!("x{}/ffmpeg", home.display()),
        ] {
            assert_eq!(shorten_home_in(&other, Some(&home)), other);
        }
        assert_eq!(shorten_home_in(&quoted, None), quoted);
        assert_eq!(shorten_home_in(&quoted, Some(Path::new(""))), quoted);
    }

    #[test]
    fn the_home_folder_is_not_spelled_out_in_ffmpeg_inputs() {
        // FFmpeg's inputs are written `file:<path>`, as plain or quoted parts
        // of the command lines in the log.
        let linux = Path::new("/home/alice");
        assert_eq!(
            shorten_home_in(
                "ffmpeg -i file:/home/alice/film.mkv -f rawvideo",
                Some(linux)
            ),
            "ffmpeg -i file:~/film.mkv -f rawvideo"
        );
        let windows = Path::new(r"C:\Users\alice");
        assert_eq!(
            shorten_home_in(r"ffmpeg -i file:C:\Users\alice\a.mkv", Some(windows)),
            r"ffmpeg -i file:~\a.mkv"
        );
        assert_eq!(
            shorten_home_in(
                r#"ffmpeg -i "file:C:\\Users\\alice\\My films\\a.mkv""#,
                Some(windows)
            ),
            r#"ffmpeg -i "file:~\\My films\\a.mkv""#
        );
        // Still only as a whole folder.
        for other in ["file:/home/alice2/a.mkv", "file:/x/home/alice/a.mkv"] {
            assert_eq!(shorten_home_in(other, Some(linux)), other);
        }
    }

    #[test]
    fn details_shorten_home_paths_in_the_reason_ffmpeg_is_missing() {
        let Some(home) = std::env::home_dir() else {
            return;
        };
        let path = home.join("tools").join("ffmpeg");
        let reason = format!("ffmpeg was set to {path:?} (from FRAMEPRINT_FFMPEG)");
        let text = details(Err(&reason));
        let last = text.lines().last().unwrap_or_default();
        assert!(
            last.starts_with("FFmpeg: not found: ffmpeg was set to \"~"),
            "{last}"
        );
        assert!(
            !last.contains(&format!("{home:?}").replace('"', "")),
            "{last}"
        );
    }

    #[test]
    fn the_bundled_copy_is_the_one_next_to_the_program() {
        let dir = tempfile::TempDir::new().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let program = dir.path().join("frameprint");
        assert!(same_directory(&program, &dir.path().join("ffmpeg")));
        // Spelled differently, still the same place.
        assert!(same_directory(&program, &sub.join("..").join("ffmpeg")));
        assert!(!same_directory(&program, &sub.join("ffmpeg")));
        assert!(!same_directory(Path::new(""), &program));
    }

    #[test]
    fn a_missing_ffmpeg_is_an_error() {
        let dir = tempfile::TempDir::new().unwrap();
        assert!(ffmpeg(&dir.path().join("no-ffmpeg")).is_err());
    }
}

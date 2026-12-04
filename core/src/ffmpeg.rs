//! Finding and checking the FFmpeg executables (`ffmpeg` and `ffprobe`).
//!
//! frameprint never links FFmpeg; it runs the executables as separate
//! processes. They are looked up in this order:
//!
//! 1. a path given explicitly (for example a command-line option),
//! 2. the tool's environment variable (`FRAMEPRINT_FFMPEG`, `FRAMEPRINT_FFPROBE`),
//! 3. next to the running program, as `ffmpeg` or `ffmpeg-<target triple>`,
//! 4. the directories on `PATH`.
//!
//! An explicit path or environment variable is used as given: if nothing is
//! there, that is an error rather than a silent fallback to another copy.
//! The automatic search (3 and 4) skips files that cannot be run, so on Unix a
//! file without an execute bit does not hide a working copy found later.
//!
//! The located path is always absolute. A bare name such as `ffmpeg` would
//! make [`std::process::Command`] search `PATH` and possibly run a different
//! copy than the one that was found.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

/// The Rust target triple frameprint was built for, e.g. `x86_64-pc-windows-msvc`.
///
/// Sidecar copies of the FFmpeg tools carry it in their file name.
pub const TARGET_TRIPLE: &str = env!("FRAMEPRINT_TARGET");

/// One of the FFmpeg executables frameprint runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// `ffmpeg`, which decodes and filters video.
    Ffmpeg,
    /// `ffprobe`, which reads stream metadata.
    Ffprobe,
}

impl Tool {
    /// Every tool, in a fixed order.
    pub const ALL: [Self; 2] = [Self::Ffmpeg, Self::Ffprobe];

    /// Base name of the executable, without any extension.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg",
            Self::Ffprobe => "ffprobe",
        }
    }

    /// Environment variable that can point to this tool.
    pub const fn env_var(self) -> &'static str {
        match self {
            Self::Ffmpeg => "FRAMEPRINT_FFMPEG",
            Self::Ffprobe => "FRAMEPRINT_FFPROBE",
        }
    }

    /// Executable file name for a target: `ffmpeg.exe` on Windows, `ffmpeg` elsewhere.
    pub fn file_name(self, triple: &str) -> String {
        format!("{}{}", self.name(), exe_suffix(triple))
    }

    /// Sidecar file name for a target, e.g. `ffmpeg-x86_64-pc-windows-msvc.exe`.
    pub fn sidecar_file_name(self, triple: &str) -> String {
        format!("{}-{triple}{}", self.name(), exe_suffix(triple))
    }
}

impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

fn exe_suffix(triple: &str) -> &'static str {
    if triple.contains("windows") {
        ".exe"
    } else {
        ""
    }
}

/// Errors from finding or running an FFmpeg tool.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// An explicit path or environment variable named a file that does not exist.
    #[error("{tool} was set to {path:?} ({origin}), but there is no file there")]
    MissingConfigured {
        /// The tool that was looked up.
        tool: Tool,
        /// The configured path.
        path: PathBuf,
        /// Where the path came from.
        origin: String,
    },
    /// The tool was not found in any searched location.
    #[error(
        "{tool} not found next to the program or on PATH; set {} to its location",
        tool.env_var()
    )]
    NotFound {
        /// The tool that was looked up.
        tool: Tool,
        /// Every path that was checked, in order.
        searched: Vec<PathBuf>,
    },
    /// The executable could not be started. The cause is available through
    /// [`std::error::Error::source`], so it is not repeated in the message.
    #[error("could not run {path:?}")]
    Run {
        /// The executable.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
    /// The executable ran but reported failure.
    #[error("{path:?} -version failed ({status})")]
    Failed {
        /// The executable.
        path: PathBuf,
        /// Its exit status.
        status: ExitStatus,
    },
    /// The output of `-version` was not recognised.
    #[error("{path:?} -version printed something that does not look like {tool}")]
    UnrecognisedVersion {
        /// The tool that was expected.
        tool: Tool,
        /// The executable.
        path: PathBuf,
    },
}

/// Where to look for the FFmpeg tools.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    /// Path given explicitly, e.g. by a command-line option. Used as given.
    pub explicit: Option<PathBuf>,
    /// Value of the tool's environment variable. Used as given; empty means unset.
    pub env_value: Option<OsString>,
    /// Directory of the running program.
    pub exe_dir: Option<PathBuf>,
    /// Value of `PATH`.
    pub path_var: Option<OsString>,
}

impl Search {
    /// Builds a search for `tool` from the real process environment.
    pub fn from_environment(tool: Tool, explicit: Option<PathBuf>) -> Self {
        Self {
            explicit,
            env_value: std::env::var_os(tool.env_var()),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf)),
            path_var: std::env::var_os("PATH"),
        }
    }

    /// Finds `tool`, following the order described in the module docs, and
    /// returns its absolute path.
    ///
    /// # Errors
    ///
    /// [`Error::MissingConfigured`] if an explicit path or the environment
    /// variable points to nothing, [`Error::NotFound`] if no location has it.
    pub fn locate(&self, tool: Tool) -> Result<PathBuf, Error> {
        if let Some(path) = &self.explicit {
            return configured(tool, path, "given explicitly".to_owned());
        }
        if let Some(value) = self.env_value.as_ref().filter(|v| !v.is_empty()) {
            return configured(tool, Path::new(value), format!("from {}", tool.env_var()));
        }

        let mut searched = Vec::new();
        if let Some(dir) = &self.exe_dir {
            for name in [
                tool.file_name(TARGET_TRIPLE),
                tool.sidecar_file_name(TARGET_TRIPLE),
            ] {
                searched.push(dir.join(name));
            }
        }
        if let Some(path_var) = &self.path_var {
            for dir in std::env::split_paths(path_var) {
                if !dir.as_os_str().is_empty() {
                    searched.push(dir.join(tool.file_name(TARGET_TRIPLE)));
                }
            }
        }

        match searched
            .iter()
            .find_map(|candidate| absolute(candidate).filter(|path| is_executable(path)))
        {
            Some(found) => {
                log::debug!("found {} at {}", tool.name(), found.display());
                Ok(found)
            }
            None => Err(Error::NotFound { tool, searched }),
        }
    }
}

/// An explicit or environment-variable path: it only has to be a file. If it
/// cannot be run, running it reports that clearly instead of silently using
/// another copy.
fn configured(tool: Tool, path: &Path, origin: String) -> Result<PathBuf, Error> {
    absolute(path)
        .filter(|absolute| absolute.is_file())
        .inspect(|found| log::debug!("using {} at {} ({origin})", tool.name(), found.display()))
        .ok_or_else(|| Error::MissingConfigured {
            tool,
            path: path.to_path_buf(),
            origin,
        })
}

/// The absolute form of `path`; relative paths are resolved against the
/// current directory.
fn absolute(path: &Path) -> Option<PathBuf> {
    std::path::absolute(path).ok()
}

/// True if `path` is a file that can be run. On Unix that needs at least one
/// execute bit; Windows has no such bit, so any file counts.
fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Version and build configuration reported by `<tool> -version`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildInfo {
    /// Version string, e.g. `n9.1-7-gb19b76de55`.
    pub version: String,
    /// The `configuration:` line: the flags FFmpeg was built with.
    pub configuration: String,
}

impl BuildInfo {
    /// Parses the output of `<tool> -version`. Returns `None` if it is not
    /// recognised as that tool's output.
    pub fn parse(tool: Tool, output: &str) -> Option<Self> {
        let mut lines = output.lines();
        let first = lines.next()?;
        let version = first
            .strip_prefix(tool.name())?
            .strip_prefix(" version ")?
            .split_whitespace()
            .next()?
            .to_owned();
        let configuration = lines
            .find_map(|line| line.trim_start().strip_prefix("configuration:"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        Some(Self {
            version,
            configuration,
        })
    }

    /// True when the build has no GPL or nonfree parts, so it may be shipped
    /// under the LGPL.
    pub fn is_lgpl(&self) -> bool {
        !self
            .configuration
            .split_whitespace()
            .any(|flag| flag == "--enable-gpl" || flag == "--enable-nonfree")
    }
}

/// Windows' `CREATE_NO_WINDOW` process creation flag.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A command that runs the FFmpeg tool at `path`. Every FFmpeg run goes
/// through here.
///
/// On Windows the tool is started without a console window. `ffmpeg` and
/// `ffprobe` are console programs, so when the program starting them has no
/// console of its own (the desktop app's release build), Windows would
/// otherwise open one for each run, flashing a window on screen. frameprint
/// always reads their output through pipes, so the window would show nothing
/// anyway, and the command-line tool loses nothing either.
pub fn command(path: &Path) -> Command {
    #[cfg_attr(not(windows), expect(unused_mut, reason = "only Windows sets flags"))]
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Runs `<path> -version` and parses the result.
///
/// # Errors
///
/// [`Error::Run`] if the program cannot be started, [`Error::Failed`] if it
/// exits with an error, [`Error::UnrecognisedVersion`] if the output is not
/// that tool's version information.
pub fn build_info(tool: Tool, path: &Path) -> Result<BuildInfo, Error> {
    let output = command(path)
        .arg("-version")
        .output()
        .map_err(|source| Error::Run {
            path: path.to_path_buf(),
            source,
        })?;
    if !output.status.success() {
        return Err(Error::Failed {
            path: path.to_path_buf(),
            status: output.status,
        });
    }
    BuildInfo::parse(tool, &String::from_utf8_lossy(&output.stdout)).ok_or_else(|| {
        Error::UnrecognisedVersion {
            tool,
            path: path.to_path_buf(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// Every FFmpeg run must go through [`command`], or the desktop app
    /// flashes a console window on Windows for it. Only this module may
    /// build a `Command` for one itself.
    #[test]
    fn ffmpeg_is_only_started_through_command() {
        fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    sources(&path, found);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    found.push(path);
                }
            }
        }
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&src, &mut files);
        assert!(files.len() > 10, "{files:?}");
        for file in files {
            let text = fs::read_to_string(&file).unwrap();
            // Split so this test does not count itself.
            let uses = text.matches(concat!("Command", "::new(")).count();
            let allowed = usize::from(file.ends_with("ffmpeg.rs"));
            assert_eq!(
                uses,
                allowed,
                "{} builds a Command itself; use ffmpeg::command",
                file.display()
            );
        }
    }

    #[test]
    fn commands_run_the_given_program() {
        let path = Path::new("tools").join("ffmpeg");
        assert_eq!(command(&path).get_program(), path.as_os_str());
        assert_eq!(command(&path).get_args().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn the_no_window_flag_is_windows_own() {
        // CREATE_NO_WINDOW in WinBase.h.
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
    }

    const LINUX: &str = "x86_64-unknown-linux-gnu";
    const WINDOWS: &str = "x86_64-pc-windows-msvc";

    const FFMPEG_OUTPUT: &str = "\
ffmpeg version n9.1-7-gb19b76de55-20261130 Copyright (c) 2000-2026 the FFmpeg developers
built with gcc 15.2.0 (crosstool-NG 1.28.0.1_403899e)
configuration: --prefix=/ffbuild/prefix --pkg-config-flags=--static --enable-version3 --disable-debug
libavutil      60. 26.100 / 60. 26.100
";

    /// Creates an empty executable file.
    fn touch(path: &Path) {
        fs::write(path, b"").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// Creates an empty file without any execute bit.
    #[cfg(unix)]
    fn touch_not_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, b"").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn non_executable_file_on_path_does_not_hide_a_later_executable() {
        let first = TempDir::new().unwrap();
        let second = TempDir::new().unwrap();
        touch_not_executable(&first.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE)));
        let usable = second.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE));
        touch(&usable);
        let search = Search {
            path_var: Some(std::env::join_paths([first.path(), second.path()]).unwrap()),
            ..Search::default()
        };
        assert_eq!(search.locate(Tool::Ffmpeg).unwrap(), usable);
    }

    #[cfg(unix)]
    #[test]
    fn non_executable_file_next_to_program_is_skipped() {
        let dir = TempDir::new().unwrap();
        touch_not_executable(&dir.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE)));
        let sidecar = dir
            .path()
            .join(Tool::Ffmpeg.sidecar_file_name(TARGET_TRIPLE));
        touch(&sidecar);
        let search = Search {
            exe_dir: Some(dir.path().to_path_buf()),
            ..Search::default()
        };
        assert_eq!(search.locate(Tool::Ffmpeg).unwrap(), sidecar);

        fs::remove_file(&sidecar).unwrap();
        assert!(matches!(
            search.locate(Tool::Ffmpeg),
            Err(Error::NotFound { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn configured_paths_stay_authoritative_even_if_not_executable() {
        let dir = TempDir::new().unwrap();
        let configured = dir.path().join("my-ffmpeg");
        touch_not_executable(&configured);
        touch(&dir.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE)));
        let explicit = Search {
            explicit: Some(configured.clone()),
            exe_dir: Some(dir.path().to_path_buf()),
            ..Search::default()
        };
        assert_eq!(explicit.locate(Tool::Ffmpeg).unwrap(), configured);
        let from_env = Search {
            env_value: Some(configured.clone().into_os_string()),
            exe_dir: Some(dir.path().to_path_buf()),
            ..Search::default()
        };
        assert_eq!(from_env.locate(Tool::Ffmpeg).unwrap(), configured);
    }

    #[test]
    fn target_triple_is_set() {
        assert!(TARGET_TRIPLE.split('-').count() >= 3, "{TARGET_TRIPLE:?}");
    }

    #[test]
    fn names_and_env_vars() {
        assert_eq!(Tool::Ffmpeg.name(), "ffmpeg");
        assert_eq!(Tool::Ffprobe.name(), "ffprobe");
        assert_eq!(Tool::Ffmpeg.env_var(), "FRAMEPRINT_FFMPEG");
        assert_eq!(Tool::Ffprobe.env_var(), "FRAMEPRINT_FFPROBE");
        assert_eq!(Tool::Ffprobe.to_string(), "ffprobe");
        assert_eq!(Tool::ALL, [Tool::Ffmpeg, Tool::Ffprobe]);
    }

    #[test]
    fn file_names_depend_on_target() {
        assert_eq!(Tool::Ffmpeg.file_name(WINDOWS), "ffmpeg.exe");
        assert_eq!(Tool::Ffmpeg.file_name(LINUX), "ffmpeg");
        assert_eq!(
            Tool::Ffprobe.sidecar_file_name(WINDOWS),
            "ffprobe-x86_64-pc-windows-msvc.exe"
        );
        assert_eq!(
            Tool::Ffmpeg.sidecar_file_name(LINUX),
            "ffmpeg-x86_64-unknown-linux-gnu"
        );
    }

    #[test]
    fn explicit_path_wins_over_everything() {
        let dir = TempDir::new().unwrap();
        let explicit = dir.path().join("my-ffmpeg");
        touch(&explicit);
        let env = dir.path().join("env-ffmpeg");
        touch(&env);
        let search = Search {
            explicit: Some(explicit.clone()),
            env_value: Some(env.into_os_string()),
            exe_dir: Some(dir.path().to_path_buf()),
            path_var: None,
        };
        assert_eq!(search.locate(Tool::Ffmpeg).unwrap(), explicit);
    }

    #[test]
    fn missing_explicit_path_is_an_error_without_fallback() {
        let dir = TempDir::new().unwrap();
        touch(&dir.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE)));
        let missing = dir.path().join("nope");
        let search = Search {
            explicit: Some(missing.clone()),
            exe_dir: Some(dir.path().to_path_buf()),
            ..Search::default()
        };
        match search.locate(Tool::Ffmpeg) {
            Err(Error::MissingConfigured { path, origin, .. }) => {
                assert_eq!(path, missing);
                assert_eq!(origin, "given explicitly");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// `Cargo.toml` is a bare relative name that exists in the current
    /// directory: cargo runs tests from the package folder.
    fn relative_existing_file() -> (PathBuf, PathBuf) {
        let relative = PathBuf::from("Cargo.toml");
        let expected = Path::new(env!("CARGO_MANIFEST_DIR")).join(&relative);
        assert!(relative.is_file(), "tests must run from the package folder");
        (relative, expected)
    }

    fn assert_same_file(found: &Path, expected: &Path) {
        assert!(found.is_absolute(), "{found:?} is not absolute");
        assert_eq!(
            fs::canonicalize(found).unwrap(),
            fs::canonicalize(expected).unwrap()
        );
    }

    #[test]
    fn relative_explicit_path_is_returned_absolute() {
        let (relative, expected) = relative_existing_file();
        let search = Search {
            explicit: Some(relative),
            ..Search::default()
        };
        assert_same_file(&search.locate(Tool::Ffmpeg).unwrap(), &expected);
    }

    #[test]
    fn relative_env_var_path_is_returned_absolute() {
        let (relative, expected) = relative_existing_file();
        let search = Search {
            env_value: Some(relative.into_os_string()),
            ..Search::default()
        };
        assert_same_file(&search.locate(Tool::Ffprobe).unwrap(), &expected);
    }

    #[test]
    fn relative_missing_path_is_still_an_error_and_keeps_the_given_path() {
        let search = Search {
            explicit: Some(PathBuf::from("no-such-ffmpeg")),
            ..Search::default()
        };
        match search.locate(Tool::Ffmpeg) {
            Err(Error::MissingConfigured { path, .. }) => {
                assert_eq!(path, PathBuf::from("no-such-ffmpeg"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn empty_explicit_path_is_an_error() {
        let search = Search {
            explicit: Some(PathBuf::new()),
            ..Search::default()
        };
        assert!(matches!(
            search.locate(Tool::Ffmpeg),
            Err(Error::MissingConfigured { .. })
        ));
    }

    #[test]
    fn found_paths_are_absolute() {
        let dir = TempDir::new().unwrap();
        touch(&dir.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE)));
        let search = Search {
            exe_dir: Some(dir.path().to_path_buf()),
            ..Search::default()
        };
        assert!(search.locate(Tool::Ffmpeg).unwrap().is_absolute());
    }

    #[test]
    fn env_var_is_used_and_reported_when_missing() {
        let dir = TempDir::new().unwrap();
        let env = dir.path().join("env-ffprobe");
        touch(&env);
        let found = Search {
            env_value: Some(env.clone().into_os_string()),
            ..Search::default()
        };
        assert_eq!(found.locate(Tool::Ffprobe).unwrap(), env);

        let missing = Search {
            env_value: Some(dir.path().join("gone").into_os_string()),
            ..Search::default()
        };
        let err = missing.locate(Tool::Ffprobe).unwrap_err();
        assert!(err.to_string().contains("from FRAMEPRINT_FFPROBE"), "{err}");
    }

    #[test]
    fn empty_env_var_counts_as_unset() {
        let dir = TempDir::new().unwrap();
        let plain = dir.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE));
        touch(&plain);
        let search = Search {
            env_value: Some(OsString::new()),
            exe_dir: Some(dir.path().to_path_buf()),
            ..Search::default()
        };
        assert_eq!(search.locate(Tool::Ffmpeg).unwrap(), plain);
    }

    #[test]
    fn next_to_program_prefers_plain_name_then_sidecar_name() {
        let dir = TempDir::new().unwrap();
        let sidecar = dir
            .path()
            .join(Tool::Ffmpeg.sidecar_file_name(TARGET_TRIPLE));
        touch(&sidecar);
        let search = Search {
            exe_dir: Some(dir.path().to_path_buf()),
            ..Search::default()
        };
        assert_eq!(search.locate(Tool::Ffmpeg).unwrap(), sidecar);

        let plain = dir.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE));
        touch(&plain);
        assert_eq!(search.locate(Tool::Ffmpeg).unwrap(), plain);
    }

    #[test]
    fn path_is_searched_in_order_after_program_dir() {
        let exe_dir = TempDir::new().unwrap();
        let first = TempDir::new().unwrap();
        let second = TempDir::new().unwrap();
        let in_second = second.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE));
        touch(&in_second);
        let path_var = std::env::join_paths([first.path(), Path::new(""), second.path()]).unwrap();
        let search = Search {
            exe_dir: Some(exe_dir.path().to_path_buf()),
            path_var: Some(path_var),
            ..Search::default()
        };
        assert_eq!(search.locate(Tool::Ffmpeg).unwrap(), in_second);

        let in_first = first.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE));
        touch(&in_first);
        assert_eq!(search.locate(Tool::Ffmpeg).unwrap(), in_first);
    }

    #[test]
    fn directories_with_the_tool_name_are_ignored() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(Tool::Ffmpeg.file_name(TARGET_TRIPLE))).unwrap();
        let search = Search {
            exe_dir: Some(dir.path().to_path_buf()),
            ..Search::default()
        };
        assert!(matches!(
            search.locate(Tool::Ffmpeg),
            Err(Error::NotFound { .. })
        ));
    }

    #[test]
    fn not_found_lists_every_searched_path() {
        let exe_dir = TempDir::new().unwrap();
        let on_path = TempDir::new().unwrap();
        let search = Search {
            exe_dir: Some(exe_dir.path().to_path_buf()),
            path_var: Some(on_path.path().as_os_str().to_owned()),
            ..Search::default()
        };
        let err = search.locate(Tool::Ffprobe).unwrap_err();
        assert!(err.to_string().contains("set FRAMEPRINT_FFPROBE"), "{err}");
        let Error::NotFound { tool, searched } = err else {
            panic!("expected NotFound");
        };
        assert_eq!(tool, Tool::Ffprobe);
        assert_eq!(
            searched,
            vec![
                exe_dir.path().join(Tool::Ffprobe.file_name(TARGET_TRIPLE)),
                exe_dir
                    .path()
                    .join(Tool::Ffprobe.sidecar_file_name(TARGET_TRIPLE)),
                on_path.path().join(Tool::Ffprobe.file_name(TARGET_TRIPLE)),
            ]
        );
    }

    #[test]
    fn from_environment_reads_the_process_environment() {
        let search = Search::from_environment(Tool::Ffmpeg, Some(PathBuf::from("x")));
        assert_eq!(search.explicit, Some(PathBuf::from("x")));
        assert_eq!(search.path_var, std::env::var_os("PATH"));
        assert_eq!(search.env_value, std::env::var_os("FRAMEPRINT_FFMPEG"));
        let exe_dir = search.exe_dir.unwrap();
        assert!(exe_dir.is_dir(), "{exe_dir:?}");
    }

    #[test]
    fn parses_ffmpeg_version_output() {
        let info = BuildInfo::parse(Tool::Ffmpeg, FFMPEG_OUTPUT).unwrap();
        assert_eq!(info.version, "n9.1-7-gb19b76de55-20261130");
        assert!(info.configuration.starts_with("--prefix=/ffbuild/prefix"));
        assert!(info.is_lgpl());
    }

    #[test]
    fn parses_ffprobe_version_output() {
        let output = FFMPEG_OUTPUT.replacen("ffmpeg version", "ffprobe version", 1);
        let info = BuildInfo::parse(Tool::Ffprobe, &output).unwrap();
        assert_eq!(info.version, "n9.1-7-gb19b76de55-20261130");
    }

    #[test]
    fn rejects_output_of_another_tool_or_garbage() {
        assert_eq!(BuildInfo::parse(Tool::Ffprobe, FFMPEG_OUTPUT), None);
        assert_eq!(BuildInfo::parse(Tool::Ffmpeg, ""), None);
        assert_eq!(BuildInfo::parse(Tool::Ffmpeg, "ffmpeg version \n"), None);
        assert_eq!(BuildInfo::parse(Tool::Ffmpeg, "ffmpegversion 1\n"), None);
    }

    #[test]
    fn missing_configuration_line_is_empty() {
        let info = BuildInfo::parse(Tool::Ffmpeg, "ffmpeg version 7.0\n").unwrap();
        assert_eq!(info.version, "7.0");
        assert_eq!(info.configuration, "");
        assert!(info.is_lgpl());
    }

    #[test]
    fn gpl_and_nonfree_builds_are_not_lgpl() {
        for flag in ["--enable-gpl", "--enable-nonfree"] {
            let info = BuildInfo {
                version: "x".to_owned(),
                configuration: format!("--enable-version3 {flag} --disable-debug"),
            };
            assert!(!info.is_lgpl(), "{flag}");
        }
        let similar = BuildInfo {
            version: "x".to_owned(),
            configuration: "--enable-gplfoo --disable-gpl".to_owned(),
        };
        assert!(similar.is_lgpl());
    }

    #[test]
    fn build_info_reports_a_program_that_cannot_start() {
        let dir = TempDir::new().unwrap();
        let err = build_info(Tool::Ffmpeg, &dir.path().join("missing")).unwrap_err();
        assert!(matches!(err, Error::Run { .. }), "{err:?}");
        assert!(err.to_string().starts_with("could not run"), "{err}");
        let cause = std::error::Error::source(&err).unwrap().to_string();
        assert!(!err.to_string().contains(&cause), "cause repeated: {err}");
    }

    #[test]
    fn build_info_reports_a_failing_program() {
        // The test binary itself rejects `-version` and exits with an error.
        let me = std::env::current_exe().unwrap();
        let err = build_info(Tool::Ffmpeg, &me).unwrap_err();
        assert!(matches!(err, Error::Failed { .. }), "{err:?}");
        assert!(err.to_string().contains("-version failed"), "{err}");
    }

    #[test]
    fn error_messages() {
        let err = Error::UnrecognisedVersion {
            tool: Tool::Ffprobe,
            path: PathBuf::from("p"),
        };
        assert_eq!(
            err.to_string(),
            "\"p\" -version printed something that does not look like ffprobe"
        );
    }
}

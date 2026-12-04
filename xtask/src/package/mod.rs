//! `cargo xtask package`: builds the release files this machine can build
//! into `release/<version>/`, then writes their `SHA256SUMS`:
//!
//! - Windows x64: the app's NSIS installer and the CLI as a zip file;
//! - Linux x64: the app as an AppImage and a .deb, and the CLI as a tar.gz.
//!
//! Steps: fetch the pinned FFmpeg, build the window's frontend (which also
//! lists the licences of the JavaScript it bundles), list the Rust crates'
//! licences with cargo-about, put the licence files together, build the app
//! with the Tauri CLI (adding the licence files to the bundles), build the
//! CLI, pack it with FFmpeg and the licences, and copy everything into the
//! release folder.

pub mod archive;
pub mod licences;
pub mod sources;

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use frameprint_core::about;
use frameprint_core::ffmpeg::{self as core_ffmpeg, TARGET_TRIPLE, Tool};

use crate::ffmpeg::pins::Pins;
use crate::ffmpeg::{self, BINARIES_DIR, PINS_FILE, under};

/// The version being packaged: the workspace's.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The oldest glibc the Linux builds must run on: Ubuntu 22.04's.
const OLDEST_GLIBC: (u32, u32) = (2, 35);

/// A system release files are built on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// Windows x64.
    Windows,
    /// Linux x64.
    Linux,
}

impl Platform {
    /// The platform of the target triple `triple`.
    ///
    /// # Errors
    ///
    /// For any other target.
    pub fn of(triple: &str) -> Result<Self> {
        match triple {
            "x86_64-pc-windows-msvc" => Ok(Self::Windows),
            "x86_64-unknown-linux-gnu" => Ok(Self::Linux),
            other => bail!("release files are built on Windows x64 or Linux x64, not {other}"),
        }
    }

    /// The Tauri bundle types built here, for `tauri build --bundles`.
    pub fn bundles(self) -> &'static str {
        match self {
            Self::Windows => "nsis",
            Self::Linux => "appimage,deb",
        }
    }

    /// The folders under `target/release/bundle` holding the app's packages,
    /// each with the packages' file extension.
    pub fn bundle_outputs(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Windows => &[("nsis", "exe")],
            Self::Linux => &[("appimage", "AppImage"), ("deb", "deb")],
        }
    }

    /// The CLI package's name, which is also its top folder.
    pub fn cli_package(self, version: &str) -> String {
        let system = match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
        };
        format!("frameprint-cli_{version}_{system}_x64")
    }

    /// The CLI package's file name.
    pub fn cli_archive(self, version: &str) -> String {
        let extension = match self {
            Self::Windows => "zip",
            Self::Linux => "tar.gz",
        };
        format!("{}.{extension}", self.cli_package(version))
    }

    /// A program's file name here.
    pub fn program(self, name: &str) -> String {
        match self {
            Self::Windows => format!("{name}.exe"),
            Self::Linux => name.to_owned(),
        }
    }
}

/// Builds the release files for this machine in the workspace at `root`.
///
/// # Errors
///
/// When a step fails; the message says which.
pub fn run(root: &Path) -> Result<PathBuf> {
    let platform = Platform::of(TARGET_TRIPLE)?;
    if platform == Platform::Linux {
        warn_about_newer_glibc();
    }
    ffmpeg::run(root)?;

    let target = target_dir(root)?;
    let work = target.join("package");
    fresh_dir(&work)?;
    let app = root.join("app");

    println!("Building the window's frontend");
    run_command(npm().arg("ci"), &app)?;
    run_command(npm().args(["run", "build"]), &app)?;

    println!("Listing the licences");
    let rust_app = cargo_about(root, "app/src-tauri/Cargo.toml")?;
    let rust_cli = cargo_about(root, "cli/Cargo.toml")?;
    let npm_list = read(&under(&app, &["dist", ".vite", "licenses.json"]))?;
    let ffmpeg_path = under(root, BINARIES_DIR).join(Tool::Ffmpeg.sidecar_file_name(TARGET_TRIPLE));
    let ffmpeg_info = core_ffmpeg::build_info(Tool::Ffmpeg, &ffmpeg_path)?;
    let pins = Pins::load(&under(root, PINS_FILE))?;
    let notice = licences::ffmpeg_notice(
        &about::Ffmpeg::new(ffmpeg_path, &ffmpeg_info, true),
        &ffmpeg_info.configuration,
        &pins,
    )?;
    let app_licences = work.join("licenses-app");
    stage_licences(
        root,
        &app_licences,
        &notice,
        &licences::third_party(
            VERSION,
            &licences::rust_licences(&[&rust_app])?,
            &licences::npm_packages(&npm_list)?,
        ),
    )?;
    let cli_licences = work.join("licenses-cli");
    stage_licences(
        root,
        &cli_licences,
        &notice,
        &licences::third_party(VERSION, &licences::rust_licences(&[&rust_cli])?, &[]),
    )?;

    println!("Building the app");
    let config = work.join("tauri.package.json");
    fs::write(&config, tauri_config(&app_licences))?;
    run_command(
        npm()
            .args([
                "run",
                "tauri",
                "--",
                "build",
                "--bundles",
                platform.bundles(),
                "--config",
            ])
            .arg(&config)
            // Tauri's cargo runs in app/src-tauri: the bundles must still
            // land where they are looked for below.
            .env("CARGO_TARGET_DIR", &target),
        &app,
    )?;

    println!("Building the CLI");
    let cli_target = target.join("cli");
    run_command(
        Command::new("cargo")
            .args([
                "build",
                "--release",
                "--locked",
                "--package",
                "frameprint-cli",
            ])
            .arg("--target-dir")
            .arg(&cli_target)
            .env(
                "RUSTFLAGS",
                cli_rustflags(platform, std::env::var("RUSTFLAGS").ok()),
            ),
        root,
    )?;

    let out = under(root, &["release", VERSION]);
    fs::create_dir_all(&out).with_context(|| format!("could not create {}", out.display()))?;
    for (folder, extension) in platform.bundle_outputs() {
        let found = bundles_in(
            &under(&target, &["release", "bundle", folder]),
            extension,
            VERSION,
        )?;
        for file in found {
            copy_into(&file, &out)?;
        }
    }
    pack_cli(root, platform, &cli_target, &cli_licences, &work, &out)?;
    archive::write_checksums(&out)?;

    println!("\nRelease files in {}:", out.display());
    for entry in fs::read_dir(&out)?.filter_map(Result::ok) {
        println!("  {}", entry.file_name().to_string_lossy());
    }
    Ok(out)
}

/// Puts the licence files shipped with a program into `dest`: frameprint's
/// own licence, the GNU texts FFmpeg's licence refers to, the FFmpeg notice
/// and the third-party list.
fn stage_licences(root: &Path, dest: &Path, ffmpeg_notice: &str, third_party: &str) -> Result<()> {
    fresh_dir(dest)?;
    fs::copy(root.join("LICENSE"), dest.join("LICENSE.txt")).context("could not copy LICENSE")?;
    for text in ["LGPL-3.0.txt", "GPL-3.0.txt"] {
        fs::copy(under(root, &["licenses", text]), dest.join(text))
            .with_context(|| format!("could not copy licenses/{text}"))?;
    }
    fs::write(dest.join("FFmpeg.txt"), ffmpeg_notice)?;
    fs::write(dest.join("third-party-licenses.txt"), third_party)?;
    Ok(())
}

/// The Tauri settings added for packaging: the licence files go into the
/// bundles as a `licenses` folder next to the app.
pub fn tauri_config(licences: &Path) -> String {
    let source = format!("{}/", licences.display()).replace('\\', "/");
    serde_json::json!({ "bundle": { "resources": { source: "licenses/" } } }).to_string()
}

/// The compiler flags for the CLI: on Windows the C runtime is linked in, so
/// it runs without the Visual C++ Redistributable (Tauri does the same for
/// the app). `existing` flags are kept. The CLI has its own target folder, so
/// these flags do not make the next ordinary build start over.
pub fn cli_rustflags(platform: Platform, existing: Option<String>) -> String {
    let mut flags = existing.unwrap_or_default();
    if platform == Platform::Windows {
        if !flags.is_empty() {
            flags.push(' ');
        }
        flags.push_str("-C target-feature=+crt-static");
    }
    flags
}

/// The CLI package: the program, FFmpeg under its plain names (the CLI looks
/// for `ffmpeg` and `ffprobe` next to itself), the licences and a README.
fn pack_cli(
    root: &Path,
    platform: Platform,
    target: &Path,
    licences: &Path,
    work: &Path,
    out: &Path,
) -> Result<()> {
    let folder = work.join(platform.cli_package(VERSION));
    fresh_dir(&folder)?;
    let program = platform.program("frameprint-cli");
    fs::copy(under(target, &["release", &program]), folder.join(&program))
        .with_context(|| format!("could not copy {program}"))?;
    let binaries = under(root, BINARIES_DIR);
    for tool in Tool::ALL {
        fs::copy(
            binaries.join(tool.sidecar_file_name(TARGET_TRIPLE)),
            folder.join(tool.file_name(TARGET_TRIPLE)),
        )
        .with_context(|| format!("could not copy {tool}"))?;
    }
    fs::copy(root.join("LICENSE"), folder.join("LICENSE.txt"))?;
    let licence_folder = folder.join("licenses");
    fresh_dir(&licence_folder)?;
    for entry in fs::read_dir(licences)? {
        let entry = entry?;
        fs::copy(entry.path(), licence_folder.join(entry.file_name()))?;
    }
    fs::write(folder.join("README.txt"), cli_readme(platform))?;

    let dest = out.join(platform.cli_archive(VERSION));
    match platform {
        Platform::Windows => archive::zip_dir(&folder, &dest),
        Platform::Linux => archive::tar_gz_dir(&folder, &dest),
    }
}

/// The README in the CLI package.
pub fn cli_readme(platform: Platform) -> String {
    let program = match platform {
        Platform::Windows => "frameprint-cli.exe",
        Platform::Linux => "./frameprint-cli",
    };
    format!(
        "frameprint-cli {VERSION}\n\
         \n\
         Turns a video into a film barcode from the command line.\n\
         \n\
         \x20 {program} film.mkv -o barcode.png\n\
         \x20 {program} --help\n\
         \n\
         FFmpeg (ffmpeg and ffprobe) comes with it and must stay in this folder,\n\
         or be given with --ffmpeg. The licences of frameprint, FFmpeg and the\n\
         libraries frameprint is built with are in LICENSE.txt and licenses/.\n\
         \n\
         {}\n",
        about::REPOSITORY
    )
}

/// The files named like a release of `version` with `extension` in `dir`.
///
/// # Errors
///
/// When there are none: the build made no such package.
pub fn bundles_in(dir: &Path, extension: &str, version: &str) -> Result<Vec<PathBuf>> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .with_context(|| format!("no packages were made in {}", dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path.extension().is_some_and(|ext| ext == extension)
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().contains(&format!("_{version}_")))
        })
        .collect();
    found.sort();
    if found.is_empty() {
        bail!("no .{extension} for version {version} in {}", dir.display());
    }
    Ok(found)
}

/// The glibc version in `ldd --version`'s first line, e.g.
/// `ldd (Ubuntu GLIBC 2.35-0ubuntu3.8) 2.35`.
pub fn glibc_version(ldd_output: &str) -> Option<(u32, u32)> {
    let last = ldd_output.lines().next()?.split_whitespace().last()?;
    let (major, minor) = last.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// What to say about a machine with `glibc`, if anything.
pub fn glibc_warning(glibc: (u32, u32)) -> Option<String> {
    (glibc > OLDEST_GLIBC).then(|| {
        format!(
            "warning: this system has glibc {}.{}, newer than Ubuntu 22.04's {}.{}, so the \
             AppImage and .deb built here will not start on Ubuntu 22.04. Build release files \
             on Ubuntu 22.04 (a VM, a container or the \"Build release files\" workflow).",
            glibc.0, glibc.1, OLDEST_GLIBC.0, OLDEST_GLIBC.1
        )
    })
}

fn warn_about_newer_glibc() {
    let output = Command::new("ldd").arg("--version").output();
    match output
        .ok()
        .and_then(|o| glibc_version(&String::from_utf8_lossy(&o.stdout)))
    {
        Some(glibc) => {
            if let Some(warning) = glibc_warning(glibc) {
                eprintln!("{warning}");
            }
        }
        None => eprintln!("warning: could not tell this system's glibc version"),
    }
}

/// Lists the licences of the crates `manifest` (relative to `root`) is built
/// from, as cargo-about's JSON.
fn cargo_about(root: &Path, manifest: &str) -> Result<String> {
    let output = Command::new("cargo")
        .current_dir(root)
        .args([
            "about", "generate", "--format", "json", "--locked", "--fail",
        ])
        .args(["--config", "about.toml", "--manifest-path", manifest])
        .output()
        .context("could not run cargo")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("no such command") {
            bail!("cargo-about is not installed; run `make package-tools` once");
        }
        bail!("cargo about failed for {manifest}:\n{stderr}");
    }
    String::from_utf8(output.stdout).context("cargo about wrote something that is not UTF-8")
}

/// npm: on Windows a batch file, which `Command` must name in full.
fn npm() -> Command {
    Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" })
}

fn run_command(command: &mut Command, dir: &Path) -> Result<()> {
    let shown = format!("{command:?}");
    let status = command
        .current_dir(dir)
        .status()
        .with_context(|| format!("could not run {shown}"))?;
    if !status.success() {
        bail!("{shown} failed ({status})");
    }
    Ok(())
}

/// Cargo's output folder, as an absolute path: see [`resolve_target_dir`].
fn target_dir(root: &Path) -> Result<PathBuf> {
    let current = std::env::current_dir().context("could not tell the current folder")?;
    Ok(resolve_target_dir(
        root,
        std::env::var_os("CARGO_TARGET_DIR").as_deref(),
        &current,
    ))
}

/// Cargo's output folder for the workspace at `root`: `target` in it, or
/// `variable` (`CARGO_TARGET_DIR`) when set. A relative `variable` counts
/// from `current`, the folder cargo was started in, as cargo reads it. The
/// result is absolute, so the tools started from other folders (Tauri from
/// `app`, its cargo from `app/src-tauri`) all use the same folder.
pub fn resolve_target_dir(root: &Path, variable: Option<&OsStr>, current: &Path) -> PathBuf {
    match variable.filter(|dir| !dir.is_empty()) {
        Some(dir) => current.join(dir),
        None => root.join("target"),
    }
}

/// Empties `dir`, making it if needed.
fn fresh_dir(dir: &Path) -> Result<()> {
    if dir.exists() {
        fs::remove_dir_all(dir).with_context(|| format!("could not empty {}", dir.display()))?;
    }
    fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))
}

fn copy_into(file: &Path, dir: &Path) -> Result<()> {
    let name = file.file_name().context("a package has no file name")?;
    fs::copy(file, dir.join(name)).with_context(|| format!("could not copy {}", file.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn release_files_are_built_on_windows_and_linux_x64_only() {
        assert_eq!(
            Platform::of("x86_64-pc-windows-msvc").unwrap(),
            Platform::Windows
        );
        assert_eq!(
            Platform::of("x86_64-unknown-linux-gnu").unwrap(),
            Platform::Linux
        );
        let err = Platform::of("aarch64-unknown-linux-gnu").unwrap_err();
        assert_eq!(
            err.to_string(),
            "release files are built on Windows x64 or Linux x64, not aarch64-unknown-linux-gnu"
        );
    }

    #[test]
    fn each_platform_has_its_packages() {
        assert_eq!(Platform::Windows.bundles(), "nsis");
        assert_eq!(Platform::Linux.bundles(), "appimage,deb");
        assert_eq!(Platform::Windows.bundle_outputs(), [("nsis", "exe")]);
        assert_eq!(
            Platform::Linux.bundle_outputs(),
            [("appimage", "AppImage"), ("deb", "deb")]
        );
        assert_eq!(
            Platform::Windows.cli_archive("1.0.0"),
            "frameprint-cli_1.0.0_windows_x64.zip"
        );
        assert_eq!(
            Platform::Linux.cli_archive("1.0.0"),
            "frameprint-cli_1.0.0_linux_x64.tar.gz"
        );
        assert_eq!(
            Platform::Windows.program("frameprint-cli"),
            "frameprint-cli.exe"
        );
        assert_eq!(Platform::Linux.program("frameprint-cli"), "frameprint-cli");
    }

    #[test]
    fn the_windows_cli_has_the_c_runtime_built_in() {
        assert_eq!(
            cli_rustflags(Platform::Windows, None),
            "-C target-feature=+crt-static"
        );
        assert_eq!(
            cli_rustflags(Platform::Windows, Some("-D warnings".to_owned())),
            "-D warnings -C target-feature=+crt-static"
        );
        assert_eq!(cli_rustflags(Platform::Linux, None), "");
        assert_eq!(
            cli_rustflags(Platform::Linux, Some("-D warnings".to_owned())),
            "-D warnings"
        );
    }

    #[test]
    fn the_version_is_the_workspaces() {
        assert_eq!(VERSION, about::VERSION);
    }

    #[test]
    fn the_cli_readme_shows_how_to_run_it_here() {
        let windows = cli_readme(Platform::Windows);
        assert!(windows.starts_with(&format!("frameprint-cli {VERSION}\n")));
        assert!(windows.contains("\n  frameprint-cli.exe film.mkv -o barcode.png\n"));
        assert!(cli_readme(Platform::Linux).contains("\n  ./frameprint-cli --help\n"));
        assert!(windows.ends_with("https://github.com/AleksaMCode/frameprint\n"));
    }

    #[test]
    fn the_licence_folder_is_added_to_the_bundles() {
        let config = tauri_config(&Path::new("C:\\work").join("licenses-app"));
        let value: serde_json::Value = serde_json::from_str(&config).unwrap();
        let resources = value["bundle"]["resources"].as_object().unwrap();
        assert_eq!(resources.len(), 1);
        let (source, dest) = resources.iter().next().unwrap();
        assert!(source.ends_with("/licenses-app/"), "{source}");
        assert!(!source.contains('\\'), "{source}");
        assert_eq!(dest, "licenses/");
    }

    #[test]
    fn only_this_versions_packages_are_taken() {
        let dir = TempDir::new().unwrap();
        for name in [
            "frameprint_1.0.0_amd64.deb",
            "frameprint_0.9.0_amd64.deb",
            "frameprint_1.0.0_amd64.AppImage",
            "notes.txt",
        ] {
            fs::write(dir.path().join(name), b"").unwrap();
        }
        let found = bundles_in(dir.path(), "deb", "1.0.0").unwrap();
        assert_eq!(found, [dir.path().join("frameprint_1.0.0_amd64.deb")]);
        let err = bundles_in(dir.path(), "exe", "1.0.0").unwrap_err();
        assert!(
            err.to_string().starts_with("no .exe for version 1.0.0"),
            "{err}"
        );
        assert!(bundles_in(&dir.path().join("missing"), "deb", "1.0.0").is_err());
    }

    #[test]
    fn glibc_is_read_from_ldd() {
        assert_eq!(
            glibc_version("ldd (Ubuntu GLIBC 2.35-0ubuntu3.8) 2.35\nCopyright (C) 2022"),
            Some((2, 35))
        );
        assert_eq!(glibc_version("ldd (GNU libc) 2.43\n"), Some((2, 43)));
        assert_eq!(glibc_version("musl libc\n"), None);
        assert_eq!(glibc_version(""), None);
    }

    #[test]
    fn only_a_newer_glibc_than_ubuntu_22_04s_is_warned_about() {
        assert_eq!(glibc_warning((2, 35)), None);
        assert_eq!(glibc_warning((2, 31)), None);
        let warning = glibc_warning((2, 43)).unwrap();
        assert!(
            warning.contains("glibc 2.43, newer than Ubuntu 22.04's 2.35"),
            "{warning}"
        );
    }

    #[test]
    fn licence_files_are_put_together() {
        let root = TempDir::new().unwrap();
        fs::write(root.path().join("LICENSE"), "MIT").unwrap();
        fs::create_dir(root.path().join("licenses")).unwrap();
        fs::write(root.path().join("licenses").join("LGPL-3.0.txt"), "LGPL").unwrap();
        fs::write(root.path().join("licenses").join("GPL-3.0.txt"), "GPL").unwrap();
        let dest = root.path().join("out");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("stale.txt"), "old").unwrap();

        stage_licences(root.path(), &dest, "notice", "list").unwrap();
        let mut names: Vec<String> = fs::read_dir(&dest)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "FFmpeg.txt",
                "GPL-3.0.txt",
                "LGPL-3.0.txt",
                "LICENSE.txt",
                "third-party-licenses.txt"
            ]
        );
        assert_eq!(
            fs::read_to_string(dest.join("FFmpeg.txt")).unwrap(),
            "notice"
        );
        assert_eq!(fs::read_to_string(dest.join("LICENSE.txt")).unwrap(), "MIT");

        fs::remove_file(root.path().join("licenses").join("GPL-3.0.txt")).unwrap();
        assert!(stage_licences(root.path(), &dest, "notice", "list").is_err());
    }

    #[test]
    fn the_workspace_has_the_gnu_texts_ffmpegs_licence_needs() {
        let root = crate::workspace_root();
        for (file, first_line) in [
            ("LGPL-3.0.txt", "GNU LESSER GENERAL PUBLIC LICENSE"),
            ("GPL-3.0.txt", "GNU GENERAL PUBLIC LICENSE"),
        ] {
            let text = fs::read_to_string(under(root, &["licenses", file])).unwrap();
            assert_eq!(text.lines().next().unwrap().trim(), first_line);
            assert!(text.contains("Version 3, 29 June 2007"));
        }
    }

    #[test]
    fn the_target_folder_is_always_absolute() {
        let root = Path::new(if cfg!(windows) { "C:\\work" } else { "/work" });
        let current = root.join("somewhere");
        // Unset or empty: the workspace's own target folder.
        assert_eq!(
            resolve_target_dir(root, None, &current),
            root.join("target")
        );
        assert_eq!(
            resolve_target_dir(root, Some(OsStr::new("")), &current),
            root.join("target")
        );
        // Relative: from the folder cargo was started in, as cargo reads it.
        let relative = Path::new("build").join("out");
        let resolved = resolve_target_dir(root, Some(relative.as_os_str()), &current);
        assert_eq!(resolved, current.join("build").join("out"));
        assert!(resolved.is_absolute());
        // Absolute: as it is.
        let elsewhere = if cfg!(windows) {
            "D:\\cache\\target"
        } else {
            "/cache/target"
        };
        assert_eq!(
            resolve_target_dir(root, Some(OsStr::new(elsewhere)), &current),
            Path::new(elsewhere)
        );
        // So the Tauri config and the licence folder under it are absolute
        // too, wherever Tauri runs.
        let config = tauri_config(&resolved.join("package").join("licenses-app"));
        let value: serde_json::Value = serde_json::from_str(&config).unwrap();
        let (source, _) = value["bundle"]["resources"]
            .as_object()
            .unwrap()
            .iter()
            .next()
            .unwrap();
        assert!(Path::new(source).is_absolute(), "{source}");
    }

    #[test]
    fn a_failing_command_names_itself() {
        let dir = TempDir::new().unwrap();
        let err = run_command(
            Command::new("cargo").arg("no-such-subcommand-here"),
            dir.path(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("no-such-subcommand-here"), "{err}");
        assert!(run_command(&mut Command::new("no-such-program-anywhere"), dir.path()).is_err());
    }
}

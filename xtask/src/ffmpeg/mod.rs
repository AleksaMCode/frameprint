//! `cargo xtask fetch-ffmpeg`: installs the pinned FFmpeg build for this
//! machine as Tauri sidecars in `app/src-tauri/binaries/`.
//!
//! Steps: skip if the stamp file says this exact build is already installed;
//! otherwise download the archive, check its SHA-256, extract `ffmpeg` and
//! `ffprobe` under their sidecar names, and write the stamp. Finally both
//! executables are run once to confirm they work and are LGPL builds; if not,
//! the stamp is removed so the next run installs them again.

pub mod archive;
pub mod checksum;
pub mod pins;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use frameprint_core::ffmpeg::{self as core_ffmpeg, BuildInfo, TARGET_TRIPLE, Tool};

use archive::Wanted;
use pins::{Build, Pins};

/// Pins file, relative to the workspace root.
pub const PINS_FILE: &[&str] = &["xtask", "ffmpeg.toml"];
/// Sidecar folder, relative to the workspace root.
pub const BINARIES_DIR: &[&str] = &["app", "src-tauri", "binaries"];
/// Downloads larger than this are cut off (the checksum then fails).
const MAX_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;

/// Opens a URL for reading.
pub type Opener<'a> = dyn FnMut(&str) -> Result<Box<dyn Read>> + 'a;

/// Runs an installed tool and reports its version and build configuration.
pub type Inspector<'a> = dyn Fn(Tool, &Path) -> Result<BuildInfo, core_ffmpeg::Error> + 'a;

/// What [`install`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The pinned build was already installed; nothing was downloaded.
    UpToDate,
    /// The pinned build was downloaded and installed.
    Installed,
}

/// Runs the whole task for the machine xtask was built for.
pub fn run(root: &Path) -> Result<Outcome> {
    run_with(root, TARGET_TRIPLE, &mut download, &core_ffmpeg::build_info)
}

/// Runs the whole task for `triple` in the workspace at `root`, downloading
/// with `open` and checking the installed tools with `inspect`.
pub fn run_with(
    root: &Path,
    triple: &str,
    open: &mut Opener<'_>,
    inspect: &Inspector<'_>,
) -> Result<Outcome> {
    let pins = Pins::load(&under(root, PINS_FILE))?;
    let build = pins.for_triple(triple)?;
    let dest = under(root, BINARIES_DIR);
    let outcome = install(&pins, build, &dest, open)?;

    for (tool, path, info) in verify(&dest, &build.triple, inspect)? {
        println!("{tool} {} works: {}", info.version, path.display());
    }
    match outcome {
        Outcome::UpToDate => println!(
            "FFmpeg {} for {} is already up to date",
            pins.version, build.triple
        ),
        Outcome::Installed => println!("Installed FFmpeg {} for {}", pins.version, build.triple),
    }
    Ok(outcome)
}

/// Installs `build` into `dest` unless it is already there, using `open` to
/// download the archive.
pub fn install(pins: &Pins, build: &Build, dest: &Path, open: &mut Opener<'_>) -> Result<Outcome> {
    let stamp = stamp_path(dest, &build.triple);
    let wanted: Vec<Wanted> = Tool::ALL
        .iter()
        .map(|&tool| Wanted {
            file_name: tool.file_name(&build.triple),
            dest: sidecar_path(dest, tool, &build.triple),
        })
        .collect();
    if is_up_to_date(&stamp, &build.sha256, &wanted) {
        return Ok(Outcome::UpToDate);
    }

    // Remove the old stamp first: if anything below fails, the next run must
    // not think the half-finished install is complete.
    if stamp.exists() {
        fs::remove_file(&stamp).with_context(|| format!("could not remove {}", stamp.display()))?;
    }
    let download_dir = dest.join(".download");
    fs::create_dir_all(&download_dir)
        .with_context(|| format!("could not create {}", download_dir.display()))?;

    let result = download_and_extract(pins, build, &download_dir, &wanted, open);
    // Best effort: the archive is no longer needed whether or not this worked.
    let _ = fs::remove_dir_all(&download_dir);
    result?;

    fs::write(&stamp, format!("{}\n", build.sha256))
        .with_context(|| format!("could not write {}", stamp.display()))?;
    Ok(Outcome::Installed)
}

/// Runs both installed tools once with `inspect`. If either cannot be run, is
/// not recognised, or is not an LGPL build, the stamp is removed, so the next
/// run downloads and installs them again instead of trusting a broken install.
pub fn verify(
    dest: &Path,
    triple: &str,
    inspect: &Inspector<'_>,
) -> Result<Vec<(Tool, PathBuf, BuildInfo)>> {
    let checked: Result<Vec<_>> = Tool::ALL
        .iter()
        .map(|&tool| {
            let path = sidecar_path(dest, tool, triple);
            let info = inspect(tool, &path)?;
            if !info.is_lgpl() {
                bail!(
                    "{} is not an LGPL build (configured with --enable-gpl or --enable-nonfree)",
                    path.display()
                );
            }
            Ok((tool, path, info))
        })
        .collect();
    checked.map_err(|err| {
        // Best effort: the error below matters more than a failed cleanup.
        let _ = fs::remove_file(stamp_path(dest, triple));
        err.context("the installed FFmpeg does not work; the next run will install it again")
    })
}

fn download_and_extract(
    pins: &Pins,
    build: &Build,
    download_dir: &Path,
    wanted: &[Wanted],
    open: &mut Opener<'_>,
) -> Result<()> {
    let url = pins.url(build);
    println!("Downloading {url}");
    let archive_path = download_dir.join(&build.asset);
    let reader = open(&url)?;
    checksum::save_verified(
        reader.take(MAX_DOWNLOAD_BYTES),
        &archive_path,
        &build.sha256,
    )?;
    println!("Checksum OK, extracting");
    archive::extract(&archive_path, build.kind(), wanted)
}

/// `root` joined with each part, so separators match the platform.
pub fn under(root: &Path, parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

fn stamp_path(dest: &Path, triple: &str) -> PathBuf {
    dest.join(format!(".ffmpeg-{triple}.sha256"))
}

fn sidecar_path(dest: &Path, tool: Tool, triple: &str) -> PathBuf {
    dest.join(tool.sidecar_file_name(triple))
}

fn is_up_to_date(stamp: &Path, sha256: &str, wanted: &[Wanted]) -> bool {
    fs::read_to_string(stamp).is_ok_and(|content| content.trim() == sha256)
        && wanted.iter().all(|w| w.dest.is_file())
}

/// Opens `url` over HTTPS and reports progress on stderr.
fn download(url: &str) -> Result<Box<dyn Read>> {
    let response = ureq::get(url)
        .call()
        .with_context(|| format!("could not download {url}"))?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    Ok(Box::new(Progress::new(
        response.into_body().into_reader(),
        total,
    )))
}

/// Wraps a reader and prints every 10% of `total` bytes read.
struct Progress<R> {
    inner: R,
    total: Option<u64>,
    done: u64,
    shown: u64,
}

impl<R> Progress<R> {
    fn new(inner: R, total: Option<u64>) -> Self {
        Self {
            inner,
            total,
            done: 0,
            shown: 0,
        }
    }
}

/// Which 10% step `done` of `total` has reached (0 to 10).
fn tenths(done: u64, total: u64) -> u64 {
    done.saturating_mul(10)
        .checked_div(total)
        .map_or(10, |step| step.min(10))
}

impl<R: Read> Read for Progress<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.done = self
            .done
            .saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
        if let Some(total) = self.total {
            let step = tenths(self.done, total);
            if step > self.shown {
                self.shown = step;
                eprintln!("  {}%", step * 10);
            }
        }
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::archive::tests::{make_tar_xz, make_zip};
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::Cursor;
    use tempfile::TempDir;

    /// A fake release: an archive file plus pins that point at it.
    struct Fixture {
        _dir: TempDir,
        dest: PathBuf,
        archive: Vec<u8>,
        pins: Pins,
    }

    fn fixture(triple: &str) -> Fixture {
        let dir = TempDir::new().unwrap();
        let windows = triple.contains("windows");
        let (asset, exe) = if windows {
            ("ffmpeg-test.zip", ".exe")
        } else {
            ("ffmpeg-test.tar.xz", "")
        };
        let archive_path = dir.path().join(asset);
        let ffmpeg = format!("ffmpeg-test/bin/ffmpeg{exe}");
        let ffprobe = format!("ffmpeg-test/bin/ffprobe{exe}");
        let entries: &[(&str, &[u8])] = &[(&ffmpeg, b"FFMPEG"), (&ffprobe, b"FFPROBE")];
        if windows {
            make_zip(&archive_path, entries);
        } else {
            make_tar_xz(&archive_path, entries);
        }
        let archive = fs::read(&archive_path).unwrap();
        let sha = hex::encode(Sha256::digest(&archive));
        let pins = Pins::parse(&format!(
            "release = \"r\"\nversion = \"v\"\n[[target]]\ntriple = \"{triple}\"\nasset = \"{asset}\"\nsha256 = \"{sha}\"\n"
        ))
        .unwrap();
        Fixture {
            dest: dir.path().join("binaries"),
            _dir: dir,
            archive,
            pins,
        }
    }

    /// An opener that serves `data` and counts how often it was called.
    fn serve(
        data: Vec<u8>,
        calls: &mut Vec<String>,
    ) -> impl FnMut(&str) -> Result<Box<dyn Read>> + '_ {
        move |url| {
            calls.push(url.to_owned());
            Ok(Box::new(Cursor::new(data.clone())))
        }
    }

    fn check_install(triple: &str, exe: &str) {
        let fx = fixture(triple);
        let build = &fx.pins.targets[0];
        let mut calls = Vec::new();
        let outcome = install(
            &fx.pins,
            build,
            &fx.dest,
            &mut serve(fx.archive.clone(), &mut calls),
        )
        .unwrap();
        assert_eq!(outcome, Outcome::Installed);
        assert_eq!(
            calls,
            [format!(
                "https://github.com/BtbN/FFmpeg-Builds/releases/download/r/{}",
                build.asset
            )]
        );
        assert_eq!(
            fs::read(fx.dest.join(format!("ffmpeg-{triple}{exe}"))).unwrap(),
            b"FFMPEG"
        );
        assert_eq!(
            fs::read(fx.dest.join(format!("ffprobe-{triple}{exe}"))).unwrap(),
            b"FFPROBE"
        );
        assert_eq!(
            fs::read_to_string(fx.dest.join(format!(".ffmpeg-{triple}.sha256"))).unwrap(),
            format!("{}\n", build.sha256)
        );
        assert!(!fx.dest.join(".download").exists());
    }

    #[test]
    fn installs_windows_build_from_zip() {
        check_install("x86_64-pc-windows-msvc", ".exe");
    }

    #[test]
    fn installs_linux_build_from_tar_xz() {
        check_install("x86_64-unknown-linux-gnu", "");
    }

    #[test]
    fn second_run_downloads_nothing() {
        let fx = fixture("x86_64-unknown-linux-gnu");
        let build = &fx.pins.targets[0];
        let mut calls = Vec::new();
        install(
            &fx.pins,
            build,
            &fx.dest,
            &mut serve(fx.archive.clone(), &mut calls),
        )
        .unwrap();
        let outcome = install(
            &fx.pins,
            build,
            &fx.dest,
            &mut serve(fx.archive.clone(), &mut calls),
        )
        .unwrap();
        assert_eq!(outcome, Outcome::UpToDate);
        assert_eq!(calls.len(), 1);
    }

    #[test]
    fn reinstalls_when_a_binary_is_missing_or_the_pin_changes() {
        let fx = fixture("x86_64-unknown-linux-gnu");
        let build = &fx.pins.targets[0];
        let mut calls = Vec::new();
        install(
            &fx.pins,
            build,
            &fx.dest,
            &mut serve(fx.archive.clone(), &mut calls),
        )
        .unwrap();

        fs::remove_file(fx.dest.join("ffprobe-x86_64-unknown-linux-gnu")).unwrap();
        let outcome = install(
            &fx.pins,
            build,
            &fx.dest,
            &mut serve(fx.archive.clone(), &mut calls),
        )
        .unwrap();
        assert_eq!(outcome, Outcome::Installed);

        fs::write(
            fx.dest.join(".ffmpeg-x86_64-unknown-linux-gnu.sha256"),
            "old\n",
        )
        .unwrap();
        let outcome = install(
            &fx.pins,
            build,
            &fx.dest,
            &mut serve(fx.archive.clone(), &mut calls),
        )
        .unwrap();
        assert_eq!(outcome, Outcome::Installed);
        assert_eq!(calls.len(), 3);
    }

    #[test]
    fn checksum_mismatch_installs_nothing() {
        let fx = fixture("x86_64-unknown-linux-gnu");
        let build = &fx.pins.targets[0];
        let mut tampered = fx.archive.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        let mut calls = Vec::new();
        let err = install(&fx.pins, build, &fx.dest, &mut serve(tampered, &mut calls)).unwrap_err();
        assert!(format!("{err:#}").contains("checksum mismatch"), "{err:#}");
        assert!(!fx.dest.join("ffmpeg-x86_64-unknown-linux-gnu").exists());
        assert!(
            !fx.dest
                .join(".ffmpeg-x86_64-unknown-linux-gnu.sha256")
                .exists()
        );
        assert!(!fx.dest.join(".download").exists());
    }

    #[test]
    fn failed_reinstall_removes_the_old_stamp() {
        let fx = fixture("x86_64-unknown-linux-gnu");
        let build = &fx.pins.targets[0];
        let stamp = fx.dest.join(".ffmpeg-x86_64-unknown-linux-gnu.sha256");
        fs::create_dir_all(&fx.dest).unwrap();
        fs::write(&stamp, "old\n").unwrap();
        let mut failing = |_: &str| -> Result<Box<dyn Read>> { bail!("offline") };
        let err = install(&fx.pins, build, &fx.dest, &mut failing).unwrap_err();
        assert_eq!(format!("{err:#}"), "offline");
        assert!(!stamp.exists());
    }

    const LINUX: &str = "x86_64-unknown-linux-gnu";

    /// Installs the fake release and returns the fixture and stamp path.
    fn installed() -> (Fixture, PathBuf) {
        let fx = fixture(LINUX);
        let mut calls = Vec::new();
        install(
            &fx.pins,
            &fx.pins.targets[0],
            &fx.dest,
            &mut serve(fx.archive.clone(), &mut calls),
        )
        .unwrap();
        let stamp = fx.dest.join(format!(".ffmpeg-{LINUX}.sha256"));
        assert!(stamp.is_file());
        (fx, stamp)
    }

    fn info(configuration: &str) -> BuildInfo {
        BuildInfo {
            version: "n9.1".to_owned(),
            configuration: configuration.to_owned(),
        }
    }

    #[test]
    fn verify_keeps_the_stamp_when_both_tools_work() {
        let (fx, stamp) = installed();
        let checked = verify(&fx.dest, LINUX, &|_, _| Ok(info("--enable-version3"))).unwrap();
        let tools: Vec<Tool> = checked.iter().map(|(tool, _, _)| *tool).collect();
        assert_eq!(tools, Tool::ALL);
        assert_eq!(checked[1].1, fx.dest.join(format!("ffprobe-{LINUX}")));
        assert!(stamp.is_file());
    }

    #[test]
    fn verify_removes_the_stamp_when_a_tool_cannot_be_inspected() {
        let (fx, stamp) = installed();
        let err = verify(&fx.dest, LINUX, &|tool, path| match tool {
            Tool::Ffmpeg => Ok(info("")),
            Tool::Ffprobe => Err(core_ffmpeg::Error::UnrecognisedVersion {
                tool,
                path: path.to_path_buf(),
            }),
        })
        .unwrap_err();
        let message = format!("{err:#}");
        assert!(
            message.contains("next run will install it again"),
            "{message}"
        );
        assert!(message.contains("does not look like ffprobe"), "{message}");
        assert!(!stamp.exists());
    }

    #[test]
    fn verify_removes_the_stamp_for_a_gpl_build() {
        let (fx, stamp) = installed();
        let err = verify(&fx.dest, LINUX, &|_, _| Ok(info("--enable-gpl"))).unwrap_err();
        assert!(format!("{err:#}").contains("not an LGPL build"), "{err:#}");
        assert!(!stamp.exists());
    }

    #[test]
    fn broken_sidecar_is_reinstalled_on_the_next_run() {
        // The fake sidecars hold text, not programs, like a truncated download:
        // running them fails, so verify must drop the stamp and the next
        // install must download again instead of reporting "up to date".
        let (fx, stamp) = installed();
        let err = verify(&fx.dest, LINUX, &core_ffmpeg::build_info).unwrap_err();
        assert!(format!("{err:#}").contains("does not work"), "{err:#}");
        assert!(!stamp.exists());

        let mut calls = Vec::new();
        let outcome = install(
            &fx.pins,
            &fx.pins.targets[0],
            &fx.dest,
            &mut serve(fx.archive.clone(), &mut calls),
        )
        .unwrap();
        assert_eq!(outcome, Outcome::Installed);
        assert_eq!(calls.len(), 1);
    }

    /// A temporary workspace whose `xtask/ffmpeg.toml` pins the fixture's
    /// archive.
    fn workspace(fx: &Fixture) -> TempDir {
        let root = TempDir::new().unwrap();
        let build = &fx.pins.targets[0];
        let pins_file = under(root.path(), PINS_FILE);
        fs::create_dir_all(pins_file.parent().unwrap()).unwrap();
        fs::write(
            &pins_file,
            format!(
                "release = \"{}\"\nversion = \"{}\"\n[[target]]\ntriple = \"{}\"\nasset = \"{}\"\nsha256 = \"{}\"\n",
                fx.pins.release, fx.pins.version, build.triple, build.asset, build.sha256
            ),
        )
        .unwrap();
        root
    }

    #[test]
    fn run_with_installs_then_reports_up_to_date() {
        let fx = fixture(LINUX);
        let root = workspace(&fx);
        let lgpl = |_: Tool, _: &Path| Ok(info("--enable-version3"));
        let mut calls = Vec::new();
        let first = run_with(
            root.path(),
            LINUX,
            &mut serve(fx.archive.clone(), &mut calls),
            &lgpl,
        )
        .unwrap();
        assert_eq!(first, Outcome::Installed);
        let second = run_with(
            root.path(),
            LINUX,
            &mut serve(fx.archive.clone(), &mut calls),
            &lgpl,
        )
        .unwrap();
        assert_eq!(second, Outcome::UpToDate);
        assert_eq!(calls.len(), 1);
        assert!(
            under(root.path(), BINARIES_DIR)
                .join(format!("ffmpeg-{LINUX}"))
                .is_file()
        );
    }

    #[test]
    fn run_with_reports_a_broken_install_and_drops_the_stamp() {
        let fx = fixture(LINUX);
        let root = workspace(&fx);
        let mut calls = Vec::new();
        let err = run_with(
            root.path(),
            LINUX,
            &mut serve(fx.archive.clone(), &mut calls),
            &core_ffmpeg::build_info,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("does not work"), "{err:#}");
        assert!(
            !under(root.path(), BINARIES_DIR)
                .join(format!(".ffmpeg-{LINUX}.sha256"))
                .exists()
        );
    }

    #[test]
    fn run_with_rejects_an_unpinned_platform() {
        let fx = fixture(LINUX);
        let root = workspace(&fx);
        let mut calls = Vec::new();
        let err = run_with(
            root.path(),
            "riscv64gc-unknown-linux-gnu",
            &mut serve(fx.archive.clone(), &mut calls),
            &|_, _| Ok(info("")),
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("no pinned FFmpeg build for riscv64gc"),
            "{err:#}"
        );
        assert_eq!(calls, Vec::<String>::new());
    }

    #[test]
    fn run_reports_the_installed_sidecars_as_up_to_date() {
        // Uses the real workspace. Runs only when `cargo xtask fetch-ffmpeg`
        // has installed FFmpeg, so it never downloads anything itself.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let stamp = stamp_path(&under(root, BINARIES_DIR), TARGET_TRIPLE);
        if !stamp.is_file() {
            assert!(
                std::env::var_os("FRAMEPRINT_REQUIRE_FFMPEG").is_none_or(|v| v != "1"),
                "FFmpeg is not installed; run `cargo xtask fetch-ffmpeg`"
            );
            eprintln!("skipped: FFmpeg is not installed");
            return;
        }
        assert_eq!(run(root).unwrap(), Outcome::UpToDate);
    }

    /// Serves one HTTP response on 127.0.0.1 and returns a URL for it.
    fn serve_http_once(status: &'static str, body: &'static [u8]) -> String {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0_u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(body).unwrap();
        });
        format!("http://{address}/ffmpeg.zip")
    }

    #[test]
    fn download_streams_the_response_body() {
        let url = serve_http_once("200 OK", b"archive bytes");
        let mut body = Vec::new();
        download(&url).unwrap().read_to_end(&mut body).unwrap();
        assert_eq!(body, b"archive bytes");
    }

    #[test]
    fn download_reports_http_errors() {
        let url = serve_http_once("404 Not Found", b"");
        let err = download(&url).err().unwrap();
        assert!(
            format!("{err:#}").starts_with(&format!("could not download {url}")),
            "{err:#}"
        );
    }

    #[test]
    fn install_reports_a_download_folder_it_cannot_create() {
        let fx = fixture(LINUX);
        fs::write(&fx.dest, b"a file where the folder should be").unwrap();
        let mut calls = Vec::new();
        let err = install(
            &fx.pins,
            &fx.pins.targets[0],
            &fx.dest,
            &mut serve(fx.archive.clone(), &mut calls),
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("could not create"), "{err:#}");
        assert_eq!(calls, Vec::<String>::new());
    }

    #[test]
    fn install_reports_a_stamp_it_cannot_remove() {
        let fx = fixture(LINUX);
        fs::create_dir_all(fx.dest.join(format!(".ffmpeg-{LINUX}.sha256"))).unwrap();
        let mut calls = Vec::new();
        let err = install(
            &fx.pins,
            &fx.pins.targets[0],
            &fx.dest,
            &mut serve(fx.archive.clone(), &mut calls),
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("could not remove"), "{err:#}");
    }

    #[test]
    fn under_joins_each_part() {
        let root = Path::new("root");
        assert_eq!(
            under(root, BINARIES_DIR),
            root.join("app").join("src-tauri").join("binaries")
        );
        assert_eq!(under(root, &[]), root);
    }

    #[test]
    fn progress_steps() {
        assert_eq!(tenths(0, 100), 0);
        assert_eq!(tenths(9, 100), 0);
        assert_eq!(tenths(10, 100), 1);
        assert_eq!(tenths(100, 100), 10);
        assert_eq!(tenths(250, 100), 10);
        assert_eq!(tenths(5, 0), 10);
        assert_eq!(tenths(u64::MAX, 10), 10);
    }

    #[test]
    fn progress_reader_passes_data_through() {
        for total in [Some(1000), None] {
            let data = vec![3_u8; 1000];
            let mut reader = Progress::new(Cursor::new(data.clone()), total);
            let mut out = Vec::new();
            let mut chunk = [0_u8; 64];
            loop {
                let n = reader.read(&mut chunk).unwrap();
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&chunk[..n]);
            }
            assert_eq!(out, data);
            assert_eq!(reader.shown, if total.is_some() { 10 } else { 0 });
        }
    }
}

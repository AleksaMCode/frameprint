//! Pulling the `ffmpeg` and `ffprobe` executables out of a BtbN archive.
//!
//! BtbN archives hold one top-level folder with the executables in `bin/`:
//! `ffmpeg-<version>-<platform>-lgpl-<branch>/bin/ffmpeg[.exe]`. Only those
//! exact entries are read, and they are written to paths chosen by the caller,
//! so entry names in the archive can never write anywhere else.

use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// Archive formats BtbN uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    /// `.zip` (Windows builds).
    Zip,
    /// `.tar.xz` (Linux builds).
    TarXz,
}

impl ArchiveKind {
    /// Format from a file name, or `None` if it is not supported.
    pub fn from_file_name(name: &str) -> Option<Self> {
        let path = Path::new(name);
        let extension = path.extension()?;
        if extension.eq_ignore_ascii_case("zip") {
            return Some(Self::Zip);
        }
        let inner = path.file_stem().map(Path::new).and_then(Path::extension);
        (extension.eq_ignore_ascii_case("xz")
            && inner.is_some_and(|e| e.eq_ignore_ascii_case("tar")))
        .then_some(Self::TarXz)
    }
}

/// One executable to extract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// File name inside the archive's `bin/` folder, e.g. `ffmpeg.exe`.
    pub file_name: String,
    /// Where to write it.
    pub dest: PathBuf,
}

/// True if `entry` is `<top folder>/bin/<file_name>`.
fn is_bin_entry(entry: &str, file_name: &str) -> bool {
    let normalised = entry.replace('\\', "/");
    let parts: Vec<&str> = normalised
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    matches!(parts.as_slice(), [_, "bin", name] if *name == file_name)
}

/// Extracts every `wanted` executable from the archive at `archive`.
///
/// # Errors
///
/// Fails if the archive cannot be read or any wanted file is missing.
pub fn extract(archive: &Path, kind: ArchiveKind, wanted: &[Wanted]) -> Result<()> {
    let mut remaining: Vec<&Wanted> = wanted.iter().collect();
    let open =
        || File::open(archive).with_context(|| format!("could not open {}", archive.display()));
    match kind {
        ArchiveKind::Zip => {
            let mut zip = zip::ZipArchive::new(BufReader::new(open()?))
                .with_context(|| format!("{} is not a valid zip file", archive.display()))?;
            for index in 0..zip.len() {
                if remaining.is_empty() {
                    break;
                }
                let mut entry = zip.by_index(index)?;
                if !entry.is_file() {
                    continue;
                }
                let name = entry.name()?.into_owned();
                take_if_wanted(&mut remaining, &name, &mut entry)?;
            }
        }
        ArchiveKind::TarXz => {
            let xz = lzma_rust2::XzReader::new(BufReader::new(open()?), false);
            let mut tar = tar::Archive::new(xz);
            let entries = tar
                .entries()
                .with_context(|| format!("{} is not a valid tar.xz file", archive.display()))?;
            for entry in entries {
                if remaining.is_empty() {
                    break;
                }
                let mut entry =
                    entry.with_context(|| format!("{} is damaged", archive.display()))?;
                if !entry.header().entry_type().is_file() {
                    continue;
                }
                let name = entry.path()?.to_string_lossy().into_owned();
                take_if_wanted(&mut remaining, &name, &mut entry)?;
            }
        }
    }

    if let Some(missing) = remaining.first() {
        bail!("{} has no bin/{}", archive.display(), missing.file_name);
    }
    Ok(())
}

fn take_if_wanted(
    remaining: &mut Vec<&Wanted>,
    entry_name: &str,
    reader: &mut impl Read,
) -> Result<()> {
    if let Some(position) = remaining
        .iter()
        .position(|w| is_bin_entry(entry_name, &w.file_name))
    {
        let wanted = remaining.remove(position);
        write_executable(reader, &wanted.dest)
            .with_context(|| format!("could not extract {entry_name}"))?;
    }
    Ok(())
}

/// Writes to a temporary file next to `dest`, then renames it into place, so
/// an interrupted run never leaves a half-written executable.
fn write_executable(reader: &mut impl Read, dest: &Path) -> io::Result<()> {
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    {
        let mut file = File::create(&part)?;
        io::copy(reader, &mut file)?;
        file.sync_all()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&part, fs::Permissions::from_mode(0o755))?;
    }
    if dest.exists() {
        fs::remove_file(dest)?;
    }
    fs::rename(&part, dest)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;

    /// Builds a zip archive with the given (name, contents) entries.
    pub(crate) fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            if name.ends_with('/') {
                zip.add_directory(*name, options).unwrap();
            } else {
                zip.start_file(*name, options).unwrap();
                zip.write_all(data).unwrap();
            }
        }
        zip.finish().unwrap();
    }

    /// Builds a tar.xz archive with the given (name, contents) entries.
    pub(crate) fn make_tar_xz(path: &Path, entries: &[(&str, &[u8])]) {
        let xz = lzma_rust2::XzWriter::new(
            File::create(path).unwrap(),
            lzma_rust2::XzOptions::with_preset(1),
        )
        .unwrap();
        let mut tar = tar::Builder::new(xz);
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            if name.ends_with('/') {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_size(0);
            } else {
                header.set_size(u64::try_from(data.len()).unwrap());
            }
            header.set_mode(0o755);
            tar.append_data(&mut header, name, *data).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
    }

    fn wanted(dir: &Path, names: &[&str]) -> Vec<Wanted> {
        names
            .iter()
            .map(|name| Wanted {
                file_name: (*name).to_owned(),
                dest: dir.join(format!("out-{name}")),
            })
            .collect()
    }

    const ENTRIES: &[(&str, &[u8])] = &[
        ("ffmpeg-n9/", b""),
        ("ffmpeg-n9/LICENSE.txt", b"license"),
        ("ffmpeg-n9/doc/bin/ffmpeg", b"decoy: too deep"),
        ("ffmpeg-n9/bin/ffmpeg.txt", b"decoy: other name"),
        ("ffmpeg-n9/bin/ffmpeg", b"FFMPEG"),
        ("ffmpeg-n9/bin/ffprobe", b"FFPROBE"),
        ("ffmpeg-n9/bin/ffplay", b"FFPLAY"),
    ];

    #[test]
    fn kind_from_file_name() {
        assert_eq!(ArchiveKind::from_file_name("a.zip"), Some(ArchiveKind::Zip));
        assert_eq!(
            ArchiveKind::from_file_name("a.tar.xz"),
            Some(ArchiveKind::TarXz)
        );
        assert_eq!(ArchiveKind::from_file_name("A.ZIP"), Some(ArchiveKind::Zip));
        assert_eq!(
            ArchiveKind::from_file_name("a.TAR.XZ"),
            Some(ArchiveKind::TarXz)
        );
        assert_eq!(ArchiveKind::from_file_name("a.xz"), None);
        assert_eq!(ArchiveKind::from_file_name("a.tar.gz"), None);
        assert_eq!(ArchiveKind::from_file_name("zip"), None);
    }

    #[test]
    fn matches_only_top_folder_bin_entries() {
        assert!(is_bin_entry("top/bin/ffmpeg", "ffmpeg"));
        assert!(is_bin_entry("./top/bin/ffmpeg", "ffmpeg"));
        assert!(is_bin_entry("top\\bin\\ffmpeg.exe", "ffmpeg.exe"));
        assert!(!is_bin_entry("bin/ffmpeg", "ffmpeg"));
        assert!(!is_bin_entry("top/doc/bin/ffmpeg", "ffmpeg"));
        assert!(!is_bin_entry("top/bin/ffmpeg.txt", "ffmpeg"));
        assert!(!is_bin_entry("top/lib/ffmpeg", "ffmpeg"));
    }

    type MakeArchive = fn(&Path, &[(&str, &[u8])]);

    fn check_extraction(make: MakeArchive, kind: ArchiveKind) {
        let dir = TempDir::new().unwrap();
        let archive = dir.path().join("archive");
        make(&archive, ENTRIES);
        let wanted = wanted(dir.path(), &["ffmpeg", "ffprobe"]);
        extract(&archive, kind, &wanted).unwrap();
        assert_eq!(fs::read(&wanted[0].dest).unwrap(), b"FFMPEG");
        assert_eq!(fs::read(&wanted[1].dest).unwrap(), b"FFPROBE");
        assert!(!dir.path().join("out-ffmpeg.part").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&wanted[0].dest).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "not executable: {mode:o}");
        }
    }

    #[test]
    fn extracts_from_zip() {
        check_extraction(make_zip, ArchiveKind::Zip);
    }

    #[test]
    fn extracts_from_tar_xz() {
        check_extraction(make_tar_xz, ArchiveKind::TarXz);
    }

    #[test]
    fn unwritable_destination_is_reported() {
        let dir = TempDir::new().unwrap();
        let archive = dir.path().join("archive.zip");
        make_zip(&archive, ENTRIES);
        let wanted = [Wanted {
            file_name: "ffmpeg".to_owned(),
            dest: dir.path().join("missing-folder").join("ffmpeg"),
        }];
        let err = extract(&archive, ArchiveKind::Zip, &wanted).unwrap_err();
        assert!(
            format!("{err:#}").contains("could not extract ffmpeg-n9/bin/ffmpeg"),
            "{err:#}"
        );
    }

    #[test]
    fn replaces_existing_files() {
        let dir = TempDir::new().unwrap();
        let archive = dir.path().join("archive.zip");
        make_zip(&archive, ENTRIES);
        let wanted = wanted(dir.path(), &["ffmpeg"]);
        fs::write(&wanted[0].dest, b"old").unwrap();
        extract(&archive, ArchiveKind::Zip, &wanted).unwrap();
        assert_eq!(fs::read(&wanted[0].dest).unwrap(), b"FFMPEG");
    }

    #[test]
    fn missing_executable_is_an_error() {
        for (make, kind) in [
            (make_zip as MakeArchive, ArchiveKind::Zip),
            (make_tar_xz, ArchiveKind::TarXz),
        ] {
            let dir = TempDir::new().unwrap();
            let archive = dir.path().join("archive");
            make(&archive, ENTRIES);
            let err =
                extract(&archive, kind, &wanted(dir.path(), &["ffmpeg", "ffserver"])).unwrap_err();
            assert!(
                format!("{err:#}").ends_with("has no bin/ffserver"),
                "{err:#}"
            );
        }
    }

    #[test]
    fn invalid_archives_are_errors() {
        let dir = TempDir::new().unwrap();
        let junk = dir.path().join("junk");
        fs::write(&junk, b"this is not an archive").unwrap();
        let wanted = wanted(dir.path(), &["ffmpeg"]);

        let err = extract(&junk, ArchiveKind::Zip, &wanted).unwrap_err();
        assert!(format!("{err:#}").contains("not a valid zip"), "{err:#}");

        let err = extract(&junk, ArchiveKind::TarXz, &wanted).unwrap_err();
        assert!(format!("{err:#}").contains("damaged"), "{err:#}");

        let err = extract(&dir.path().join("missing"), ArchiveKind::Zip, &wanted).unwrap_err();
        assert!(format!("{err:#}").contains("could not open"), "{err:#}");
    }
}

//! Packing a folder into a zip or tar.gz file, and the `SHA256SUMS` file.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use flate2::Compression;
use flate2::write::GzEncoder;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, System, ZipWriter};

/// The checksum file's name.
pub const CHECKSUMS: &str = "SHA256SUMS";

/// Packs `dir` into a zip file at `dest`, with every entry under a folder
/// named like `dir`. Programs (`.exe`, or with the executable bit on Unix)
/// are marked executable for unzip tools that read Unix modes.
///
/// # Errors
///
/// When a file cannot be read or the zip file written.
pub fn zip_dir(dir: &Path, dest: &Path) -> Result<()> {
    let root = folder_name(dir)?;
    let file =
        File::create(dest).with_context(|| format!("could not create {}", dest.display()))?;
    let mut zip = ZipWriter::new(BufWriter::new(file));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .system(System::Unix);
    zip.add_directory(format!("{root}/"), options.unix_permissions(0o755))?;
    for path in files_in(dir)? {
        let relative = path.strip_prefix(dir)?;
        let name = format!("{root}/{}", entry_name(relative));
        if path.is_dir() {
            zip.add_directory(format!("{name}/"), options.unix_permissions(0o755))?;
            continue;
        }
        let mode = if is_executable(&path)? { 0o755 } else { 0o644 };
        zip.start_file(name, options.unix_permissions(mode))?;
        let mut source =
            File::open(&path).with_context(|| format!("could not read {}", path.display()))?;
        io::copy(&mut source, &mut zip)?;
    }
    zip.finish()?.flush()?;
    Ok(())
}

/// Packs `dir` into a gzip-compressed tar file at `dest`, with every entry
/// under a folder named like `dir`. Modes are 755 for programs and folders
/// and 644 otherwise; owners and times are left out, so the same files give
/// the same archive.
///
/// # Errors
///
/// When a file cannot be read or the archive written.
pub fn tar_gz_dir(dir: &Path, dest: &Path) -> Result<()> {
    let root = folder_name(dir)?;
    let file =
        File::create(dest).with_context(|| format!("could not create {}", dest.display()))?;
    let mut tar = tar::Builder::new(GzEncoder::new(BufWriter::new(file), Compression::best()));
    tar.mode(tar::HeaderMode::Deterministic);
    append_dir(&mut tar, &root)?;
    for path in files_in(dir)? {
        let name = format!("{root}/{}", entry_name(path.strip_prefix(dir)?));
        if path.is_dir() {
            append_dir(&mut tar, &name)?;
            continue;
        }
        let mut source =
            File::open(&path).with_context(|| format!("could not read {}", path.display()))?;
        let mut header = tar::Header::new_gnu();
        header.set_size(source.metadata()?.len());
        header.set_mode(if is_executable(&path)? { 0o755 } else { 0o644 });
        tar.append_data(&mut header, name, &mut source)?;
    }
    tar.into_inner()?.finish()?.flush()?;
    Ok(())
}

fn append_dir<W: Write>(tar: &mut tar::Builder<W>, name: &str) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Directory);
    header.set_size(0);
    header.set_mode(0o755);
    tar.append_data(&mut header, format!("{name}/"), io::empty())?;
    Ok(())
}

/// Writes `SHA256SUMS` in `dir`: one `<sha256>  <name>` line for every file
/// in it (not in folders below it), sorted by name, as `sha256sum -c` reads.
/// Returns the file's path.
///
/// # Errors
///
/// When the folder cannot be listed, a file in it cannot be read or has a
/// name that is not Unicode, or the list cannot be written. A file is never
/// left out quietly, since it would then ship with no checksum.
pub fn write_checksums(dir: &Path) -> Result<PathBuf> {
    let mut lines = String::new();
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("could not list {}", dir.display()))? {
        let path = entry
            .with_context(|| format!("could not list {}", dir.display()))?
            .path();
        // Follows links, as reading the file does.
        let metadata =
            fs::metadata(&path).with_context(|| format!("could not read {}", path.display()))?;
        if !metadata.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .with_context(|| format!("{} does not have a Unicode name", path.display()))?;
        if name != CHECKSUMS {
            names.push(name.to_owned());
        }
    }
    names.sort();
    for name in names {
        let path = dir.join(&name);
        let mut file =
            File::open(&path).with_context(|| format!("could not read {}", path.display()))?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0_u8; 256 * 1024];
        loop {
            let read = file.read(&mut buffer)?;
            let Some(chunk) = buffer.get(..read).filter(|chunk| !chunk.is_empty()) else {
                break;
            };
            hasher.update(chunk);
        }
        lines.push_str(&checksum_line(&hex::encode(hasher.finalize()), &name));
    }
    let dest = dir.join(CHECKSUMS);
    fs::write(&dest, lines).with_context(|| format!("could not write {}", dest.display()))?;
    Ok(dest)
}

/// The `SHA256SUMS` line for a file `name` with the hex `digest`, as GNU
/// `sha256sum` writes it. A name holding a backslash, a line feed or a
/// carriage return has them escaped (`\\`, `\n`, `\r`) and the line starts
/// with a backslash, which tells `sha256sum -c` to read them back; without
/// that, a line break would split the line in two. Other names are written
/// as they are.
fn checksum_line(digest: &str, name: &str) -> String {
    if !name.contains(['\\', '\n', '\r']) {
        return format!("{digest}  {name}\n");
    }
    let mut line = format!("\\{digest}  ");
    for character in name.chars() {
        match character {
            '\\' => line.push_str("\\\\"),
            '\n' => line.push_str("\\n"),
            '\r' => line.push_str("\\r"),
            _ => line.push(character),
        }
    }
    line.push('\n');
    line
}

/// Every file and folder below `dir`, parents before their contents, sorted.
fn files_in(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .with_context(|| format!("could not list {}", dir.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<_>>()?;
    entries.sort();
    for path in entries {
        found.push(path.clone());
        if path.is_dir() {
            found.extend(files_in(&path)?);
        }
    }
    Ok(found)
}

fn folder_name(dir: &Path) -> Result<String> {
    dir.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .with_context(|| format!("{} has no usable folder name", dir.display()))
}

/// A relative path with `/` between its parts, as archives store them.
fn entry_name(relative: &Path) -> String {
    relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(unix)]
fn is_executable(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    Ok(fs::metadata(path)?.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "same signature as on Unix, where reading the mode can fail"
)]
fn is_executable(path: &Path) -> io::Result<bool> {
    Ok(path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use tempfile::TempDir;

    /// A folder `pkg` with a program, a text file and a subfolder.
    fn sample(tmp: &TempDir) -> PathBuf {
        let dir = tmp.path().join("pkg");
        fs::create_dir_all(dir.join("licenses")).unwrap();
        let program = dir.join(if cfg!(windows) { "tool.exe" } else { "tool" });
        fs::write(&program, b"program").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(dir.join("README.txt"), b"read me").unwrap();
        fs::write(dir.join("licenses").join("MIT.txt"), b"mit").unwrap();
        dir
    }

    fn program_name() -> &'static str {
        if cfg!(windows) {
            "pkg/tool.exe"
        } else {
            "pkg/tool"
        }
    }

    #[test]
    fn a_zip_holds_the_folder_with_programs_executable() {
        let tmp = TempDir::new().unwrap();
        let dir = sample(&tmp);
        let dest = tmp.path().join("pkg.zip");
        zip_dir(&dir, &dest).unwrap();

        let mut zip = zip::ZipArchive::new(File::open(&dest).unwrap()).unwrap();
        let mut entries = Vec::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).unwrap();
            let mut content = String::new();
            entry.read_to_string(&mut content).unwrap();
            entries.push((
                entry.name().unwrap().to_string(),
                entry.unix_mode().unwrap() & 0o777,
                content,
            ));
        }
        let mut expected = vec![
            ("pkg/".to_owned(), 0o755, String::new()),
            ("pkg/README.txt".to_owned(), 0o644, "read me".to_owned()),
            ("pkg/licenses/".to_owned(), 0o755, String::new()),
            ("pkg/licenses/MIT.txt".to_owned(), 0o644, "mit".to_owned()),
            (program_name().to_owned(), 0o755, "program".to_owned()),
        ];
        expected.sort();
        entries.sort();
        assert_eq!(entries, expected);
    }

    #[test]
    fn a_tar_gz_holds_the_folder_with_programs_executable_and_no_times() {
        let tmp = TempDir::new().unwrap();
        let dir = sample(&tmp);
        let dest = tmp.path().join("pkg.tar.gz");
        tar_gz_dir(&dir, &dest).unwrap();

        let mut archive = tar::Archive::new(GzDecoder::new(File::open(&dest).unwrap()));
        let mut entries = Vec::new();
        for entry in archive.entries().unwrap() {
            let mut entry = entry.unwrap();
            let name = entry.path().unwrap().to_string_lossy().into_owned();
            let mode = entry.header().mode().unwrap();
            assert_eq!(entry.header().mtime().unwrap(), 0, "{name}");
            let mut content = String::new();
            entry.read_to_string(&mut content).unwrap();
            entries.push((name, mode, content));
        }
        let mut expected = vec![
            ("pkg/".to_owned(), 0o755, String::new()),
            ("pkg/README.txt".to_owned(), 0o644, "read me".to_owned()),
            ("pkg/licenses/".to_owned(), 0o755, String::new()),
            ("pkg/licenses/MIT.txt".to_owned(), 0o644, "mit".to_owned()),
            (program_name().to_owned(), 0o755, "program".to_owned()),
        ];
        expected.sort();
        entries.sort();
        assert_eq!(entries, expected);

        // The same files give the same archive.
        let again = tmp.path().join("again.tar.gz");
        tar_gz_dir(&dir, &again).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), fs::read(&again).unwrap());
    }

    #[test]
    fn checksums_list_the_files_sorted_and_skip_folders_and_themselves() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("b.deb"), b"b").unwrap();
        fs::write(tmp.path().join("a.exe"), b"").unwrap();
        fs::create_dir(tmp.path().join("folder")).unwrap();
        fs::write(tmp.path().join(CHECKSUMS), b"old").unwrap();

        let path = write_checksums(tmp.path()).unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  a.exe\n\
             3e23e8160039594a33894f6564e1b1348bbd7a0088d42c4acb73eeaed59c009d  b.deb\n"
        );
    }

    /// The digests of `x`, `y` and `z`.
    const X: &str = "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881";
    const Y: &str = "a1fce4363854ff888cff4b8e7875d600c2682390412a8cf79b37d0b11148b0fa";
    const Z: &str = "594e519ae499312b29433b7dd8a97ff068defcba9755b6d5d00e84c524d67b06";

    #[test]
    fn names_are_escaped_as_gnu_sha256sum_writes_them() {
        // Byte for byte what GNU coreutils 9.4's sha256sum writes for these
        // names, and reads back with --check.
        assert_eq!(checksum_line(X, "a\nb.zip"), format!("\\{X}  a\\nb.zip\n"));
        assert_eq!(
            checksum_line(Y, "back\\slash.zip"),
            format!("\\{Y}  back\\\\slash.zip\n")
        );
        assert_eq!(
            checksum_line(Z, "cr\rx.zip"),
            format!("\\{Z}  cr\\rx.zip\n")
        );
        // Ordinary names stay as they are, spaces and all.
        assert_eq!(
            checksum_line(X, "frameprint 1.0 setup.exe"),
            format!("{X}  frameprint 1.0 setup.exe\n")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_with_a_line_break_stays_on_one_line() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("a\nb.zip"), b"x").unwrap();
        fs::write(tmp.path().join("plain.zip"), b"x").unwrap();
        let path = write_checksums(tmp.path()).unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            format!("\\{X}  a\\nb.zip\n{X}  plain.zip\n")
        );
    }

    /// A file name that is not Unicode: invalid UTF-8 on Unix, an unpaired
    /// surrogate on Windows.
    fn not_unicode() -> std::ffi::OsString {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(b"film-\xff.zip".to_vec())
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            let mut wide: Vec<u16> = "film-".encode_utf16().collect();
            wide.push(0xd800);
            wide.extend(".zip".encode_utf16());
            std::ffi::OsString::from_wide(&wide)
        }
    }

    #[test]
    fn a_file_with_a_name_that_is_not_unicode_is_an_error_not_left_out() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("a.exe"), b"").unwrap();
        // Some file systems (macOS's) refuse such names; nothing to test.
        if fs::write(tmp.path().join(not_unicode()), b"film").is_err() {
            return;
        }
        let err = write_checksums(tmp.path()).unwrap_err().to_string();
        assert!(err.ends_with("does not have a Unicode name"), "{err}");
        assert!(err.contains("film-"), "{err}");
        assert!(!tmp.path().join(CHECKSUMS).exists());
    }

    #[test]
    fn missing_folders_are_errors() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("missing");
        assert!(write_checksums(&missing).is_err());
        assert!(zip_dir(&missing, &tmp.path().join("x.zip")).is_err());
        assert!(tar_gz_dir(&missing, &tmp.path().join("x.tar.gz")).is_err());
    }

    #[test]
    fn entry_names_use_forward_slashes() {
        assert_eq!(
            entry_name(&Path::new("a").join("b").join("c.txt")),
            "a/b/c.txt"
        );
    }
}

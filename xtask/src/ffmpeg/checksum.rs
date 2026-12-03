//! Saving a download while checking its SHA-256.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

/// Copies `reader` into a new file at `dest` and checks that the SHA-256 of
/// the data is `expected` (hex, any case). On a mismatch or read error the file
/// is deleted. Returns the number of bytes written.
pub fn save_verified(reader: impl Read, dest: &Path, expected: &str) -> Result<u64> {
    let result = copy_and_hash(reader, dest).and_then(|(bytes, actual)| {
        if actual.eq_ignore_ascii_case(expected) {
            Ok(bytes)
        } else {
            bail!(
                "checksum mismatch for {}: expected {expected}, got {actual}",
                dest.display()
            )
        }
    });
    if result.is_err() {
        // Best effort: the error below matters more than a failed cleanup.
        let _ = std::fs::remove_file(dest);
    }
    result
}

/// True when the file at `path` exists and its SHA-256 is `expected` (hex,
/// any case); false when there is no such file or it differs.
///
/// # Errors
///
/// When the file is there but cannot be read.
pub fn file_matches(path: &Path, expected: &str) -> Result<bool> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => {
            return Err(err).with_context(|| format!("could not read {}", path.display()));
        }
    };
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("could not read {}", path.display()))?;
        let Some(chunk) = buffer.get(..read).filter(|chunk| !chunk.is_empty()) else {
            break;
        };
        hasher.update(chunk);
    }
    Ok(hex::encode(hasher.finalize()).eq_ignore_ascii_case(expected))
}

fn copy_and_hash(mut reader: impl Read, dest: &Path) -> Result<(u64, String)> {
    let file =
        File::create(dest).with_context(|| format!("could not create {}", dest.display()))?;
    let mut writer = BufWriter::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 256 * 1024];
    let mut total = 0_u64;
    loop {
        let read = reader.read(&mut buffer).context("download interrupted")?;
        let Some(chunk) = buffer.get(..read).filter(|chunk| !chunk.is_empty()) else {
            break;
        };
        hasher.update(chunk);
        writer
            .write_all(chunk)
            .with_context(|| format!("could not write {}", dest.display()))?;
        total += u64::try_from(read).unwrap_or(u64::MAX);
    }
    writer
        .flush()
        .with_context(|| format!("could not write {}", dest.display()))?;
    Ok((total, hex::encode(hasher.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Cursor};
    use tempfile::TempDir;

    /// SHA-256 of "hello".
    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn saves_matching_data() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("out");
        let bytes = save_verified(Cursor::new(b"hello"), &dest, HELLO).unwrap();
        assert_eq!(bytes, 5);
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello");
    }

    #[test]
    fn expected_hash_is_case_insensitive() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("out");
        save_verified(Cursor::new(b"hello"), &dest, &HELLO.to_uppercase()).unwrap();
    }

    #[test]
    fn large_input_spanning_many_buffers() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("out");
        let data = vec![7_u8; 1_000_000];
        let expected = hex::encode(Sha256::digest(&data));
        assert_eq!(
            save_verified(Cursor::new(&data), &dest, &expected).unwrap(),
            1_000_000
        );
        assert_eq!(std::fs::read(&dest).unwrap(), data);
    }

    #[test]
    fn mismatch_is_an_error_and_deletes_the_file() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("out");
        let err = save_verified(Cursor::new(b"hellO"), &dest, HELLO).unwrap_err();
        let message = format!("{err:#}");
        assert!(message.contains("checksum mismatch"), "{message}");
        assert!(message.contains(HELLO), "{message}");
        assert!(!dest.exists());
    }

    struct Broken;

    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("connection reset"))
        }
    }

    #[test]
    fn read_error_is_reported_and_deletes_the_file() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("out");
        let err = save_verified(Broken, &dest, HELLO).unwrap_err();
        let message = format!("{err:#}");
        assert!(message.contains("download interrupted"), "{message}");
        assert!(message.contains("connection reset"), "{message}");
        assert!(!dest.exists());
    }

    #[test]
    fn unwritable_destination_is_reported() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("no-such-dir").join("out");
        let err = save_verified(Cursor::new(b"hello"), &dest, HELLO).unwrap_err();
        assert!(format!("{err:#}").contains("could not create"), "{err:#}");
    }

    #[test]
    fn a_file_matches_only_its_own_checksum() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("file");
        // No file: no match, and no error.
        assert!(!file_matches(&path, HELLO).unwrap());
        std::fs::write(&path, b"hello").unwrap();
        assert!(file_matches(&path, HELLO).unwrap());
        assert!(file_matches(&path, &HELLO.to_uppercase()).unwrap());
        std::fs::write(&path, b"hellO").unwrap();
        assert!(!file_matches(&path, HELLO).unwrap());
        // Larger than one buffer.
        let data = vec![7_u8; 1_000_000];
        std::fs::write(&path, &data).unwrap();
        assert!(file_matches(&path, &hex::encode(Sha256::digest(&data))).unwrap());
        // There but unreadable as a file (a folder): an error, not a miss.
        let err = file_matches(dir.path(), HELLO).unwrap_err();
        assert!(format!("{err:#}").contains("could not read"), "{err:#}");
    }
}

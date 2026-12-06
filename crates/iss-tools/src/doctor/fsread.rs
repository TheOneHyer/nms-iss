//! The doctor's only file-system access for inputs: read-only helpers.
//!
//! Every file the doctor inspects (game folder, saves folder, Steam files, tool
//! markers) goes through this module. Files are opened with
//! `OpenOptions::new().read(true)` and nothing else; directories are only listed
//! and stat-ed. This module never creates, writes, renames, or deletes anything
//! (Req 20.1). The doctor's own outputs (`.iss/`) are written by `report.rs`.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::Path;

/// Reads a whole file, opened read-only.
pub fn read_bytes(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = OpenOptions::new().read(true).open(path)?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

/// Reads a whole file, opened read-only, unless it is larger than `max_len` bytes
/// (then `Ok(None)`).
pub fn read_bytes_limited(path: &Path, max_len: u64) -> io::Result<Option<Vec<u8>>> {
    let mut file = OpenOptions::new().read(true).open(path)?;
    if file.metadata()?.len() > max_len {
        return Ok(None);
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    Ok(Some(buf))
}

/// Reads a whole file as text (lossy UTF-8, BOM stripped), opened read-only.
pub fn read_text(path: &Path) -> io::Result<String> {
    let bytes = read_bytes(path)?;
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// `true` if `path` is an existing regular file (follows links, stat only).
#[must_use]
pub fn is_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// `true` if `path` is an existing directory (follows links, stat only).
#[must_use]
pub fn is_dir(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_dir())
}

/// Names of the regular files directly inside `dir` (not recursive), sorted.
pub fn list_file_names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.path().is_file()
            && let Some(name) = entry.file_name().to_str()
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// Names of the directories directly inside `dir` (not recursive), sorted.
pub fn list_dir_names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.path().is_dir()
            && let Some(name) = entry.file_name().to_str()
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_lists_without_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join("a.txt"), b"\xEF\xBB\xBFhello").expect("write");
        fs::write(dir.path().join("big.bin"), vec![0u8; 100]).expect("write");
        fs::create_dir(dir.path().join("sub")).expect("mkdir");

        assert_eq!(read_text(&dir.path().join("a.txt")).expect("read"), "hello");
        assert_eq!(
            read_bytes_limited(&dir.path().join("big.bin"), 10).expect("read"),
            None
        );
        assert_eq!(
            read_bytes_limited(&dir.path().join("big.bin"), 100)
                .expect("read")
                .map(|b| b.len()),
            Some(100)
        );
        assert_eq!(
            list_file_names(dir.path()).expect("list"),
            vec!["a.txt".to_owned(), "big.bin".to_owned()]
        );
        assert_eq!(
            list_dir_names(dir.path()).expect("list"),
            vec!["sub".to_owned()]
        );
        assert!(is_file(&dir.path().join("a.txt")));
        assert!(is_dir(&dir.path().join("sub")));
        assert!(!is_file(&dir.path().join("missing")));
        assert!(read_bytes(&dir.path().join("missing")).is_err());
    }
}

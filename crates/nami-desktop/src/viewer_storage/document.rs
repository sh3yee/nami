//! Byte-level save protection for local Markdown documents.

use std::cell::Cell;
use std::io::{self, Read, Write};
use std::path::Path;

use lume_backend::fs::{self, SaveOptions};
use serde::{Deserialize, Serialize};

use super::{FileStamp, save_error_to_io, stamp_of};

/// Stable FNV-1a fingerprint of the exact bytes, also stored in crash drafts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Fingerprint(u64);

impl Fingerprint {
    const EMPTY: Self = Self(0xcbf2_9ce4_8422_2325);

    fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiskVersion {
    Missing,
    File(Fingerprint),
}

pub(crate) fn disk_version(path: &Path) -> io::Result<DiskVersion> {
    let mut opened = match fs::open(path, 0) {
        Ok(opened) => opened,
        // A dangling link still occupies the destination.
        Err(error) if fs::is_absent(&error) => match fs::symlink_metadata(path) {
            Err(error) if fs::is_absent(&error) => return Ok(DiskVersion::Missing),
            _ => return Err(error),
        },
        Err(error) => return Err(error),
    };
    let mut reader = opened.reader()?;
    let mut fingerprint = Fingerprint::EMPTY;
    let mut buffer = [0; 16 * 1024];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            return Ok(DiskVersion::File(fingerprint));
        }
        fingerprint.update(&buffer[..count]);
    }
}

pub(crate) fn read_document(path: &Path) -> io::Result<(String, FileStamp, Fingerprint)> {
    let mut opened = fs::open(path, 0)?;
    let stamp = stamp_of(&opened.metadata);
    let mut source = String::new();
    opened.reader()?.read_to_string(&mut source)?;
    let mut fingerprint = Fingerprint::EMPTY;
    fingerprint.update(source.as_bytes());
    Ok((source, stamp, fingerprint))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DocumentSave {
    Saved(FileStamp, Fingerprint),
    Conflict(DiskVersion),
}

struct FingerprintingWriter<'a> {
    file: &'a mut dyn Write,
    fingerprint: Fingerprint,
}

impl Write for FingerprintingWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes)?;
        self.fingerprint.update(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Validate the destination again immediately before the atomic replacement.
pub(crate) fn save_document_version(
    path: &Path,
    expected: Option<DiskVersion>,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<DocumentSave> {
    if matches!(expected, Some(DiskVersion::File(_)))
        && matches!(fs::symlink_metadata(path), Err(error) if fs::is_absent(&error))
    {
        return Ok(DocumentSave::Conflict(DiskVersion::Missing));
    }

    let conflict = Cell::new(None);
    let validate = |dest: &Path| {
        let current = disk_version(dest)?;
        if Some(current) == expected {
            return Ok(());
        }
        conflict.set(Some(current));
        Err(io::Error::other("document changed on disk"))
    };
    let mut fingerprint = Fingerprint::EMPTY;
    let result = fs::save(
        path,
        &SaveOptions {
            before_publish: Some(&validate),
            ..SaveOptions::default()
        },
        |file| {
            let mut writer = FingerprintingWriter { file, fingerprint };
            write(&mut writer)?;
            fingerprint = writer.fingerprint;
            Ok(())
        },
    );
    if let Some(current) = conflict.get() {
        return Ok(DocumentSave::Conflict(current));
    }
    let metadata = result.map_err(save_error_to_io)?;
    Ok(DocumentSave::Saved(stamp_of(&metadata), fingerprint))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_exact_bytes_and_records_what_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let DocumentSave::Saved(_, fingerprint) =
            save_document_version(&path, Some(DiskVersion::Missing), |file| {
                file.write_all("\u{feff}中文\r\n".as_bytes())?;
                file.write_all(b"second\n")
            })
            .unwrap()
        else {
            panic!("new destination should be saved");
        };
        let (source, _, loaded) = read_document(&path).unwrap();
        assert_eq!(source, "\u{feff}中文\r\nsecond\n");
        assert_eq!(loaded, fingerprint);
        assert_eq!(disk_version(&path).unwrap(), DiskVersion::File(fingerprint));
    }

    #[test]
    fn refuses_same_size_external_edits_even_with_the_same_modified_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        std::fs::write(&path, b"original").unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let baseline = disk_version(&path).unwrap();
        std::fs::write(&path, b"external").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let observed = disk_version(&path).unwrap();
        assert_eq!(
            save_document_version(&path, Some(baseline), |file| file.write_all(b"edited")).unwrap(),
            DocumentSave::Conflict(observed)
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"external");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn rechecks_after_writing_even_after_the_user_confirmed_the_observed_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        std::fs::write(&path, b"first external edit").unwrap();
        let confirmed = disk_version(&path).unwrap();
        let result = save_document_version(&path, Some(confirmed), |file| {
            file.write_all(b"my edit")?;
            std::fs::write(&path, b"second external edit")
        })
        .unwrap();
        assert_eq!(result, DocumentSave::Conflict(disk_version(&path).unwrap()));
        assert_eq!(std::fs::read(&path).unwrap(), b"second external edit");
    }

    #[test]
    fn missing_file_and_legacy_draft_require_a_new_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        std::fs::write(&path, b"original").unwrap();
        let baseline = disk_version(&path).unwrap();
        let write = |file: &mut dyn Write| file.write_all(b"draft");
        assert_eq!(
            save_document_version(&path, None, write).unwrap(),
            DocumentSave::Conflict(baseline)
        );

        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            save_document_version(&path, Some(baseline), write).unwrap(),
            DocumentSave::Conflict(DiskVersion::Missing)
        );
        assert!(!path.exists());

        assert!(matches!(
            save_document_version(&path, Some(DiskVersion::Missing), write).unwrap(),
            DocumentSave::Saved(..)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), b"draft");
    }
}

//! What a folder holds of a release.
//!
//! The folder is anybody's: someone downloaded into it, and whoever looks
//! may do so with administrator rights. So each file is opened in the way
//! a configuration file is, which gives nothing away to what is there in
//! its place, and no more of it is read than a file of a release can
//! have. Nothing a file holds is passed on unless the makers of corelane
//! signed it: of everything else, only that it is not theirs.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

use super::{
    Differs, Entry, MANIFEST_NAME, MAX_MANIFEST_BYTES, MAX_SIGNATURES_BYTES, Manifest, PublicKey,
    Refused, SIGNATURES_NAME, verified,
};
use crate::config::{is_ordinary, open};

/// How a file a manifest names stands in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// It is there, and it is the file the manifest names.
    Same,
    /// It is there, and it is another file.
    Differs(Differs),
    /// There is no file by that name.
    Absent,
    /// What is there could not be read; this is why.
    Unread(String),
}

/// A release, and what a folder holds of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looked {
    /// The manifest in the folder, which is signed.
    pub manifest: Manifest,
    /// How each file stands that the manifest names, in its order.
    pub files: Vec<Standing>,
}

/// Why nothing can be said of the files in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookError {
    /// The manifest or its signatures are not in the folder; this is the
    /// name of the file that is missing.
    Absent(&'static str),
    /// The manifest or its signatures could not be read: the name of the
    /// file, and why.
    Unread(&'static str, String),
    /// The manifest is not one to go by.
    Refused(Refused),
}

/// Looks at what `folder` holds of the release whose manifest is in it,
/// if one of `keys` signed that manifest.
///
/// # Errors
///
/// Returns a [`LookError`] when there is no signed manifest to go by.
pub fn look(folder: &Path, keys: &[PublicKey]) -> Result<Looked, LookError> {
    let manifest = whole(folder, MANIFEST_NAME, MAX_MANIFEST_BYTES)?;
    let signatures = whole(folder, SIGNATURES_NAME, MAX_SIGNATURES_BYTES)?;
    let manifest = verified(&manifest, &signatures, keys).map_err(LookError::Refused)?;
    let files = manifest
        .files
        .iter()
        .map(|entry| standing(folder, entry))
        .collect();
    Ok(Looked { manifest, files })
}

/// Opens the file called `name` in `folder`, if there is one and it is a
/// file on a disk.
fn file_in(folder: &Path, name: &str) -> io::Result<Option<File>> {
    match open(&folder.join(name)) {
        Ok(file) if is_ordinary(&file) => Ok(Some(file)),
        Ok(_) => Err(io::Error::other("it is not a file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The bytes of the file called `name`, or one more than `most` of them:
/// enough to tell that there are too many.
fn whole(folder: &Path, name: &'static str, most: usize) -> Result<Vec<u8>, LookError> {
    let unread = |error: io::Error| LookError::Unread(name, error.to_string());
    let file = file_in(folder, name)
        .map_err(unread)?
        .ok_or(LookError::Absent(name))?;
    let limit = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).map_err(unread)?;
    Ok(bytes)
}

/// How the file `entry` names stands in `folder`.
fn standing(folder: &Path, entry: &Entry) -> Standing {
    let compared = file_in(folder, &entry.name).and_then(|file| match file {
        Some(mut file) => entry.compare(&mut file).map(Some),
        None => Ok(None),
    });
    match compared {
        Ok(Some(Ok(()))) => Standing::Same,
        Ok(Some(Err(differs))) => Standing::Differs(differs),
        Ok(None) => Standing::Absent,
        Err(error) => Standing::Unread(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::release::KEYS;
    use crate::release::tests::{MANIFEST, SIGNATURE, TEST_KEY};
    use crate::testing::TempDir;

    /// A folder with the release the test key signed, whole.
    fn release() -> TempDir {
        let dir = TempDir::new("release-folder");
        fs::write(dir.path().join(MANIFEST_NAME), MANIFEST).unwrap();
        fs::write(dir.path().join(SIGNATURES_NAME), format!("{SIGNATURE}\n")).unwrap();
        fs::write(dir.path().join("corelane.exe"), "first").unwrap();
        fs::write(dir.path().join("corelane-tray.exe"), "second").unwrap();
        dir
    }

    #[test]
    fn the_files_of_a_release_are_told_from_others() {
        let dir = release();
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert_eq!(looked.manifest, Manifest::parse(MANIFEST).unwrap());
        assert_eq!(looked.files, [Standing::Same, Standing::Same]);

        // One byte more, other bytes, no file, and a folder in its place.
        fs::write(dir.path().join("corelane.exe"), "first!").unwrap();
        fs::write(dir.path().join("corelane-tray.exe"), "secend").unwrap();
        assert_eq!(
            look(dir.path(), &[TEST_KEY]).unwrap().files,
            [
                Standing::Differs(Differs::Size),
                Standing::Differs(Differs::Contents)
            ]
        );
        fs::remove_file(dir.path().join("corelane.exe")).unwrap();
        fs::remove_file(dir.path().join("corelane-tray.exe")).unwrap();
        fs::create_dir(dir.path().join("corelane-tray.exe")).unwrap();
        let files = look(dir.path(), &[TEST_KEY]).unwrap().files;
        assert_eq!(files[0], Standing::Absent);
        assert!(matches!(files[1], Standing::Unread(_)), "{files:?}");
    }

    #[test]
    fn without_a_signed_manifest_nothing_is_said_of_the_files() {
        let dir = release();
        // Signed, but not by a key that is gone by.
        assert_eq!(
            look(dir.path(), KEYS),
            Err(LookError::Refused(Refused::NotSigned))
        );

        // A manifest that was changed after it was signed.
        let changed = MANIFEST.replace("1.4.0", "1.5.0");
        fs::write(dir.path().join(MANIFEST_NAME), changed).unwrap();
        assert_eq!(
            look(dir.path(), &[TEST_KEY]),
            Err(LookError::Refused(Refused::NotSigned))
        );

        // More than a manifest or its signatures can be.
        let large = "x".repeat(MAX_MANIFEST_BYTES + 1);
        fs::write(dir.path().join(MANIFEST_NAME), large).unwrap();
        assert_eq!(
            look(dir.path(), &[TEST_KEY]),
            Err(LookError::Refused(Refused::TooLarge))
        );
        fs::write(dir.path().join(MANIFEST_NAME), MANIFEST).unwrap();
        let many = format!("{SIGNATURE}\n").repeat(5);
        fs::write(dir.path().join(SIGNATURES_NAME), many).unwrap();
        assert_eq!(
            look(dir.path(), &[TEST_KEY]),
            Err(LookError::Refused(Refused::NoSignatures))
        );

        // Neither of the two files, one after the other.
        fs::remove_file(dir.path().join(SIGNATURES_NAME)).unwrap();
        assert_eq!(
            look(dir.path(), &[TEST_KEY]),
            Err(LookError::Absent(SIGNATURES_NAME))
        );
        fs::remove_file(dir.path().join(MANIFEST_NAME)).unwrap();
        assert_eq!(
            look(dir.path(), &[TEST_KEY]),
            Err(LookError::Absent(MANIFEST_NAME))
        );
        fs::create_dir(dir.path().join(MANIFEST_NAME)).unwrap();
        assert!(matches!(
            look(dir.path(), &[TEST_KEY]),
            Err(LookError::Unread(MANIFEST_NAME, _))
        ));
        assert_eq!(
            look(&dir.path().join("nowhere"), &[TEST_KEY]),
            Err(LookError::Absent(MANIFEST_NAME))
        );
    }
}

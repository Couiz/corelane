//! What a folder holds of a release.
//!
//! The folder is anybody's: someone downloaded into it, and whoever looks
//! may do so with administrator rights. So it is reached without following
//! a link, which could lead to another machine before anything is known of
//! what is there, and each file is opened in it by name, itself and not
//! what it may link to. No more of a file is read than a file of a release
//! can have, and nothing a file holds is passed on unless the makers of
//! corelane signed it: of everything else, only that it is not theirs.
//!
//! What is found holds for each file as it was when it was looked at. A
//! file that was read is kept open for as long as the answer is, and nobody
//! can change it meanwhile. A file that was not there cannot be held: one
//! may have been put there since. What becomes of any of them afterwards
//! is not known here.

use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use super::{
    Differs, Entry, MANIFEST_NAME, MAX_MANIFEST_BYTES, MAX_SIGNATURES_BYTES, Manifest, PublicKey,
    Refused, SIGNATURES_NAME, verified,
};
use crate::datadir::{Reached, Unreached};

/// How a file a manifest names stands in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// It is there, and it is the file the manifest names.
    Same,
    /// It is there, and it is another file.
    Differs(Differs),
    /// There was no file by that name when it was looked for.
    Absent,
    /// What is there could not be read, so it was not compared; this is
    /// why.
    Unread(String),
}

/// A release, and what a folder holds of it.
///
/// The files that were looked at stay open, and as they are, until this is
/// dropped.
#[derive(Debug)]
pub struct Looked {
    /// The manifest in the folder, which is signed.
    pub manifest: Manifest,
    /// How each file stands that the manifest names, in its order.
    pub files: Vec<Standing>,
    /// The manifest, its signatures and the files that were compared: held,
    /// not read again.
    _held: Vec<File>,
}

impl Looked {
    /// What was found, without the files being kept as they are.
    #[must_use]
    pub fn new(manifest: Manifest, files: Vec<Standing>) -> Self {
        Self {
            manifest,
            files,
            _held: Vec::new(),
        }
    }
}

/// Why nothing can be said of the files in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookError {
    /// The folder could not be looked into; this is why.
    Folder(String),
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
    // Spelled out from the drive, which is how it is gone to.
    let spelled =
        std::path::absolute(folder).map_err(|error| LookError::Folder(error.to_string()))?;
    let reached = Reached::at(&spelled).map_err(|unreached| {
        LookError::Folder(match unreached {
            Unreached::NotSpelledOut => {
                "it is not named by a path that begins with a drive letter".to_owned()
            }
            Unreached::NotADisk => "its drive is not a disk of this machine; a network drive, \
                                    or a letter that stands for a folder, is not gone to"
                .to_owned(),
            Unreached::Link(name) => format!(
                "`{name}` on the way there is a link, and links are not followed; name the \
                 folder it leads to"
            ),
            Unreached::Failed(None, error) => format!("its drive could not be opened: {error}"),
            Unreached::Failed(Some(name), error) => {
                format!("`{name}` on the way there could not be opened: {error}")
            }
        })
    })?;

    let mut held = Vec::new();
    let manifest = whole(&reached, MANIFEST_NAME, MAX_MANIFEST_BYTES, &mut held)?;
    let signatures = whole(&reached, SIGNATURES_NAME, MAX_SIGNATURES_BYTES, &mut held)?;
    let manifest = verified(&manifest, &signatures, keys).map_err(LookError::Refused)?;
    let files = manifest
        .files
        .iter()
        .map(|entry| standing(&reached, entry, &mut held))
        .collect();
    Ok(Looked {
        manifest,
        files,
        _held: held,
    })
}

/// Why a file in the folder was not opened, in words.
fn unopened(unreached: Unreached) -> String {
    match unreached {
        Unreached::NotSpelledOut | Unreached::NotADisk => {
            "its name is not one a file can have".to_owned()
        }
        Unreached::Link(_) => "it is a link, and links are not followed".to_owned(),
        Unreached::Failed(_, error) => error.to_string(),
    }
}

/// The bytes of the file called `name`, or one more than `most` of them:
/// enough to tell that there are too many. The file stays open in `held`.
fn whole(
    folder: &Reached,
    name: &'static str,
    most: usize,
    held: &mut Vec<File>,
) -> Result<Vec<u8>, LookError> {
    let file = folder
        .file(name)
        .map_err(|unreached| LookError::Unread(name, unopened(unreached)))?
        .ok_or(LookError::Absent(name))?;
    let limit = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    (&file)
        .take(limit)
        .read_to_end(&mut bytes)
        .map_err(|error| LookError::Unread(name, error.to_string()))?;
    held.push(file);
    Ok(bytes)
}

/// How the file `entry` names stands in `folder`. A file that was compared
/// stays open in `held`.
fn standing(folder: &Reached, entry: &Entry, held: &mut Vec<File>) -> Standing {
    let file = match folder.file(&entry.name) {
        Ok(Some(file)) => file,
        Ok(None) => return Standing::Absent,
        Err(unreached) => return Standing::Unread(unopened(unreached)),
    };
    let compared = entry.compare(&mut &file);
    held.push(file);
    match compared {
        Ok(Ok(())) => Standing::Same,
        Ok(Err(differs)) => Standing::Differs(differs),
        Err(error) => Standing::Unread(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;

    use super::*;
    use crate::release::KEYS;
    use crate::release::tests::{MANIFEST, SIGNATURE, TEST_KEY};
    use crate::testing::TempDir;

    /// Puts the release the test key signed, whole, in a folder.
    fn release_in(folder: &Path) {
        fs::write(folder.join(MANIFEST_NAME), MANIFEST).unwrap();
        fs::write(folder.join(SIGNATURES_NAME), format!("{SIGNATURE}\n")).unwrap();
        fs::write(folder.join("corelane.exe"), "first").unwrap();
        fs::write(folder.join("corelane-tray.exe"), "second").unwrap();
    }

    /// A folder with the release the test key signed, whole.
    fn release() -> TempDir {
        let dir = TempDir::new("release-folder");
        release_in(dir.path());
        dir
    }

    /// A junction, which takes no special rights to make.
    fn link(from: &Path, to: &Path) {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([from, to])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    fn refused(folder: &Path, keys: &[PublicKey]) -> LookError {
        look(folder, keys).unwrap_err()
    }

    #[test]
    fn the_files_of_a_release_are_told_from_others() {
        let dir = release();
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert_eq!(looked.manifest, Manifest::parse(MANIFEST).unwrap());
        assert_eq!(looked.files, [Standing::Same, Standing::Same]);
        drop(looked);

        // A `\` at the end names the same folder.
        let mut slashed = dir.path().as_os_str().to_owned();
        slashed.push("\\");
        assert_eq!(
            look(Path::new(&slashed), &[TEST_KEY]).unwrap().files,
            [Standing::Same, Standing::Same]
        );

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
    fn the_files_stay_as_they_were_found_for_as_long_as_the_answer_is_kept() {
        let dir = release();
        let program = dir.path().join("corelane.exe");
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert_eq!(looked.files, [Standing::Same, Standing::Same]);

        // Not written to, not removed, and not moved out of the way for
        // another: neither the files nor what they were checked against.
        for name in [
            "corelane.exe",
            "corelane-tray.exe",
            MANIFEST_NAME,
            SIGNATURES_NAME,
        ] {
            let file = dir.path().join(name);
            assert!(fs::write(&file, "other").is_err(), "{name} was written to");
            assert!(fs::remove_file(&file).is_err(), "{name} was removed");
            let aside = dir.path().join("aside");
            assert!(fs::rename(&file, aside).is_err(), "{name} was moved");
        }
        // Reading is in nobody's way.
        assert_eq!(fs::read(&program).unwrap(), b"first");

        drop(looked);
        fs::write(&program, "other").unwrap();
        assert_eq!(
            look(dir.path(), &[TEST_KEY]).unwrap().files[0],
            Standing::Differs(Differs::Contents)
        );
    }

    #[test]
    fn a_file_that_someone_is_writing_is_not_compared() {
        let dir = release();
        let writer = File::options()
            .append(true)
            .open(dir.path().join("corelane.exe"))
            .unwrap();
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert!(
            matches!(looked.files[0], Standing::Unread(_)),
            "{:?}",
            looked.files
        );
        assert_eq!(looked.files[1], Standing::Same);
        drop(writer);
    }

    #[test]
    fn nothing_is_reached_through_a_link() {
        let dir = TempDir::new("release-links");
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        release_in(&real);
        assert!(look(&real, &[TEST_KEY]).is_ok());

        // A link in the place of the folder, and one on the way to it.
        let linked = dir.path().join("linked");
        link(&linked, &real);
        let LookError::Folder(why) = refused(&linked, &[TEST_KEY]) else {
            panic!("a link was followed");
        };
        assert!(
            why.starts_with("`linked` on the way there is a link"),
            "{why}"
        );
        fs::create_dir(real.join("inner")).unwrap();
        release_in(&real.join("inner"));
        let LookError::Folder(why) = refused(&linked.join("inner"), &[TEST_KEY]) else {
            panic!("a link was followed");
        };
        assert!(
            why.starts_with("`linked` on the way there is a link"),
            "{why}"
        );
        assert!(look(&real.join("inner"), &[TEST_KEY]).is_ok());

        // A folder, linked or not, in the place of a file.
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::remove_file(real.join("corelane.exe")).unwrap();
        link(&real.join("corelane.exe"), &elsewhere);
        let files = look(&real, &[TEST_KEY]).unwrap().files;
        assert!(matches!(files[0], Standing::Unread(_)), "{files:?}");
        assert_eq!(files[1], Standing::Same);
    }

    #[test]
    fn a_link_to_a_file_is_not_the_file() {
        use std::os::windows::fs::symlink_file;

        const LINK: &str = "it is a link, and links are not followed";
        /// What Windows says to an account that may not make such a link.
        const PRIVILEGE_NOT_HELD: i32 = 1314;

        let dir = TempDir::new("release-file-links");
        let real = dir.path().join("real");
        let linked = dir.path().join("linked");
        fs::create_dir(&real).unwrap();
        fs::create_dir(&linked).unwrap();
        release_in(&real);
        release_in(&linked);

        // The program, as a link to the very file the release names.
        fs::remove_file(linked.join("corelane.exe")).unwrap();
        match symlink_file(real.join("corelane.exe"), linked.join("corelane.exe")) {
            Ok(()) => {}
            // Windows lets only some accounts make such a link, and this
            // is not one of them; a folder in the place of a file is
            // covered where junctions are.
            Err(error) if error.raw_os_error() == Some(PRIVILEGE_NOT_HELD) => {
                eprintln!("skipped: this account may not make a link to a file");
                return;
            }
            Err(error) => panic!("the link could not be made: {error}"),
        }
        // Followed, it would compare as the file it leads to.
        assert_eq!(fs::read(linked.join("corelane.exe")).unwrap(), b"first");
        let files = look(&linked, &[TEST_KEY]).unwrap().files;
        assert_eq!(files, [Standing::Unread(LINK.to_owned()), Standing::Same]);

        // The manifest, as a link to the manifest.
        fs::remove_file(linked.join(MANIFEST_NAME)).unwrap();
        symlink_file(real.join(MANIFEST_NAME), linked.join(MANIFEST_NAME)).unwrap();
        assert_eq!(
            refused(&linked, &[TEST_KEY]),
            LookError::Unread(MANIFEST_NAME, LINK.to_owned())
        );
    }

    /// A drive letter this test made stand for a folder, taken back when
    /// dropped. There is one only for a letter that was free and was
    /// given its meaning here, and what is taken back is that meaning and
    /// no other: a letter that stands for something else, before or by
    /// then, is never touched.
    struct Letter {
        drive: String,
        folder: PathBuf,
        taken_back: bool,
    }

    impl Letter {
        /// The first letter that is free, standing for `folder`.
        fn standing_for(folder: &Path) -> Option<Self> {
            ('D'..='Z').rev().find_map(|letter| {
                let drive = format!("{letter}:");
                // Fails, and changes nothing, for a letter that is in use.
                let made = Command::new("subst")
                    .arg(&drive)
                    .arg(folder)
                    .output()
                    .is_ok_and(|made| made.status.success());
                // Only then is there something to take back.
                made.then(|| Self {
                    drive,
                    folder: folder.to_owned(),
                    taken_back: false,
                })
            })
        }

        /// Takes back that the letter stands for the folder, and says
        /// whether that worked. Whatever else the letter has been made to
        /// stand for by now is left as it is.
        fn take_back(&mut self) -> bool {
            use std::os::windows::ffi::OsStrExt as _;

            use windows_sys::Win32::Storage::FileSystem::{
                DDD_EXACT_MATCH_ON_REMOVE, DDD_REMOVE_DEFINITION, DefineDosDeviceW,
            };

            let drive: Vec<u16> = self.drive.encode_utf16().chain([0]).collect();
            let folder: Vec<u16> = self.folder.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: both names end with a NUL and outlive the call.
            let removed = unsafe {
                DefineDosDeviceW(
                    DDD_REMOVE_DEFINITION | DDD_EXACT_MATCH_ON_REMOVE,
                    drive.as_ptr(),
                    folder.as_ptr(),
                )
            };
            self.taken_back = removed != 0;
            self.taken_back
        }
    }

    impl Drop for Letter {
        fn drop(&mut self) {
            if !self.taken_back {
                self.take_back();
            }
        }
    }

    #[test]
    fn a_drive_letter_that_stands_for_a_folder_is_not_gone_to() {
        let dir = release();
        assert!(look(dir.path(), &[TEST_KEY]).is_ok());
        let Some(mut letter) = Letter::standing_for(dir.path()) else {
            eprintln!("skipped: no drive letter is free");
            return;
        };
        let root = format!("{}\\", letter.drive);
        // It is there by that name, and it is the release.
        assert!(Path::new(&root).join(MANIFEST_NAME).is_file());
        assert_eq!(
            refused(Path::new(&root), &[TEST_KEY]),
            LookError::Folder(
                "its drive is not a disk of this machine; a network drive, or a letter that \
                 stands for a folder, is not gone to"
                    .to_owned()
            )
        );
        // Taken back once, it is gone; there is nothing to take back twice.
        assert!(letter.take_back(), "{} was left behind", letter.drive);
        assert!(!Path::new(&root).exists());
        assert!(!letter.take_back());
    }

    #[test]
    fn a_folder_that_is_not_on_a_drive_is_not_looked_into() {
        for path in [
            r"\\server\share\release",
            r"\\?\C:\release",
            r"\\.\pipe\release",
        ] {
            let LookError::Folder(why) = refused(Path::new(path), &[TEST_KEY]) else {
                panic!("{path} was gone to");
            };
            assert_eq!(
                why, "it is not named by a path that begins with a drive letter",
                "{path}"
            );
        }
        // A stream of a folder is not a folder.
        let dir = release();
        let mut stream = dir.path().as_os_str().to_owned();
        stream.push(":stream");
        assert!(matches!(
            refused(Path::new(&stream), &[TEST_KEY]),
            LookError::Folder(_)
        ));
    }

    #[test]
    fn without_a_signed_manifest_nothing_is_said_of_the_files() {
        let dir = release();
        // Signed, but not by a key that is gone by.
        assert_eq!(
            refused(dir.path(), KEYS),
            LookError::Refused(Refused::NotSigned)
        );

        // A manifest that was changed after it was signed.
        let changed = MANIFEST.replace("1.4.0", "1.5.0");
        fs::write(dir.path().join(MANIFEST_NAME), changed).unwrap();
        assert_eq!(
            refused(dir.path(), &[TEST_KEY]),
            LookError::Refused(Refused::NotSigned)
        );

        // More than a manifest or its signatures can be.
        let large = "x".repeat(MAX_MANIFEST_BYTES + 1);
        fs::write(dir.path().join(MANIFEST_NAME), large).unwrap();
        assert_eq!(
            refused(dir.path(), &[TEST_KEY]),
            LookError::Refused(Refused::TooLarge)
        );
        fs::write(dir.path().join(MANIFEST_NAME), MANIFEST).unwrap();
        let many = format!("{SIGNATURE}\n").repeat(5);
        fs::write(dir.path().join(SIGNATURES_NAME), many).unwrap();
        assert_eq!(
            refused(dir.path(), &[TEST_KEY]),
            LookError::Refused(Refused::NoSignatures)
        );

        // Neither of the two files, one after the other.
        fs::remove_file(dir.path().join(SIGNATURES_NAME)).unwrap();
        assert_eq!(
            refused(dir.path(), &[TEST_KEY]),
            LookError::Absent(SIGNATURES_NAME)
        );
        fs::remove_file(dir.path().join(MANIFEST_NAME)).unwrap();
        assert_eq!(
            refused(dir.path(), &[TEST_KEY]),
            LookError::Absent(MANIFEST_NAME)
        );
        fs::create_dir(dir.path().join(MANIFEST_NAME)).unwrap();
        assert!(matches!(
            refused(dir.path(), &[TEST_KEY]),
            LookError::Unread(MANIFEST_NAME, _)
        ));
        // No such folder, and a file where the folder should be.
        let LookError::Folder(why) = refused(&dir.path().join("nowhere"), &[TEST_KEY]) else {
            panic!("a folder that is not there was looked into");
        };
        assert!(
            why.starts_with("`nowhere` on the way there could not be opened"),
            "{why}"
        );
        fs::write(dir.path().join("a-file"), "x").unwrap();
        assert!(matches!(
            refused(&dir.path().join("a-file"), &[TEST_KEY]),
            LookError::Folder(_)
        ));
    }
}

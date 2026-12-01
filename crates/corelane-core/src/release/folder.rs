//! What a folder holds of a release, and what else it holds.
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
//!
//! # What else the folder holds
//!
//! Only the files a release names are opened, but a program is not alone
//! in its folder: Windows can make it load what lies beside it. So the
//! folder is also asked for the names of everything in it, and what the
//! release does not account for is counted and, for the first few, named.
//! A file, a folder and a link count alike, whatever they are called:
//! which of them Windows would make use of is not for a list kept here to
//! say. The names are asked of the folder that was reached, the one the
//! files were opened in, once those are held. None of what they name is
//! opened, followed or read. The folder may hold any number of things, so
//! the counting stops at [`MAX_OTHERS_COUNTED`] and the first
//! [`MAX_OTHERS_NAMED`] names are kept.
//!
//! Which entry is the release's is not told by a name being like one of
//! its names. Windows mostly takes `CORELANE.EXE` for `corelane.exe`, but
//! a folder can be made to tell the two apart, and can then hold both,
//! one of which was checked. So each file that was opened is asked what
//! its folder calls it, and the entry by that very name, unit for unit, is
//! the one that is the release's; where a file system does not say, the
//! name it was opened by stands in, which is what an entry by exactly that
//! name is opened by. A name of the release that led to something that
//! could not be opened is spoken for in the same way: that entry is said
//! not to have been checked, which is the worse news, and an entry by
//! exactly that name is not listed a second time. One whose name differs
//! in the case of a letter is listed as well, because nothing shows that
//! it is what the name led to. Each name accounts for one entry and no
//! more. Everything else is listed, a second name for a file that was
//! checked among it.
//!
//! A list of names is not all there is to a folder, and this is what it
//! does not show:
//!
//! - A short name that a file answers to besides its own. It leads to a
//!   file that is listed by its own name, or to a file of the release,
//!   which is as signed by whatever name it is reached.
//! - The other streams of a file, such as the one Windows adds to say
//!   where a download came from. A program is started from the stream that
//!   was compared, and a library is not found in another.
//! - What is in a folder that is listed, or behind a link.
//! - What is put into the folder after it was listed.

use std::ffi::OsString;
use std::fs::File;
use std::io::Read as _;
use std::ops::ControlFlow;
use std::os::windows::ffi::OsStringExt as _;
use std::path::Path;

use super::{
    Differs, Entry, MANIFEST_NAME, MAX_MANIFEST_BYTES, MAX_SIGNATURES_BYTES, Manifest, PublicKey,
    Refused, SIGNATURES_NAME, verified,
};
use crate::datadir::{Reached, Unreached, name_in_folder};

/// The most things a release does not account for that are counted in a
/// folder.
pub const MAX_OTHERS_COUNTED: usize = 1000;

/// The most of them whose names are kept.
pub const MAX_OTHERS_NAMED: usize = 10;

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

/// What a folder holds that a release does not account for: everything in
/// it but the manifest, its signatures and the files the manifest names.
/// Files, folders and links are among it alike.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Others {
    /// The names of the first of them, in the order Windows listed them:
    /// at most [`MAX_OTHERS_NAMED`]. They are as someone chose them, and
    /// not fit to be shown as they are: see [`crate::foreign`].
    pub names: Vec<OsString>,
    /// How many there are, counted no further than
    /// [`MAX_OTHERS_COUNTED`].
    pub count: usize,
    /// Whether there are more than were counted.
    pub more: bool,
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
    /// What else the folder held when its names were asked for, or why
    /// they could not be had. Nothing here says anything of the files the
    /// manifest names.
    pub others: Result<Others, String>,
    /// The manifest, its signatures and the files that were compared: held,
    /// not read again.
    _held: Vec<File>,
}

impl Looked {
    /// What was found, without the files being kept as they are.
    #[must_use]
    pub fn new(manifest: Manifest, files: Vec<Standing>, others: Result<Others, String>) -> Self {
        Self {
            manifest,
            files,
            others,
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
/// if one of `keys` signed that manifest, and at what else it holds.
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

    let mut spoken = Spoken::default();
    let manifest = whole(&reached, MANIFEST_NAME, MAX_MANIFEST_BYTES, &mut spoken)?;
    let signatures = whole(&reached, SIGNATURES_NAME, MAX_SIGNATURES_BYTES, &mut spoken)?;
    let manifest = verified(&manifest, &signatures, keys).map_err(LookError::Refused)?;
    let files = manifest
        .files
        .iter()
        .map(|entry| standing(&reached, entry, &mut spoken))
        .collect();
    // Now that every file that was found is held: none of them can be
    // given another name before the names are read.
    let others = others(&reached, spoken.entries);
    Ok(Looked {
        manifest,
        files,
        others,
        _held: spoken.held,
    })
}

/// What has been spoken for in a folder: the files that were opened as
/// files of a release, and the entry of the folder each of its names led
/// to.
#[derive(Default)]
struct Spoken {
    /// The files that were opened: held, not read again.
    held: Vec<File>,
    /// What the folder calls each entry that a name of the release led to,
    /// whether or not it could be opened.
    entries: Vec<Vec<u16>>,
}

impl Spoken {
    /// Keeps `file`, which `name` opened, as it is, and takes the entry
    /// of the folder that it is for spoken for.
    fn hold(&mut self, file: File, name: &str) {
        // By what the folder calls the file that is open, which need not
        // be `name` letter for letter. Where the file system will not say,
        // an entry called exactly `name` is still the one: nothing else is
        // opened by a name while there is an entry that has it.
        let entry = name_in_folder(&file).unwrap_or_else(|_| name.encode_utf16().collect());
        self.entries.push(entry);
        self.held.push(file);
    }

    /// Takes the entry called exactly `name` for spoken for. Something has
    /// that name and could not be opened, which is what is said of it.
    fn unopened(&mut self, name: &str) {
        self.entries.push(name.encode_utf16().collect());
    }
}

/// What `folder` holds besides the entries in `spoken`, or why its names
/// could not be had.
fn others(folder: &Reached, mut spoken: Vec<Vec<u16>>) -> Result<Others, String> {
    let mut others = Others::default();
    folder
        .each_name(|name| {
            // One entry for each name that was spoken for. Should a name
            // ever come twice, the second is something else.
            if let Some(at) = spoken.iter().position(|entry| entry == name) {
                spoken.swap_remove(at);
                return ControlFlow::Continue(());
            }
            if others.count == MAX_OTHERS_COUNTED {
                others.more = true;
                return ControlFlow::Break(());
            }
            others.count += 1;
            if others.names.len() < MAX_OTHERS_NAMED {
                others.names.push(OsString::from_wide(name));
            }
            ControlFlow::Continue(())
        })
        .map_err(|error| error.to_string())?;
    Ok(others)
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
/// enough to tell that there are too many. The file stays open in
/// `spoken`.
fn whole(
    folder: &Reached,
    name: &'static str,
    most: usize,
    spoken: &mut Spoken,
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
    spoken.hold(file, name);
    Ok(bytes)
}

/// How the file `entry` names stands in `folder`. A file that was opened
/// stays open in `spoken`.
fn standing(folder: &Reached, entry: &Entry, spoken: &mut Spoken) -> Standing {
    let file = match folder.file(&entry.name) {
        Ok(Some(file)) => file,
        Ok(None) => return Standing::Absent,
        Err(unreached) => {
            spoken.unopened(&entry.name);
            return Standing::Unread(unopened(unreached));
        }
    };
    let compared = entry.compare(&mut &file);
    spoken.hold(file, &entry.name);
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
        assert_eq!(looked.others, Ok(Others::default()));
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

    /// What a folder with the release in it held besides.
    fn others_in(folder: &Path) -> Others {
        look(folder, &[TEST_KEY]).unwrap().others.unwrap()
    }

    /// The names of what a folder with the release in it held besides, in
    /// the order of their units, when all of it was counted and named.
    fn besides(folder: &Path) -> Vec<String> {
        let others = others_in(folder);
        assert!(!others.more, "{others:?}");
        assert_eq!(others.count, others.names.len(), "{others:?}");
        let mut names: Vec<String> = others
            .names
            .into_iter()
            .map(|name| name.into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// The path that Windows takes as it is, which is how a name is given
    /// that it would otherwise change or refuse.
    fn as_it_is(folder: &Path) -> PathBuf {
        let mut path = OsString::from(r"\\?\");
        path.push(folder);
        PathBuf::from(path)
    }

    #[test]
    fn what_a_folder_holds_besides_the_release_is_named_whatever_it_is() {
        let dir = TempDir::new("release-others");
        let folder = dir.path().join("release");
        fs::create_dir(&folder).unwrap();
        release_in(&folder);
        // Nothing else: neither the manifest nor its signatures count,
        // nor do the folder itself and the one above it.
        let looked = look(&folder, &[TEST_KEY]).unwrap();
        assert_eq!(looked.files, [Standing::Same, Standing::Same]);
        assert_eq!(looked.others, Ok(Others::default()));
        drop(looked);

        // One other file.
        fs::write(folder.join("bcrypt.dll"), "planted").unwrap();
        assert_eq!(
            others_in(&folder),
            Others {
                names: vec!["bcrypt.dll".into()],
                count: 1,
                more: false
            }
        );

        // A folder: it is named, and what is in it is not.
        let local = folder.join("corelane.exe.local");
        fs::create_dir(&local).unwrap();
        fs::write(local.join("inside.dll"), "planted").unwrap();
        assert_eq!(besides(&folder), ["bcrypt.dll", "corelane.exe.local"]);

        // A link: it is named, and not followed. What it leads to is not
        // listed, and it makes no difference that it leads nowhere.
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("behind"), "").unwrap();
        link(&folder.join("linked"), &elsewhere);
        let all = ["bcrypt.dll", "corelane.exe.local", "linked"];
        assert_eq!(besides(&folder), all);
        fs::remove_file(elsewhere.join("behind")).unwrap();
        fs::remove_dir(&elsewhere).unwrap();
        assert!(fs::read_dir(folder.join("linked")).is_err());
        assert_eq!(besides(&folder), all);

        // What is said of the files of the release is said as before, and
        // what else there is does not depend on how they stand.
        let looked = look(&folder, &[TEST_KEY]).unwrap();
        assert_eq!(looked.files, [Standing::Same, Standing::Same]);
        drop(looked);
        fs::write(folder.join("corelane.exe"), "other").unwrap();
        fs::remove_file(folder.join("corelane-tray.exe")).unwrap();
        let looked = look(&folder, &[TEST_KEY]).unwrap();
        assert_eq!(
            looked.files,
            [Standing::Differs(Differs::Contents), Standing::Absent]
        );
        drop(looked);
        assert_eq!(besides(&folder), all);
    }

    #[test]
    fn a_link_to_a_file_beside_the_release_is_named_and_not_followed() {
        use std::os::windows::fs::symlink_file;

        /// What Windows says to an account that may not make such a link.
        const PRIVILEGE_NOT_HELD: i32 = 1314;

        let dir = release();
        // It leads to no file at all.
        match symlink_file(dir.path().join("nowhere"), dir.path().join("version.dll")) {
            Ok(()) => {}
            Err(error) if error.raw_os_error() == Some(PRIVILEGE_NOT_HELD) => {
                eprintln!("skipped: this account may not make a link to a file");
                return;
            }
            Err(error) => panic!("the link could not be made: {error}"),
        }
        assert_eq!(besides(dir.path()), ["version.dll"]);
    }

    #[test]
    fn a_folder_that_holds_a_great_many_things_is_not_counted_to_the_end() {
        let dir = release();
        let add = |names: std::ops::Range<usize>| {
            for number in names {
                fs::write(dir.path().join(format!("other-{number:04}")), "").unwrap();
            }
        };
        // As many as are counted: every one of them is, and the first few
        // are named.
        add(0..MAX_OTHERS_COUNTED);
        let others = others_in(dir.path());
        assert_eq!((others.count, others.more), (MAX_OTHERS_COUNTED, false));
        assert_eq!(others.names.len(), MAX_OTHERS_NAMED);

        // One more, and many more: that there are more is all that is
        // known of them.
        for most in [MAX_OTHERS_COUNTED + 1, MAX_OTHERS_COUNTED + 500] {
            add(MAX_OTHERS_COUNTED..most);
            let looked = look(dir.path(), &[TEST_KEY]).unwrap();
            assert_eq!(looked.files, [Standing::Same, Standing::Same]);
            let others = looked.others.unwrap();
            assert_eq!((others.count, others.more), (MAX_OTHERS_COUNTED, true));
            // The names are those of things that are there, each once.
            let mut names = others.names;
            assert_eq!(names.len(), MAX_OTHERS_NAMED);
            names.sort();
            names.dedup();
            assert_eq!(names.len(), MAX_OTHERS_NAMED);
            for name in names {
                let name = name.into_string().unwrap();
                assert!(name.starts_with("other-"), "{name}");
                assert!(dir.path().join(name).is_file());
            }
        }
    }

    #[test]
    fn a_name_in_another_letter_case_is_the_releases_only_if_it_was_checked() {
        // Where Windows does not tell letter case apart, the file by a
        // name of the release in any case is the one that is checked.
        let dir = release();
        let renamed = |from: &str, to: &str| {
            fs::rename(dir.path().join(from), dir.path().join(to)).unwrap();
        };
        renamed("corelane.exe", "CORELANE.EXE");
        renamed(MANIFEST_NAME, "Corelane.Manifest");
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert_eq!(looked.files, [Standing::Same, Standing::Same]);
        assert_eq!(looked.others, Ok(Others::default()));
        drop(looked);

        // A second name for a file that was checked is not the entry that
        // was.
        fs::hard_link(
            dir.path().join("CORELANE.EXE"),
            dir.path().join("version.dll"),
        )
        .unwrap();
        assert_eq!(besides(dir.path()), ["version.dll"]);
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert_eq!(looked.files, [Standing::Same, Standing::Same]);
        drop(looked);

        // Where a folder is made to tell letter case apart, it can hold
        // both, and one of them is not the file that was checked.
        // Windows lets that be set for a folder while it is empty.
        let dir = TempDir::new("release-letter-case");
        let _ = Command::new("fsutil")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(dir.path())
            .arg("enable")
            .output();
        fs::write(dir.path().join("CORELANE.EXE"), "planted").unwrap();
        fs::write(dir.path().join("Corelane-Tray.exe"), "planted").unwrap();
        release_in(dir.path());
        // Whether it worked shows in what the folder does, not in what
        // the command returns: the release was written over the two files
        // or beside them.
        if fs::read(dir.path().join("CORELANE.EXE")).unwrap() != b"planted" {
            eprintln!("skipped: a folder cannot be made to tell letter case apart here");
            return;
        }
        assert_eq!(fs::read(dir.path().join("corelane.exe")).unwrap(), b"first");
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert_eq!(looked.files, [Standing::Same, Standing::Same]);
        drop(looked);
        assert_eq!(besides(dir.path()), ["CORELANE.EXE", "Corelane-Tray.exe"]);

        // With only the other one there, the file of the release is not,
        // and the other one is not taken for it.
        fs::remove_file(dir.path().join("corelane.exe")).unwrap();
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert_eq!(looked.files, [Standing::Absent, Standing::Same]);
        drop(looked);
        assert_eq!(besides(dir.path()), ["CORELANE.EXE", "Corelane-Tray.exe"]);
    }

    #[test]
    fn what_has_a_name_of_the_release_and_was_not_opened_is_said_once() {
        let dir = release();
        let tray = dir.path().join("corelane-tray.exe");
        // A folder in the place of a file: it is said not to have been
        // checked, and is not listed as something else as well.
        fs::remove_file(&tray).unwrap();
        fs::create_dir(&tray).unwrap();
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert!(matches!(looked.files[1], Standing::Unread(_)));
        assert_eq!(looked.others, Ok(Others::default()));
        drop(looked);

        // In another letter case, nothing tells that it is what was not
        // opened, so it is listed.
        fs::rename(&tray, dir.path().join("CORELANE-TRAY.EXE")).unwrap();
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert!(matches!(looked.files[1], Standing::Unread(_)));
        drop(looked);
        assert_eq!(besides(dir.path()), ["CORELANE-TRAY.EXE"]);

        // A file that someone is writing.
        let dir = release();
        let writer = File::options()
            .append(true)
            .open(dir.path().join("corelane.exe"))
            .unwrap();
        let looked = look(dir.path(), &[TEST_KEY]).unwrap();
        assert!(matches!(looked.files[0], Standing::Unread(_)));
        assert_eq!(looked.others, Ok(Others::default()));
        drop(writer);
    }

    #[test]
    fn names_are_kept_as_they_are_however_hostile_or_long() {
        use std::os::windows::ffi::OsStrExt as _;

        let dir = release();
        let folder = as_it_is(dir.path());
        let wide = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let mut names = vec![
            // Reads as `evilexe.txt` where the order is turned round.
            wide("evil\u{202e}txt.exe"),
            // A control character that begins a sequence for a terminal.
            wide("\u{9b}31mred"),
            // What ends a line without being a line feed.
            wide("one\u{2028}two"),
            // Half of a pair, which is no character.
            vec![u16::from(b'a'), 0xd800, u16::from(b'b')],
            // As long as a name can be, and none of it to be seen.
            wide(&"\u{202e}".repeat(255)),
            // What Windows itself takes off the end of a name.
            wide("ends in a space "),
            wide("ends in a dot."),
        ];
        for name in &names {
            fs::write(folder.join(OsString::from_wide(name)), "").unwrap();
        }

        let others = others_in(dir.path());
        assert_eq!((others.count, others.more), (names.len(), false));
        let mut kept: Vec<Vec<u16>> = others
            .names
            .iter()
            .map(|name| name.encode_wide().collect())
            .collect();
        kept.sort();
        names.sort();
        assert_eq!(kept, names);

        // Taken away as they were put there: not every one of them can be
        // named in the ordinary way.
        for name in &names {
            fs::remove_file(folder.join(OsString::from_wide(name))).unwrap();
        }
    }

    #[test]
    fn a_folder_that_cannot_be_listed_is_said_to_be_one() {
        /// Everyone, as Windows writes it.
        const EVERYONE: &str = "*S-1-1-0";

        let dir = release();
        let icacls = |change: &[&str]| {
            let changed = Command::new("icacls")
                .arg(dir.path())
                .args(change)
                .output()
                .unwrap();
            assert!(changed.status.success(), "{changed:?}");
        };
        // Nobody may list it. The files in it can still be opened by
        // their names.
        icacls(&["/deny", &format!("{EVERYONE}:(RD)")]);
        let looked = look(dir.path(), &[TEST_KEY]);
        icacls(&["/remove:d", EVERYONE]);

        let looked = looked.unwrap();
        assert_eq!(looked.files, [Standing::Same, Standing::Same]);
        let why = looked.others.unwrap_err();
        assert_eq!(why, std::io::Error::from_raw_os_error(5).to_string());
    }
}

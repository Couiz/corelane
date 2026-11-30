//! Finding, creating and checking the data directory on Windows.
//!
//! The directory is created together with its protection, in one step, so
//! there is no moment at which it exists and is open to everyone. One that
//! is already there is opened first and judged through that handle, and the
//! handle is kept: for as long as a [`DataDir`] lives, the directory that
//! was judged cannot be renamed or removed, so the path keeps leading to
//! it.
//!
//! The files in it are then reached by that path, by code that knows
//! nothing of all this. That is sound because of what was checked: nobody
//! but an administrator can add, remove, rename or write to anything in a
//! directory that passed, so what a path names in it cannot be changed by
//! anyone the checks are there to keep out.

use std::ffi::{OsStr, c_void};
use std::fs::{self, File};
use std::io;
use std::mem::{offset_of, size_of, zeroed};
use std::ops::ControlFlow;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_COMPLETE_IF_OPLOCKED, FILE_DIRECTORY_FILE, FILE_NAMES_INFORMATION,
    FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    FileNamesInformation, NtCreateFile, NtQueryDirectoryFile,
};
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_BAD_PATHNAME, ERROR_BUSY, ERROR_FILE_NOT_FOUND,
    ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_DATA, ERROR_INVALID_NAME, ERROR_INVALID_OWNER,
    ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, GetLastError, LocalFree, NTSTATUS,
    OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, STATUS_NAME_TOO_LONG, STATUS_NO_MORE_FILES,
    STATUS_NO_SUCH_FILE, STATUS_OBJECT_NAME_NOT_FOUND, STATUS_OPLOCK_BREAK_IN_PROGRESS,
    STATUS_SUCCESS, UNICODE_STRING,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
    CheckTokenMembership, CreateWellKnownSid, DACL_SECURITY_INFORMATION, GetAce, GetAclInformation,
    GetTokenInformation, IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, SECURITY_MAX_SID_SIZE, SECURITY_QUALITY_OF_SERVICE,
    SecurityIdentification, TOKEN_OWNER, TOKEN_QUERY, TokenOwner, WinBuiltinAdministratorsSid,
    WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
    FILE_LIST_DIRECTORY, FILE_NAME_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileNormalizedNameInfo, FileStandardInfo,
    GetFileInformationByHandleEx, QueryDosDeviceW, READ_CONTROL, SYNCHRONIZE,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY,
    RegGetValueW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::{
    DataDirError, Entry, Exposed, Protection, Trustee, Unprotected, admit, drive_of, judge,
    judge_directory, program_data,
};

/// Name of the directory, inside the machine's folder for program data.
const NAME: &str = "corelane";

/// How corelane protects the directory it creates, in the language Windows
/// has for it: owned by Administrators; full access for SYSTEM and for
/// Administrators, passed on to everything inside; nothing passed down from
/// the folder above.
const CREATED_AS: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// `ACCESS_ALLOWED_ACE_TYPE`: an entry that grants access and does nothing
/// else.
const PLAIN_GRANT: u8 = 0;

/// `OBJECT_INHERIT_ACE`: the flag of an entry that files created in the
/// directory get too.
const PASSED_ON_TO_FILES: u8 = 0x1;

/// Where an entry that is a plain grant says what it grants.
const RIGHTS_AT: usize = offset_of!(ACCESS_ALLOWED_ACE, Mask);

/// Everything an entry may grant and still be for reading and running
/// only: the rights Windows gathers under reading a file and under running
/// one, and the two words that stand for those on entries that are passed
/// on.
const READING_AND_RUNNING: u32 = 0x0012_00a9 | 0x8000_0000 | 0x2000_0000;

/// Where the trustee sits in an entry that is a plain grant.
const TRUSTEE_AT: usize = offset_of!(ACCESS_ALLOWED_ACE, SidStart);

/// The fixed part of a security identifier, in bytes. Four more follow for
/// each of the parts it counts.
const MIN_IDENTIFIER: usize = 8;

#[expect(
    clippy::cast_possible_truncation,
    reason = "the structure is a few dozen bytes"
)]
const ATTRIBUTES_BYTES: u32 = size_of::<SECURITY_ATTRIBUTES>() as u32;

#[expect(
    clippy::cast_possible_truncation,
    reason = "the structure is twelve bytes"
)]
const LIST_SIZE_BYTES: u32 = size_of::<ACL_SIZE_INFORMATION>() as u32;

/// corelane's data directory, checked and held.
///
/// The directory and what was in it when it was opened are known to be
/// writable by administrators and the system only, files created in it
/// from then on are protected the same way, and it stays in place for as
/// long as this lives.
#[derive(Debug)]
pub struct DataDir {
    path: PathBuf,
    /// Opened without letting anyone rename or remove the directory.
    _held: File,
}

/// The data directory, judged and not kept in place.
///
/// The directory may be removed while this is held, and then anyone can
/// make another by its name: the folder around it lets every user of the
/// machine make folders. So nothing is done by the directory's path once
/// it has been judged. A file is opened by its name in the directory that
/// was judged, through the handle it was judged by, and is found there or
/// not at all.
///
/// What is in the directory is not judged when the directory is, as it is
/// for a [`DataDir`]: that would be going by the path again. Each file is
/// judged when it is opened, and one that others are let at is not given.
#[derive(Debug)]
pub struct Located {
    /// Where the directory was when it was judged.
    path: PathBuf,
    /// Open on the directory that was judged, without keeping anyone from
    /// removing it.
    judged: File,
}

impl Located {
    /// Where the directory was when it was judged: for naming it, or a
    /// file of it, to a person. Nothing is to be opened by it, since what
    /// is there by now may be another directory; see [`Located::open`].
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Opens a file of the directory for reading, without keeping anyone
    /// from writing to it, replacing it or removing it; `None` if the
    /// directory has no file by that name. `name` is a name and not a
    /// path, and a link by the name is not followed.
    ///
    /// # Errors
    ///
    /// Returns an error when `name` is not the name of a file, when what
    /// has the name is not a file, when another program is asking to be
    /// left alone with it, and when Windows would not open it, which it
    /// will not once the directory has been removed. When the file was
    /// opened and is a link, or one that others than administrators can
    /// change or read, the error holds an [`Exposed`] that says so.
    pub fn open(&self, name: &str) -> io::Result<Option<File>> {
        let Some(file) = open_in(&self.judged, name)? else {
            return Ok(None);
        };
        // Before anything is read from it. A file has a protection of its
        // own, and keeps it when it is moved here.
        let protection = protection_of(&file).map_err(|error| match error {
            DataDirError::Os { code, .. } => io::Error::from_raw_os_error(code.cast_signed()),
            other => io::Error::other(other.to_string()),
        })?;
        match judge(&protection) {
            Ok(()) => Ok(Some(file)),
            Err(why) => Err(exposed(name, why)),
        }
    }

    /// Whether the directory has been removed since it was judged. `false`
    /// also when Windows would not say.
    #[must_use]
    pub fn is_removed(&self) -> bool {
        let mut standard = FILE_STANDARD_INFO::default();
        // SAFETY: the handle is open, and `standard` is valid for a write
        // of the size given.
        let read = unsafe {
            GetFileInformationByHandleEx(
                self.judged.as_raw_handle(),
                FileStandardInfo,
                (&raw mut standard).cast(),
                STANDARD_BYTES,
            )
        };
        read != 0 && standard.DeletePending
    }
}

/// The error for a file of the directory that was looked at and is not
/// out of the reach of others.
fn exposed(name: &str, why: Unprotected) -> io::Error {
    let name = name.to_owned();
    io::Error::new(io::ErrorKind::PermissionDenied, Exposed { name, why })
}

/// The size of what Windows says about a file's standing, in bytes.
#[expect(clippy::cast_possible_truncation, reason = "a few bytes")]
const STANDARD_BYTES: u32 = size_of::<FILE_STANDARD_INFO>() as u32;

/// Opens the file called `name` in the directory `dir` is open on, for
/// reading; `None` if there is none. The path the directory was opened by
/// plays no part, so it does not matter what is at that path by now.
fn open_in(dir: &File, name: &str) -> io::Result<Option<File>> {
    // A name in the directory, not a way out of it or to a stream.
    let is_a_name =
        !name.is_empty() && name != "." && name != ".." && !name.contains(['\\', '/', ':']);
    if !is_a_name {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    // A file and not a folder.
    let file = match open_without_waiting(
        Some(dir),
        &mut wide,
        FILE_GENERIC_READ,
        FILE_NON_DIRECTORY_FILE,
        IN_NOBODYS_WAY,
    ) {
        Ok(file) => file,
        Err(STATUS_OBJECT_NAME_NOT_FOUND) => return Ok(None),
        Err(status) => return Err(failure(status)),
    };
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(exposed(name, Unprotected::Link));
    }
    Ok(Some(file))
}

/// Opens what is at `path` to judge it, as [`look_at`] does, for someone
/// who goes by a path that anyone may have put something at: whoever made
/// what is there cannot keep the opening waiting.
fn look_at_without_waiting(path: &Path) -> io::Result<File> {
    open_at_without_waiting(path, 0, IN_NOBODYS_WAY)
}

/// Opens what is at `path`, itself and not what it may link to, without
/// waiting for anyone: with the rights given on top of reading its
/// attributes and its protection, and leaving to others what `sharing`
/// says. The path must be spelled out: a drive, and then names with one
/// `\` before each.
fn open_at_without_waiting(path: &Path, access: u32, sharing: u32) -> io::Result<File> {
    // The path as Windows itself takes it, which it only does when
    // nothing in it is left to be worked out. It is taken as it is
    // spelled: a drive, and then names with one `\` before each.
    let given: Vec<u16> = path.as_os_str().encode_wide().collect();
    let is = |unit: u16, character: u8| unit == u16::from(character);
    let is_a_name = |name: &[u16]| {
        // Not empty, not `.` or `..`, and not a way to a stream.
        !name.iter().all(|&unit| is(unit, b'.'))
            && !name.iter().any(|&unit| is(unit, b'/') || is(unit, b':'))
    };
    let plain = match given.as_slice() {
        [drive, colon, names @ ..] => {
            u8::try_from(*drive).is_ok_and(|drive| drive.is_ascii_alphabetic())
                && is(*colon, b':')
                && names.first().is_some_and(|&unit| is(unit, b'\\'))
                && names[1..].split(|&unit| is(unit, b'\\')).all(is_a_name)
        }
        _ => false,
    };
    if !plain {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let mut name: Vec<u16> = r"\??\".encode_utf16().chain(given).collect();
    open_without_waiting(
        None,
        &mut name,
        access | READ_CONTROL | FILE_READ_ATTRIBUTES,
        0,
        sharing,
    )
    .map_err(failure)
}

/// What others may do with something while this process has it open:
/// anything.
const IN_NOBODYS_WAY: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

/// A folder that was reached from its drive one name at a time, and never
/// through a link.
///
/// This is for a folder that is anybody's: one that someone downloaded
/// into, and that a process with administrator rights is then pointed at.
/// A link can lead anywhere, to another machine among other places, which
/// would be asked to let this process in before anything is known of what
/// is there. So nothing on the way is followed, and what is opened in the
/// folder is opened in it, by the handle, wherever its path leads by now.
#[derive(Debug)]
pub(crate) struct Reached(File);

/// Why a folder was not reached, or a file in one not opened.
#[derive(Debug)]
pub(crate) enum Unreached {
    /// The path is not a drive followed by names.
    NotSpelledOut,
    /// The drive is not a disk of this machine: it stands for another
    /// machine, for a folder, or for something else that is not a volume.
    NotADisk,
    /// What has this name on the way, or the file itself, is a link.
    Link(String),
    /// Windows would not open what has this name; `None` for the drive.
    Failed(Option<String>, io::Error),
}

impl Reached {
    /// Goes to the folder at `path`, which must be spelled out: a drive,
    /// and then names with one `\` before each.
    pub(crate) fn at(path: &Path) -> Result<Self, Unreached> {
        // Enough to tell a link from a folder, and to open what is in it.
        const LOOKING: u32 = FILE_READ_ATTRIBUTES;

        let given: Vec<u16> = path.as_os_str().encode_wide().collect();
        let is = |unit: u16, character: u8| unit == u16::from(character);
        let [drive, colon, separator, names @ ..] = given.as_slice() else {
            return Err(Unreached::NotSpelledOut);
        };
        let rooted = u8::try_from(*drive).is_ok_and(|drive| drive.is_ascii_alphabetic())
            && is(*colon, b':')
            && is(*separator, b'\\');
        if !rooted {
            return Err(Unreached::NotSpelledOut);
        }
        // The volume is opened by its own name. Going by the letter again
        // would be asking a second time what it stands for.
        let mut root = volume_of(*drive)?;
        root.push(*separator);
        let mut folder = open_without_waiting(
            None,
            &mut root,
            LOOKING,
            FILE_DIRECTORY_FILE,
            IN_NOBODYS_WAY,
        )
        .map_err(|status| Unreached::Failed(None, failure(status)))?;
        // A `\` at the end names the same folder.
        let names = names.strip_suffix(&[u16::from(b'\\')]).unwrap_or(names);
        if names.is_empty() {
            return Ok(Self(folder));
        }
        for name in names.split(|&unit| is(unit, b'\\')) {
            // Not empty, not `.` or `..`, and not a way to a stream.
            let is_a_name = !name.iter().all(|&unit| is(unit, b'.'))
                && !name.iter().any(|&unit| is(unit, b'/') || is(unit, b':'));
            if !is_a_name {
                return Err(Unreached::NotSpelledOut);
            }
            let said = String::from_utf16_lossy(name);
            let mut name = name.to_vec();
            let next = open_without_waiting(
                Some(&folder),
                &mut name,
                LOOKING,
                FILE_DIRECTORY_FILE,
                IN_NOBODYS_WAY,
            )
            .map_err(|status| Unreached::Failed(Some(said.clone()), failure(status)))?;
            if is_link(&next).map_err(|error| Unreached::Failed(Some(said.clone()), error))? {
                return Err(Unreached::Link(said));
            }
            folder = next;
        }
        Ok(Self(folder))
    }

    /// Opens the file called `name` in the folder for reading, itself and
    /// not what it may link to; `None` if there is none. While it is
    /// open, nobody can write to it, remove it or put another in its
    /// place.
    pub(crate) fn file(&self, name: &str) -> Result<Option<File>, Unreached> {
        // A name in the folder, not a way out of it or to a stream.
        let is_a_name =
            !name.is_empty() && name != "." && name != ".." && !name.contains(['\\', '/', ':']);
        if !is_a_name {
            return Err(Unreached::NotSpelledOut);
        }
        let failed = |error| Unreached::Failed(Some(name.to_owned()), error);
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        let file = match open_without_waiting(
            Some(&self.0),
            &mut wide,
            FILE_GENERIC_READ,
            FILE_NON_DIRECTORY_FILE,
            FILE_SHARE_READ,
        ) {
            Ok(file) => file,
            Err(STATUS_OBJECT_NAME_NOT_FOUND) => return Ok(None),
            Err(status) => return Err(failed(failure(status))),
        };
        if is_link(&file).map_err(failed)? {
            return Err(Unreached::Link(name.to_owned()));
        }
        Ok(Some(file))
    }

    /// Tells `visit` the name of each thing the folder holds, a file, a
    /// folder or a link alike, in the order Windows lists them, until
    /// there are no more or `visit` breaks off. The folder's entries for
    /// itself and for the one above it are not among them.
    ///
    /// The folder that is listed is the one that was reached, wherever its
    /// path leads by now, and its names are all that is asked for: nothing
    /// in it is opened, and nothing a name may link to is gone to. A name
    /// is the one in full; that a file may answer to a short one as well
    /// is not told, nor what streams it has.
    ///
    /// This goes on for as long as Windows has names and `visit` takes
    /// them. A folder that is anybody's can hold any number: whoever lists
    /// one says when it is enough.
    ///
    /// # Errors
    ///
    /// Returns an error when Windows would not list the folder, and when
    /// what it gave is not a list of names.
    pub(crate) fn each_name(
        &self,
        mut visit: impl FnMut(&[u16]) -> ControlFlow<()>,
    ) -> io::Result<()> {
        const DOT: u16 = 0x2e;

        // The folder again, by the handle and no name, with the right to
        // list it: it was reached with no more than it takes to tell a
        // link from a folder.
        let listed = open_without_waiting(
            Some(&self.0),
            &mut [],
            FILE_LIST_DIRECTORY,
            FILE_DIRECTORY_FILE,
            IN_NOBODYS_WAY,
        )
        .map_err(failure)?;
        let mut room = vec![0_u64; ROOM_WORDS];
        // Every folder but the first of a drive lists itself and the one
        // above it. Each is passed over once: a name that comes again is
        // an entry like any other, so that nothing is skipped without end.
        let mut own = [false; 2];
        let mut first = true;
        loop {
            let mut outcome = IO_STATUS_BLOCK::default();
            // SAFETY: the handle is open on a folder, and was opened so
            // that a call returns when it is done. `outcome` is valid for
            // a write, and `room` for one of the length given, aligned as
            // the records are. No event, no routine and no pattern for
            // the names are given.
            let status = unsafe {
                NtQueryDirectoryFile(
                    listed.as_raw_handle(),
                    null_mut(),
                    None,
                    null(),
                    &raw mut outcome,
                    room.as_mut_ptr().cast(),
                    ROOM_BYTES,
                    FileNamesInformation,
                    false,
                    null(),
                    first,
                )
            };
            match status {
                STATUS_SUCCESS => {}
                STATUS_NO_MORE_FILES => return Ok(()),
                // How a folder with nothing at all in it answers when it
                // is first asked.
                STATUS_NO_SUCH_FILE if first => return Ok(()),
                // Anything else, a record that does not fit among them:
                // nothing was written that can be gone by.
                status => return Err(failure(status)),
            }
            first = false;
            let visited = bytes_of(&room, outcome.Information).and_then(|records| {
                names_in(&records, |name| {
                    let which = match name {
                        [DOT] => Some(0),
                        [DOT, DOT] => Some(1),
                        _ => None,
                    };
                    match which {
                        Some(which) if !own[which] => {
                            own[which] = true;
                            ControlFlow::Continue(())
                        }
                        _ => visit(name),
                    }
                })
            });
            match visited {
                Some(ControlFlow::Continue(())) => {}
                Some(ControlFlow::Break(())) => return Ok(()),
                None => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "what Windows gave for the folder is not a list of names",
                    ));
                }
            }
        }
    }
}

/// How many words of eight bytes make room for the longest path Windows
/// has, 32767 units, with its length before it. Storage of such words is
/// aligned for whatever Windows writes into it.
const ROOM_WORDS: usize = (size_of::<u32>() + 2 * 32767).div_ceil(size_of::<u64>());

/// That room in bytes.
#[expect(clippy::cast_possible_truncation, reason = "a little over 64 KiB")]
const ROOM_BYTES: u32 = (ROOM_WORDS * size_of::<u64>()) as u32;

/// The name a file that is open has in its folder, as the file system has
/// it: in the letter case it is kept in, however the name was written to
/// open it, and in full where it was opened by a short name. This is the
/// name its folder lists it by.
///
/// # Errors
///
/// Returns an error when the file system would not say, and when what it
/// said is not a name.
pub(crate) fn name_in_folder(file: &File) -> io::Result<Vec<u16>> {
    let mut room = vec![0_u64; ROOM_WORDS];
    // SAFETY: the handle is open, and `room` is valid for a write of the
    // length given and aligned as what is written is.
    let read = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileNormalizedNameInfo,
            room.as_mut_ptr().cast(),
            ROOM_BYTES,
        )
    };
    if read == 0 {
        return Err(io::Error::last_os_error());
    }
    bytes_of(&room, ROOM_WORDS * size_of::<u64>())
        .and_then(|path| last_name(&path))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "what Windows gave for the file is not a name",
            )
        })
}

/// The first `count` bytes of `room`, copied out; `None` if it has fewer.
/// What Windows wrote is read from the copy, whose every byte can be
/// reached without saying how the words were laid out.
fn bytes_of(room: &[u64], count: usize) -> Option<Vec<u8>> {
    if count > size_of_val(room) {
        return None;
    }
    Some(
        room.iter()
            .flat_map(|word| word.to_ne_bytes())
            .take(count)
            .collect(),
    )
}

/// The number of four bytes at `at` in `bytes`; `None` if it is not all
/// there.
fn number_at(bytes: &[u8], at: usize) -> Option<usize> {
    let end = at.checked_add(size_of::<u32>())?;
    let number: [u8; 4] = bytes.get(at..end)?.try_into().ok()?;
    usize::try_from(u32::from_ne_bytes(number)).ok()
}

/// The units of UTF-16 that take `length` bytes at `at` in `bytes`;
/// `None` if they are not all there, or if `length` is not a number of
/// whole units.
fn units_at(bytes: &[u8], at: usize, length: usize) -> Option<Vec<u16>> {
    let end = at.checked_add(length)?;
    let (units, []) = bytes.get(at..end)?.as_chunks::<2>() else {
        return None;
    };
    Some(units.iter().copied().map(u16::from_ne_bytes).collect())
}

/// Tells `visit` each name in `records`, which is what Windows wrote when
/// asked for the names in a folder: one record after another, each saying
/// how long its name is and where the next record begins. Says whether
/// `visit` broke off; `None` if the records are not what they should be.
///
/// Nothing a record says is taken on trust. A name ends within what was
/// written, and the next record begins after the name of this one and
/// within what was written, so each step leads forward and to something
/// that is there.
fn names_in(
    records: &[u8],
    mut visit: impl FnMut(&[u16]) -> ControlFlow<()>,
) -> Option<ControlFlow<()>> {
    const NEXT_AT: usize = offset_of!(FILE_NAMES_INFORMATION, NextEntryOffset);
    const LENGTH_AT: usize = offset_of!(FILE_NAMES_INFORMATION, FileNameLength);
    const NAME_AT: usize = offset_of!(FILE_NAMES_INFORMATION, FileName);

    let mut rest = records;
    loop {
        let next = number_at(rest, NEXT_AT)?;
        let length = number_at(rest, LENGTH_AT)?;
        let name = units_at(rest, NAME_AT, length)?;
        // Nothing in a folder is without a name.
        if name.is_empty() {
            return None;
        }
        if visit(&name).is_break() {
            return Some(ControlFlow::Break(()));
        }
        // The last record says so with a zero.
        if next == 0 {
            return Some(ControlFlow::Continue(()));
        }
        if next < NAME_AT.checked_add(length)? {
            return None;
        }
        rest = rest.get(next..)?;
    }
}

/// The last name of the path Windows wrote into `info` when asked what an
/// open file is called: the length of the path in bytes, and then the
/// path, with a `\` before each name. `None` if that is not what is
/// there.
fn last_name(info: &[u8]) -> Option<Vec<u16>> {
    let length = number_at(info, offset_of!(FILE_NAME_INFO, FileNameLength))?;
    let path = units_at(info, offset_of!(FILE_NAME_INFO, FileName), length)?;
    let name = path.rsplit(|&unit| unit == u16::from(b'\\')).next()?;
    (!name.is_empty()).then(|| name.to_vec())
}

/// The volume a drive letter stands for, by the name Windows itself has
/// for it, if it is a disk of this machine.
///
/// A letter can stand for a folder on another machine, which would be
/// asked to let this process in the moment the drive is opened, or for a
/// folder anywhere, reached by a path nobody has looked at. Neither is
/// gone to: this asks what the letter stands for, which opens nothing.
fn volume_of(drive: u16) -> Result<Vec<u16>, Unreached> {
    const DISK: &str = r"\Device\HarddiskVolume";
    const ROOM: u32 = 512;

    let letter = [drive, u16::from(b':'), 0];
    let mut stands_for = [0_u16; ROOM as usize];
    // SAFETY: the name ends with a NUL, and the buffer is valid for a
    // write of the length that is given.
    let written = unsafe { QueryDosDeviceW(letter.as_ptr(), stands_for.as_mut_ptr(), ROOM) };
    if written == 0 {
        return Err(Unreached::Failed(None, io::Error::last_os_error()));
    }
    // What it stands for now comes first, and ends with a NUL.
    let end = stands_for
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(stands_for.len());
    let volume = &stands_for[..end];
    let number = String::from_utf16(volume)
        .ok()
        .and_then(|name| name.strip_prefix(DISK).map(str::to_owned));
    match number {
        Some(number) if !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()) => {
            Ok(volume.to_vec())
        }
        _ => Err(Unreached::NotADisk),
    }
}

/// Whether what was opened, itself and not what it may link to, is a link.
fn is_link(opened: &File) -> io::Result<bool> {
    Ok(opened.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

/// Opens what has the name `name`, itself and not what it may link to,
/// without waiting for anyone, and leaving to others what `sharing` says: in
/// `root` if that is given, and otherwise by the whole path, as Windows
/// itself takes it. The failure is the status Windows gave.
///
/// Whoever can open a file can ask to be told before anyone else opens
/// it, and may take as long as they like to answer. Such a file is not
/// waited for: it fails with [`STATUS_OPLOCK_BREAK_IN_PROGRESS`].
fn open_without_waiting(
    root: Option<&File>,
    name: &mut [u16],
    access: u32,
    options: u32,
    sharing: u32,
) -> Result<File, NTSTATUS> {
    #[expect(clippy::cast_possible_truncation, reason = "a few bytes")]
    const ATTRIBUTES_BYTES: u32 = size_of::<OBJECT_ATTRIBUTES>() as u32;
    #[expect(clippy::cast_possible_truncation, reason = "a few bytes")]
    const QUALITY_BYTES: u32 = size_of::<SECURITY_QUALITY_OF_SERVICE>() as u32;

    let Ok(bytes) = u16::try_from(name.len() * 2) else {
        return Err(STATUS_NAME_TOO_LONG);
    };
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: name.as_mut_ptr(),
    };
    // Whatever answers the opening may learn who asked, and may not act
    // as them. Nothing but a file or a folder is expected to answer.
    let quality = SECURITY_QUALITY_OF_SERVICE {
        Length: QUALITY_BYTES,
        ImpersonationLevel: SecurityIdentification,
        ContextTrackingMode: 0,
        EffectiveOnly: true,
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: ATTRIBUTES_BYTES,
        RootDirectory: root.map_or(null_mut(), File::as_raw_handle),
        ObjectName: &raw const name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: null(),
        SecurityQualityOfService: &raw const quality,
    };
    let mut handle = null_mut();
    let mut outcome = IO_STATUS_BLOCK::default();
    // SAFETY: every pointer is to something that lives until the call
    // returns, the name is as long as it says, and the two that are
    // written to are valid for a write. There are no extended attributes.
    let status = unsafe {
        NtCreateFile(
            &raw mut handle,
            access | SYNCHRONIZE,
            &raw const attributes,
            &raw mut outcome,
            null(),
            0,
            sharing,
            FILE_OPEN,
            // Used in the ordinary way, itself and not what it may link
            // to, and without waiting for anyone's answer.
            options
                | FILE_SYNCHRONOUS_IO_NONALERT
                | FILE_OPEN_REPARSE_POINT
                | FILE_COMPLETE_IF_OPLOCKED,
            null(),
            0,
        )
    };
    if status < 0 {
        return Err(status);
    }
    // SAFETY: the call succeeded, so the handle is open and nobody else
    // owns it.
    let opened = unsafe { File::from_raw_handle(handle) };
    if status == STATUS_OPLOCK_BREAK_IN_PROGRESS {
        // Opened, but whatever is done with it next waits for the answer.
        // It is closed instead.
        return Err(status);
    }
    Ok(opened)
}

/// The error for a status Windows gave for an opening.
fn failure(status: NTSTATUS) -> io::Error {
    let code = if status == STATUS_OPLOCK_BREAK_IN_PROGRESS {
        // Someone has asked to be left alone with it.
        ERROR_BUSY
    } else {
        // SAFETY: the function only translates a number.
        unsafe { RtlNtStatusToDosError(status) }
    };
    io::Error::from_raw_os_error(code.cast_signed())
}

impl DataDir {
    /// Opens the data directory, creating it if there is none.
    ///
    /// # Errors
    ///
    /// Returns [`DataDirError::NeedsAdministrator`] without looking any
    /// further when this process has no administrator rights,
    /// [`DataDirError::CreatesAsOther`] when the files it creates would not
    /// belong to Administrators or SYSTEM, and
    /// [`DataDirError::Unprotected`] when a directory is there that others
    /// are let into, or that holds something they are. Such a directory is
    /// never repaired: where others could write, corelane cannot know what
    /// was put in it, and where they can only read, taking that away is
    /// for whoever gave it. Returns [`DataDirError::Os`] when Windows would not open what
    /// is there, which includes another program asking to be left alone
    /// with it: that is not waited for.
    pub fn open() -> Result<Self, DataDirError> {
        require_fit_process()?;
        Self::open_at(&location()?)
    }

    /// Opens the data directory if there is one, and creates nothing.
    ///
    /// # Errors
    ///
    /// As for [`DataDir::open`].
    pub fn find() -> Result<Option<Self>, DataDirError> {
        require_fit_process()?;
        Self::find_at(&location()?)
    }

    /// Where the directory is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn open_at(path: &Path) -> Result<Self, DataDirError> {
        create(path, CREATED_AS)?;
        // Whether it was created just now or was there before, it is judged
        // the same way.
        Self::find_at(path)?.ok_or(DataDirError::Os {
            doing: OPENING,
            code: ERROR_PATH_NOT_FOUND,
        })
    }

    /// Finds the data directory, if there is one that can be trusted,
    /// without keeping it in place: for someone who only wants to read
    /// what is in it, and must not stand in the way of its being removed.
    /// The directory is judged as [`DataDir::find`] judges it; what is in
    /// it is judged as it is opened, see [`Located`].
    ///
    /// # Errors
    ///
    /// As for [`DataDir::open`].
    pub fn locate() -> Result<Option<Located>, DataDirError> {
        require_fit_process()?;
        Self::locate_at(&location()?)
    }

    fn locate_at(path: &Path) -> Result<Option<Located>, DataDirError> {
        // Anyone may have put something at the path, so it is opened
        // without waiting for them. And the path is not gone by again:
        // what it leads to may be another directory by now.
        Ok(
            Self::judged(path, look_at_without_waiting)?.map(|judged| Located {
                path: path.to_owned(),
                judged,
            }),
        )
    }

    fn find_at(path: &Path) -> Result<Option<Self>, DataDirError> {
        let Some(held) = Self::judged(path, hold)? else {
            return Ok(None);
        };
        // Only now, when it is known that nobody else can add to it, and
        // while it is kept where it is: the path leads to what was judged.
        check_contents(path)?;
        Ok(Some(Self {
            path: path.to_owned(),
            _held: held,
        }))
    }

    /// Opens what is at `path` the way `open` does, and returns it if it
    /// is a data directory that can be trusted; `None` if nothing is
    /// there. What is in it is not looked at.
    fn judged(
        path: &Path,
        open: fn(&Path) -> io::Result<File>,
    ) -> Result<Option<File>, DataDirError> {
        let held = match open(path) {
            Ok(held) => held,
            Err(error) => {
                return match code_of(&error) {
                    ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
                    code => Err(DataDirError::Os {
                        doing: OPENING,
                        code,
                    }),
                };
            }
        };
        let unprotected = |why| DataDirError::Unprotected {
            path: path.to_owned(),
            why,
        };
        let attributes = attributes_of(&held)?;
        // A link was opened itself rather than followed, and is refused:
        // where it leads is up to whoever made it.
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(unprotected(Unprotected::Link));
        }
        if attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(unprotected(Unprotected::NotADirectory));
        }
        judge_directory(&protection_of(&held)?).map_err(unprotected)?;
        Ok(Some(held))
    }
}

const OPENING: &str = "opening the data directory";

/// The Windows error code behind a failed file operation.
fn code_of(error: &io::Error) -> u32 {
    error
        .raw_os_error()
        .and_then(|code| u32::try_from(code).ok())
        .unwrap_or_default()
}

fn last_error(doing: &'static str) -> DataDirError {
    DataDirError::Os {
        doing,
        // SAFETY: reads the calling thread's last error code.
        code: unsafe { GetLastError() },
    }
}

/// Text as Windows wants it: UTF-16 with a terminator.
fn wide(text: &OsStr) -> Result<Vec<u16>, DataDirError> {
    let mut units: Vec<u16> = text.encode_wide().collect();
    // Windows would stop reading at a terminator in the middle and act on
    // some other name.
    if units.contains(&0) {
        return Err(DataDirError::Os {
            doing: "naming the data directory",
            code: ERROR_INVALID_NAME,
        });
    }
    units.push(0);
    Ok(units)
}

/// Memory that Windows allocated and `LocalFree` gives back.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: the pointer came from a function that documents
        // `LocalFree` as the way to release it, and is released once.
        unsafe { LocalFree(self.0) };
    }
}

/// Whether this process has the rights of the local Administrators group:
/// it does when started elevated or as the system, and does not when the
/// group is in its token only to be denied by.
#[must_use]
pub fn is_administrator() -> bool {
    // Room for the largest security identifier there is, aligned for one.
    let mut administrators = [0u32; SECURITY_MAX_SID_SIZE as usize / 4];
    let mut size = SECURITY_MAX_SID_SIZE;
    // SAFETY: the buffer is `size` bytes long and suitably aligned.
    let named = unsafe {
        CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            null_mut(),
            administrators.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    if named == 0 {
        return false;
    }
    let mut member = 0;
    // SAFETY: the buffer holds the identifier that was just written to it.
    // No token is given, which means the one this thread runs with.
    let checked = unsafe {
        CheckTokenMembership(
            null_mut(),
            administrators.as_mut_ptr().cast(),
            &raw mut member,
        )
    };
    checked != 0 && member != 0
}

/// Who the files this process creates belong to, unless it names an owner
/// for one. The process is asked, not the thread: corelane never acts in
/// anyone else's name.
fn default_owner() -> Result<Trustee, DataDirError> {
    const READING: &str = "reading who this process creates files as";
    /// Room for a pointer to the owner and the owner itself, which Windows
    /// puts right behind it, aligned for both.
    const ROOM: usize = (size_of::<TOKEN_OWNER>() + SECURITY_MAX_SID_SIZE as usize).div_ceil(8);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the buffer is less than a hundred bytes"
    )]
    const ROOM_BYTES: u32 = (ROOM * 8) as u32;

    // SAFETY: gives a pseudo handle that is always valid and never closed.
    let process = unsafe { GetCurrentProcess() };
    let mut token = null_mut();
    // SAFETY: the process handle is valid, and the last argument is where
    // the function leaves the handle it opened.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(last_error(READING));
    }
    // SAFETY: the handle was just opened, is owned by nothing else, and is
    // closed by this and nothing else.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut buffer = [0u64; ROOM];
    let mut used = 0;
    // SAFETY: the token is open for querying, and the buffer is as long as
    // it is said to be.
    let read = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenOwner,
            buffer.as_mut_ptr().cast(),
            ROOM_BYTES,
            &raw mut used,
        )
    };
    if read == 0 {
        return Err(last_error(READING));
    }
    // SAFETY: the call succeeded, so the buffer begins with this structure,
    // for which it is large enough and aligned.
    let owner = unsafe { buffer.as_ptr().cast::<TOKEN_OWNER>().read() }.Owner;
    if owner.is_null() {
        return Ok(Trustee::Other);
    }
    // SAFETY: Windows wrote a valid identifier into the buffer, which is
    // still alive, and pointed the structure at it.
    Ok(unsafe { trustee(owner) })
}

/// Lets through a process that may use the data directory.
fn require_fit_process() -> Result<(), DataDirError> {
    if is_administrator() {
        admit(true, default_owner()?)
    } else {
        admit(false, Trustee::Other)
    }
}

/// Where the data directory belongs on this machine: in the folder the
/// machine keeps program data in.
///
/// The environment has no say in where that is. It is handed down by
/// whoever started this process and says what they like, and whoever
/// decided where this directory is would decide which journal is acted on
/// with administrator rights, and could keep two corelanes from finding
/// each other's locks. That rules out asking Windows for the folder as
/// well: Windows has it on record with a variable for the drive, and fills
/// that in from the environment of whoever asks. So the record is read as
/// it is kept, and the drive is the one Windows itself is on.
fn location() -> Result<PathBuf, DataDirError> {
    let recorded = recorded_program_data()?;
    let folder = program_data(&recorded, &system_drive()?)?;
    Ok(Path::new(&folder).join(NAME))
}

/// The drive Windows is installed on, such as `C:`, as Windows has it and
/// not as the environment names it.
fn system_drive() -> Result<String, DataDirError> {
    const FINDING: &str = "finding the drive Windows is on";
    const ROOM: u32 = 512;
    let failed = |code| DataDirError::Os {
        doing: FINDING,
        code,
    };

    let mut folder = [0u16; ROOM as usize];
    // SAFETY: the buffer is valid for a write of as many units as it is
    // said to have.
    let length = unsafe { GetSystemWindowsDirectoryW(folder.as_mut_ptr(), ROOM) } as usize;
    if length == 0 {
        return Err(last_error(FINDING));
    }
    // More than there was room for is how much room it would have taken.
    let written = folder
        .get(..length)
        .ok_or(failed(ERROR_INSUFFICIENT_BUFFER))?;
    let folder = String::from_utf16(written).map_err(|_| failed(ERROR_BAD_PATHNAME))?;
    drive_of(&folder)
        .map(str::to_owned)
        .ok_or(failed(ERROR_BAD_PATHNAME))
}

/// What Windows has on record as the folder the machine keeps program data
/// in, as it is kept: `%SystemDrive%\ProgramData` as a rule, with the
/// variable not filled in. Only administrators can change the record.
fn recorded_program_data() -> Result<String, DataDirError> {
    // Room for the longest path Windows takes without being asked to.
    recorded_program_data_in(260)
}

/// [`recorded_program_data`], read into room for `room` units of text to
/// begin with, and into as much as it takes after that.
fn recorded_program_data_in(room: usize) -> Result<String, DataDirError> {
    const READING: &str = "reading where Windows keeps program data";
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
    const VALUE: &str = "ProgramData";
    /// Text, with or without variables in it, handed over as it is kept:
    /// left to itself, the function would fill the variables in from the
    /// environment. Read where a 64-bit Windows keeps it, whatever this
    /// program was built as.
    const AS_KEPT: u32 =
        RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND | RRF_SUBKEY_WOW6464KEY;
    let failed = |code| DataDirError::Os {
        doing: READING,
        code,
    };
    let terminated = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();

    let (key, value) = (terminated(KEY), terminated(VALUE));
    let mut text = vec![0u16; room];
    loop {
        let room = u32::try_from(text.len() * 2).map_err(|_| failed(ERROR_MORE_DATA))?;
        let mut bytes = room;
        // SAFETY: the two names end with a NUL, `text` is valid for a write
        // of `bytes` bytes and aligned for the text that is written to it,
        // and `bytes` is valid for a read and a write.
        let code = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                AS_KEPT,
                null_mut(),
                text.as_mut_ptr().cast(),
                &raw mut bytes,
            )
        };
        match code {
            ERROR_SUCCESS => {
                // `bytes` is what was written, and the text ends at the
                // first terminator.
                let written = text.get(..bytes as usize / 2).unwrap_or(&text);
                let end = written.iter().position(|&unit| unit == 0);
                let written = &written[..end.unwrap_or(written.len())];
                return String::from_utf16(written).map_err(|_| failed(ERROR_INVALID_DATA));
            }
            // `bytes` is the room it takes.
            ERROR_MORE_DATA if bytes > room => text.resize((bytes as usize).div_ceil(2), 0),
            code => return Err(failed(code)),
        }
    }
}

/// Creates the directory with the protection `sddl` describes, unless
/// something is already at `path`.
fn create(path: &Path, sddl: &str) -> Result<(), DataDirError> {
    let path = wide(path.as_os_str())?;
    let sddl = wide(OsStr::new(sddl))?;
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: the text is terminated, and the third argument is where the
    // function leaves the descriptor it allocated.
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &raw mut descriptor,
            null_mut(),
        )
    };
    if converted == 0 {
        return Err(last_error("describing the data directory's protection"));
    }
    let _descriptor = Local(descriptor);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: ATTRIBUTES_BYTES,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // SAFETY: the path is terminated, and the attributes and the descriptor
    // they point to outlive the call.
    if unsafe { CreateDirectoryW(path.as_ptr(), &raw const attributes) } != 0 {
        return Ok(());
    }
    // SAFETY: reads the calling thread's last error code.
    match unsafe { GetLastError() } {
        ERROR_ALREADY_EXISTS => Ok(()),
        // Only an administrator can make Administrators the owner.
        ERROR_INVALID_OWNER => Err(DataDirError::NeedsAdministrator),
        code => Err(DataDirError::Os {
            doing: "creating the data directory",
            code,
        }),
    }
}

/// Creates a directory with the protection `sddl` describes, unless
/// something is already at `path`, for the other directory corelane makes:
/// the one its programs are installed in. The error is the code Windows
/// gave.
pub(crate) fn make(path: &Path, sddl: &str) -> Result<(), u32> {
    create(path, sddl).map_err(|error| match error {
        DataDirError::Os { code, .. } => code,
        _ => ERROR_INVALID_OWNER,
    })
}

/// Reads what is at `path`, itself and not what it may link to: its
/// attributes and how it is protected. The error is the code Windows gave.
pub(crate) fn inspect(path: &Path) -> Result<(u32, Protection), u32> {
    let code = |error| match error {
        DataDirError::Os { code, .. } => code,
        _ => 0,
    };
    let opened = look_at(path).map_err(|error| code_of(&error))?;
    let attributes = attributes_of(&opened).map_err(code)?;
    let protection = protection_of(&opened).map_err(code)?;
    Ok((attributes, protection))
}

/// Opens the directory to judge it and to keep it in place. Others may go
/// on using it, but nobody can rename or remove it until the handle is
/// closed.
///
/// What is at the path is not known to be corelane's until it has been
/// judged: any user of the machine can put a file or a folder there first,
/// and ask to be told before anyone else opens it. So it is opened without
/// waiting for them, and fails where it would have had to wait.
fn hold(path: &Path) -> io::Result<File> {
    // Listing the directory is asked for although nothing is listed
    // through this handle: Windows only lets a handle stand in the way of a
    // rename or a removal if it was opened for the contents, not just for
    // the attributes and the protection.
    open_at_without_waiting(
        path,
        FILE_LIST_DIRECTORY,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    )
}

/// Opens what is at `path` to judge it, itself and not what it may link
/// to, without getting in anyone's way.
fn look_at(path: &Path) -> io::Result<File> {
    File::options()
        .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
        .share_mode(IN_NOBODYS_WAY)
        // The first flag is what lets a directory be opened at all.
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// The attributes of what a handle is open on.
fn attributes_of(opened: &File) -> Result<u32, DataDirError> {
    opened
        .metadata()
        .map(|metadata| metadata.file_attributes())
        .map_err(|error| DataDirError::Os {
            doing: "reading what is in the place of the data directory",
            code: code_of(&error),
        })
}

/// Checks that everything in a directory that passed is as much out of
/// reach as the directory: a file has a protection of its own, and keeps it
/// when it is moved or when the directory around it is put right.
///
/// Folders in it are judged like files and not looked into. corelane puts
/// none there and reads nothing from one.
fn check_contents(dir: &Path) -> Result<(), DataDirError> {
    const LISTING: &str = "listing the data directory";
    let failed = |doing| {
        move |error: io::Error| DataDirError::Os {
            doing,
            code: code_of(&error),
        }
    };
    for entry in fs::read_dir(dir).map_err(failed(LISTING))? {
        let path = entry.map_err(failed(LISTING))?.path();
        let opened = match look_at(&path) {
            Ok(opened) => opened,
            Err(error) => match code_of(&error) {
                // Gone since it was listed: a corelane that is running
                // replaces its journal by renaming a file over it.
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => continue,
                _ => return Err(failed("opening what is in the data directory")(error)),
            },
        };
        let judged = if attributes_of(&opened)? & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            Err(Unprotected::Link)
        } else {
            judge(&protection_of(&opened)?)
        };
        judged.map_err(|why| DataDirError::Unprotected { path, why })?;
    }
    Ok(())
}

/// Reads who owns what a handle is open on and who its access list lets
/// in.
///
/// Whether the list was set on it or inherited by it is not looked at.
/// What it says now decides who can write now, and only someone it already
/// lets in, or an administrator, can make it say something else.
fn protection_of(dir: &File) -> Result<Protection, DataDirError> {
    let mut owner: PSID = null_mut();
    let mut list: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: the handle is open with the right to read the protection, and
    // the pointers are where the function leaves its answers. The owner and
    // the list point into the descriptor, which it allocated.
    let code = unsafe {
        GetSecurityInfo(
            dir.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &raw mut owner,
            null_mut(),
            &raw mut list,
            null_mut(),
            &raw mut descriptor,
        )
    };
    if code != ERROR_SUCCESS {
        return Err(DataDirError::Os {
            doing: "reading how the data directory is protected",
            code,
        });
    }
    let _descriptor = Local(descriptor);
    let owner = if owner.is_null() {
        Trustee::Other
    } else {
        // SAFETY: Windows returned the owner as a valid security
        // identifier inside the descriptor, which is still allocated.
        unsafe { trustee(owner) }
    };
    let entries = if list.is_null() {
        None
    } else {
        // SAFETY: Windows returned the list inside the descriptor, which is
        // still allocated.
        Some(unsafe { entries(list) }?)
    };
    Ok(Protection { owner, entries })
}

/// Who a security identifier stands for.
///
/// # Safety
///
/// `identifier` must point to a valid security identifier.
unsafe fn trustee(identifier: PSID) -> Trustee {
    // SAFETY: the caller vouches for the identifier.
    let is = |kind| unsafe { IsWellKnownSid(identifier, kind) } != 0;
    if is(WinLocalSystemSid) {
        Trustee::System
    } else if is(WinBuiltinAdministratorsSid) {
        Trustee::Administrators
    } else {
        Trustee::Other
    }
}

/// The entries of an access list.
///
/// # Safety
///
/// `list` must point to a valid access list.
unsafe fn entries(list: *const ACL) -> Result<Vec<Entry>, DataDirError> {
    const READING: &str = "reading the data directory's access list";
    /// What is not a plain grant: who it names does not matter.
    const SOMETHING_ELSE: Entry = Entry {
        trustee: Trustee::Other,
        grants: false,
        passed_on: false,
        reads_only: false,
    };

    // SAFETY: all zeroes is a valid value of this plain structure.
    let mut size: ACL_SIZE_INFORMATION = unsafe { zeroed() };
    // SAFETY: the caller vouches for the list, and the buffer is of the
    // kind and size named.
    let read = unsafe {
        GetAclInformation(
            list,
            (&raw mut size).cast(),
            LIST_SIZE_BYTES,
            AclSizeInformation,
        )
    };
    if read == 0 {
        return Err(last_error(READING));
    }
    (0..size.AceCount)
        .map(|index| {
            let mut entry: *mut c_void = null_mut();
            // SAFETY: the caller vouches for the list, and the index is
            // below the number of entries it holds.
            if unsafe { GetAce(list, index, &raw mut entry) } == 0 {
                return Err(last_error(READING));
            }
            // SAFETY: every entry of a valid list begins with a header.
            let header = unsafe { entry.cast::<ACE_HEADER>().read_unaligned() };
            if header.AceType != PLAIN_GRANT {
                return Ok(SOMETHING_ELSE);
            }
            // A plain grant holds its trustee from a fixed place to its
            // end. Windows checks lists when they are set; that one read
            // here has room for at least the fixed part of an identifier
            // costs nothing to check again.
            let room = usize::from(header.AceSize).saturating_sub(TRUSTEE_AT);
            if room < MIN_IDENTIFIER {
                return Ok(SOMETHING_ELSE);
            }
            // SAFETY: the entry is a plain grant with room for an
            // identifier where one belongs.
            let identifier = unsafe { entry.byte_add(TRUSTEE_AT) };
            // SAFETY: the second byte of an identifier counts the four-byte
            // parts that follow its eight fixed bytes.
            let parts = unsafe { identifier.cast::<u8>().wrapping_add(1).read() };
            if room < MIN_IDENTIFIER + 4 * usize::from(parts) {
                return Ok(SOMETHING_ELSE);
            }
            // A plain grant has its rights at a fixed place in front of
            // the trustee, which was just found to be in the entry.
            let rights = entry.wrapping_byte_add(RIGHTS_AT).cast::<u32>();
            // SAFETY: as above; the place is inside the entry.
            let rights = unsafe { rights.read_unaligned() };
            Ok(Entry {
                // SAFETY: the identifier lies within the entry in full.
                trustee: unsafe { trustee(identifier) },
                grants: true,
                passed_on: header.AceFlags & PASSED_ON_TO_FILES != 0,
                reads_only: rights & !READING_AND_RUNNING == 0,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
    use windows_sys::Win32::Security::Authorization::SetNamedSecurityInfoW;
    use windows_sys::Win32::Security::{
        PROTECTED_DACL_SECURITY_INFORMATION, UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::UI::Shell::FOLDERID_ProgramData;

    use super::*;
    use crate::journal::Journal;
    use crate::paths::known_folder;
    use crate::testing::TempDir;

    /// A protection that is corelane's own but for a grant to ordinary
    /// users. Without an owner named, it is whoever creates the directory.
    const LETS_USERS_IN: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;BU)";

    /// What was refused when looking for a data directory, and why.
    fn refusal(path: &Path) -> (PathBuf, Unprotected) {
        match DataDir::find_at(path) {
            Err(DataDirError::Unprotected { path, why }) => (path, why),
            other => panic!("expected {} to be refused, got {other:?}", path.display()),
        }
    }

    /// Why the thing at `path` itself was refused as a data directory.
    fn refused(path: &Path) -> Unprotected {
        let (named, why) = refusal(path);
        assert_eq!(named, path);
        why
    }

    /// What in `dir` was refused, and why.
    fn refused_inside(dir: &Path) -> (PathBuf, Unprotected) {
        match check_contents(dir) {
            Err(DataDirError::Unprotected { path, why }) => (path, why),
            other => panic!(
                "expected something in {} to be refused, got {other:?}",
                dir.display()
            ),
        }
    }

    /// Why something made with [`LETS_USERS_IN`] is refused: for its owner
    /// when this process makes things in a name that is not trusted, and
    /// for the grant when not even that is wrong with it.
    fn why_what_lets_users_in_is_refused() -> Unprotected {
        if default_owner().unwrap().is_trusted() {
            Unprotected::AccessList
        } else {
            Unprotected::Owner
        }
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

    /// Checks that this process is one corelane would let use the data
    /// directory, which the tests named `elevated` take for granted: they
    /// make files in a directory the way corelane does, and those belong to
    /// whoever this returns.
    fn admitted() -> Trustee {
        assert!(is_administrator(), "run this from an elevated terminal");
        let creates_as = default_owner().unwrap();
        assert_eq!(
            admit(true, creates_as),
            Ok(()),
            "corelane itself would refuse to run like this"
        );
        creates_as
    }

    /// The protection corelane gives, as read back from the directory it
    /// created (`passed_on`) or from a file that got it from one.
    fn ours(passed_on: bool) -> Protection {
        let grant = |trustee| Entry {
            trustee,
            grants: true,
            passed_on,
            reads_only: false,
        };
        Protection {
            owner: Trustee::Administrators,
            entries: Some(vec![grant(Trustee::System), grant(Trustee::Administrators)]),
        }
    }

    #[test]
    fn files_are_opened_in_the_directory_that_was_judged_and_nowhere_else() {
        use std::io::Read as _;

        let dir = TempDir::new("datadir-located");
        let path = dir.path().join("data");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("journal"), "kept").unwrap();
        let located = Located {
            path: path.clone(),
            judged: look_at(&path).unwrap(),
        };
        assert!(!located.is_removed());
        assert_eq!(located.path(), path);

        let opened = |name: &str| open_in(&located.judged, name);
        let mut held = opened("journal").unwrap().unwrap();
        let mut text = String::new();
        held.read_to_string(&mut text).unwrap();
        assert_eq!(text, "kept");
        assert!(located.open("missing").unwrap().is_none());
        // It is a file anyone could have made, whoever runs this: it is
        // opened, and then not given.
        let refused = located.open("journal").unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            refused
                .to_string()
                .starts_with("journal is not out of the reach of others: "),
            "{refused}"
        );
        // That it was looked at and found wanting can be told from a file
        // Windows would not let be looked at.
        let found = refused.get_ref().unwrap().downcast_ref::<Exposed>();
        assert_eq!(found.map(|found| found.name.as_str()), Some("journal"));
        let denied = io::Error::from_raw_os_error(5);
        assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);
        assert!(denied.get_ref().is_none());

        // A name is all that is taken: not a way out of the directory, to
        // another, or to a stream of a file.
        fs::write(dir.path().join("outside"), "").unwrap();
        for name in [
            "",
            ".",
            "..",
            r"..\outside",
            "../outside",
            "journal::$DATA",
            r"C:\Windows\win.ini",
        ] {
            assert!(located.open(name).is_err(), "{name:?}");
        }
        // Neither a folder nor a link by a name is a file.
        fs::create_dir(path.join("folder")).unwrap();
        assert!(located.open("folder").is_err());
        link(&path.join("link"), dir.path());
        assert!(located.open("link").is_err());
        assert!(located.open(r"link\outside").is_err());
        fs::remove_dir(path.join("link")).unwrap();
        fs::remove_dir(path.join("folder")).unwrap();

        // Neither the directory nor a file that is open stands in the way
        // of a removal.
        fs::remove_file(path.join("journal")).unwrap();
        fs::remove_dir(&path).unwrap();
        assert!(located.is_removed());

        // What someone then puts in a directory by the same name is not
        // the file of the directory that was judged, and is not opened.
        fs::create_dir(&path).unwrap();
        fs::write(path.join("journal"), "planted").unwrap();
        assert!(!matches!(opened("journal"), Ok(Some(_))));
        assert!(!matches!(located.open("journal"), Ok(Some(_))));
        assert!(located.is_removed());
        drop(held);
    }

    /// Opens the file at `path` and asks to be told before anyone else
    /// opens it, never to answer: until what is returned is dropped,
    /// whoever opens the file and waits for the answer waits for good.
    fn left_alone_with(path: &Path) -> File {
        use std::time::Duration;

        use windows_sys::Win32::Foundation::ERROR_IO_PENDING;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED;
        use windows_sys::Win32::System::IO::DeviceIoControl;

        /// Asks for a level 1 oplock.
        const FSCTL_REQUEST_OPLOCK_LEVEL_1: u32 = 0x0009_0000;

        // It is only granted to the one program that has the file open, so
        // whatever looks at new files on this machine has to be done first.
        for _ in 0..100 {
            let file = File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
                .custom_flags(FILE_FLAG_OVERLAPPED)
                .open(path)
                .unwrap();
            // SAFETY: the handle is open, the request takes and gives no
            // data, and what it is answered in lives as long as the
            // process.
            let asked = unsafe {
                DeviceIoControl(
                    file.as_raw_handle(),
                    FSCTL_REQUEST_OPLOCK_LEVEL_1,
                    null(),
                    0,
                    null_mut(),
                    0,
                    null_mut(),
                    never_answered(),
                )
            };
            // SAFETY: the function only reads this thread's last error.
            if asked == 0 && unsafe { GetLastError() } == ERROR_IO_PENDING {
                return file;
            }
            drop(file);
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("nobody was let alone with {}", path.display());
    }

    /// What Windows writes to when a request is answered that the test
    /// never sees answered. That is after the request returns at the
    /// earliest, so it is never freed.
    fn never_answered() -> &'static mut windows_sys::Win32::System::IO::OVERLAPPED {
        use windows_sys::Win32::System::Threading::CreateEventW;

        let pending = Box::leak(Box::<windows_sys::Win32::System::IO::OVERLAPPED>::default());
        // SAFETY: no name and no protection are given.
        pending.hEvent = unsafe { CreateEventW(null(), 1, 0, null()) };
        assert!(!pending.hEvent.is_null());
        pending
    }

    /// Opens the folder at `path` with the right to remove it, and asks to
    /// be told before anyone opens it who does not let others use that
    /// right, never to answer: until what is returned is dropped, whoever
    /// opens the folder to keep it in place, and waits for the answer,
    /// waits for good. Unlike a file, a folder cannot be had to oneself;
    /// this is what can be asked for one.
    fn left_alone_with_folder(path: &Path) -> File {
        use windows_sys::Win32::Foundation::ERROR_IO_PENDING;
        use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_OVERLAPPED};
        use windows_sys::Win32::System::IO::DeviceIoControl;

        /// Asks for an oplock of the kinds named in what is sent along.
        const FSCTL_REQUEST_OPLOCK: u32 = 0x0009_0240;
        /// `OPLOCK_LEVEL_CACHE_READ | OPLOCK_LEVEL_CACHE_HANDLE`: to be
        /// told before the folder changes, and before an opening that
        /// this handle is in the way of.
        const READ_AND_HANDLE: u32 = 0x1 | 0x2;
        /// `REQUEST_OPLOCK_INPUT_FLAG_REQUEST`.
        const REQUEST: u32 = 0x1;

        /// `REQUEST_OPLOCK_INPUT_BUFFER`.
        #[repr(C)]
        struct Asked {
            version: u16,
            length: u16,
            level: u32,
            flags: u32,
        }
        /// `REQUEST_OPLOCK_OUTPUT_BUFFER`.
        #[repr(C)]
        #[derive(Default)]
        struct Answered {
            version: u16,
            length: u16,
            original_level: u32,
            new_level: u32,
            flags: u32,
            access: u32,
            sharing: u16,
        }
        #[expect(clippy::cast_possible_truncation, reason = "a few bytes each")]
        const BYTES: (u16, u32, u32) = (
            size_of::<Asked>() as u16,
            size_of::<Asked>() as u32,
            size_of::<Answered>() as u32,
        );

        let folder = File::options()
            .access_mode(DELETE)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OVERLAPPED | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .unwrap();
        let asked = Asked {
            version: 1,
            length: BYTES.0,
            level: READ_AND_HANDLE,
            flags: REQUEST,
        };
        // Written to when the request is answered, like what goes with it.
        let answered: &'static mut Answered = Box::leak(Box::default());
        // SAFETY: the handle is open, what is sent is read before the call
        // returns and is as long as it is said to be, and what the answer
        // goes to, and what it is answered in, live as long as the process.
        let taken = unsafe {
            DeviceIoControl(
                folder.as_raw_handle(),
                FSCTL_REQUEST_OPLOCK,
                (&raw const asked).cast(),
                BYTES.1,
                (&raw mut *answered).cast(),
                BYTES.2,
                null_mut(),
                never_answered(),
            )
        };
        // SAFETY: the function only reads this thread's last error.
        let code = unsafe { GetLastError() };
        assert!(
            taken == 0 && code == ERROR_IO_PENDING,
            "nobody was let alone with {}: error {code}",
            path.display()
        );
        folder
    }

    #[test]
    fn a_file_someone_asks_to_be_left_alone_with_does_not_keep_the_reader_waiting() {
        let dir = TempDir::new("datadir-oplock");
        let path = dir.path().join("journal");
        fs::write(&path, "kept").unwrap();
        let judged = look_at(dir.path()).unwrap();
        let mut holder = Some(left_alone_with(&path));

        // The holder never answers. The file is not opened, and that is
        // found out at once.
        let again = judged.try_clone().unwrap();
        let refused = promptly(&mut holder, move || open_in(&again, "journal")).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::ResourceBusy, "{refused}");

        drop(holder);
        assert!(open_in(&judged, "journal").unwrap().is_some());
    }

    /// What `look` returns, which it is to do without waiting for whoever
    /// `holder` is left alone with a file. If it does wait, the holder
    /// lets go, so that it comes back and the test fails instead of
    /// standing still.
    fn promptly<T: Send + 'static>(
        holder: &mut Option<File>,
        look: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        let (done, wait) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _ = done.send(look());
        });
        let returned = wait.recv_timeout(std::time::Duration::from_secs(30));
        if returned.is_err() {
            holder.take();
        }
        worker.join().unwrap();
        returned.expect("it waited for whoever was left alone with the file")
    }

    #[test]
    fn what_anyone_put_in_the_place_of_the_directory_does_not_keep_the_looking_waiting() {
        let temp = TempDir::new("datadir-squatted");
        let path = temp.path().join("data");
        assert_eq!(
            DataDir::locate_at(&path).map(|found| found.is_some()),
            Ok(false)
        );
        // Nor is there one where the folder it would be in is missing.
        assert_eq!(
            DataDir::locate_at(&path.join("deeper")).map(|found| found.is_some()),
            Ok(false)
        );

        // A file by the directory's name, which any user of the machine
        // can make where the data directory goes, and be left alone with.
        fs::write(&path, "").unwrap();
        let mut holder = Some(left_alone_with(&path));
        let place = path.clone();
        let found = promptly(&mut holder, move || DataDir::locate_at(&place));
        assert_eq!(
            found.err(),
            Some(DataDirError::Os {
                doing: OPENING,
                code: ERROR_BUSY
            })
        );
        // Let go, it is looked at and refused for what it is.
        drop(holder);
        assert_eq!(refused_to_locate(&path), Unprotected::NotADirectory);
        fs::remove_file(&path).unwrap();

        // A link is opened itself, and refused.
        link(&path, temp.path());
        assert_eq!(refused_to_locate(&path), Unprotected::Link);
        fs::remove_dir(&path).unwrap();

        // Only a path with nothing left to work out is gone by.
        // It is told by how the path is spelled, since that is what
        // Windows is given.
        let spelled = |end: &str| PathBuf::from(format!("{}{end}", temp.path().display()));
        for odd in [
            PathBuf::from(r"data"),
            PathBuf::from(r"C:data"),
            PathBuf::from(r"C:"),
            PathBuf::from(r"\data"),
            PathBuf::from(r"\\server\share\data"),
            PathBuf::from(format!(r"\\?\{}", temp.path().display())),
            PathBuf::from(temp.path().to_string_lossy().replace('\\', "/")),
            spelled(r"\data\..\data"),
            spelled(r"\.\data"),
            spelled(r"\data\."),
            spelled(r"\\data"),
            spelled(r"\"),
            spelled(r"\data/data"),
            spelled(r"\data:stream"),
        ] {
            let refused = look_at_without_waiting(&odd).unwrap_err();
            assert_eq!(
                refused.kind(),
                io::ErrorKind::InvalidInput,
                "{}",
                odd.display()
            );
        }
        // What it opens is what the ordinary way opens.
        assert_eq!(
            attributes_of(&look_at_without_waiting(temp.path()).unwrap()),
            attributes_of(&look_at(temp.path()).unwrap())
        );
    }

    /// Why what is at `path` was refused when it was looked for without
    /// being kept in place.
    fn refused_to_locate(path: &Path) -> Unprotected {
        match DataDir::locate_at(path) {
            Err(DataDirError::Unprotected { path: named, why }) => {
                assert_eq!(named, path);
                why
            }
            other => panic!("expected {} to be refused, got {other:?}", path.display()),
        }
    }

    #[test]
    fn what_anyone_put_in_the_place_of_the_directory_does_not_keep_the_opening_waiting() {
        type Opening = fn(&Path) -> Result<Option<DataDir>, DataDirError>;
        // To use what is there, and to use it or make it.
        let openings: [Opening; 2] = [DataDir::find_at, |path| DataDir::open_at(path).map(Some)];
        let temp = TempDir::new("datadir-squatted-held");
        let path = temp.path().join("data");
        let refused_with = |open: Opening, holder: File| {
            let mut holder = Some(holder);
            let place = path.clone();
            promptly(&mut holder, move || open(&place)).err()
        };
        let not_opened = |code| {
            Some(DataDirError::Os {
                doing: OPENING,
                code,
            })
        };

        // A file by the directory's name, which any user of the machine
        // can make where the data directory goes, and be left alone with.
        fs::write(&path, "").unwrap();
        for open in openings {
            assert_eq!(
                refused_with(open, left_alone_with(&path)),
                not_opened(ERROR_BUSY)
            );
        }
        // Let go, it is looked at and refused for what it is.
        assert_eq!(refused(&path), Unprotected::NotADirectory);
        fs::remove_file(&path).unwrap();

        // A folder by its name, which they can make as well. The opening
        // that keeps it in place is one their hold on it is in the way of.
        fs::create_dir(&path).unwrap();
        for open in openings {
            assert_eq!(
                refused_with(open, left_alone_with_folder(&path)),
                not_opened(ERROR_SHARING_VIOLATION)
            );
        }
        // Let go, it is opened, and judged by who made it and where.
        assert!(!matches!(
            DataDir::find_at(&path),
            Err(DataDirError::Os { .. })
        ));
    }

    #[test]
    fn a_directory_that_is_held_stays_where_it_is() {
        let temp = TempDir::new("datadir-held");
        let path = temp.path().join("data");
        let moved = temp.path().join("moved");
        fs::create_dir(&path).unwrap();

        let held = hold(&path).unwrap();
        assert!(fs::rename(&path, &moved).is_err());
        assert!(fs::remove_dir(&path).is_err());
        // Others go on using it meanwhile, and any number may hold it.
        fs::write(path.join("journal"), "kept").unwrap();
        assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
        fs::remove_file(path.join("journal")).unwrap();
        let again = hold(&path).unwrap();
        // What is held is the directory itself, not what a link leads to.
        assert_eq!(
            attributes_of(&held),
            attributes_of(&look_at(&path).unwrap())
        );

        drop((held, again));
        fs::rename(&path, &moved).unwrap();
        fs::remove_dir(&moved).unwrap();
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_reads_only_what_is_in_the_directory_that_was_judged() {
        use std::io::Read as _;

        admitted();
        let temp = TempDir::new("datadir-locate");
        let path = temp.path().join("data");
        assert!(DataDir::locate_at(&path).unwrap().is_none());

        // One that lets others in is refused, as it is for use.
        let shared = temp.path().join("shared");
        create(&shared, &format!("O:BA{LETS_USERS_IN}")).unwrap();
        assert!(matches!(
            DataDir::locate_at(&shared),
            Err(DataDirError::Unprotected {
                why: Unprotected::AccessList,
                ..
            })
        ));

        drop(DataDir::open_at(&path).unwrap());
        fs::write(path.join("journal"), "kept").unwrap();
        fs::write(path.join("log.txt"), "a line\n").unwrap();
        let located = DataDir::locate_at(&path).unwrap().unwrap();
        let read = |name: &str| {
            let mut text = String::new();
            let mut file = located.open(name)?.expect("there is such a file");
            file.read_to_string(&mut text)?;
            Ok::<_, io::Error>(text)
        };
        assert_eq!(read("journal").unwrap(), "kept");
        assert_eq!(read("log.txt").unwrap(), "a line\n");

        // A file ordinary users may write to, as one moved in from
        // elsewhere could be, is not read. The others still are.
        let granted = Command::new("icacls")
            .arg(path.join("log.txt"))
            .args(["/grant", "*S-1-5-32-545:(F)"])
            .output()
            .unwrap();
        assert!(granted.status.success(), "{granted:?}");
        let refused = read("log.txt").unwrap_err();
        assert_eq!(
            refused.get_ref().unwrap().downcast_ref::<Exposed>(),
            Some(&Exposed {
                name: "log.txt".to_owned(),
                why: Unprotected::AccessList
            })
        );
        assert_eq!(read("journal").unwrap(), "kept");

        // It is not kept in place. Once it is removed, what is put in
        // another directory by its name is not read, although nothing is
        // wrong with that one's protection.
        fs::remove_file(path.join("journal")).unwrap();
        fs::remove_file(path.join("log.txt")).unwrap();
        fs::remove_dir(&path).unwrap();
        assert!(located.is_removed());
        drop(DataDir::open_at(&path).unwrap());
        fs::write(path.join("journal"), "planted").unwrap();
        assert!(!matches!(located.open("journal"), Ok(Some(_))));
        // Looked for again, it is the one that is there now.
        let again = DataDir::locate_at(&path).unwrap().unwrap();
        assert!(again.open("journal").unwrap().is_some());
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_a_record_that_was_set_aside_is_seen_in_the_directory_that_was_judged() {
        use crate::journal::{DAMAGED, Record};

        admitted();
        let temp = TempDir::new("datadir-on-record");
        let path = temp.path().join("data");
        drop(DataDir::open_at(&path).unwrap());
        let located = DataDir::locate_at(&path).unwrap().unwrap();
        // What the directory is called to a person.
        assert_eq!(located.path(), path);
        // The way someone looks who must not keep the directory in place.
        let look = || Journal::peek(|name| located.open(name));
        assert_eq!(look().unwrap().record(), Record::Empty);

        // A journal nobody can read is set aside by the corelane that
        // finds it. Whoever looks afterwards finds no journal, and is
        // not to take that for nothing being left.
        fs::write(path.join("journal"), "what is this\n").unwrap();
        let (journal, problem) = Journal::open(&path).unwrap();
        assert!(problem.is_some());
        drop(journal);
        let found = look().unwrap();
        assert_eq!(found.listed, Ok(Vec::new()));
        assert!(found.set_aside);
        assert_eq!(found.record(), Record::Damaged);

        // One that ordinary users may write to is not taken for there or
        // for not there: it is what the whole directory is refused for.
        let granted = Command::new("icacls")
            .arg(path.join(DAMAGED))
            .args(["/grant", "*S-1-5-32-545:(F)"])
            .output()
            .unwrap();
        assert!(granted.status.success(), "{granted:?}");
        let refused = look().unwrap_err();
        assert_eq!(
            refused.get_ref().unwrap().downcast_ref::<Exposed>(),
            Some(&Exposed {
                name: DAMAGED.to_owned(),
                why: Unprotected::AccessList
            })
        );
    }

    /// Takes every entry of its own off what is at `path`. Its folder's are
    /// kept from it as well, or given to it again, as `folders` says. The
    /// answer is the error code Windows gives.
    fn without_entries(path: &Path, folders: u32) -> u32 {
        /// A list of entries where Windows wants one: at an address that
        /// four divides, which `ACL` does not ask for by itself.
        #[repr(C, align(4))]
        struct Aligned(ACL);
        let name = wide(path.as_os_str()).unwrap();
        // A list of entries with none in it.
        let none = Aligned(ACL {
            AclRevision: 2,
            Sbz1: 0,
            AclSize: u16::try_from(size_of::<ACL>()).unwrap(),
            AceCount: 0,
            Sbz2: 0,
        });
        // SAFETY: the path is terminated, the list is a whole one that
        // says it holds nothing and lies where four divides the address,
        // and both outlive the call. No owner, group or auditing is passed,
        // as the third argument says.
        unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | folders,
                null_mut(),
                null_mut(),
                &raw const none.0,
                null(),
            )
        }
    }

    /// Takes every entry off what is at `path`, and keeps its folder's from
    /// coming back to it.
    fn bare(path: &Path) {
        let set = without_entries(path, PROTECTED_DACL_SECURITY_INFORMATION);
        assert_eq!(set, ERROR_SUCCESS, "{}", path.display());
    }

    /// A folder to try rights on. When this goes, removing the folder is
    /// tried, also when the test fails with the folder left bare: nothing
    /// could list it then to remove it with the rest. A removal that fails
    /// on the way out is not reported.
    struct Tried(PathBuf);

    impl Tried {
        /// Removes the folder, once it has its folder's entries again,
        /// which let it be removed whatever it was left with.
        fn remove(&self) -> io::Result<()> {
            match without_entries(&self.0, UNPROTECTED_DACL_SECURITY_INFORMATION) {
                ERROR_SUCCESS => fs::remove_dir(&self.0),
                code => Err(io::Error::from_raw_os_error(code.cast_signed())),
            }
        }
    }

    impl Drop for Tried {
        fn drop(&mut self) {
            // Nothing to do, and nothing to say, when the test removed it.
            let _ = self.remove();
        }
    }

    /// How grants to the users of the machine read back when they are the
    /// only entries of what is at `path`. Each of `rights` is how `icacls`
    /// writes what one entry grants.
    ///
    /// What is at `path` is left without an entry first, and kept from
    /// being given its folder's, so that what is counted below is the
    /// grants asked for here and nothing else.
    fn users_entries(path: &Path, rights: &[&str]) -> Vec<Entry> {
        bare(path);
        let set = Command::new("icacls")
            .arg(path)
            .arg("/grant")
            .args(
                rights
                    .iter()
                    .map(|rights| format!("*S-1-5-32-545:{rights}")),
            )
            .output()
            .unwrap();
        assert!(set.status.success(), "{rights:?}: {set:?}");
        let (_, protection) =
            inspect(path).unwrap_or_else(|code| panic!("{rights:?}: error {code}"));
        let entries = protection.entries.unwrap();
        // Said only when the count is wrong: what `icacls` finds there.
        let found = || {
            let listed = Command::new("icacls").arg(path).output().unwrap();
            String::from_utf8_lossy(&listed.stdout).into_owned()
        };
        assert_eq!(entries.len(), rights.len(), "{rights:?}: {}", found());
        for entry in &entries {
            assert_eq!(entry.trustee, Trustee::Other);
            assert!(entry.grants);
        }
        entries
    }

    #[test]
    fn only_reading_and_running_counts_as_reading_only() {
        let dir = TempDir::new("datadir-rights");
        // What is tried on is made in a folder that hands full rights on.
        // That is what lets it be looked at and removed again, whatever it
        // grants itself. A temporary folder need not hand anything on.
        let within = dir.path().join("within");
        create(&within, LETS_USERS_IN).unwrap();
        // A new file each time: what is granted is added to what is
        // there.
        let granted = |rights: &str| {
            let file = within.join("file");
            fs::write(&file, "").unwrap();
            let entry = users_entries(&file, &[rights])[0];
            fs::remove_file(&file).unwrap();
            entry
        };
        for reading in [
            "(R)",
            "(RX)",
            "(GR,GE)",
            "(GR)",
            "(GE)",
            "(RD,RA,REA,X,RC,S)",
        ] {
            assert!(granted(reading).reads_only, "{reading}");
        }
        // Everything else lets a program be changed, removed, or handed
        // to someone who then can.
        for more in [
            "(F)",
            "(M)",
            "(W)",
            "(GA)",
            "(GW)",
            "(GR,GE,WD)",
            "(GR,GE,AD)",
            "(GR,GE,WA)",
            "(GR,GE,WEA)",
            "(GR,GE,DE)",
            "(GR,GE,DC)",
            "(GR,GE,WDAC)",
            "(GR,GE,WO)",
        ] {
            assert!(!granted(more).reads_only, "{more}");
        }

        // On a folder, what is only there to be passed on is judged the
        // same way. Each time there is an entry that stays with the folder
        // too, to tell the two kinds apart by.
        let passed_on = |rights: &str| {
            let folder = Tried(within.join("folder"));
            fs::create_dir(&folder.0).unwrap();
            let rights = format!("(OI)(CI)(IO){rights}");
            let entries = users_entries(&folder.0, &["(RX)", &rights]);
            folder.remove().unwrap();
            let kept: Vec<_> = entries.iter().filter(|entry| !entry.passed_on).collect();
            assert_eq!(kept.len(), 1, "{rights}");
            assert!(kept[0].reads_only);
            *entries.iter().find(|entry| entry.passed_on).unwrap()
        };
        assert!(passed_on("(GR,GE)").reads_only);
        assert!(!passed_on("(GW)").reads_only);
        assert!(!passed_on("(GA)").reads_only);
        assert!(!passed_on("(GR,GE,DE)").reads_only);
    }

    /// The entries of what is at `path`, read by its name. That takes no
    /// more than owning it, and is all that whoever runs this has of a
    /// directory that lets nobody in but administrators.
    fn entries_at(path: &Path) -> Vec<Entry> {
        use windows_sys::Win32::Security::Authorization::GetNamedSecurityInfoW;

        let name = wide(path.as_os_str()).unwrap();
        let mut list: *mut ACL = null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: the path is terminated, and the pointers that are given
        // are where the function leaves its answers. The list points into
        // the descriptor, which it allocated.
        let code = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &raw mut list,
                null_mut(),
                &raw mut descriptor,
            )
        };
        assert_eq!(code, ERROR_SUCCESS, "{}", path.display());
        let _descriptor = Local(descriptor);
        assert!(!list.is_null());
        // SAFETY: Windows returned the list inside the descriptor, which is
        // still allocated.
        unsafe { entries(list) }.unwrap()
    }

    #[test]
    fn what_others_may_only_read_is_put_right_by_taking_their_entry_away() {
        /// The users of the machine, as `icacls` takes them.
        const USERS: &str = "*S-1-5-32-545";

        let dir = TempDir::new("datadir-read");
        // Made in a folder that hands full rights on, which is what lets
        // this test look at the directory and remove it again although the
        // directory itself lets nobody in but administrators.
        let within = dir.path().join("within");
        create(&within, LETS_USERS_IN).unwrap();
        let data = Tried(within.join("data"));
        // corelane's own protection but for the owner, who is whoever runs
        // this and cannot make it Administrators without their rights. So
        // the owner is put right in what was read: it is the list that is
        // tried here.
        create(&data.0, "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)").unwrap();
        let judged = || {
            judge_directory(&Protection {
                owner: Trustee::Administrators,
                entries: Some(entries_at(&data.0)),
            })
        };
        let icacls = |arguments: &[&str]| {
            Command::new("icacls")
                .arg(&data.0)
                .args(arguments)
                .output()
                .unwrap()
        };
        assert_eq!(judged(), Ok(()));

        // What Explorer adds for whoever opens the directory in it and
        // chooses "Continue", here for all users.
        let granted = icacls(&["/grant", &format!("{USERS}:(OI)(CI)(RX)")]);
        assert!(granted.status.success(), "{granted:?}");
        assert_eq!(judged(), Err(Unprotected::ReadByOthers));
        // The command that is named to whoever is refused for it. What it
        // returns is not gone by here: once the entry is off the directory
        // it goes on to what is inside, which only an administrator is let
        // into by then, and says so to anyone else.
        icacls(&["/remove:g", USERS, "/T"]);
        assert_eq!(judged(), Ok(()));

        // Anything more than reading is not put right like that.
        let granted = icacls(&["/grant", &format!("{USERS}:(OI)(CI)(RX,WD)")]);
        assert!(granted.status.success(), "{granted:?}");
        assert_eq!(judged(), Err(Unprotected::AccessList));
        data.remove().unwrap();
    }

    #[test]
    fn the_directory_belongs_under_the_folder_for_program_data() {
        let location = location().unwrap();
        assert!(location.is_absolute(), "{}", location.display());
        assert_eq!(location.file_name(), Some(OsStr::new(NAME)));
        assert!(location.parent().unwrap().is_dir());
        // Where nobody has put anything in the environment's place, that is
        // the folder Windows itself comes to.
        assert_eq!(
            location.parent(),
            known_folder(&FOLDERID_ProgramData).ok().as_deref()
        );
        // And it is spelled the way the opening that waits for nobody takes
        // it.
        assert!(look_at_without_waiting(location.parent().unwrap()).is_ok());
    }

    #[test]
    fn the_record_is_read_whole_however_little_room_it_is_given_at_first() {
        let recorded = recorded_program_data().unwrap();
        assert_ne!(recorded, "");
        assert!(!recorded.contains('\0'), "{recorded:?}");
        for room in [0, 1, recorded.len(), recorded.len() + 1] {
            assert_eq!(
                recorded_program_data_in(room).as_ref(),
                Ok(&recorded),
                "{room}"
            );
        }
    }

    /// Set in the environment of this test program when it is started again
    /// to say where the data directory belongs: the file to say it in.
    const SAYS_WHERE: &str = "CORELANE_TEST_SAYS_WHERE";

    /// Not a test of anything: when started by the test below, in an
    /// environment of that test's choosing, this writes down where the
    /// data directory belongs.
    #[test]
    fn child_that_says_where_the_directory_belongs() {
        let Some(file) = std::env::var_os(SAYS_WHERE) else {
            return;
        };
        fs::write(file, format!("{:?}", location())).unwrap();
    }

    #[test]
    fn the_environment_has_no_say_in_where_the_directory_belongs() {
        const CHILD: &str = "datadir::windows::tests::child_that_says_where_the_directory_belongs";

        let temp = TempDir::new("datadir-environment");
        let here = format!("{:?}", Ok::<_, DataDirError>(location().unwrap()));
        // What Windows goes by when it is asked for the folder, in small
        // letters, on another machine and on a drive there is none of; and
        // the names the environment has for the folder itself and for the
        // one Windows is in.
        for (number, changed) in [
            &[("SystemDrive", "c:")][..],
            &[("SystemDrive", r"\\localhost\C$")],
            &[("SystemDrive", "0:")],
            &[
                ("ProgramData", r"C:\Users\Public"),
                ("ALLUSERSPROFILE", r"C:\Users\Public"),
            ],
            &[("SystemRoot", r"D:\Elsewhere"), ("windir", r"D:\Elsewhere")],
        ]
        .into_iter()
        .enumerate()
        {
            let said = temp.path().join(format!("said-{number}"));
            let status = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", CHILD])
                .env(SAYS_WHERE, &said)
                .envs(changed.iter().copied())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "{changed:?}: {status}");
            assert_eq!(fs::read_to_string(&said).unwrap(), here, "{changed:?}");
        }
    }

    #[test]
    fn a_directory_that_is_not_there_is_not_found() {
        let temp = TempDir::new("datadir-missing");
        assert!(
            DataDir::find_at(&temp.path().join("none"))
                .unwrap()
                .is_none()
        );
        // Nor is one whose parent is missing.
        let deeper = temp.path().join("none").join("deeper");
        assert!(DataDir::find_at(&deeper).unwrap().is_none());
    }

    #[test]
    fn a_directory_that_lets_users_in_is_refused() {
        let temp = TempDir::new("datadir-users");
        let path = temp.path().join("data");
        create(&path, LETS_USERS_IN).unwrap();
        let why = refused(&path);
        assert_eq!(why, why_what_lets_users_in_is_refused());
        // Opening does not repair it.
        assert!(matches!(
            DataDir::open_at(&path),
            Err(DataDirError::Unprotected { .. })
        ));
        assert_eq!(refused(&path), why);
    }

    #[test]
    fn a_file_is_refused() {
        let temp = TempDir::new("datadir-file");
        let file = temp.path().join("corelane");
        fs::write(&file, "not a directory").unwrap();
        assert_eq!(refused(&file), Unprotected::NotADirectory);
        // And is left as it was, by opening as well as by finding.
        assert!(matches!(
            DataDir::open_at(&file),
            Err(DataDirError::Unprotected {
                why: Unprotected::NotADirectory,
                ..
            })
        ));
        assert_eq!(fs::read_to_string(&file).unwrap(), "not a directory");
    }

    #[test]
    fn a_link_to_a_directory_is_refused() {
        let temp = TempDir::new("datadir-link");
        let target = temp.path().join("target");
        let from = temp.path().join("link");
        fs::create_dir(&target).unwrap();
        link(&from, &target);
        assert_eq!(refused(&from), Unprotected::Link);
    }

    #[test]
    fn a_name_cut_short_by_a_terminator_is_refused() {
        let temp = TempDir::new("datadir-terminator");
        let path = temp.path().join("data\0elsewhere");
        assert_eq!(
            DataDir::open_at(&path).err(),
            Some(DataDirError::Os {
                doing: "naming the data directory",
                code: ERROR_INVALID_NAME
            })
        );
        assert!(!temp.path().join("data").exists());
    }

    #[test]
    fn an_empty_directory_holds_nothing_to_refuse() {
        let temp = TempDir::new("datadir-empty");
        assert_eq!(check_contents(temp.path()), Ok(()));
    }

    #[test]
    fn what_is_in_the_directory_is_judged_too() {
        let temp = TempDir::new("datadir-contents");
        let inside = temp.path().join("journal");
        create(&inside, LETS_USERS_IN).unwrap();
        let (path, why) = refused_inside(temp.path());
        assert_eq!(path, inside);
        assert_eq!(why, why_what_lets_users_in_is_refused());
    }

    #[test]
    fn a_link_in_the_directory_is_refused() {
        let temp = TempDir::new("datadir-link-inside");
        let outside = TempDir::new("datadir-link-target");
        let from = temp.path().join("journal");
        link(&from, outside.path());
        assert_eq!(refused_inside(temp.path()), (from, Unprotected::Link));
    }

    #[test]
    fn what_this_process_creates_belongs_to_whom_it_says() {
        let owner = default_owner().unwrap();
        if !is_administrator() {
            // An account without the rights cannot name Administrators or
            // the system as the owner of anything.
            assert_eq!(owner, Trustee::Other);
        }
        // A directory made without naming an owner bears it out. It lets
        // users in so that this process can look at it whatever its rights.
        let temp = TempDir::new("datadir-owner");
        let path = temp.path().join("made");
        create(&path, LETS_USERS_IN).unwrap();
        let made = protection_of(&look_at(&path).unwrap()).unwrap();
        assert_eq!(made.owner, owner);
    }

    #[test]
    fn without_administrator_rights_nothing_is_created_or_looked_for() {
        if is_administrator() {
            // The tests named `elevated` cover this side.
            return;
        }
        assert_eq!(
            DataDir::open().err(),
            Some(DataDirError::NeedsAdministrator)
        );
        assert_eq!(
            DataDir::find().err(),
            Some(DataDirError::NeedsAdministrator)
        );
        // Asking for a directory owned by Administrators is refused by
        // Windows itself, and leaves nothing behind.
        let temp = TempDir::new("datadir-rights");
        let path = temp.path().join("data");
        assert_eq!(
            DataDir::open_at(&path).err(),
            Some(DataDirError::NeedsAdministrator)
        );
        assert!(!path.exists());
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_creates_a_directory_only_administrators_can_write_to() {
        let creates_as = admitted();
        let temp = TempDir::new("datadir-created");
        let path = temp.path().join("data");

        let dir = DataDir::open_at(&path).unwrap();
        assert_eq!(dir.path(), path);
        assert_eq!(protection_of(&look_at(&path).unwrap()), Ok(ours(true)));

        // While it is held it stays where it is, and can be used.
        let moved = temp.path().join("moved");
        assert!(fs::rename(&path, &moved).is_err());
        let (journal, problem) = Journal::open(dir.path()).unwrap();
        assert!(problem.is_none());
        drop(journal);

        // What the journal put there has the directory's protection, and
        // belongs to whoever this process creates files as.
        let lock = look_at(&path.join("lock")).unwrap();
        assert_eq!(
            protection_of(&lock),
            Ok(Protection {
                owner: creates_as,
                ..ours(false)
            })
        );
        drop(lock);

        // One that is already there, with what corelane left in it, is
        // found and opened as it is, by any number of holders.
        let found = DataDir::find_at(&path).unwrap().unwrap();
        let again = DataDir::open_at(&path).unwrap();
        assert_eq!(found.path(), again.path());
        drop((dir, found, again));
        fs::rename(&path, &moved).unwrap();
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_refuses_a_directory_that_lets_others_in() {
        admitted();
        let temp = TempDir::new("datadir-open");

        // Administrators own it, but ordinary users may write to it.
        let shared = temp.path().join("shared");
        create(&shared, &format!("O:BA{LETS_USERS_IN}")).unwrap();
        assert_eq!(refused(&shared), Unprotected::AccessList);

        // No access list at all.
        let bare = temp.path().join("bare");
        create(&bare, "O:BAD:NO_ACCESS_CONTROL").unwrap();
        assert_eq!(refused(&bare), Unprotected::NoAccessList);

        // A denial among the grants.
        let arranged = temp.path().join("arranged");
        create(
            &arranged,
            "O:BAD:P(D;;FA;;;BG)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)",
        )
        .unwrap();
        assert_eq!(refused(&arranged), Unprotected::AccessList);

        // The right grants, kept to the directory: a file created in it
        // would not get them.
        let kept = temp.path().join("kept");
        create(&kept, "O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)").unwrap();
        assert_eq!(refused(&kept), Unprotected::NotPassedOn);

        // The right grants, and one for ordinary users to read by. Nothing
        // can have been put in it, and it is refused for what it is.
        let read = temp.path().join("read");
        create(
            &read,
            "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)",
        )
        .unwrap();
        assert_eq!(refused(&read), Unprotected::ReadByOthers);
        assert!(matches!(
            DataDir::locate_at(&read),
            Err(DataDirError::Unprotected {
                why: Unprotected::ReadByOthers,
                ..
            })
        ));
        // With the entry taken away as the refusal says, it is used.
        let put_right = Command::new("icacls")
            .arg(&read)
            .args(["/remove:g", "*S-1-5-32-545", "/T"])
            .output()
            .unwrap();
        assert!(put_right.status.success(), "{put_right:?}");
        assert!(DataDir::find_at(&read).unwrap().is_some());
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_refuses_a_directory_that_holds_what_others_can_write() {
        admitted();
        let temp = TempDir::new("datadir-holds");
        let path = temp.path().join("data");
        drop(DataDir::open_at(&path).unwrap());

        // A file made in it is protected by it.
        let journal = path.join("journal");
        fs::write(&journal, "").unwrap();
        assert!(DataDir::find_at(&path).unwrap().is_some());

        // The same file once ordinary users may write to it, as one moved
        // in from elsewhere could be.
        let granted = Command::new("icacls")
            .arg(&journal)
            .args(["/grant", "*S-1-5-32-545:(F)"])
            .output()
            .unwrap();
        assert!(granted.status.success(), "{granted:?}");
        assert_eq!(refusal(&path), (journal.clone(), Unprotected::AccessList));
        assert!(matches!(
            DataDir::open_at(&path),
            Err(DataDirError::Unprotected { .. })
        ));
        fs::remove_file(&journal).unwrap();
        assert!(DataDir::find_at(&path).unwrap().is_some());

        // A file ordinary users may read and not change is refused for
        // that, and is none the worse once they no longer may.
        fs::write(&journal, "kept").unwrap();
        let icacls = |arguments: &[&str]| {
            let ran = Command::new("icacls")
                .arg(&journal)
                .args(arguments)
                .output()
                .unwrap();
            assert!(ran.status.success(), "{arguments:?}: {ran:?}");
        };
        icacls(&["/grant", "*S-1-5-32-545:(R)"]);
        assert_eq!(refusal(&path), (journal.clone(), Unprotected::ReadByOthers));
        icacls(&["/remove:g", "*S-1-5-32-545", "/T"]);
        assert!(DataDir::find_at(&path).unwrap().is_some());
        assert_eq!(fs::read_to_string(&journal).unwrap(), "kept");
        fs::remove_file(&journal).unwrap();

        // A folder that lets users in, and a link out of the directory.
        let folder = path.join("folder");
        create(&folder, &format!("O:BA{LETS_USERS_IN}")).unwrap();
        assert_eq!(refusal(&path), (folder.clone(), Unprotected::AccessList));
        fs::remove_dir(&folder).unwrap();

        let from = path.join("link");
        link(&from, temp.path());
        assert_eq!(refusal(&path), (from.clone(), Unprotected::Link));
        fs::remove_dir(&from).unwrap();
        assert!(DataDir::find_at(&path).unwrap().is_some());
    }

    /// The names a folder lists, in the order of their units.
    fn names(reached: &Reached) -> Vec<String> {
        let mut names = Vec::new();
        reached
            .each_name(|name| {
                names.push(String::from_utf16(name).unwrap());
                ControlFlow::Continue(())
            })
            .unwrap();
        names.sort();
        names
    }

    #[test]
    fn a_folder_is_listed_by_the_way_it_was_reached_and_nothing_in_it_is_gone_to() {
        let dir = TempDir::new("reached-names");
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        let reached = Reached::at(&folder).unwrap();
        // Itself and the folder above are not what it holds.
        assert_eq!(names(&reached), [] as [String; 0]);

        // A file, a folder and a link: each by its name, and nothing of
        // what is in a folder or behind a link.
        fs::write(folder.join("a file"), "").unwrap();
        fs::create_dir(folder.join("a folder")).unwrap();
        fs::write(folder.join("a folder").join("inside"), "").unwrap();
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("behind the link"), "").unwrap();
        link(&folder.join("a link"), &elsewhere);
        let held = ["a file", "a folder", "a link"];
        assert_eq!(names(&reached), held);
        // Each listing begins at the beginning.
        assert_eq!(names(&reached), held);

        // Whoever lists says when it is enough.
        let mut taken = 0;
        reached
            .each_name(|_| {
                taken += 1;
                ControlFlow::Break(())
            })
            .unwrap();
        assert_eq!(taken, 1);

        // Another folder is at the path now. What is listed is the one
        // that was reached.
        fs::rename(&folder, dir.path().join("aside")).unwrap();
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("planted"), "").unwrap();
        assert_eq!(names(&reached), held);
        assert_eq!(names(&Reached::at(&folder).unwrap()), ["planted"]);

        // The first folder of a drive has no entries for itself and for
        // one above, and none is made up for it.
        let drive = dir.path().ancestors().last().unwrap();
        let first = names(&Reached::at(drive).unwrap());
        assert_ne!(first, [] as [String; 0]);
        assert!(!first.iter().any(|name| name == "." || name == ".."));
    }

    #[test]
    fn an_open_file_is_known_by_the_name_its_folder_lists_it_by() {
        use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

        let dir = TempDir::new("reached-name");
        let reached = Reached::at(dir.path()).unwrap();
        let name = |file: &File| String::from_utf16(&name_in_folder(file).unwrap()).unwrap();

        // In the letter case it is kept in, not the one it was asked for
        // in.
        fs::write(dir.path().join("CoreLane.EXE"), "").unwrap();
        // A file with two names: each opening knows the one it went by.
        fs::hard_link(
            dir.path().join("CoreLane.EXE"),
            dir.path().join("other.dll"),
        )
        .unwrap();
        let file = reached.file("corelane.exe").unwrap().unwrap();
        let other = reached.file("OTHER.DLL").unwrap().unwrap();
        assert_eq!(name(&file), "CoreLane.EXE");
        assert_eq!(name(&other), "other.dll");
        assert_eq!(names(&reached), ["CoreLane.EXE", "other.dll"]);
        drop((file, other));

        // By the name in full when it was opened by a short one, where
        // the drive gives files such names.
        let long = dir.path().join("a name that is long.txt");
        fs::write(&long, "").unwrap();
        let path: Vec<u16> = long.as_os_str().encode_wide().chain([0]).collect();
        let mut short = [0_u16; 512];
        // SAFETY: the path ends with a NUL, and the buffer is valid for a
        // write of the length that is given.
        let written = unsafe { GetShortPathNameW(path.as_ptr(), short.as_mut_ptr(), 512) };
        assert!(written > 0 && written < 512, "{written}");
        let short = String::from_utf16(&short[..written as usize]).unwrap();
        let short = short.rsplit('\\').next().unwrap();
        if short.eq_ignore_ascii_case("a name that is long.txt") {
            eprintln!("skipped: this drive gives files no short names");
            return;
        }
        let file = reached.file(short).unwrap().unwrap();
        assert_eq!(name(&file), "a name that is long.txt");
    }

    /// A record as Windows writes one for a name in a folder, saying
    /// that the next begins `next` bytes on and that its name takes
    /// `length` bytes, whatever `name` is.
    fn record(next: u32, length: u32, name: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(next.to_ne_bytes());
        // Where the entry is in the folder, which nobody goes by.
        bytes.extend(0x5555_5555_u32.to_ne_bytes());
        bytes.extend(length.to_ne_bytes());
        bytes.extend(name.encode_utf16().flat_map(u16::to_ne_bytes));
        bytes
    }

    /// The names in `records` up to the one called `stop`, or that they
    /// are not what they should be.
    fn read(records: &[u8], stop: &str) -> Option<(Vec<String>, ControlFlow<()>)> {
        let mut names = Vec::new();
        // More steps than records of the smallest size fit: reading that
        // does not come to an end fails here instead of going on.
        let mut steps = records.len() / 12 + 1;
        let flow = names_in(records, |name| {
            steps = steps.checked_sub(1).expect("the reading does not end");
            names.push(String::from_utf16(name).unwrap());
            if names.last().is_some_and(|name| name == stop) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })?;
        Some((names, flow))
    }

    #[test]
    fn names_are_read_from_records_as_they_are_laid_out() {
        let on = ControlFlow::Continue(());
        // One name, and three, the second padded as Windows pads them.
        assert_eq!(
            read(&record(0, 6, "abc"), ""),
            Some((vec!["abc".to_owned()], on))
        );
        let mut three = record(16, 2, "a");
        three.extend([0; 2]);
        three.extend(record(24, 10, "bcdef"));
        three.extend([0; 2]);
        three.extend(record(0, 4, "gh"));
        let all = vec!["a".to_owned(), "bcdef".to_owned(), "gh".to_owned()];
        assert_eq!(read(&three, ""), Some((all.clone(), on)));
        // The last record may be followed by more than its name.
        three.extend([0; 5]);
        assert_eq!(read(&three, ""), Some((all, on)));
        // Whoever reads says when it is enough.
        assert_eq!(
            read(&three, "bcdef"),
            Some((
                vec!["a".to_owned(), "bcdef".to_owned()],
                ControlFlow::Break(())
            ))
        );
        // A name is the units it is given as, whatever they are.
        let mut odd = record(0, 4, "");
        odd.extend([0xd800_u16, 0x202e].into_iter().flat_map(u16::to_ne_bytes));
        let mut seen = Vec::new();
        let flow = names_in(&odd, |name| {
            seen.push(name.to_vec());
            ControlFlow::Continue(())
        });
        assert_eq!(flow, Some(on));
        assert_eq!(seen, [[0xd800, 0x202e]]);
    }

    #[test]
    fn records_that_say_more_than_is_there_are_not_gone_by() {
        // Nothing, and less than the part every record has.
        assert_eq!(read(&[], ""), None);
        for length in 0..12 {
            assert_eq!(read(&record(0, 2, "a")[..length], ""), None, "{length}");
        }
        // A name that ends after what was written, by one byte and by as
        // much as a number can say.
        assert_eq!(read(&record(0, 8, "abc"), ""), None);
        assert_eq!(read(&record(0, 7, "abc"), ""), None);
        assert_eq!(read(&record(0, u32::MAX, "abc"), ""), None);
        assert_eq!(read(&record(0, u32::MAX - 11, "abc"), ""), None);
        // Half a unit, and no name at all.
        assert_eq!(read(&record(0, 5, "abc"), ""), None);
        assert_eq!(read(&record(0, 0, "abc"), ""), None);

        // A next record that begins where this one has not ended: at its
        // own start, in the part every record has, or in its name. None
        // of these is followed, so none is followed round and round.
        let after = record(0, 2, "z");
        for next in [1, 4, 11, 12, 13, 17] {
            let mut records = record(next, 6, "abc");
            records.extend(&after);
            assert_eq!(read(&records, ""), None, "{next}");
        }
        // One that begins right after the name is.
        let mut records = record(18, 6, "abc");
        records.extend(&after);
        assert_eq!(
            read(&records, "").map(|(names, _)| names),
            Some(vec!["abc".to_owned(), "z".to_owned()])
        );
        // A next record that is not there: past the end, at the end, with
        // only a part of it written, and as far off as a number can say.
        for next in [19, 31, 32, 4096, u32::MAX] {
            let mut records = record(next, 6, "abc");
            records.extend(&after);
            assert_eq!(read(&records, ""), None, "{next}");
        }
        // The name before a record that is wrong was still read: what is
        // wrong is told, not left out.
        let mut seen = 0;
        let mut records = record(18, 6, "abc");
        records.extend(record(0, 400, "z"));
        assert_eq!(
            names_in(&records, |_| {
                seen += 1;
                ControlFlow::Continue(())
            }),
            None
        );
        assert_eq!(seen, 1);
    }

    #[test]
    fn what_windows_wrote_is_read_only_as_far_as_there_is_room() {
        let room = [0x0807_0605_0403_0201_u64.to_le(), u64::MAX];
        assert_eq!(bytes_of(&room, 0), Some(vec![]));
        assert_eq!(bytes_of(&room, 3), Some(vec![1, 2, 3]));
        assert_eq!(bytes_of(&room, 16).map(|bytes| bytes.len()), Some(16));
        assert_eq!(bytes_of(&room, 17), None);
        assert_eq!(bytes_of(&room, usize::MAX), None);
        assert_eq!(bytes_of(&[], 1), None);

        let bytes = [1, 0, 0, 0, 2, 0, 0, 0, 3];
        assert_eq!(
            number_at(&bytes, 0),
            Some(u32::from_ne_bytes([1, 0, 0, 0]) as usize)
        );
        assert_eq!(
            number_at(&bytes, 4),
            Some(u32::from_ne_bytes([2, 0, 0, 0]) as usize)
        );
        assert_eq!(
            number_at(&bytes, 5),
            Some(u32::from_ne_bytes([0, 0, 0, 3]) as usize)
        );
        assert_eq!(number_at(&bytes, 6), None);
        assert_eq!(number_at(&bytes, 9), None);
        assert_eq!(number_at(&bytes, usize::MAX), None);
        assert_eq!(number_at(&bytes, usize::MAX - 3), None);

        assert_eq!(units_at(&bytes, 0, 0), Some(vec![]));
        assert_eq!(units_at(&bytes, 9, 0), Some(vec![]));
        assert_eq!(units_at(&bytes, 10, 0), None);
        assert_eq!(units_at(&bytes, 4, 4).map(|units| units.len()), Some(2));
        assert_eq!(units_at(&bytes, 4, 3), None);
        assert_eq!(units_at(&bytes, 4, 6), None);
        assert_eq!(units_at(&bytes, 8, 2), None);
        assert_eq!(units_at(&bytes, 1, usize::MAX), None);
        assert_eq!(units_at(&bytes, usize::MAX, 2), None);
    }

    /// What Windows writes when asked what an open file is called: a
    /// path, said to take `length` bytes.
    fn called(length: u32, path: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(length.to_ne_bytes());
        bytes.extend(path.encode_utf16().flat_map(u16::to_ne_bytes));
        // The room is larger than what was written into it.
        bytes.extend([0xaa; 6]);
        bytes
    }

    #[test]
    fn the_name_of_an_open_file_is_the_last_of_its_path() {
        let name = |length, path| {
            last_name(&called(length, path)).map(|name| String::from_utf16(&name).unwrap())
        };
        assert_eq!(
            name(46, r"\Downloads\corelane.exe"),
            Some("corelane.exe".to_owned())
        );
        // In the first folder of a drive.
        assert_eq!(name(26, r"\corelane.exe"), Some("corelane.exe".to_owned()));
        // No more of what is there than the length says.
        assert_eq!(name(24, r"\corelane.exe"), Some("corelane.ex".to_owned()));

        // A path that ends in no name, and none at all.
        assert_eq!(name(22, r"\Downloads\"), None);
        assert_eq!(name(0, ""), None);
        // A length that is not whole units, and one that says more than
        // is there, by a little and by as much as a number can.
        assert_eq!(name(25, r"\corelane.exe"), None);
        assert_eq!(name(34, r"\corelane.exe"), None);
        assert_eq!(name(u32::MAX, r"\corelane.exe"), None);
        assert_eq!(name(u32::MAX - 3, r"\corelane.exe"), None);
        // Less than a length.
        assert_eq!(last_name(&[0, 0, 0]), None);
        assert_eq!(last_name(&[]), None);
    }
}

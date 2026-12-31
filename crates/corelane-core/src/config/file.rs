//! Reading a configuration from a file.
//!
//! The file may be anybody's. corelane reads it with administrator rights,
//! from a place its owner controls, and what is at that place when it is
//! opened need not be what was there a moment ago, nor a file at all. So
//! nothing is concluded from looking at the path beforehand: the path is
//! opened, and what was opened is looked at before a byte is read.
//!
//! Opening is not nothing, though. What it gives away, and to whom:
//!
//! - To a named pipe on this machine, who opened it and no more. Whoever
//!   serves the pipe cannot act in the name of this process; `open` sees to
//!   that.
//! - To another machine, the account. A path can lead to one outright, as
//!   `\\host\share\file` does, or through a link in the person's own
//!   folder, and Windows signs in there as the account before anything here
//!   has seen what was opened: that machine learns the account's name and
//!   gets its answer to a sign-in challenge. This is not prevented, because
//!   nothing would be gained. Any program of the same account can open the
//!   same path without administrator rights and gives away as much, so the
//!   rights this process has add nothing to it.
//!
//! What none of this bounds is time. A file on a network share is read at
//! the pace of the share.

use std::fmt;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;
use std::time::SystemTime;

use super::MAX_CONFIG_BYTES;

/// Why a configuration could not be read from a file.
#[derive(Debug)]
pub enum ReadError {
    /// There is no such file: it is not in its folder, or a folder on the
    /// way to it is not there. A drive or a server that cannot be found is
    /// not this but [`ReadError::Io`], because it says nothing about the
    /// file.
    NotFound,
    /// What is there is not an ordinary file: a pipe or a device, which
    /// could keep a reader waiting for ever or feed it without end.
    NotAFile,
    /// It is a file the account could not read without the administrator
    /// rights this process has, in the place where the account keeps its
    /// own configuration.
    Protected,
    /// It is larger than such a file may be, which is this many bytes.
    TooLarge(usize),
    /// It is not UTF-8 text.
    NotText,
    /// It could not be opened or read.
    Io(io::Error),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("there is no such file"),
            Self::NotAFile => f.write_str("it is not an ordinary file"),
            Self::Protected => f.write_str("it cannot be read without administrator rights"),
            Self::TooLarge(most) => write!(f, "it is larger than {} KiB", most / 1024),
            Self::NotText => f.write_str("it is not UTF-8 text; save it as UTF-8"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {}

/// Reads the text of a configuration file that was named by whoever runs
/// corelane, giving up once it is larger than any configuration may be.
///
/// # Errors
///
/// Returns a [`ReadError`] when there is no such file, when what is there
/// is not an ordinary file, when it is too large or not text, or when it
/// cannot be read.
pub fn read(path: &Path) -> Result<String, ReadError> {
    read_up_to(path, MAX_CONFIG_BYTES)
}

/// Reads another text file that was named by whoever runs corelane, by the
/// rules of [`read`], but gives up once it is larger than `most` bytes.
///
/// # Errors
///
/// As for [`read`].
pub fn read_up_to(path: &Path, most: usize) -> Result<String, ReadError> {
    read_from(path, false, most, Beside::Writers).map(|(text, _)| text)
}

/// Reads the configuration of the account this process runs as, from the
/// place where it is kept when none is named.
///
/// That place is its owner's, who can put a link there to any file at all.
/// Read with administrator rights, a file the account could not open by
/// itself would show in what corelane says is wrong with it. So when this
/// process has rights that the account does not have otherwise, the file
/// must be one the account could read without them. A file that is named
/// outright is not held to this: whoever names it with administrator
/// rights at hand means that file.
///
/// What is put to the test is the protection of the file itself: who its
/// access list lets read it, and the integrity level it asks of its
/// readers. That is not everything an open without administrator rights
/// would go through. The folders on the way to the file are not looked
/// at, nor the rules a network share or an organisation's central policy
/// may add.
///
/// # Errors
///
/// As for [`read`], and [`ReadError::Protected`] when the file is beyond
/// what the account can read by itself.
pub fn read_own(path: &Path) -> Result<String, ReadError> {
    read_own_up_to(path, MAX_CONFIG_BYTES)
}

/// Reads another text file from among the settings of the account, by the
/// rules of [`read_own`], but gives up once it is larger than `most` bytes.
///
/// # Errors
///
/// As for [`read_own`].
pub fn read_own_up_to(path: &Path, most: usize) -> Result<String, ReadError> {
    read_from(path, true, most, Beside::Writers).map(|(text, _)| text)
}

/// Reads the configuration of the account as [`read_own`] does, and says
/// which version of the file that was.
///
/// # Errors
///
/// As for [`read_own`], and [`ReadError::Io`] when somebody has the file open
/// to write it and that was to be left out.
pub fn read_own_stamped(path: &Path, beside: Beside) -> Result<(String, Stamp), ReadError> {
    read_from(path, true, MAX_CONFIG_BYTES, beside)
}

/// Who may have a file open while it is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beside {
    /// Anybody, also somebody who is writing it.
    Writers,
    /// Nobody who may write it: what is there may be the half of it. Nor can
    /// it be opened for that while it is read, which takes no time worth the
    /// name.
    Readers,
}

/// What tells one version of a file from another without reading it: when it
/// was written, and how large it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// When it was written the last time.
    pub written: SystemTime,
    /// How large it is, in bytes.
    pub size: u64,
}

/// Looks which version of a file is there now. The file is opened by the same
/// rules as for reading it, but only to ask about it, which works also while
/// an editor has it to itself.
///
/// # Errors
///
/// Returns a [`ReadError`] when there is no such file, when what is there is
/// not an ordinary file, or when Windows will not say.
pub fn stamp(path: &Path) -> Result<Stamp, ReadError> {
    stamp_of(&open_ordinary(path, For::Asking)?).map_err(ReadError::Io)
}

fn stamp_of(file: &File) -> io::Result<Stamp> {
    let about = file.metadata()?;
    Ok(Stamp {
        written: about.modified()?,
        size: about.len(),
    })
}

fn read_from(
    path: &Path,
    own: bool,
    most: usize,
    beside: Beside,
) -> Result<(String, Stamp), ReadError> {
    let file = open_ordinary(path, For::Reading(beside))?;
    if own && !readable_without_elevation(&file).map_err(ReadError::Io)? {
        return Err(ReadError::Protected);
    }
    // Before a byte is read: one that is written meanwhile is another one.
    let stamp = stamp_of(&file).map_err(ReadError::Io)?;
    let limit = u64::try_from(most).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(ReadError::Io)?;
    if bytes.len() > most {
        return Err(ReadError::TooLarge(most));
    }
    let text = String::from_utf8(bytes).map_err(|_| ReadError::NotText)?;
    Ok((text, stamp))
}

/// What a file is opened for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum For {
    Reading(Beside),
    /// To ask when it was written and how large it is.
    Asking,
}

fn open_ordinary(path: &Path, what_for: For) -> Result<File, ReadError> {
    let file = open(path, what_for).map_err(|error| {
        if says_absent(&error, path) {
            ReadError::NotFound
        } else {
            ReadError::Io(error)
        }
    })?;
    if is_ordinary(&file) {
        Ok(file)
    } else {
        Err(ReadError::NotAFile)
    }
}

/// Whether an error from opening `path` says that no file is there.
///
/// Callers take that to mean that there is no configuration yet, and say
/// how to make one, so it must not be said of a file that is merely out of
/// reach. Windows has two errors for a file that is not there: it is not in
/// its folder, or a folder on the way to it does not exist. The standard
/// library files more under [`io::ErrorKind::NotFound`], such as a server
/// that does not answer and a share the server does not have, which say
/// nothing about the file. So this goes by the error Windows gave, not by
/// the kind the standard library makes of it.
///
/// Windows also calls it a missing folder when the drive is one this process
/// does not have. That happens to a program with administrator rights: a
/// network drive connected without them is not there for it. The file may
/// well be, so that is not taken for absence either.
#[cfg(windows)]
fn says_absent(error: &io::Error, path: &Path) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};

    let not_there = error.raw_os_error().is_some_and(|code| {
        matches!(
            code.cast_unsigned(),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND
        )
    });
    not_there && !names_missing_drive(path)
}

#[cfg(not(windows))]
fn says_absent(error: &io::Error, _path: &Path) -> bool {
    error.kind() == io::ErrorKind::NotFound
}

/// Whether `path` begins with the letter of a drive that this process does
/// not have.
#[cfg(windows)]
fn names_missing_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};

    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;

    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let letter = letter.to_ascii_uppercase();
    if !letter.is_ascii_uppercase() {
        return false;
    }
    // SAFETY: the function takes no arguments and returns a number.
    let drives = unsafe { GetLogicalDrives() };
    // One bit for each letter that is a drive, from A. No bit at all is the
    // function failing, which says nothing about this drive.
    drives != 0 && drives & (1 << (letter - b'A')) == 0
}

/// Opens a file that may turn out to be something else.
///
/// If the path leads to a named pipe on this machine, whoever serves the
/// pipe learns who opened it and nothing more. Without that limit Windows
/// would let them act in the name of this process, administrator rights
/// and all. A pipe on another machine is not bound by it; like any pipe,
/// it is turned away before anything is read from it.
#[cfg(windows)]
fn open(path: &Path, what_for: For) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt as _;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, SECURITY_IDENTIFICATION,
    };

    let mut options = File::options();
    match what_for {
        For::Reading(Beside::Writers) => options.read(true),
        For::Reading(Beside::Readers) => options
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE),
        For::Asking => options.access_mode(FILE_READ_ATTRIBUTES),
    };
    options
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(path)
}

#[cfg(not(windows))]
fn open(path: &Path, _what_for: For) -> io::Result<File> {
    File::open(path)
}

/// Whether what was opened is a file on a disk, going by the handle and
/// not by the path, which may lead somewhere else by now.
#[cfg(windows)]
fn is_ordinary(file: &File) -> bool {
    use std::os::windows::io::AsRawHandle as _;

    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_DISK, GetFileType};

    // SAFETY: the handle is open for as long as `file` is borrowed.
    unsafe { GetFileType(file.as_raw_handle()) == FILE_TYPE_DISK }
}

#[cfg(not(windows))]
fn is_ordinary(file: &File) -> bool {
    file.metadata().is_ok_and(|metadata| metadata.is_file())
}

#[cfg(not(windows))]
fn readable_without_elevation(_file: &File) -> io::Result<bool> {
    Ok(true)
}

/// Whether the account this process runs as could read an open file
/// without the administrator rights the process has.
///
/// Windows gives an administrator two sets of rights: the full one, which
/// an elevated process has, and a limited one for everything else. If this
/// process has the full one, the file's protection is put to the limited
/// one. A process that has no such other half is not held to anything:
/// what it can read is what its account can read.
#[cfg(windows)]
fn readable_without_elevation(file: &File) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle as _;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        AccessCheck, DACL_SECURITY_INFORMATION, GENERIC_MAPPING, GROUP_SECURITY_INFORMATION,
        LABEL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PRIVILEGE_SET,
        PSECURITY_DESCRIPTOR,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    };

    /// Memory that `LocalFree` gives back.
    struct Local(PSECURITY_DESCRIPTOR);

    impl Drop for Local {
        fn drop(&mut self) {
            // SAFETY: the pointer came from `GetSecurityInfo`, which is to
            // be released this way, and is released once.
            unsafe { LocalFree(self.0) };
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "the structure is a few dozen bytes"
    )]
    const PRIVILEGES_BYTES: u32 = size_of::<PRIVILEGE_SET>() as u32;

    let Some(limited) = limited_token()? else {
        return Ok(true);
    };
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // The access list says who may read the file, and the label which
    // integrity level a reader must have: a file can let an account in by
    // the first and keep its unelevated processes out by the second. The
    // owner and the group are asked for because the check below needs
    // them to be there.
    let wanted = OWNER_SECURITY_INFORMATION
        | GROUP_SECURITY_INFORMATION
        | DACL_SECURITY_INFORMATION
        | LABEL_SECURITY_INFORMATION;
    // SAFETY: the handle is open with the right to read the protection,
    // and the last argument is where the function leaves the descriptor it
    // allocated.
    let code = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            wanted,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &raw mut descriptor,
        )
    };
    if code != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(code.cast_signed()));
    }
    let descriptor = Local(descriptor);
    // What the general rights mean for a file.
    let meaning = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ,
        GenericWrite: FILE_GENERIC_WRITE,
        GenericExecute: FILE_GENERIC_EXECUTE,
        GenericAll: FILE_ALL_ACCESS,
    };
    // SAFETY: all zeroes is a valid value of this plain structure.
    let mut privileges: PRIVILEGE_SET = unsafe { std::mem::zeroed() };
    let mut size = PRIVILEGES_BYTES;
    let (mut granted, mut allowed) = (0u32, 0);
    // SAFETY: the descriptor and the token are valid for the call, the
    // token is one for checking and not for acting, and every pointer is
    // to something of the size it is said to have.
    let checked = unsafe {
        AccessCheck(
            descriptor.0,
            limited.as_raw_handle(),
            FILE_GENERIC_READ,
            &raw const meaning,
            &raw mut privileges,
            &raw mut size,
            &raw mut granted,
            &raw mut allowed,
        )
    };
    if checked == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(allowed != 0)
}

/// Whether this process was elevated: whether it runs with the full
/// rights of an account whose other programs run with limited ones.
///
/// That is not the same as having administrator rights. With User Account
/// Control switched off, under the built-in Administrator account and as
/// the system, a process has them and so has every other program of the
/// account: there is no other half, and this is `false`. It is `true`
/// only where the account itself, through a program without those rights,
/// could have arranged something for this process to act on.
///
/// # Errors
///
/// Returns an error when Windows will not say what rights this process
/// runs with.
#[cfg(windows)]
pub fn elevated_from_limited() -> io::Result<bool> {
    Ok(limited_token()?.is_some())
}

/// The limited rights of the account, if this process runs with its full
/// ones; `None` if the account has no such other half.
#[cfg(windows)]
fn limited_token() -> io::Result<Option<std::os::windows::io::OwnedHandle>> {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use std::ptr::null_mut;

    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_LINKED_TOKEN, TOKEN_QUERY, TokenElevationType,
        TokenElevationTypeFull, TokenLinkedToken,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    #[expect(
        clippy::cast_possible_truncation,
        reason = "the structure is the size of a pointer"
    )]
    const LINKED_BYTES: u32 = size_of::<TOKEN_LINKED_TOKEN>() as u32;

    // SAFETY: gives a pseudo handle that is always valid and never closed.
    let process = unsafe { GetCurrentProcess() };
    let mut token = null_mut();
    // SAFETY: the process handle is valid, and the last argument is where
    // the function leaves the handle it opened.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle was just opened and is owned by nothing else.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };

    let mut kind = 0i32;
    let mut used = 0u32;
    // SAFETY: the token is open for querying, and `kind` is the four bytes
    // this class of information fills in.
    let asked = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevationType,
            (&raw mut kind).cast(),
            4,
            &raw mut used,
        )
    };
    if asked == 0 {
        return Err(io::Error::last_os_error());
    }
    if kind != TokenElevationTypeFull {
        return Ok(None);
    }

    let mut linked = TOKEN_LINKED_TOKEN {
        LinkedToken: null_mut(),
    };
    // SAFETY: the token is open for querying, and `linked` is the
    // structure this class of information fills in, of the size given.
    let asked = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenLinkedToken,
            (&raw mut linked).cast(),
            LINKED_BYTES,
            &raw mut used,
        )
    };
    if asked == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Windows opened this handle for the caller, who owns it.
    Ok(Some(unsafe {
        OwnedHandle::from_raw_handle(linked.LinkedToken)
    }))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn the_text_of_a_file_is_read() {
        let dir = TempDir::new("config-read");
        let file = dir.path().join("config.toml");
        fs::write(&file, "schema = 1\n").unwrap();
        assert_eq!(read(&file).unwrap(), "schema = 1\n");
        // A file of the account's own, in a folder of its own.
        assert_eq!(read_own(&file).unwrap(), "schema = 1\n");
    }

    #[test]
    fn a_version_of_a_file_is_told_by_its_time_and_size() {
        let dir = TempDir::new("config-stamp");
        let file = dir.path().join("config.toml");
        assert!(matches!(stamp(&file), Err(ReadError::NotFound)));
        fs::write(&file, "one").unwrap();
        let first = stamp(&file).unwrap();
        assert_eq!((first.size, stamp(&file).unwrap()), (3, first));
        fs::write(&file, "three").unwrap();
        assert_eq!(stamp(&file).unwrap().size, 5);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_an_editor_has_to_itself_can_still_be_asked_about() {
        use std::os::windows::fs::OpenOptionsExt as _;

        let dir = TempDir::new("config-alone");
        let file = dir.path().join("config.toml");
        fs::write(&file, "one").unwrap();
        let alone = File::options().read(true).share_mode(0).open(&file);
        assert_eq!(stamp(&file).unwrap().size, 3);
        assert!(matches!(read_own(&file), Err(ReadError::Io(_))));
        drop(alone);
        // Somebody who lets others read meanwhile is not done either.
        let writer = File::options().append(true).open(&file).unwrap();
        assert_eq!(read_own(&file).unwrap(), "one");
        let read = |beside| read_own_stamped(&file, beside);
        assert!(matches!(read(Beside::Readers), Err(ReadError::Io(_))));
        drop(writer);
        let found = read(Beside::Readers).unwrap();
        assert_eq!(found, ("one".to_owned(), stamp(&file).unwrap()));
        assert!(matches!(stamp(Path::new("NUL")), Err(ReadError::NotAFile)));
    }

    #[test]
    fn what_cannot_be_a_configuration_is_refused() {
        let dir = TempDir::new("config-refused");
        for read in [read, read_own] {
            assert!(matches!(
                read(&dir.path().join("missing.toml")),
                Err(ReadError::NotFound)
            ));
            // A folder on the way that is not there is no file either.
            assert!(matches!(
                read(&dir.path().join("missing").join("config.toml")),
                Err(ReadError::NotFound)
            ));

            let binary = dir.path().join("binary.toml");
            fs::write(&binary, [0xFF, 0xFE, 0x00]).unwrap();
            assert!(matches!(read(&binary), Err(ReadError::NotText)));

            // One byte more than a configuration may have, and exactly as
            // many.
            let large = dir.path().join("large.toml");
            fs::write(&large, "#".repeat(MAX_CONFIG_BYTES + 1)).unwrap();
            assert!(matches!(read(&large), Err(ReadError::TooLarge(_))));
            fs::write(&large, "#".repeat(MAX_CONFIG_BYTES)).unwrap();
            assert_eq!(read(&large).unwrap().len(), MAX_CONFIG_BYTES);

            // A folder is no file either.
            assert!(read(dir.path()).is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn only_a_file_that_is_not_there_is_called_absent() {
        use windows_sys::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_BAD_NET_NAME, ERROR_BAD_NETPATH, ERROR_FILE_NOT_FOUND,
            ERROR_INVALID_DRIVE, ERROR_PATH_NOT_FOUND,
        };

        let dir = TempDir::new("config-absent");
        let file = dir.path().join("config.toml");
        let absent = |code: u32| {
            let error = io::Error::from_raw_os_error(code.cast_signed());
            says_absent(&error, &file)
        };
        assert!(absent(ERROR_FILE_NOT_FOUND));
        assert!(absent(ERROR_PATH_NOT_FOUND));
        // A drive that does not exist, a server that does not answer and a
        // share it does not have: the standard library calls each of them
        // "not found", and none says that the file is not there.
        assert!(!absent(ERROR_INVALID_DRIVE));
        assert!(!absent(ERROR_BAD_NETPATH));
        assert!(!absent(ERROR_BAD_NET_NAME));
        assert!(!absent(ERROR_ACCESS_DENIED));
        // Nor does an error that is not one of Windows.
        let kind_only = io::Error::from(io::ErrorKind::NotFound);
        assert!(!says_absent(&kind_only, &file));
    }

    /// The letter of a drive this process does not have, if there is one.
    #[cfg(windows)]
    fn letter_without_a_drive() -> Option<char> {
        use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;

        // SAFETY: the function takes no arguments and returns a number.
        let drives = unsafe { GetLogicalDrives() };
        assert_ne!(drives, 0);
        ('A'..='Z')
            .zip(0..)
            .find(|(_, bit)| drives & (1 << bit) == 0)
            .map(|(letter, _)| letter)
    }

    #[cfg(windows)]
    #[test]
    fn a_file_on_a_drive_this_process_does_not_have_is_not_called_absent() {
        // The drive of this folder is one the process has.
        let dir = TempDir::new("config-drive");
        assert!(!names_missing_drive(dir.path()));
        // A path that names no drive is on the one the process is in.
        assert!(!names_missing_drive(Path::new("config.toml")));
        assert!(!names_missing_drive(Path::new(
            r"\\server\share\config.toml"
        )));

        let Some(letter) = letter_without_a_drive() else {
            // Every letter is taken on this machine.
            return;
        };
        for path in [
            format!(r"{letter}:\corelane\config.toml"),
            format!(r"{}:\config.toml", letter.to_ascii_lowercase()),
            format!(r"\\?\{letter}:\corelane\config.toml"),
        ] {
            let path = Path::new(&path);
            assert!(names_missing_drive(path), "{}", path.display());
            // Windows says that a folder is missing. It is the drive.
            for read in [read, read_own] {
                let read = read(path);
                assert!(
                    matches!(read, Err(ReadError::Io(_))),
                    "{}: {read:?}",
                    path.display()
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_device_is_not_read() {
        // It would read as an empty file, which is a valid configuration.
        assert!(matches!(read(Path::new("NUL")), Err(ReadError::NotAFile)));
        assert!(matches!(
            read_own(Path::new("NUL")),
            Err(ReadError::NotAFile)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn a_pipe_is_refused_without_being_read() {
        use std::os::windows::ffi::OsStrExt as _;
        use std::os::windows::io::{FromRawHandle as _, OwnedHandle};
        use std::ptr::null;

        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows_sys::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};

        let name = format!(r"\\.\pipe\corelane-test-{}-config", std::process::id());
        let wide: Vec<u16> = std::ffi::OsStr::new(&name)
            .encode_wide()
            .chain([0])
            .collect();
        // SAFETY: the name is terminated, and no security attributes are
        // given.
        let pipe = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE,
                1,
                0,
                0,
                0,
                null(),
            )
        };
        assert_ne!(pipe, INVALID_HANDLE_VALUE);
        // SAFETY: the handle was just created and is owned by nothing else.
        let _pipe = unsafe { OwnedHandle::from_raw_handle(pipe) };

        // Nothing is ever written to the pipe: reading from it would wait
        // for ever.
        assert!(matches!(read(Path::new(&name)), Err(ReadError::NotAFile)));
    }

    #[cfg(windows)]
    #[test]
    fn a_process_without_more_rights_than_its_account_is_held_to_nothing() {
        // Started without elevation, this process has no other half to be
        // compared with; started with it, the file below is the account's
        // own all the same.
        let dir = TempDir::new("config-own");
        let file = dir.path().join("config.toml");
        fs::write(&file, "").unwrap();
        let opened = File::open(&file).unwrap();
        assert!(readable_without_elevation(&opened).unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn a_process_that_was_not_elevated_is_not_taken_for_one_that_was() {
        // It can be told either way, and is told as the other half is
        // found or not.
        let elevated = elevated_from_limited().unwrap();
        assert_eq!(elevated, limited_token().unwrap().is_some());
        // Without administrator rights, as the tests are run by default,
        // this process was not elevated. With them it may have been, or
        // every program of the account has them.
        if !crate::datadir::is_administrator() {
            assert!(!elevated);
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_a_file_the_account_cannot_read_by_itself_is_not_its_configuration() {
        let dir = TempDir::new("config-protected");
        let file = dir.path().join("config.toml");
        fs::write(&file, "schema = 1\n").unwrap();
        assert!(limited_token().unwrap().is_some());
        assert!(elevated_from_limited().unwrap());
        assert_eq!(read_own(&file).unwrap(), "schema = 1\n");

        // Now only administrators and the system may read it, as a file
        // would be that a link in the account's settings leads to.
        let restricted = std::process::Command::new("icacls")
            .arg(&file)
            .args(["/inheritance:r", "/grant:r", "*S-1-5-32-544:(F)"])
            .args(["/grant:r", "*S-1-5-18:(F)"])
            .output()
            .unwrap();
        assert!(restricted.status.success(), "{restricted:?}");

        assert!(matches!(read_own(&file), Err(ReadError::Protected)));
        // Named outright, it is read: whoever names it with administrator
        // rights at hand means that file.
        assert_eq!(read(&file).unwrap(), "schema = 1\n");
    }

    /// Gives a file a label that keeps processes below high integrity
    /// from reading it, whatever its access list says.
    #[cfg(windows)]
    fn keep_lower_integrity_from_reading(file: &Path) {
        use std::os::windows::ffi::OsStrExt as _;
        use std::ptr::null_mut;

        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT,
            SetNamedSecurityInfoW,
        };
        use windows_sys::Win32::Security::{GetSecurityDescriptorSacl, LABEL_SECURITY_INFORMATION};

        let wide = |text: &std::ffi::OsStr| -> Vec<u16> { text.encode_wide().chain([0]).collect() };
        // A mandatory label: no reading from below high integrity.
        let label = wide(std::ffi::OsStr::new("S:(ML;;NR;;;HI)"));
        let path = wide(file.as_os_str());
        let mut descriptor = null_mut();
        // SAFETY: the text is terminated, and the third argument is where
        // the function leaves the descriptor it allocated.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                label.as_ptr(),
                SDDL_REVISION_1,
                &raw mut descriptor,
                null_mut(),
            )
        };
        assert_ne!(converted, 0);
        let (mut present, mut list, mut defaulted) = (0, null_mut(), 0);
        // SAFETY: the descriptor is the one just made, and the other
        // arguments are where the function leaves its answers.
        let found = unsafe {
            GetSecurityDescriptorSacl(
                descriptor,
                &raw mut present,
                &raw mut list,
                &raw mut defaulted,
            )
        };
        assert!(found != 0 && present != 0);
        // SAFETY: the path is terminated, and the list points into the
        // descriptor, which is still allocated.
        let set = unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                LABEL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                list,
            )
        };
        // SAFETY: the descriptor came from a function that documents
        // `LocalFree` as the way to release it, and is released once.
        unsafe { LocalFree(descriptor) };
        assert_eq!(set, 0);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_a_file_that_asks_for_more_integrity_than_the_account_has_is_refused() {
        let dir = TempDir::new("config-labelled");
        let file = dir.path().join("config.toml");
        fs::write(&file, "schema = 1\n").unwrap();
        assert_eq!(read_own(&file).unwrap(), "schema = 1\n");

        // Its access list still lets the account read it. Its label does
        // not let a process read it that runs without elevation.
        keep_lower_integrity_from_reading(&file);

        assert!(matches!(read_own(&file), Err(ReadError::Protected)));
        assert_eq!(read(&file).unwrap(), "schema = 1\n");
    }

    #[test]
    fn errors_say_what_is_wrong() {
        assert_eq!(ReadError::NotFound.to_string(), "there is no such file");
        assert_eq!(
            ReadError::Protected.to_string(),
            "it cannot be read without administrator rights"
        );
        assert_eq!(
            ReadError::TooLarge(MAX_CONFIG_BYTES).to_string(),
            "it is larger than 1024 KiB"
        );
        assert_eq!(
            ReadError::NotText.to_string(),
            "it is not UTF-8 text; save it as UTF-8"
        );
    }
}

//! Finding, creating and checking the data directory on Windows.
//!
//! The directory is created together with its protection, in one step, so
//! there is no moment at which it exists and is open to everyone. One that
//! is already there is opened first and judged through that handle, and the
//! handle is kept: for as long as a [`DataDir`] lives, the directory that
//! was judged cannot be renamed or removed, so the path keeps leading to
//! it.

use std::ffi::{OsStr, OsString, c_void};
use std::fs::File;
use std::mem::{offset_of, size_of, zeroed};
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::os::windows::io::AsRawHandle as _;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::{io, slice};

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_INVALID_NAME, ERROR_INVALID_OWNER,
    ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, GetLastError, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
    CheckTokenMembership, CreateWellKnownSid, DACL_SECURITY_INFORMATION, GetAce, GetAclInformation,
    IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    SECURITY_MAX_SID_SIZE, WinBuiltinAdministratorsSid, WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
    FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, SHGetKnownFolderPath};

use super::{DataDirError, Entry, Protection, Trustee, Unprotected, judge};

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
/// The directory is known to be writable by administrators and the system
/// only, and stays in place for as long as this lives.
#[derive(Debug)]
pub struct DataDir {
    path: PathBuf,
    /// Opened without letting anyone rename or remove the directory.
    _held: File,
}

impl DataDir {
    /// Opens the data directory, creating it if there is none.
    ///
    /// # Errors
    ///
    /// Returns [`DataDirError::NeedsAdministrator`] without looking any
    /// further when this process has no administrator rights, and
    /// [`DataDirError::Unprotected`] when a directory is there that others
    /// could have written to. Such a directory is never repaired: corelane
    /// cannot know what was put in it.
    pub fn open() -> Result<Self, DataDirError> {
        require_administrator()?;
        Self::open_at(&location()?)
    }

    /// Opens the data directory if there is one, and creates nothing.
    ///
    /// # Errors
    ///
    /// As for [`DataDir::open`].
    pub fn find() -> Result<Option<Self>, DataDirError> {
        require_administrator()?;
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

    fn find_at(path: &Path) -> Result<Option<Self>, DataDirError> {
        let held = match hold(path) {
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
        let attributes = held
            .metadata()
            .map_err(|error| DataDirError::Os {
                doing: "reading what the data directory is",
                code: code_of(&error),
            })?
            .file_attributes();
        // A link would have been opened itself rather than followed, and is
        // refused: where it leads is up to whoever made it.
        if attributes & FILE_ATTRIBUTE_DIRECTORY == 0
            || attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(unprotected(Unprotected::NotADirectory));
        }
        judge(&protection_of(&held)?).map_err(unprotected)?;
        Ok(Some(Self {
            path: path.to_owned(),
            _held: held,
        }))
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
fn is_administrator() -> bool {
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

fn require_administrator() -> Result<(), DataDirError> {
    if is_administrator() {
        Ok(())
    } else {
        Err(DataDirError::NeedsAdministrator)
    }
}

/// Where the data directory belongs on this machine.
///
/// Windows is asked for the folder rather than the environment, which is
/// handed down by whoever started this process and says what they like.
fn location() -> Result<PathBuf, DataDirError> {
    /// Memory that `CoTaskMemFree` gives back.
    struct Returned(*mut u16);

    impl Drop for Returned {
        fn drop(&mut self) {
            // SAFETY: the pointer is the one `SHGetKnownFolderPath` set,
            // which is to be released this way whether or not it succeeded;
            // releasing a null pointer does nothing.
            unsafe { CoTaskMemFree(self.0.cast()) };
        }
    }

    let mut folder = Returned(null_mut());
    // SAFETY: the identifier is a constant, and the last argument is where
    // the function leaves a pointer to text it allocated.
    let result =
        unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramData, 0, null_mut(), &raw mut folder.0) };
    if result < 0 || folder.0.is_null() {
        return Err(DataDirError::Os {
            doing: "finding the folder for program data",
            code: result.cast_unsigned(),
        });
    }
    let mut length = 0;
    // SAFETY: on success the pointer is to UTF-16 text that ends with a
    // terminator, and nothing past the terminator is read.
    while unsafe { folder.0.wrapping_add(length).read() } != 0 {
        length += 1;
    }
    // SAFETY: the text is `length` units long, as counted above, and stays
    // allocated until `folder` is dropped.
    let text = unsafe { slice::from_raw_parts(folder.0, length) };
    Ok(PathBuf::from(OsString::from_wide(text)).join(NAME))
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

/// Opens what is at `path`, itself and not what it may link to, for
/// reading its attributes and its protection. Others may go on using it,
/// but nobody can rename or remove it until the handle is closed.
fn hold(path: &Path) -> io::Result<File> {
    File::options()
        // Listing the directory is asked for although nothing is listed:
        // Windows only lets a handle stand in the way of a rename or a
        // removal if it was opened for the contents, not just for the
        // attributes and the protection.
        .access_mode(FILE_LIST_DIRECTORY | READ_CONTROL | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        // The first flag is what lets a directory be opened at all.
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// Reads who owns an open directory and who its access list lets in.
///
/// Whether the list was set on the directory or inherited by it is not
/// looked at. What it says now decides who can write now, and only someone
/// it already lets in, or an administrator, can make it say something else.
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
            doing: "reading the data directory's protection",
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
            Ok(Entry {
                // SAFETY: the identifier lies within the entry in full.
                trustee: unsafe { trustee(identifier) },
                grants: true,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;

    use super::*;
    use crate::journal::Journal;
    use crate::testing::TempDir;

    fn refused(path: &Path) -> Unprotected {
        match DataDir::find_at(path) {
            Err(DataDirError::Unprotected { path: named, why }) => {
                assert_eq!(named, path);
                why
            }
            other => panic!("expected {} to be refused, got {other:?}", path.display()),
        }
    }

    fn grant(trustee: Trustee) -> Entry {
        Entry {
            trustee,
            grants: true,
        }
    }

    #[test]
    fn the_directory_belongs_under_the_folder_for_program_data() {
        let location = location().unwrap();
        assert!(location.is_absolute(), "{}", location.display());
        assert_eq!(location.file_name(), Some(OsStr::new(NAME)));
        assert!(location.parent().unwrap().is_dir());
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
    fn a_directory_made_the_ordinary_way_is_refused() {
        // A folder in the user's own temporary files: it is the user's, or,
        // when the tests run elevated, it at least lets the user in.
        let temp = TempDir::new("datadir-ordinary");
        let why = refused(temp.path());
        if is_administrator() {
            assert!(
                matches!(why, Unprotected::Owner | Unprotected::AccessList),
                "{why:?}"
            );
        } else {
            assert_eq!(why, Unprotected::Owner);
        }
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
        let link = temp.path().join("link");
        fs::create_dir(&target).unwrap();
        // A junction, which takes no special rights to make.
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &target])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        assert_eq!(refused(&link), Unprotected::NotADirectory);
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
        assert!(is_administrator());
        let temp = TempDir::new("datadir-created");
        let path = temp.path().join("data");

        let dir = DataDir::open_at(&path).unwrap();
        assert_eq!(dir.path(), path);
        assert_eq!(
            protection_of(&hold(&path).unwrap()).unwrap(),
            Protection {
                owner: Trustee::Administrators,
                entries: Some(vec![grant(Trustee::System), grant(Trustee::Administrators)]),
            }
        );

        // While it is held it stays where it is, and can be used.
        let moved = temp.path().join("moved");
        assert!(fs::rename(&path, &moved).is_err());
        let (journal, problem) = Journal::open(dir.path()).unwrap();
        assert!(problem.is_none());
        drop(journal);

        // What the journal put there has the directory's protection.
        let lock = hold(&path.join("lock")).unwrap();
        assert_eq!(
            protection_of(&lock).unwrap(),
            Protection {
                owner: Trustee::Administrators,
                entries: Some(vec![grant(Trustee::System), grant(Trustee::Administrators)]),
            }
        );
        drop(lock);

        // One that is already there is found and opened as it is, by any
        // number of holders.
        let found = DataDir::find_at(&path).unwrap().unwrap();
        let again = DataDir::open_at(&path).unwrap();
        assert_eq!(found.path(), again.path());
        drop((dir, found, again));
        fs::rename(&path, &moved).unwrap();
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_refuses_a_directory_that_lets_others_in() {
        assert!(is_administrator());
        let temp = TempDir::new("datadir-open");

        // Administrators own it, but ordinary users may write to it.
        let shared = temp.path().join("shared");
        create(
            &shared,
            "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;BU)",
        )
        .unwrap();
        assert_eq!(refused(&shared), Unprotected::AccessList);
        // Opening does not repair it.
        assert!(matches!(
            DataDir::open_at(&shared),
            Err(DataDirError::Unprotected {
                why: Unprotected::AccessList,
                ..
            })
        ));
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
    }
}

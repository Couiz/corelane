//! Starting a program without the administrator rights corelane has.
//!
//! What a person opens from the menu, an editor for their configuration,
//! must not run with corelane's rights: it would be a program of their own
//! choosing, with their own add-ons, writing files as an administrator.
//! Windows gives a new process the rights of its parent, and lets an
//! administrator say who the parent is. So the desktop shell is named as
//! the parent.
//!
//! That only takes rights away if the shell has none itself, and only
//! opens the right person's file if the shell is theirs. Neither is taken
//! for granted: a shell that runs with administrator rights, or as another
//! account than corelane, is not used, and nothing is opened.

use std::ffi::OsStr;
use std::fmt;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{GetLastError, HANDLE};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, PSID, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation,
    TokenUser,
};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetCurrentProcess, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    OpenProcess, OpenProcessToken, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS,
    PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOEXW, STARTUPINFOW,
    UpdateProcThreadAttribute,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

use crate::wide::command_line;

/// Why a file could not be opened for the person.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OpenError {
    /// There is no desktop shell to start a program under.
    NoShell,
    /// The desktop shell runs with administrator rights, so what is
    /// started under it would too.
    Elevated,
    /// The desktop shell runs as another account than corelane.
    OtherAccount,
    /// The path cannot be put on a command line.
    Path,
    /// Windows refused.
    Os {
        /// What was being done, for the message.
        doing: &'static str,
        /// The code Windows gave.
        code: u32,
    },
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoShell => f.write_str("there is no desktop to open it on"),
            Self::Elevated => f.write_str(
                "the desktop itself runs with administrator rights, and an editor started from \
                 it would too",
            ),
            Self::OtherAccount => {
                f.write_str("the desktop belongs to another account than corelane runs as")
            }
            Self::Path => f.write_str("its path cannot be passed to a program"),
            Self::Os { doing, code } => write!(f, "{doing} failed (error {code})"),
        }
    }
}

/// The error Windows has for what the calling thread did last.
fn failed(doing: &'static str) -> OpenError {
    // SAFETY: the call takes no arguments and only reads thread state.
    let code = unsafe { GetLastError() };
    OpenError::Os { doing, code }
}

/// Opens `file` with the program the person has for such files, as the
/// person and without administrator rights.
pub(crate) fn open(file: &Path) -> Result<(), OpenError> {
    let shell = shell()?;
    let windows = windows_directory()?;
    // Windows Explorer, given a file, opens it the way a double click does.
    let explorer = windows.join("explorer.exe");
    start_under(&shell, &explorer, file.as_os_str(), &windows).map(drop)
}

/// The id of the process that owns the desktop: the shell the person
/// signed in to.
fn shell_id() -> Result<u32, OpenError> {
    // SAFETY: the call takes no arguments.
    let window = unsafe { GetShellWindow() };
    if window.is_null() {
        return Err(OpenError::NoShell);
    }
    let mut pid = 0;
    // SAFETY: `pid` is valid for a write.
    let thread = unsafe { GetWindowThreadProcessId(window, &raw mut pid) };
    if thread == 0 || pid == 0 {
        return Err(OpenError::NoShell);
    }
    Ok(pid)
}

/// The process of the desktop shell, with the right to start processes
/// under it, once it is known to be fit for that.
fn shell() -> Result<OwnedHandle, OpenError> {
    let pid = shell_id()?;
    // SAFETY: the call takes no pointers.
    let process = unsafe {
        OpenProcess(
            PROCESS_CREATE_PROCESS | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        )
    };
    if process.is_null() {
        return Err(failed("opening the desktop shell"));
    }
    // SAFETY: the handle was just opened and nothing else owns it.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    // Asked of the handle that is used afterwards, so that what is found
    // out is about the process that becomes the parent, whatever happens
    // to its id in the meantime.
    fit_as_parent(process.as_raw_handle())?;
    Ok(process)
}

/// Whether what is started under a process runs as the account corelane
/// runs as and without administrator rights.
fn fit_as_parent(process: HANDLE) -> Result<(), OpenError> {
    let theirs = token_of(process)?;
    if is_elevated(&theirs)? {
        return Err(OpenError::Elevated);
    }
    // SAFETY: the call takes no arguments; what it returns stands for this
    // process and need not be closed.
    let ours = token_of(unsafe { GetCurrentProcess() })?;
    if !User::of(&theirs)?.is(&User::of(&ours)?) {
        return Err(OpenError::OtherAccount);
    }
    Ok(())
}

/// What a process runs as, open for questions.
fn token_of(process: HANDLE) -> Result<OwnedHandle, OpenError> {
    let mut token = null_mut();
    // SAFETY: the process handle is open, and `token` is valid for a write.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(failed("asking what a process runs as"));
    }
    // SAFETY: the handle was just opened and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

/// Whether a token has administrator rights in use.
fn is_elevated(token: &OwnedHandle) -> Result<bool, OpenError> {
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = 0;
    // SAFETY: `elevation` is valid for a write of its own size, which is
    // the size that is passed, and `length` for a write.
    let read = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&raw mut elevation).cast(),
            u32::try_from(size_of::<TOKEN_ELEVATION>()).unwrap_or(0),
            &raw mut length,
        )
    };
    if read == 0 {
        return Err(failed("asking whether a process has administrator rights"));
    }
    Ok(elevation.TokenIsElevated != 0)
}

/// The account of a token.
///
/// Windows writes a small structure and, behind it, the identifier the
/// structure points to. It is kept where it was written, on the heap, so
/// that the pointer inside stays good wherever this value goes.
struct User(Box<[u64; User::WORDS]>);

impl User {
    /// Enough for the structure and the longest identifier there can be,
    /// in units that are aligned the way the structure must be.
    const WORDS: usize = 16;

    fn of(token: &OwnedHandle) -> Result<Self, OpenError> {
        let mut memory = Box::new([0u64; Self::WORDS]);
        let mut length = 0;
        // SAFETY: `memory` is valid for a write of the size that is
        // passed, and `length` for a write.
        let read = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                memory.as_mut_ptr().cast(),
                u32::try_from(size_of::<[u64; Self::WORDS]>()).unwrap_or(0),
                &raw mut length,
            )
        };
        if read == 0 {
            return Err(failed("asking which account a process runs as"));
        }
        Ok(Self(memory))
    }

    /// The identifier of the account.
    fn sid(&self) -> PSID {
        // SAFETY: `of` only returns memory Windows wrote this structure
        // to, and the memory is aligned for it.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    /// Whether two tokens are of the same account.
    fn is(&self, other: &Self) -> bool {
        // SAFETY: both identifiers were written by Windows into memory
        // that lives as long as `self` and `other`.
        unsafe { EqualSid(self.sid(), other.sid()) != 0 }
    }
}

/// Where Windows is installed.
fn windows_directory() -> Result<PathBuf, OpenError> {
    let mut buffer = [0u16; 260];
    // SAFETY: the buffer is valid for the length that is passed.
    let length = unsafe { GetSystemWindowsDirectoryW(buffer.as_mut_ptr(), 260) };
    match buffer.get(..length as usize) {
        Some(path) if length > 0 => Ok(PathBuf::from(std::ffi::OsString::from_wide(path))),
        _ => Err(failed("asking where Windows is installed")),
    }
}

/// A list of attributes for a new process, cleared when it is dropped.
struct Attributes {
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    /// What the list is kept in. Whole pointers, so that it is aligned the
    /// way a list must be.
    _memory: Vec<usize>,
}

impl Attributes {
    /// A list with room for one attribute.
    fn new() -> Result<Self, OpenError> {
        const DOING: &str = "preparing to start a program";

        let mut size = 0;
        // SAFETY: with no list given, only the size one needs is written,
        // and `size` is valid for that write.
        let _ = unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &raw mut size) };
        if size == 0 {
            return Err(failed(DOING));
        }
        let mut memory = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list: LPPROC_THREAD_ATTRIBUTE_LIST = memory.as_mut_ptr().cast();
        // SAFETY: `memory` is at least `size` bytes and aligned for
        // pointers, and it is not moved or freed before the list is.
        if unsafe { InitializeProcThreadAttributeList(list, 1, 0, &raw mut size) } == 0 {
            return Err(failed(DOING));
        }
        Ok(Self {
            list,
            _memory: memory,
        })
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was initialised in `new` and is cleared once.
        unsafe { DeleteProcThreadAttributeList(self.list) };
    }
}

/// Text of a path with a zero at the end; `None` if there is a zero in it
/// already.
fn wide_path(path: &Path) -> Option<Vec<u16>> {
    let text: Vec<u16> = path.as_os_str().encode_wide().collect();
    (!text.contains(&0)).then(|| text.into_iter().chain([0]).collect())
}

/// Starts `program` with one `argument` as a child of `parent`, with the
/// rights `parent` has, in `directory`, and returns the new process.
///
/// The directory is named so that nothing depends on where corelane was
/// started from. The environment is corelane's own, which is that of the
/// same account: [`shell`] sees to that.
fn start_under(
    parent: &OwnedHandle,
    program: &Path,
    argument: &OsStr,
    directory: &Path,
) -> Result<OwnedHandle, OpenError> {
    const DOING: &str = "starting a program";

    let application = wide_path(program).ok_or(OpenError::Path)?;
    let directory = wide_path(directory).ok_or(OpenError::Path)?;
    let mut line = command_line(program.as_os_str(), argument).map_err(|_| OpenError::Path)?;

    // Declared before the list, which keeps a pointer to it.
    let parent: HANDLE = parent.as_raw_handle();
    let attributes = Attributes::new()?;
    // SAFETY: the list is initialised and has room for this attribute; the
    // value is a handle that stays open, at an address that stays valid,
    // until the list is cleared at the end of this function.
    let updated = unsafe {
        UpdateProcThreadAttribute(
            attributes.list,
            0,
            PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
            (&raw const parent).cast(),
            size_of::<HANDLE>(),
            null_mut(),
            null(),
        )
    };
    if updated == 0 {
        return Err(failed(DOING));
    }

    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = u32::try_from(size_of::<STARTUPINFOEXW>()).unwrap_or(0);
    startup.lpAttributeList = attributes.list;
    let mut started = PROCESS_INFORMATION::default();
    // SAFETY: the application name, the command line and the directory end
    // with a zero, and the command line may be written to; the startup
    // information is the extended kind, which the flags say, and its list
    // is initialised; `started` is valid for a write. No handles are
    // passed on.
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW,
            null(),
            directory.as_ptr(),
            (&raw const startup).cast::<STARTUPINFOW>(),
            &raw mut started,
        )
    };
    if created == 0 {
        return Err(failed(DOING));
    }
    // SAFETY: the handle was just opened for this process and nothing else
    // owns it.
    let _thread = unsafe { OwnedHandle::from_raw_handle(started.hThread) };
    // SAFETY: as above.
    let process = unsafe { OwnedHandle::from_raw_handle(started.hProcess) };
    Ok(process)
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    use corelane_core::process::System;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessId, TerminateProcess, WaitForSingleObject,
    };

    use super::*;

    fn windows() -> PathBuf {
        windows_directory().unwrap()
    }

    fn system32(program: &str) -> PathBuf {
        windows().join("System32").join(program)
    }

    /// A process, with the right to start processes under it.
    fn process(pid: u32) -> OwnedHandle {
        // SAFETY: the call takes no pointers.
        let handle = unsafe { OpenProcess(PROCESS_CREATE_PROCESS, 0, pid) };
        assert!(!handle.is_null());
        // SAFETY: the handle was just opened and nothing else owns it.
        unsafe { OwnedHandle::from_raw_handle(handle) }
    }

    /// This process, as far as its token can be asked for.
    fn this_process() -> HANDLE {
        // SAFETY: the call takes no arguments.
        unsafe { GetCurrentProcess() }
    }

    /// Waits for a process to end and returns its exit code.
    fn exit_code(process: &OwnedHandle) -> u32 {
        let handle = process.as_raw_handle();
        // SAFETY: the handle is open.
        let waited = unsafe { WaitForSingleObject(handle, 30_000) };
        assert_eq!(waited, WAIT_OBJECT_0);
        let mut code = 0;
        // SAFETY: the handle is open and `code` is valid for a write.
        let read = unsafe { GetExitCodeProcess(handle, &raw mut code) };
        assert_ne!(read, 0);
        code
    }

    #[test]
    fn windows_says_where_it_is_installed() {
        assert!(windows().is_absolute());
        assert!(windows().join("explorer.exe").is_file());
    }

    #[test]
    fn a_program_is_started_under_the_parent_that_was_named() {
        // Something that stays until it is told to go: it waits for input
        // that never comes.
        let mut parent = Command::new(system32("cmd.exe"))
            .args(["/c", "pause"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let handle = process(parent.id());

        // Something that stays a few seconds, so that it can be looked at.
        let child = start_under(
            &handle,
            &system32("ping.exe"),
            OsStr::new("127.0.0.1"),
            &windows(),
        )
        .unwrap();
        // SAFETY: the handle is open.
        let pid = unsafe { GetProcessId(child.as_raw_handle()) };
        let details = System.details(pid).unwrap();
        // SAFETY: the handle is open.
        unsafe { TerminateProcess(child.as_raw_handle(), 1) };
        parent.kill().unwrap();
        parent.wait().unwrap();

        assert_eq!(details.parent, Some(parent.id()));
        assert!(
            details
                .image
                .is_some_and(|image| image.to_lowercase().ends_with(r"\ping.exe"))
        );
    }

    #[test]
    fn an_argument_with_spaces_reaches_the_program_as_one() {
        let folder =
            std::env::temp_dir().join(format!("corelane tray test {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("it is here.txt"), "").unwrap();
        let this = process(std::process::id());
        // `where` looks in a folder for a name when it is given both with
        // a colon between them, and says by its exit code what came of it:
        // 0 for found, 1 for not found, 2 for a request it cannot make
        // sense of. Taken apart at the spaces, this request is one of
        // those.
        let look_for = |name: &str| {
            let mut request = folder.clone().into_os_string();
            request.push(":");
            request.push(name);
            let child = start_under(&this, &system32("where.exe"), &request, &windows()).unwrap();
            exit_code(&child)
        };
        let found = look_for("it is here.txt");
        let missing = look_for("it is not here.txt");
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(found, 0);
        assert_eq!(missing, 1);
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        let this = process(std::process::id());
        let missing = system32("corelane-no-such-program.exe");
        assert_eq!(
            start_under(&this, &missing, OsStr::new("x"), &windows()).unwrap_err(),
            OpenError::Os {
                doing: "starting a program",
                code: 2
            }
        );
        assert_eq!(
            start_under(
                &this,
                &system32("where.exe"),
                OsStr::new("a\"b"),
                &windows()
            )
            .unwrap_err(),
            OpenError::Path
        );
    }

    #[test]
    fn a_process_is_of_its_own_account_wherever_the_answer_is_kept() {
        let ours = token_of(this_process()).unwrap();
        let again = token_of(this_process()).unwrap();
        assert!(User::of(&ours).unwrap().is(&User::of(&again).unwrap()));

        // The answer points into itself; moving it about must not matter.
        let moved = vec![User::of(&ours).unwrap(), User::of(&again).unwrap()];
        let moved: Vec<User> = moved.into_iter().rev().collect();
        assert!(moved[0].is(&moved[1]));
    }

    #[test]
    fn a_process_without_administrator_rights_is_fit_to_start_under() {
        if is_elevated(&token_of(this_process()).unwrap()).unwrap() {
            // The elevated test says what holds then.
            return;
        }
        assert_eq!(fit_as_parent(this_process()), Ok(()));
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_what_is_opened_for_the_person_has_no_administrator_rights() {
        let ours = token_of(this_process()).unwrap();
        assert!(
            is_elevated(&ours).unwrap(),
            "run this from an elevated terminal"
        );
        // A process with administrator rights is no parent for an editor.
        assert_eq!(fit_as_parent(this_process()), Err(OpenError::Elevated));

        let shell = shell().unwrap();
        let child = start_under(
            &shell,
            &system32("ping.exe"),
            OsStr::new("127.0.0.1"),
            &windows(),
        )
        .unwrap();
        let elevated = is_elevated(&token_of(child.as_raw_handle()).unwrap()).unwrap();
        let same_account = User::of(&token_of(child.as_raw_handle()).unwrap())
            .unwrap()
            .is(&User::of(&ours).unwrap());
        // SAFETY: the handle is open.
        let pid = unsafe { GetProcessId(child.as_raw_handle()) };
        let details = System.details(pid).unwrap();
        // SAFETY: the handle is open.
        unsafe { TerminateProcess(child.as_raw_handle(), 1) };

        assert!(!elevated, "the program got administrator rights");
        assert!(same_account, "the program runs as another account");
        assert_eq!(details.parent, Some(shell_id().unwrap()));
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_a_process_of_the_system_is_of_another_account() {
        // The program that signs people in runs as the system, in every
        // session.
        let winlogon = System
            .list()
            .unwrap()
            .into_iter()
            .find(|pid| {
                System.details(*pid).is_ok_and(|details| {
                    details
                        .image
                        .is_some_and(|image| image.to_lowercase().ends_with(r"\winlogon.exe"))
                })
            })
            .expect("winlogon is running");
        // SAFETY: the call takes no pointers.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, winlogon) };
        assert!(!handle.is_null());
        // SAFETY: the handle was just opened and nothing else owns it.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };

        let theirs = token_of(handle.as_raw_handle()).unwrap();
        let ours = token_of(this_process()).unwrap();
        assert!(!User::of(&theirs).unwrap().is(&User::of(&ours).unwrap()));
        // It has administrator rights as well, which is found out first.
        assert_eq!(
            fit_as_parent(handle.as_raw_handle()),
            Err(OpenError::Elevated)
        );
    }

    #[test]
    fn errors_say_what_went_wrong() {
        assert_eq!(
            OpenError::NoShell.to_string(),
            "there is no desktop to open it on"
        );
        assert_eq!(
            OpenError::Elevated.to_string(),
            "the desktop itself runs with administrator rights, and an editor started from it \
             would too"
        );
        assert_eq!(
            OpenError::OtherAccount.to_string(),
            "the desktop belongs to another account than corelane runs as"
        );
        assert_eq!(
            OpenError::Os {
                doing: "starting a program",
                code: 5
            }
            .to_string(),
            "starting a program failed (error 5)"
        );
    }
}

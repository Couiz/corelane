//! Starting a program without the administrator rights corelane has.
//!
//! What a person opens from the menu, an editor for their configuration,
//! must not run with corelane's rights: it would be a program of their own
//! choosing, with their own add-ons, writing files as an administrator.
//! Windows gives a new process the rights of its parent, and lets an
//! administrator say who the parent is. So the desktop shell is named as
//! the parent, which runs as the person and with no more than their rights.

use std::ffi::OsStr;
use std::fmt;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{GetLastError, HANDLE};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess,
    PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS, PROCESS_INFORMATION,
    STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

use crate::wide::command_line;

/// Why a file could not be opened for the person.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OpenError {
    /// There is no desktop shell to start a program under.
    NoShell,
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
    // Windows Explorer, given a file, opens it the way a double click does.
    let explorer = windows_directory()?.join("explorer.exe");
    start_under(&shell, &explorer, file.as_os_str()).map(drop)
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
/// under it.
fn shell() -> Result<OwnedHandle, OpenError> {
    let pid = shell_id()?;
    // SAFETY: the call takes no pointers.
    let process = unsafe { OpenProcess(PROCESS_CREATE_PROCESS, 0, pid) };
    if process.is_null() {
        return Err(failed("opening the desktop shell"));
    }
    // SAFETY: the handle was just opened and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(process) })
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

/// Starts `program` with one `argument` as a child of `parent`, with the
/// rights `parent` has, and returns the new process.
fn start_under(
    parent: &OwnedHandle,
    program: &Path,
    argument: &OsStr,
) -> Result<OwnedHandle, OpenError> {
    const DOING: &str = "starting a program";

    let application: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
    if application[..application.len() - 1].contains(&0) {
        return Err(OpenError::Path);
    }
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
    // SAFETY: the application name and the command line end with a zero,
    // and the command line may be written to; the startup information is
    // the extended kind, which the flags say, and its list is initialised;
    // `started` is valid for a write. No handles are passed on.
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW,
            null(),
            null(),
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

    fn system32(program: &str) -> PathBuf {
        windows_directory().unwrap().join("System32").join(program)
    }

    /// A process, with the right to start processes under it.
    fn process(pid: u32) -> OwnedHandle {
        // SAFETY: the call takes no pointers.
        let handle = unsafe { OpenProcess(PROCESS_CREATE_PROCESS, 0, pid) };
        assert!(!handle.is_null());
        // SAFETY: the handle was just opened and nothing else owns it.
        unsafe { OwnedHandle::from_raw_handle(handle) }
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
        let windows = windows_directory().unwrap();
        assert!(windows.is_absolute());
        assert!(windows.join("explorer.exe").is_file());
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
        let child = start_under(&handle, &system32("ping.exe"), OsStr::new("127.0.0.1")).unwrap();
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
    fn the_argument_reaches_the_program_as_one() {
        let this = process(std::process::id());
        // `where` finds the first and not the second, and says which by
        // its exit code. A path with a space in it would be two arguments
        // if it were not quoted.
        let found = start_under(&this, &system32("where.exe"), OsStr::new("cmd.exe")).unwrap();
        assert_eq!(exit_code(&found), 0);
        let missing = start_under(
            &this,
            &system32("where.exe"),
            OsStr::new("no such program.exe"),
        )
        .unwrap();
        assert_eq!(exit_code(&missing), 1);
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        let this = process(std::process::id());
        let missing = system32("corelane-no-such-program.exe");
        assert_eq!(
            start_under(&this, &missing, OsStr::new("x")).unwrap_err(),
            OpenError::Os {
                doing: "starting a program",
                code: 2
            }
        );
        assert_eq!(
            start_under(&this, &system32("where.exe"), OsStr::new("a\"b")).unwrap_err(),
            OpenError::Path
        );
    }

    /// Whether a process runs with administrator rights in use.
    fn is_elevated(process: HANDLE) -> bool {
        use windows_sys::Win32::Security::{
            GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
        };
        use windows_sys::Win32::System::Threading::OpenProcessToken;

        let mut token = null_mut();
        // SAFETY: the process handle is open and `token` is valid for a
        // write.
        let opened = unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) };
        assert_ne!(opened, 0);
        // SAFETY: the handle was just opened and nothing else owns it.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut elevation = TOKEN_ELEVATION::default();
        let mut length = 0;
        // SAFETY: `elevation` is valid for a write of its own size, which
        // is the size that is passed, and `length` for a write.
        let read = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenElevation,
                (&raw mut elevation).cast(),
                u32::try_from(size_of::<TOKEN_ELEVATION>()).unwrap(),
                &raw mut length,
            )
        };
        assert_ne!(read, 0);
        elevation.TokenIsElevated != 0
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_what_is_opened_for_the_person_has_no_administrator_rights() {
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        // SAFETY: the call takes no arguments.
        let this = unsafe { GetCurrentProcess() };
        assert!(is_elevated(this), "run this from an elevated terminal");

        let shell = shell().unwrap();
        let child = start_under(&shell, &system32("ping.exe"), OsStr::new("127.0.0.1")).unwrap();
        let elevated = is_elevated(child.as_raw_handle());
        // SAFETY: the handle is open.
        let pid = unsafe { GetProcessId(child.as_raw_handle()) };
        let details = System.details(pid).unwrap();
        // SAFETY: the handle is open.
        unsafe { TerminateProcess(child.as_raw_handle(), 1) };

        assert!(!elevated, "the program got administrator rights");
        assert_eq!(details.parent, Some(shell_id().unwrap()));
    }

    #[test]
    fn errors_say_what_went_wrong() {
        assert_eq!(
            OpenError::NoShell.to_string(),
            "there is no desktop to open it on"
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

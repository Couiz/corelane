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
//! for granted: a shell that runs with administrator rights, or is
//! trusted with more than a person's programs are, or runs as another
//! account than corelane, is not used, and nothing is opened.

use std::ffi::OsStr;
use std::fmt;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{GetLastError, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Security::{
    EqualSid, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, PSID,
    SID_AND_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TokenElevation,
    TokenIntegrityLevel, TokenUser,
};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetCurrentProcess, GetExitCodeProcess, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, OpenProcessToken,
    PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOEXW, STARTUPINFOW, UpdateProcThreadAttribute,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

use crate::wide::command_line;

/// Why a file could not be opened for the person.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OpenError {
    /// There is no desktop shell to start a program under.
    NoShell,
    /// The desktop shell runs with administrator rights, or is trusted
    /// with more than a person's programs are, so what is started under
    /// it would be too.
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
                "the desktop itself runs with more rights than your programs have, and an \
                 editor started from it would too",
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
    start_under(&shell, &explorer, &[file.as_os_str()], &windows).map(drop)
}

/// How long [`corelane`] waits for the program to end.
const PATIENCE: u32 = 10_000;

/// Runs the `corelane.exe` beside this program with these arguments, as the
/// person and without administrator rights, and waits for it to end. Returns
/// whether it did what it was asked.
///
/// This is how something is written in the person's own folders, where a
/// program of theirs could put a link in the way.
pub(crate) fn corelane(arguments: &[&OsStr]) -> Result<bool, OpenError> {
    let program = std::env::current_exe().map_err(|error| OpenError::Os {
        doing: "asking where corelane is",
        code: error.raw_os_error().unwrap_or(0).cast_unsigned(),
    })?;
    run(&program.with_file_name("corelane.exe"), arguments)
}

fn run(program: &Path, arguments: &[&OsStr]) -> Result<bool, OpenError> {
    const DOING: &str = "waiting for a program to end";

    let process = start_under(&shell()?, program, arguments, &windows_directory()?)?;
    let handle = process.as_raw_handle();
    // SAFETY: the handle is open.
    match unsafe { WaitForSingleObject(handle, PATIENCE) } {
        WAIT_OBJECT_0 => {}
        WAIT_TIMEOUT => {
            return Err(OpenError::Os {
                doing: DOING,
                code: WAIT_TIMEOUT,
            });
        }
        _ => return Err(failed(DOING)),
    }
    let mut code = 0;
    // SAFETY: the handle is open and `code` is valid for a write.
    if unsafe { GetExitCodeProcess(handle, &raw mut code) } == 0 {
        return Err(failed(DOING));
    }
    Ok(code == 0)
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
    Standing::of(process.as_raw_handle())?.fit_as_parent()?;
    Ok(process)
}

/// How much Windows trusts an ordinary program of a person who is signed
/// in: the "medium" integrity level. More than this is what administrator
/// rights bring.
const ORDINARY_TRUST: u32 = 0x2000;

/// What matters about a process that is to be the parent of a program the
/// person chose.
#[derive(Debug, Clone, Copy)]
struct Standing {
    /// Whether it has administrator rights in use.
    elevated: bool,
    /// How much Windows trusts it: its integrity level.
    trust: u32,
    /// Whether it runs as the account corelane runs as.
    same_account: bool,
}

impl Standing {
    /// The standing of a process.
    fn of(process: HANDLE) -> Result<Self, OpenError> {
        let theirs = token_of(process)?;
        // SAFETY: the call takes no arguments; what it returns stands for
        // this process and need not be closed.
        let ours = token_of(unsafe { GetCurrentProcess() })?;
        let account =
            |token| Identifier::of(token, TokenUser, "asking which account a process runs as");
        Ok(Self {
            elevated: is_elevated(&theirs)?,
            trust: trust(&theirs)?,
            same_account: account(&theirs)?.is(&account(&ours)?),
        })
    }

    /// Whether what is started under such a process runs as the account
    /// corelane runs as, with the rights of an ordinary program and no
    /// more. Each of the three is asked for itself: a process can be
    /// trusted with more than an ordinary one without being marked as
    /// having administrator rights.
    fn fit_as_parent(self) -> Result<(), OpenError> {
        if self.elevated || self.trust > ORDINARY_TRUST {
            return Err(OpenError::Elevated);
        }
        if !self.same_account {
            return Err(OpenError::OtherAccount);
        }
        Ok(())
    }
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

/// How much Windows trusts a token: its integrity level, a number that is
/// larger the more it is trusted.
fn trust(token: &OwnedHandle) -> Result<u32, OpenError> {
    const DOING: &str = "asking how much a process is trusted";

    let label = Identifier::of(token, TokenIntegrityLevel, DOING)?;
    // The level is the last number of the identifier.
    // SAFETY: the identifier was written by Windows and lives as long as
    // `label`.
    let count = unsafe { GetSidSubAuthorityCount(label.sid()) };
    // SAFETY: the call returned a pointer into that identifier.
    let count = unsafe { count.read() };
    let Some(last) = u32::from(count).checked_sub(1) else {
        return Err(OpenError::Os {
            doing: DOING,
            code: 0,
        });
    };
    // SAFETY: as above, and `last` is the index of a number it has.
    let level = unsafe { GetSidSubAuthority(label.sid(), last) };
    // SAFETY: the call returned a pointer into the identifier, to that
    // number.
    Ok(unsafe { level.read() })
}

/// An identifier Windows gives for a token: of its account, or of how much
/// it is trusted.
///
/// Windows writes a small structure and, behind it, the identifier the
/// structure points to. It is kept where it was written, on the heap, so
/// that the pointer inside stays good wherever this value goes.
///
/// The memory is a `Vec`'s and not a `Box`'s for the sake of that
/// pointer. A `Box` stands for sole access to what it points to, and
/// claims it anew each time it is moved; under the aliasing model Rust
/// code is checked against (Stacked Borrows), a pointer into the memory
/// that was made before the move, as the one Windows wrote was, may not
/// be read through after it, though it works. A `Vec` makes no such
/// claim: it hands out the address of its memory, here and in
/// [`Identifier::sid`], without borrowing what is in it. Its length is
/// never changed, so the memory is never moved.
struct Identifier(Vec<u64>);

impl Identifier {
    /// Enough for the structure and the longest identifier there can be,
    /// in units that are aligned the way the structure must be.
    const WORDS: usize = 16;

    /// Asks for one of the kinds of information that begin with an
    /// identifier and what goes with it.
    fn of(
        token: &OwnedHandle,
        kind: TOKEN_INFORMATION_CLASS,
        doing: &'static str,
    ) -> Result<Self, OpenError> {
        let mut memory = vec![0u64; Self::WORDS];
        // Measured before the address is taken: nothing borrows the
        // memory between that and Windows writing to it.
        let size = u32::try_from(size_of_val(memory.as_slice())).unwrap_or(0);
        let mut length = 0;
        // SAFETY: `memory` is valid for a write of the size that is
        // passed, and `length` for a write.
        let read = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                kind,
                memory.as_mut_ptr().cast(),
                size,
                &raw mut length,
            )
        };
        if read == 0 {
            return Err(failed(doing));
        }
        Ok(Self(memory))
    }

    /// The identifier itself.
    fn sid(&self) -> PSID {
        // SAFETY: `of` only returns memory Windows wrote such a structure
        // to, and the memory is aligned for it.
        unsafe { (*self.0.as_ptr().cast::<SID_AND_ATTRIBUTES>()).Sid }
    }

    /// Whether two identifiers are the same.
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

/// Starts `program` with `arguments` as a child of `parent`, with the
/// rights `parent` has, in `directory`, and returns the new process.
///
/// The directory is named so that nothing depends on where corelane was
/// started from. The environment is corelane's own, which is that of the
/// same account: [`shell`] sees to that.
fn start_under(
    parent: &OwnedHandle,
    program: &Path,
    arguments: &[&OsStr],
    directory: &Path,
) -> Result<OwnedHandle, OpenError> {
    const DOING: &str = "starting a program";

    let application = wide_path(program).ok_or(OpenError::Path)?;
    let directory = wide_path(directory).ok_or(OpenError::Path)?;
    let mut line = command_line(program.as_os_str(), arguments).map_err(|_| OpenError::Path)?;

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

    use corelane_core::process::{Image, System};
    use windows_sys::Win32::System::Threading::{GetProcessId, TerminateProcess};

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

    /// A process that was started for a test. It is ended when the test
    /// is over, however the test ends.
    struct Started(OwnedHandle);

    impl Started {
        fn id(&self) -> u32 {
            // SAFETY: the handle is open.
            unsafe { GetProcessId(self.0.as_raw_handle()) }
        }

        /// Waits for it to end and returns its exit code.
        fn exit_code(&self) -> u32 {
            let handle = self.0.as_raw_handle();
            // SAFETY: the handle is open.
            let waited = unsafe { WaitForSingleObject(handle, 30_000) };
            assert_eq!(waited, WAIT_OBJECT_0, "the program did not end");
            let mut code = 0;
            // SAFETY: the handle is open and `code` is valid for a write.
            let read = unsafe { GetExitCodeProcess(handle, &raw mut code) };
            assert_ne!(read, 0);
            code
        }
    }

    impl Drop for Started {
        fn drop(&mut self) {
            // SAFETY: the handle is open. Ending a process that has ended
            // already fails and does no harm.
            unsafe { TerminateProcess(self.0.as_raw_handle(), 1) };
            // Ending takes a moment, and what the test made is removed
            // after this.
            // SAFETY: the handle is open.
            unsafe { WaitForSingleObject(self.0.as_raw_handle(), 5_000) };
        }
    }

    /// A folder for a test, removed when the test is over.
    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn standing(elevated: bool, trust: u32, same_account: bool) -> Standing {
        Standing {
            elevated,
            trust,
            same_account,
        }
    }

    #[test]
    fn windows_says_where_it_is_installed() {
        assert!(windows().is_absolute());
        assert!(windows().join("explorer.exe").is_file());
    }

    #[test]
    fn a_program_is_started_under_the_parent_that_was_named() {
        /// Ends the parent when the test is over.
        struct Parent(std::process::Child);

        impl Drop for Parent {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        // Something that stays until it is told to go: it waits for input
        // that never comes.
        let parent = Parent(
            Command::new(system32("cmd.exe"))
                .args(["/c", "pause"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let handle = process(parent.0.id());

        // Something that stays a few seconds, so that it can be looked at.
        let child = Started(
            start_under(
                &handle,
                &system32("ping.exe"),
                &[OsStr::new("127.0.0.1")],
                &windows(),
            )
            .unwrap(),
        );
        let details = System.details(child.id()).unwrap();

        assert_eq!(details.parent, Some(parent.0.id()));
        assert!(matches!(
            details.image,
            Some(Image::Path(path)) if path.to_lowercase().ends_with(r"\ping.exe")
        ));
    }

    #[test]
    fn an_argument_with_spaces_reaches_the_program_as_one() {
        let folder =
            Folder(std::env::temp_dir().join(format!("corelane tray test {}", std::process::id())));
        std::fs::create_dir_all(&folder.0).unwrap();
        std::fs::write(folder.0.join("it is here.txt"), "").unwrap();
        let this = process(std::process::id());
        // `where` looks in a folder for a name when it is given both with
        // a colon between them, and says by its exit code what came of it:
        // 0 for found, 1 for not found, 2 for a request it cannot make
        // sense of. Taken apart at the spaces, this request is one of
        // those.
        let look_for = |name: &str| {
            let mut request = folder.0.clone().into_os_string();
            request.push(":");
            request.push(name);
            Started(start_under(&this, &system32("where.exe"), &[&request], &windows()).unwrap())
                .exit_code()
        };

        assert_eq!(look_for("it is here.txt"), 0);
        assert_eq!(look_for("it is not here.txt"), 1);
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        let this = process(std::process::id());
        let missing = system32("corelane-no-such-program.exe");
        assert_eq!(
            start_under(&this, &missing, &[OsStr::new("x")], &windows()).unwrap_err(),
            OpenError::Os {
                doing: "starting a program",
                code: 2
            }
        );
        assert_eq!(
            start_under(
                &this,
                &system32("where.exe"),
                &[OsStr::new("a\"b")],
                &windows()
            )
            .unwrap_err(),
            OpenError::Path
        );
    }

    #[test]
    fn only_an_ordinary_process_of_the_same_account_is_fit_to_start_under() {
        const HIGH: u32 = 0x3000;
        const LOW: u32 = 0x1000;

        assert_eq!(
            standing(false, ORDINARY_TRUST, true).fit_as_parent(),
            Ok(())
        );
        // Trusted with less is no harm.
        assert_eq!(standing(false, LOW, true).fit_as_parent(), Ok(()));

        // Administrator rights in use, however the trust is put.
        assert_eq!(
            standing(true, ORDINARY_TRUST, true).fit_as_parent(),
            Err(OpenError::Elevated)
        );
        // Trusted with more, without being marked as having the rights.
        assert_eq!(
            standing(false, HIGH, true).fit_as_parent(),
            Err(OpenError::Elevated)
        );
        assert_eq!(
            standing(false, ORDINARY_TRUST + 0x100, true).fit_as_parent(),
            Err(OpenError::Elevated)
        );
        // Someone else's.
        assert_eq!(
            standing(false, ORDINARY_TRUST, false).fit_as_parent(),
            Err(OpenError::OtherAccount)
        );
        // Rights are looked at first: they are the greater danger.
        assert_eq!(
            standing(true, HIGH, false).fit_as_parent(),
            Err(OpenError::Elevated)
        );
    }

    #[test]
    fn a_process_is_of_its_own_account_wherever_the_answer_is_kept() {
        let ours = token_of(this_process()).unwrap();
        let account = || Identifier::of(&ours, TokenUser, "testing").unwrap();
        assert!(account().is(&account()));

        // The answer points into itself; moving it about must not matter.
        let moved: Vec<Identifier> = vec![account(), account()].into_iter().rev().collect();
        assert!(moved[0].is(&moved[1]));
    }

    #[test]
    fn this_process_stands_as_windows_says() {
        let standing = Standing::of(this_process()).unwrap();
        assert!(standing.same_account);
        // Whatever this process runs with, it is fit exactly when it has
        // neither the rights nor the trust; the two are not the same
        // thing, and are not taken to go together.
        let ordinary = !standing.elevated && standing.trust <= ORDINARY_TRUST;
        assert_eq!(standing.fit_as_parent().is_ok(), ordinary, "{standing:?}");
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_what_is_opened_for_the_person_has_no_administrator_rights() {
        let ours = Standing::of(this_process()).unwrap();
        assert!(ours.elevated, "run this from an elevated terminal");
        assert!(ours.trust > ORDINARY_TRUST);
        // A process with administrator rights is no parent for an editor.
        assert_eq!(ours.fit_as_parent(), Err(OpenError::Elevated));

        let shell = shell().unwrap();
        let child = Started(
            start_under(
                &shell,
                &system32("ping.exe"),
                &[OsStr::new("127.0.0.1")],
                &windows(),
            )
            .unwrap(),
        );
        let theirs = Standing::of(child.0.as_raw_handle()).unwrap();
        let details = System.details(child.id()).unwrap();

        assert!(!theirs.elevated, "the program got administrator rights");
        assert!(theirs.trust <= ORDINARY_TRUST, "{:#x}", theirs.trust);
        assert!(theirs.same_account, "the program runs as another account");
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
                    matches!(
                        details.image,
                        Some(Image::Path(path)) if path.to_lowercase().ends_with(r"\winlogon.exe")
                    )
                })
            })
            .expect("winlogon is running");
        // SAFETY: the call takes no pointers.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, winlogon) };
        assert!(!handle.is_null());
        // SAFETY: the handle was just opened and nothing else owns it.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };

        let theirs = Standing::of(handle.as_raw_handle()).unwrap();
        assert!(!theirs.same_account);
        assert!(theirs.trust > ORDINARY_TRUST);
        assert_eq!(theirs.fit_as_parent(), Err(OpenError::Elevated));
    }

    #[test]
    #[ignore = "needs a desktop that has no administrator rights"]
    fn a_program_that_is_run_says_whether_it_did_what_it_was_asked() {
        let find = |name: &str| run(&system32("where.exe"), &["/q", name].map(OsStr::new));
        assert_eq!(find("cmd.exe"), Ok(true));
        assert_eq!(find("corelane-no-such-program.exe"), Ok(false));
        assert!(run(&system32("corelane-no-such-program.exe"), &[]).is_err());
    }

    #[test]
    fn errors_say_what_went_wrong() {
        assert_eq!(
            OpenError::NoShell.to_string(),
            "there is no desktop to open it on"
        );
        assert_eq!(
            OpenError::Elevated.to_string(),
            "the desktop itself runs with more rights than your programs have, and an editor \
             started from it would too"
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

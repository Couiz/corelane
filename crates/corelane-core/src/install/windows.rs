//! Installing and removing corelane on Windows.
//!
//! The folder is created together with its protection, and judged before
//! anything is put in it and again once everything is: the task that is
//! registered last runs what is in it with administrator rights, without
//! asking. Task Scheduler is told through `schtasks.exe`, started from
//! the Windows directory by its full path, and reads the task from a file
//! in the data directory, which only administrators can write to.

use std::ffi::{OsStr, OsString, c_void};
use std::fs::{self, File};
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND,
    ERROR_SHARING_VIOLATION, GetLastError, LocalFree,
};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, MOVEFILE_DELAY_UNTIL_REBOOT,
    MoveFileExW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::FOLDERID_ProgramFiles;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, PostMessageW, WM_CLOSE};

use super::{
    FOLDER_PROTECTION, Folder, InstallError, Kept, Left, PROGRAMS, Removal, Removed, TASK, TRAY,
    TRAY_WINDOW_CLASS, TRAY_WINDOW_TITLE, WhyLeft, remove, task,
};
use crate::apply::{Applier, Release};
use crate::datadir::{
    DataDir, Unprotected, inspect, is_administrator, judge_readable, judge_readable_directory, make,
};
use crate::journal::{Journal, JournalError, Record, Reserved};
use crate::logfile::LogFile;
use crate::paths::known_folder;
use crate::process::System;

// What is installed is two programs and nothing else. One that needed the
// C runtime beside it would look for it along the search path when Windows
// starts it, with administrator rights, and find whatever anyone put
// there. So a corelane that can install itself is one that has the runtime
// built in, which `.cargo/config.toml` sees to.
#[cfg(target_env = "msvc")]
const _: () = assert!(
    cfg!(target_feature = "crt-static"),
    "corelane must be built with the C runtime linked in: see .cargo/config.toml"
);

/// Name of the folder for the programs, among the machine's programs.
const FOLDER: &str = "corelane";

/// How long corelane is given to stop when it is asked to.
const LEAVING: Duration = Duration::from_secs(15);

/// How long corelane is given to show that it has started.
const STARTING: Duration = Duration::from_secs(10);

/// What came of installing.
#[derive(Debug)]
pub struct Installed {
    /// Where the programs are now.
    pub folder: PathBuf,
    /// Whether corelane was started and is seen to be running. It starts
    /// by itself at the next sign-in either way.
    pub started: bool,
}

/// How much of the programs is in their folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Programs {
    /// All of them.
    All,
    /// Some and not others.
    Part,
    /// None, or there is no such folder.
    Missing,
}

/// What is there of an installation, as far as this process can tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installation {
    /// The folder the programs belong in.
    pub folder: PathBuf,
    /// How much of the programs is there; `None` when that could not be
    /// told.
    pub programs: Option<Programs>,
    /// Whether Windows keeps a task by corelane's name: a file where Task
    /// Scheduler keeps its tasks. `None` when that could not be told.
    /// That there is one does not say what the task starts, that it is
    /// enabled, or which account it is for; that there is none does not
    /// say that nothing starts corelane.
    pub task: Option<bool>,
}

/// Looks for an installation without changing or holding anything.
/// `None` when Windows will not say where programs are installed.
#[must_use]
pub fn installation() -> Option<Installation> {
    let place = Place::usual().ok()?;
    let task = task_file(&place.task)
        .ok()
        .and_then(|file| is_a_task(&file).ok());
    Some(Installation {
        programs: programs_in(&place.folder),
        folder: place.folder,
        task,
    })
}

/// How much of the programs is in `folder`; `None` when it could not be
/// told.
fn programs_in(folder: &Path) -> Option<Programs> {
    match inspect(folder) {
        Err(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => return Some(Programs::Missing),
        Err(_) => return None,
        // A link by the folder's name leads somewhere this does not go,
        // and what is there is not looked at.
        Ok((attributes, _)) if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 => return None,
        // A file by the folder's name holds no programs.
        Ok((attributes, _)) if attributes & FILE_ATTRIBUTE_DIRECTORY == 0 => {
            return Some(Programs::Missing);
        }
        Ok(_) => {}
    }
    let mut found = 0;
    for name in PROGRAMS {
        // A folder by a program's name is not the program.
        match fs::symlink_metadata(folder.join(name)) {
            Ok(metadata) if metadata.is_file() => found += 1,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(match found {
        0 => Programs::Missing,
        count if count == PROGRAMS.len() => Programs::All,
        _ => Programs::Part,
    })
}

/// Where corelane is installed, and under which name Windows starts it.
struct Place {
    folder: PathBuf,
    task: String,
    /// Whether this is the installation in use, whose corelane is to be
    /// stopped, kept from starting meanwhile, and started. Not so in
    /// tests.
    live: bool,
}

impl Place {
    fn usual() -> Result<Self, InstallError> {
        let programs = known_folder(&FOLDERID_ProgramFiles).map_err(|code| InstallError::Os {
            doing: "finding the folder for programs",
            code,
        })?;
        Ok(Self {
            folder: programs.join(FOLDER),
            task: TASK.to_owned(),
            live: true,
        })
    }
}

/// Installs the programs that are next to this one, and has Windows start
/// corelane whenever the account that runs this signs in.
///
/// # Errors
///
/// Returns an [`InstallError`] when this process has no administrator
/// rights, when a program is missing, when corelane is running and does
/// not stop, when the folder or something in it cannot be trusted, or when
/// a step fails. corelane is stopped first; nothing of the installation
/// is changed before the rest is known to be in order. What was done when
/// a later step fails stays done; installing again finishes it, and
/// [`uninstall`] undoes it.
pub fn install() -> Result<Installed, InstallError> {
    let this = std::env::current_exe().map_err(|error| InstallError::Io {
        doing: "finding",
        path: PathBuf::from("this program"),
        error,
    })?;
    let source = this.parent().unwrap_or(&this).to_owned();
    install_at(&Place::usual()?, &source)
}

/// Removes what [`install`] put in place: the task, the programs, and
/// the data directory unless it still holds something worth keeping.
///
/// The task goes first, whatever is found afterwards. Changes that are
/// still on record are put back before anything else is removed. What
/// stays, and why, is in what is returned: programs in a folder that
/// cannot be trusted, and the programs and the record when a change
/// could not be put back.
///
/// # Errors
///
/// Returns an [`InstallError`] when this process has no administrator
/// rights, when the task cannot be removed, when corelane is running and
/// does not stop, or when a step fails. Nothing is changed without
/// administrator rights or while the task cannot be removed; an error
/// after that is an [`InstallError::TaskGone`] if there was a task.
pub fn uninstall() -> Result<Removed, InstallError> {
    uninstall_at(&Place::usual()?)
}

fn io(doing: &'static str, path: &Path) -> impl FnOnce(io::Error) -> InstallError {
    let path = path.to_owned();
    move |error| InstallError::Io { doing, path, error }
}

fn install_at(place: &Place, source: &Path) -> Result<Installed, InstallError> {
    if !is_administrator() {
        return Err(InstallError::NeedsAdministrator);
    }
    for name in PROGRAMS {
        let program = source.join(name);
        if !program.is_file() {
            return Err(InstallError::Missing(program));
        }
    }
    let data = DataDir::open()?;
    let quiet = quieten(place, &data)?;

    make(&place.folder, FOLDER_PROTECTION).map_err(|code| InstallError::Os {
        doing: "creating the folder for the programs",
        code,
    })?;
    // Whether it was created just now or was there before, the folder and
    // everything in it are judged before anything in it is touched:
    // writing to a file that others can change, or to a link, is what
    // they would be waiting for.
    check(&place.folder, true)?;
    check_contents(&place.folder)?;
    if !same_place(source, &place.folder) {
        for name in PROGRAMS {
            replace(&source.join(name), &place.folder.join(name))?;
        }
    }
    // And again, with what was just put there.
    check_contents(&place.folder)?;
    register(place, &data)?;

    // Only now may corelane start, and it is asked to.
    drop(quiet);
    let started = place.live && start(place);
    Ok(Installed {
        folder: place.folder.clone(),
        started,
    })
}

fn uninstall_at(place: &Place) -> Result<Removed, InstallError> {
    if !is_administrator() {
        return Err(InstallError::NeedsAdministrator);
    }
    remove(&mut Uninstall {
        place,
        data: None,
        quiet: None,
    })
}

/// What removing takes on Windows. The order is not decided here: see
/// [`remove`].
struct Uninstall<'p> {
    place: &'p Place,
    /// The data directory, once corelane is quiet, if there is one.
    data: Option<DataDir>,
    /// What keeps corelane from starting, from then on.
    quiet: Option<Quiet>,
}

impl Removal for Uninstall<'_> {
    fn disarm(&mut self) -> Result<bool, InstallError> {
        disarm(&self.place.task)
    }

    fn quieten(&mut self) -> Result<(), InstallError> {
        self.data = DataDir::find()?;
        if let Some(data) = &self.data {
            self.quiet = quieten(self.place, data)?;
        }
        Ok(())
    }

    fn folder(&mut self) -> Result<Folder, InstallError> {
        folder_found(&self.place.folder)
    }

    fn record(&mut self) -> Result<Record, InstallError> {
        match (&self.data, &self.quiet) {
            (Some(data), Some(quiet)) => quiet
                .journal
                .record()
                .map_err(|error| journal_error(error, data.path())),
            // No data directory, or one that is not this installation's
            // to look into, in a test.
            _ => Ok(Record::Empty),
        }
    }

    fn put_back(&mut self) -> Result<Option<Vec<Release>>, InstallError> {
        let (Some(data), Some(quiet)) = (&self.data, self.quiet.take()) else {
            return Ok(Some(Vec::new()));
        };
        let (journal, releases) = put_back(quiet.journal, data.path())?;
        // The log is held on to throughout.
        self.quiet = Some(Quiet { journal, ..quiet });
        Ok(releases)
    }

    fn remove_programs(&mut self, removed: &mut Removed) {
        remove_programs(&self.place.folder, removed);
    }

    fn remove_data(&mut self, removed: &mut Removed) {
        if let (Some(data), Some(quiet)) = (self.data.take(), self.quiet.take()) {
            remove_data(data, quiet, removed);
        }
    }

    fn keep_data(&mut self, why: Kept, removed: &mut Removed) {
        if let Some(data) = &self.data {
            removed.data_kept = Some((data.path().to_owned(), why));
        }
    }
}

/// Puts back what the journal in `dir` lists, the way `corelane reset`
/// does, and returns what came of each change: `None` if the journal
/// could not be read after all, and was set aside. With it comes the
/// journal, held again.
///
/// A journal can only be worked from by whoever opens it, and it cannot
/// be opened while it is held, so it is let go of before and after. A
/// corelane in the notification area cannot start in those moments: the
/// log it needs is held throughout. A `corelane run` could, and is then
/// found running, with nothing removed but the task.
fn put_back(
    journal: Reserved,
    dir: &Path,
) -> Result<(Reserved, Option<Vec<Release>>), InstallError> {
    let failed = |error| journal_error(error, dir);
    drop(journal);
    let (journal, problem) = Journal::open(dir).map_err(failed)?;
    let releases = if problem.is_some() {
        drop(journal);
        None
    } else {
        // Dropped, and the journal with it, at the end of the statement.
        Some(
            Applier::new(System, journal)
                .release_all()
                .map_err(failed)?,
        )
    };
    Ok((Journal::reserve(dir).map_err(failed)?, releases))
}

/// Removes the task Windows starts corelane by, and returns whether
/// there was one.
fn disarm(task: &str) -> Result<bool, InstallError> {
    const DOING: &str = "removing the task";
    let file = task_file(task)?;
    let registered = || is_a_task(&file).map_err(io("looking for", &file));
    if !registered()? {
        return Ok(false);
    }
    schtasks(
        DOING,
        &[
            OsStr::new("/Delete"),
            OsStr::new("/TN"),
            OsStr::new(task),
            OsStr::new("/F"),
        ],
    )?;
    if registered()? {
        return Err(InstallError::Scheduler {
            doing: DOING,
            said: "it is still there".to_owned(),
        });
    }
    Ok(true)
}

/// corelane kept from running: the two things a corelane needs before it
/// does anything are held, the log the one in the notification area
/// writes and the journal every corelane works from. Whoever starts
/// meanwhile finds them taken and gives up; nobody is left half started.
struct Quiet {
    journal: Reserved,
    /// Held, not written to.
    _log: LogFile,
}

/// Sees to it that no corelane is running, and that none starts: the one
/// in the notification area is asked to leave, and what a corelane needs
/// is held from then on. `None` where there is nothing to quieten, in a
/// test.
fn quieten(place: &Place, data: &DataDir) -> Result<Option<Quiet>, InstallError> {
    if !place.live {
        return Ok(None);
    }
    let log = take_log(data)?;
    match Journal::reserve(data.path()) {
        Ok(journal) => Ok(Some(Quiet { journal, _log: log })),
        // A `corelane run` in a terminal, which cannot be asked to leave.
        Err(JournalError::InUse) => Err(InstallError::StillRunning),
        Err(error) => Err(journal_error(error, data.path())),
    }
}

fn journal_error(error: JournalError, dir: &Path) -> InstallError {
    match error {
        JournalError::InUse => InstallError::StillRunning,
        JournalError::Full => InstallError::Os {
            doing: "reading the journal",
            code: 0,
        },
        JournalError::Io { doing, error } => InstallError::Io {
            doing,
            path: dir.to_owned(),
            error,
        },
    }
}

/// Whether two paths lead to the same folder.
fn same_place(one: &Path, other: &Path) -> bool {
    match (fs::canonicalize(one), fs::canonicalize(other)) {
        (Ok(one), Ok(other)) => one == other,
        _ => false,
    }
}

/// Whether `file`, which is where Task Scheduler keeps a task, is one:
/// `Ok(false)` only when Windows says that nothing is there, or that a
/// folder is. Task Scheduler keeps the tasks of a folder of tasks in a
/// folder of that name, which is no task, and cannot be removed as one.
/// That it could not be told is an error, not an answer.
fn is_a_task(file: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(file) {
        Ok(metadata) => Ok(metadata.is_file()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Looks at what is at `path` and says whether only administrators can
/// change it: the folder for the programs, or something in it. The outer
/// error is the code Windows gave when it could not be looked at.
fn judged(path: &Path, folder: bool) -> Result<Result<(), Unprotected>, u32> {
    let (attributes, protection) = inspect(path)?;
    // A link was looked at itself rather than followed, and is refused:
    // where it leads is up to whoever made it.
    Ok(if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        Err(Unprotected::Link)
    } else if folder && attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
        Err(Unprotected::NotADirectory)
    } else if folder {
        judge_readable_directory(&protection)
    } else {
        judge_readable(&protection)
    })
}

/// Refuses what could be changed by someone who is not an administrator:
/// the folder for the programs, or something in it.
fn check(path: &Path, folder: bool) -> Result<(), InstallError> {
    judged(path, folder)
        .map_err(|code| InstallError::Os {
            doing: "looking at what is installed",
            code,
        })?
        .map_err(|why| InstallError::Unprotected {
            path: path.to_owned(),
            why,
        })
}

/// Refuses a folder that holds something others could change. Folders in
/// it are judged like files and not looked into: corelane puts none there
/// and starts nothing from one.
fn check_contents(folder: &Path) -> Result<(), InstallError> {
    for entry in fs::read_dir(folder).map_err(io("listing", folder))? {
        let entry = entry.map_err(io("listing", folder))?;
        check(&entry.path(), false)?;
    }
    Ok(())
}

/// What the folder for the programs is found to be, for removing what
/// is in it. One that cannot be trusted is an answer, not an error: what
/// is in a folder others can change is not corelane's to remove, and
/// everything else is removed all the same.
fn folder_found(folder: &Path) -> Result<Folder, InstallError> {
    match judged(folder, true) {
        Ok(Ok(())) => Ok(Folder::Fit),
        Ok(Err(why)) => Ok(Folder::Unfit {
            path: folder.to_owned(),
            why,
        }),
        Err(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => Ok(Folder::Missing),
        Err(code) => Err(InstallError::Os {
            doing: "looking for the folder of the programs",
            code,
        }),
    }
}

/// Puts a copy of `from` in the place of `to`. The copy is made beside it
/// and moved over it, so that what is there is either the old program or
/// the new one, whole.
///
/// The copy is a new file, made here: nothing that is already there is
/// written into, and what Windows keeps beside the contents of a file,
/// such as the mark that it was downloaded, is not carried over.
fn replace(from: &Path, to: &Path) -> Result<(), InstallError> {
    let mut beside = to.as_os_str().to_owned();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    // What an installation that was cut short left. It was judged with
    // the rest of the folder, and is removed, not reused.
    match fs::remove_file(&beside) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(io("removing", &beside)(error));
        }
        _ => {}
    }
    let copied = (|| {
        let mut source = File::open(from).map_err(io("reading", from))?;
        // Fails if something is there after all.
        let mut copy = File::options()
            .write(true)
            .create_new(true)
            .open(&beside)
            .map_err(io("creating", &beside))?;
        io::copy(&mut source, &mut copy).map_err(io("copying to", &beside))?;
        copy.sync_all().map_err(io("writing", &beside))?;
        drop(copy);
        // Before it becomes the program: it must be as much out of reach
        // as the rest.
        check(&beside, false)?;
        fs::rename(&beside, to).map_err(io("replacing", to))
    })();
    if copied.is_err() {
        let _ = fs::remove_file(&beside);
    }
    copied
}

/// Has Windows start the program for the notification area when this
/// account signs in.
fn register(place: &Place, data: &DataDir) -> Result<(), InstallError> {
    const DOING: &str = "registering the task";
    let described = task(&place.folder.join(TRAY), &account()?).map_err(|_| InstallError::Os {
        doing: "describing the task",
        code: 0,
    })?;
    // In the data directory, where nobody else can put another file in
    // its place between writing it and its being read.
    let file = data.path().join("task.xml");
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(described.encode_utf16().flat_map(u16::to_le_bytes));
    fs::write(&file, bytes).map_err(io("writing", &file))?;
    let registered = schtasks(
        DOING,
        &[
            OsStr::new("/Create"),
            OsStr::new("/TN"),
            OsStr::new(&place.task),
            OsStr::new("/XML"),
            file.as_os_str(),
            OsStr::new("/F"),
        ],
    );
    let _ = fs::remove_file(&file);
    registered.map(drop)
}

/// Asks Task Scheduler to start corelane, and returns whether it is then
/// seen to be running.
fn start(place: &Place) -> bool {
    let asked = schtasks(
        "starting corelane",
        &[
            OsStr::new("/Run"),
            OsStr::new("/TN"),
            OsStr::new(&place.task),
        ],
    );
    if asked.is_err() {
        return false;
    }
    // That it was asked is not that it runs.
    let program = place.folder.join(TRAY);
    let deadline = Instant::now() + STARTING;
    loop {
        if runs(&program) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(200));
    }
}

/// Whether a process of the program at `path` is running. This only
/// looks: it takes nothing a corelane that is starting would need.
fn runs(path: &Path) -> bool {
    let Some(wanted) = path.to_str() else {
        return false;
    };
    System.list().is_ok_and(|processes| {
        processes.into_iter().any(|pid| {
            System.details(pid).is_ok_and(|details| {
                details
                    .image
                    .is_some_and(|image| image.eq_ignore_ascii_case(wanted))
            })
        })
    })
}

/// Where Task Scheduler keeps a task: a file of the task's name. Whether
/// that file is there is how a task is known to be registered, since
/// `schtasks.exe` answers every failure the same way, a task that is not
/// there included.
fn task_file(name: &str) -> Result<PathBuf, InstallError> {
    Ok(system_directory()?.join("Tasks").join(name))
}

/// Runs `schtasks.exe` and returns what it printed.
fn schtasks(doing: &'static str, arguments: &[&OsStr]) -> Result<String, InstallError> {
    let system = system_directory()?;
    let program = system.join("schtasks.exe");
    let output = Command::new(&program)
        .args(arguments)
        .current_dir(&system)
        .stdin(Stdio::null())
        .output()
        .map_err(io("starting", &program))?;
    let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
    said.push_str(&String::from_utf8_lossy(&output.stderr));
    // It goes into a message, on one line.
    let said: String = said
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|character| !character.is_control())
        .take(400)
        .collect();
    if output.status.success() {
        Ok(said)
    } else {
        Err(InstallError::Scheduler { doing, said })
    }
}

/// The folder Windows keeps its own programs in.
fn system_directory() -> Result<PathBuf, InstallError> {
    let mut buffer = [0u16; 260];
    // SAFETY: the buffer is valid for the length that is passed.
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), 260) };
    match buffer.get(..length as usize) {
        Some(path) if length > 0 => Ok(PathBuf::from(OsString::from_wide(path))),
        _ => Err(last_error("finding the Windows directory")),
    }
}

fn last_error(doing: &'static str) -> InstallError {
    InstallError::Os {
        doing,
        // SAFETY: reads the calling thread's last error code.
        code: unsafe { GetLastError() },
    }
}

/// The account this process runs as, as a security identifier in text.
fn account() -> Result<String, InstallError> {
    const DOING: &str = "reading which account this is";
    /// Memory that `LocalFree` gives back.
    struct Local(*mut u16);

    impl Drop for Local {
        fn drop(&mut self) {
            // SAFETY: the pointer is null or the one
            // `ConvertSidToStringSidW` set, which is released this way.
            unsafe { LocalFree(self.0.cast::<c_void>()) };
        }
    }

    // SAFETY: gives a pseudo handle that is always valid and never closed.
    let process = unsafe { GetCurrentProcess() };
    let mut token = null_mut();
    // SAFETY: the process handle is valid, and the last argument is where
    // the function leaves the handle it opened.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(last_error(DOING));
    }
    // SAFETY: the handle was just opened and nothing else owns it.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    // Room for the structure and the longest identifier there can be, in
    // units that are aligned the way the structure must be.
    let mut memory = [0u64; 16];
    let mut used = 0;
    // SAFETY: the buffer is as long as it is said to be, and `used` is
    // valid for a write.
    let read = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            memory.as_mut_ptr().cast(),
            u32::try_from(size_of_val(&memory)).unwrap_or(0),
            &raw mut used,
        )
    };
    if read == 0 {
        return Err(last_error(DOING));
    }
    // SAFETY: the call succeeded, so the buffer begins with this
    // structure, for which it is large enough and aligned.
    let identifier = unsafe { memory.as_ptr().cast::<TOKEN_USER>().read() }
        .User
        .Sid;
    let mut text = Local(null_mut());
    // SAFETY: the identifier points into `memory`, which is alive, and the
    // second argument is where the function leaves text it allocated.
    if unsafe { ConvertSidToStringSidW(identifier, &raw mut text.0) } == 0 || text.0.is_null() {
        return Err(last_error(DOING));
    }
    let mut length = 0;
    // SAFETY: on success the pointer is to text that ends with a zero, and
    // nothing past the zero is read.
    while unsafe { text.0.wrapping_add(length).read() } != 0 {
        length += 1;
    }
    // SAFETY: the text is `length` units long, as counted above, and
    // stays allocated until `text` is dropped.
    let units = unsafe { std::slice::from_raw_parts(text.0, length) };
    Ok(String::from_utf16_lossy(units))
}

/// Takes the log, which the corelane in the notification area has for as
/// long as it runs: if one runs, it is asked to leave, which puts back
/// everything it changed, and waited for.
///
/// The log is kept from then on, so there is no moment between finding
/// that none runs and keeping one from starting.
///
/// The window of the one that runs is found by its class, which any
/// program can give a window of its own. That costs such a program a
/// closed window and nothing else: whether corelane has left is told by
/// the log in the data directory, which only corelane can hold.
fn take_log(data: &DataDir) -> Result<LogFile, InstallError> {
    let class: Vec<u16> = TRAY_WINDOW_CLASS.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = TRAY_WINDOW_TITLE.encode_utf16().chain([0]).collect();
    let deadline = Instant::now() + LEAVING;
    // The windows that were asked already. One that is starting has the
    // log before it has a window, so they are looked for again each time.
    let mut asked = Vec::new();
    loop {
        match LogFile::open(data.path()) {
            Ok(log) => return Ok(log),
            Err(error) if error.kind() == io::ErrorKind::ResourceBusy => {}
            // That the log could not be looked at is an error, not a sign
            // that nothing runs.
            Err(error) => return Err(io("opening the log in", data.path())(error)),
        }
        if Instant::now() >= deadline {
            return Err(InstallError::StillRunning);
        }
        let mut window = null_mut();
        loop {
            // SAFETY: both texts end with a zero and outlive the call.
            window = unsafe { FindWindowExW(null_mut(), window, class.as_ptr(), title.as_ptr()) };
            if window.is_null() {
                break;
            }
            if !asked.contains(&window) {
                asked.push(window);
                // SAFETY: posting takes no pointers.
                unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Removes the programs and their folder, which was found fit. A program
/// that is in use, this one if it is the installed one, is moved out of
/// the folder and goes when Windows is next started.
fn remove_programs(folder: &Path, removed: &mut Removed) {
    for name in PROGRAMS {
        for file in [folder.join(name), folder.join(format!("{name}.new"))] {
            match fs::remove_file(&file) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => match set_aside(&file) {
                    Some(aside) if remove_at_restart(&aside) => removed.after_restart.push(aside),
                    // Out of the folder, but still there after a restart.
                    Some(aside) => removed.left.push(Left {
                        path: aside,
                        why: WhyLeft::SetAside,
                    }),
                    None => removed.left.push(Left {
                        path: file,
                        why: WhyLeft::Refused(error.to_string()),
                    }),
                },
            }
        }
    }
    remove_folder(folder, removed);
}

/// Removes a folder that corelane has taken its own files out of, or
/// notes why it stays.
fn remove_folder(folder: &Path, removed: &mut Removed) {
    // Whoever runs this from inside the folder, as from a terminal that
    // was opened where the programs are, would keep it in place.
    step_out_of(folder);
    let error = match fs::remove_dir(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => error,
        _ => return,
    };
    // Whether something is in it is looked at, not taken from what
    // Windows said: of a folder that holds something and is in use as
    // well, it only says the one.
    let holds_something = error.kind() == io::ErrorKind::DirectoryNotEmpty
        || fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_some());
    let why = if holds_something {
        WhyLeft::NotEmpty
    } else if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.cast_signed()) {
        // Someone has it open and does not let it be removed, which is
        // how a program has its current folder.
        WhyLeft::InUse
    } else {
        WhyLeft::Refused(error.to_string())
    };
    removed.left.push(Left {
        path: folder.to_owned(),
        why,
    });
}

/// Makes the Windows directory the current folder of this process, if
/// its current folder is `folder` or in it: Windows does not remove a
/// folder that a program has as its current one. Nothing here goes by
/// the current folder, and a program that is about to remove a folder
/// has no business staying in it.
fn step_out_of(folder: &Path) {
    let inside = match (
        std::env::current_dir().and_then(fs::canonicalize),
        fs::canonicalize(folder),
    ) {
        (Ok(current), Ok(folder)) => current.starts_with(folder),
        _ => false,
    };
    if inside && let Ok(system) = system_directory() {
        // If it cannot be left, removing says that it is in use.
        let _ = std::env::set_current_dir(system);
    }
}

/// Moves a program that is running, and so cannot be removed, out of its
/// folder: to the Windows folder for temporary files, under a name that
/// nothing there has. Returns where it is now, or `None` if it could not
/// be moved, on another drive for example.
///
/// A running program can be moved. With it out of the way its folder can
/// go at once, and what is removed later is a file that only this removal
/// ever called by that name: never a corelane installed again in the
/// meantime. The file keeps the protection it had, so it is still only
/// administrators who could change it while it waits.
fn set_aside(file: &Path) -> Option<PathBuf> {
    let name = file.file_name()?.to_str()?;
    let temporary = system_directory().ok()?.parent()?.join("Temp");
    let from: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    for attempt in 0..100 {
        let aside = temporary.join(format!(
            "corelane-removed-{}-{attempt}-{name}",
            std::process::id()
        ));
        let to: Vec<u16> = aside.as_os_str().encode_wide().chain([0]).collect();
        // Without any of the flags: nothing that is there is replaced, and
        // the file is not copied to another drive, which would be a new
        // file with whatever protection that folder hands out.
        // SAFETY: both paths end with a zero and outlive the call.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } != 0 {
            return Some(aside);
        }
        // SAFETY: reads the calling thread's last error code.
        let code = unsafe { GetLastError() };
        if !matches!(code, ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS) {
            return None;
        }
    }
    None
}

/// Has Windows remove a file when it is next started. This is only ever
/// asked for a file that [`set_aside`] named: what is removed then is
/// whatever has the name at that time.
fn remove_at_restart(path: &Path) -> bool {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the path ends with a zero and outlives the call; no new
    // name means removal.
    unsafe { MoveFileExW(path.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) != 0 }
}

/// Removes the data directory, whose record holds nothing worth keeping.
///
/// The files go while corelane is still kept from running, so none of
/// them is one that a corelane started meanwhile has written. Only the
/// directory itself goes after that, and only if it is empty: one that a
/// newcomer has put something in stays, with what is in it.
fn remove_data(data: DataDir, quiet: Quiet, removed: &mut Removed) {
    let path = data.path().to_owned();
    // What cannot be listed is not removed, and the directory, which is
    // not empty then, stays and is reported.
    for entry in fs::read_dir(&path).into_iter().flatten().flatten() {
        // corelane keeps files there and nothing else. A folder is not
        // its own, and stays, with the directory around it. The files
        // that are held here go when they are let go of.
        let _ = fs::remove_file(entry.path());
    }
    drop(quiet);
    // Let go of, or the directory could not be removed.
    drop(data);
    remove_folder(&path, removed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::ProgramsKept;
    use crate::testing::TempDir;

    fn is_elevated() -> bool {
        is_administrator()
    }

    /// A folder with stand-ins for the programs: copies of a small program
    /// of Windows' own.
    fn stand_ins(name: &str) -> TempDir {
        let dir = TempDir::new(name);
        let any = system_directory().unwrap().join("where.exe");
        for program in PROGRAMS {
            fs::copy(&any, dir.path().join(program)).unwrap();
        }
        dir
    }

    fn test_place(name: &str) -> Place {
        let name = format!("corelane-test-{name}-{}", std::process::id());
        Place {
            folder: known_folder(&FOLDERID_ProgramFiles).unwrap().join(&name),
            task: name,
            live: false,
        }
    }

    #[test]
    fn an_installation_is_looked_for_without_administrator_rights() {
        // Whatever is found, looking is not an error.
        let found = installation().unwrap();
        assert!(found.folder.ends_with("corelane"));
        assert!(found.programs.is_some());
        if is_elevated() {
            assert!(found.task.is_some());
        }
    }

    #[test]
    fn programs_are_all_there_or_partly_or_not() {
        let dir = TempDir::new("install-programs");
        assert_eq!(programs_in(dir.path()), Some(Programs::Missing));
        assert_eq!(
            programs_in(&dir.path().join("missing")),
            Some(Programs::Missing)
        );

        // Either of the two alone is part of them.
        fs::write(dir.path().join(PROGRAMS[1]), "").unwrap();
        assert_eq!(programs_in(dir.path()), Some(Programs::Part));
        fs::remove_file(dir.path().join(PROGRAMS[1])).unwrap();
        fs::write(dir.path().join(PROGRAMS[0]), "").unwrap();
        assert_eq!(programs_in(dir.path()), Some(Programs::Part));
        // A folder by the other program's name is not the program.
        fs::create_dir(dir.path().join(PROGRAMS[1])).unwrap();
        assert_eq!(programs_in(dir.path()), Some(Programs::Part));
        fs::remove_dir(dir.path().join(PROGRAMS[1])).unwrap();
        fs::write(dir.path().join(PROGRAMS[1]), "").unwrap();
        assert_eq!(programs_in(dir.path()), Some(Programs::All));

        // A file by the folder's name holds no programs.
        assert_eq!(
            programs_in(&dir.path().join(PROGRAMS[0])),
            Some(Programs::Missing)
        );
    }

    #[test]
    fn what_a_link_by_the_folders_name_leads_to_is_not_looked_at() {
        let dir = TempDir::new("install-programs-link");
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        for name in PROGRAMS {
            fs::write(real.join(name), "").unwrap();
        }
        assert_eq!(programs_in(&real), Some(Programs::All));

        // A junction, which takes no special rights to make.
        let link = dir.path().join("link");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &real])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        // Neither there nor missing: it cannot be told.
        assert_eq!(programs_in(&link), None);
    }

    #[test]
    fn the_usual_place_is_among_the_programs_of_the_machine() {
        let place = Place::usual().unwrap();
        assert!(place.folder.is_absolute());
        assert!(place.folder.ends_with("corelane"));
        assert!(place.folder.parent().unwrap().is_dir());
        assert_eq!(place.task, "corelane");
        assert!(place.live);
    }

    #[test]
    fn task_scheduler_is_started_from_the_windows_directory() {
        let system = system_directory().unwrap();
        assert!(system.is_absolute());
        assert!(system.join("schtasks.exe").is_file());
        // A task that is not there is an error, with what was said.
        let name = format!("corelane-no-such-task-{}", std::process::id());
        let asked = schtasks(
            "looking for the task",
            &[OsStr::new("/Query"), OsStr::new("/TN"), OsStr::new(&name)],
        );
        match asked {
            Err(InstallError::Scheduler { doing, said }) => {
                assert_eq!(doing, "looking for the task");
                assert_ne!(said, "");
                assert!(!said.contains('\n'));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn this_account_is_a_security_identifier_a_task_can_name() {
        let account = account().unwrap();
        assert!(account.starts_with("S-1-"), "{account}");
        assert!(task(Path::new(r"C:\x\corelane-tray.exe"), &account).is_ok());
    }

    #[test]
    fn two_spellings_of_one_folder_are_the_same_place() {
        let dir = TempDir::new("install-same");
        let inner = dir.path().join("inner");
        fs::create_dir(&inner).unwrap();
        assert!(same_place(dir.path(), &inner.join("..")));
        assert!(!same_place(dir.path(), &inner));
        assert!(!same_place(dir.path(), &dir.path().join("missing")));
    }

    #[test]
    fn what_cannot_be_replaced_safely_is_left_as_it_was() {
        // A folder for temporary files is the account's own, so a copy
        // made in it is refused before it takes the program's place.
        let dir = TempDir::new("install-replace");
        let from = dir.path().join("from.exe");
        let to = dir.path().join("to.exe");
        let beside = dir.path().join("to.exe.new");
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        assert!(matches!(
            replace(&from, &to),
            Err(InstallError::Unprotected { path, .. }) if path == beside
        ));
        assert_eq!(fs::read_to_string(&to).unwrap(), "old");
        assert!(!beside.exists());

        // What cannot be read leaves no trace either.
        let missing = dir.path().join("missing.exe");
        assert!(matches!(
            replace(&missing, &to),
            Err(InstallError::Io {
                doing: "reading",
                ..
            })
        ));
        assert_eq!(fs::read_to_string(&to).unwrap(), "old");
        assert!(!beside.exists());

        // A copy left by an installation that was cut short is removed,
        // not written into.
        fs::write(&beside, "left behind").unwrap();
        assert!(replace(&from, &to).is_err());
        assert!(!beside.exists());
    }

    #[test]
    fn no_task_is_told_from_not_being_able_to_tell() {
        let dir = TempDir::new("install-task");
        let file = dir.path().join("corelane");
        assert!(!is_a_task(&file).unwrap());
        fs::write(&file, "").unwrap();
        assert!(is_a_task(&file).unwrap());
        // A name Windows cannot make sense of is an error, not a "no".
        assert!(is_a_task(&dir.path().join("a\0b")).is_err());
    }

    #[test]
    fn a_folder_of_tasks_by_the_name_is_not_a_task() {
        // Where Task Scheduler keeps the tasks of a folder called
        // corelane. Taken for a task, it could not be removed as one,
        // and removing would end there.
        let dir = TempDir::new("install-task-folder");
        let folder = dir.path().join("corelane");
        fs::create_dir(&folder).unwrap();
        assert!(!is_a_task(&folder).unwrap());
    }

    #[test]
    fn a_folder_that_cannot_be_trusted_is_found_to_be_just_that() {
        let dir = TempDir::new("install-folder");
        assert_eq!(
            folder_found(&dir.path().join("missing")).unwrap(),
            Folder::Missing
        );
        // A folder that is there and is the account's own is no error:
        // it is told apart, so that nothing in it is removed while the
        // rest of corelane is.
        match folder_found(dir.path()).unwrap() {
            Folder::Unfit { path, .. } => assert_eq!(path, dir.path()),
            other => panic!("{other:?}"),
        }
        // That it could not be looked at is an error, not an answer.
        assert!(matches!(
            folder_found(&dir.path().join("a\0b")),
            Err(InstallError::Os { .. })
        ));
    }

    #[test]
    fn a_task_is_looked_for_where_task_scheduler_keeps_it() {
        let file = task_file("corelane").unwrap();
        assert!(file.ends_with(r"Tasks\corelane"));
        assert!(file.parent().unwrap().is_dir());
        let name = format!("corelane-no-such-task-{}", std::process::id());
        assert!(!is_a_task(&task_file(&name).unwrap()).unwrap());
    }

    #[test]
    fn what_a_corelane_that_was_ended_left_changed_is_put_back() {
        use crate::apply::{Applied, Released};
        use crate::process::{Processes as _, Property};
        use crate::testing::{Target, another_priority};

        let dir = TempDir::new("install-put-back");
        let target = Target::start();
        let before = System.read(target.key, Property::Priority).unwrap();
        let changed = another_priority(&before);

        // A corelane that changes a program and is gone without putting
        // anything back.
        let (journal, _) = Journal::open(dir.path()).unwrap();
        let mut applier = Applier::new(System, journal);
        assert_eq!(
            applier.apply(&[(target.key, changed.clone())]).unwrap(),
            [Ok(Applied::Changed)]
        );
        drop(applier);
        assert_eq!(System.read(target.key, Property::Priority), Ok(changed));

        let journal = Journal::reserve(dir.path()).unwrap();
        assert_eq!(journal.record().unwrap(), Record::Pending);
        let (journal, releases) = put_back(journal, dir.path()).unwrap();
        let releases = releases.unwrap();
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].process, target.key);
        assert_eq!(releases[0].outcome, Ok(Released::Restored));
        assert_eq!(System.read(target.key, Property::Priority), Ok(before));
        // Nothing is left on record, and the journal is held as before.
        assert_eq!(journal.record().unwrap(), Record::Empty);
        assert!(matches!(
            Journal::reserve(dir.path()),
            Err(JournalError::InUse)
        ));
    }

    #[test]
    fn a_record_that_turns_out_unreadable_is_set_aside_and_nothing_is_put_back() {
        let dir = TempDir::new("install-put-back-damaged");
        fs::write(dir.path().join("journal"), "not a journal\n").unwrap();
        let journal = Journal::reserve(dir.path()).unwrap();
        let (journal, releases) = put_back(journal, dir.path()).unwrap();
        assert_eq!(releases, None);
        assert_eq!(journal.record().unwrap(), Record::Damaged);
        assert_eq!(
            fs::read_to_string(dir.path().join("journal.damaged")).unwrap(),
            "not a journal\n"
        );
    }

    #[test]
    fn a_journal_someone_took_meanwhile_is_a_corelane_that_runs() {
        // What a `corelane run` that starts in the moment the journal is
        // let go of comes to: the journal is another's when it is opened.
        let dir = TempDir::new("install-put-back-taken");
        let _running = Journal::open(dir.path()).unwrap();
        // The journal that was let go of cannot be held here as well, so
        // that of another directory stands in for it.
        let other = TempDir::new("install-put-back-other");
        let let_go = Journal::reserve(other.path()).unwrap();
        assert!(matches!(
            put_back(let_go, dir.path()),
            Err(InstallError::StillRunning)
        ));
    }

    #[test]
    fn a_program_is_set_aside_under_a_name_nothing_has() {
        /// Removes what was set aside, however the test ends.
        struct Aside(PathBuf);

        impl Drop for Aside {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
            }
        }

        // On the drive Windows is on, where temporary files of the
        // account are too on an ordinary machine. Where they are not, the
        // program stays, which is what is reported.
        let dir = TempDir::new("install-aside");
        let file = dir.path().join("corelane.exe");
        fs::write(&file, "program").unwrap();
        let Some(aside) = set_aside(&file).map(Aside) else {
            assert!(file.exists());
            return;
        };
        assert!(!file.exists());
        assert_eq!(fs::read_to_string(&aside.0).unwrap(), "program");
        let name = aside.0.file_name().unwrap().to_str().unwrap().to_owned();
        assert!(name.starts_with("corelane-removed-"), "{name}");
        assert!(name.ends_with("-corelane.exe"), "{name}");

        // The next one gets another name, and the first is not replaced.
        fs::write(&file, "another").unwrap();
        let second = Aside(set_aside(&file).unwrap());
        assert_ne!(second.0, aside.0);
        assert_eq!(fs::read_to_string(&aside.0).unwrap(), "program");
        assert_eq!(fs::read_to_string(&second.0).unwrap(), "another");
    }

    /// A program of Windows' own that has `folder` as its current folder
    /// until it is dropped.
    struct Inside(std::process::Child);

    impl Inside {
        fn start(folder: &Path) -> Self {
            // `pause` waits for a key that never comes through the pipe.
            let child = Command::new(system_directory().unwrap().join("cmd.exe"))
                .args(["/c", "pause"])
                .current_dir(folder)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            Self(child)
        }
    }

    impl Drop for Inside {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn left(path: &Path, why: WhyLeft) -> Vec<Left> {
        vec![Left {
            path: path.to_owned(),
            why,
        }]
    }

    #[test]
    fn a_folder_that_stays_stays_for_the_reason_that_is_given() {
        let dir = TempDir::new("install-folder-stays");
        let folder = dir.path().join("corelane");
        fs::create_dir(&folder).unwrap();

        // Something that is not corelane's is in it.
        fs::write(folder.join("notes.txt"), "").unwrap();
        let mut removed = Removed::default();
        remove_folder(&folder, &mut removed);
        assert_eq!(removed.left, left(&folder, WhyLeft::NotEmpty));
        assert!(folder.join("notes.txt").is_file());
        fs::remove_file(folder.join("notes.txt")).unwrap();

        // Nothing is in it, but a program has it as its current folder,
        // as the terminal does that corelane was removed from.
        let inside = Inside::start(&folder);
        let mut removed = Removed::default();
        remove_folder(&folder, &mut removed);
        assert_eq!(removed.left, left(&folder, WhyLeft::InUse));

        // Both at once: what is in it is what is said, since that is
        // what still keeps it once the program has left.
        fs::write(folder.join("notes.txt"), "").unwrap();
        let mut removed = Removed::default();
        remove_folder(&folder, &mut removed);
        assert_eq!(removed.left, left(&folder, WhyLeft::NotEmpty));
        fs::remove_file(folder.join("notes.txt")).unwrap();

        drop(inside);
        let mut removed = Removed::default();
        remove_folder(&folder, &mut removed);
        assert_eq!(removed.left, []);
        assert!(!folder.exists());

        // One that is gone already is not one that stays.
        remove_folder(&folder, &mut removed);
        assert_eq!(removed.left, []);
    }

    /// Set, to the folder to leave, in the environment of the process
    /// that the test below starts to change its current folder in.
    const LEAVING_CHILD: &str = "CORELANE_TEST_LEAVING";

    #[test]
    fn a_folder_this_process_is_in_is_left_before_it_is_removed() {
        // The current folder belongs to the whole process, and other
        // tests run in this one. So it is changed in a process of its
        // own: this test again, alone.
        if let Some(folder) = std::env::var_os(LEAVING_CHILD) {
            let folder = PathBuf::from(folder);
            let deeper = folder.join("deeper");
            std::env::set_current_dir(&deeper).unwrap();
            // Somewhere else is nothing to leave.
            step_out_of(&deeper.join("missing"));
            assert!(same_place(&std::env::current_dir().unwrap(), &deeper));

            // In the folder, or in one inside it.
            let mut removed = Removed::default();
            fs::remove_dir(&deeper).unwrap_err();
            remove_folder(&deeper, &mut removed);
            assert_eq!(removed.left, []);
            assert!(!deeper.exists());
            assert!(same_place(
                &std::env::current_dir().unwrap(),
                &system_directory().unwrap()
            ));

            fs::create_dir(&deeper).unwrap();
            std::env::set_current_dir(&deeper).unwrap();
            step_out_of(&folder);
            assert!(same_place(
                &std::env::current_dir().unwrap(),
                &system_directory().unwrap()
            ));
            return;
        }

        let dir = TempDir::new("install-leave");
        fs::create_dir(dir.path().join("deeper")).unwrap();
        let name = concat!(
            module_path!(),
            "::a_folder_this_process_is_in_is_left_before_it_is_removed"
        );
        // Without the name of the crate, which is how tests are named.
        let name = name.split_once("::").unwrap().1;
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env(LEAVING_CHILD, dir.path())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{said}");
        // It ran, and was not merely not found.
        assert!(said.contains("1 passed"), "{said}");
    }

    #[test]
    fn a_folder_anyone_can_write_to_is_refused() {
        // A folder for temporary files belongs to the account, not to
        // Administrators.
        let dir = TempDir::new("install-unprotected");
        match check(dir.path(), true) {
            Err(InstallError::Unprotected { path, .. }) => assert_eq!(path, dir.path()),
            other => panic!("{other:?}"),
        }
        // A file in it is the account's to change as well.
        let file = dir.path().join("program.exe");
        fs::write(&file, "").unwrap();
        assert!(matches!(
            check(&file, false),
            Err(InstallError::Unprotected { .. })
        ));
        // And what is not there cannot be looked at.
        assert!(matches!(
            check(&dir.path().join("missing"), false),
            Err(InstallError::Os { .. })
        ));
    }

    #[test]
    fn without_administrator_rights_nothing_is_installed_or_removed() {
        if is_elevated() {
            return;
        }
        let source = stand_ins("install-unelevated");
        let place = test_place("unelevated");
        assert!(matches!(
            install_at(&place, source.path()),
            Err(InstallError::NeedsAdministrator)
        ));
        assert!(matches!(
            uninstall_at(&place),
            Err(InstallError::NeedsAdministrator)
        ));
        assert!(!place.folder.exists());
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_programs_are_installed_for_administrators_to_change_and_removed_again() {
        /// Removes what the test installed, however it ends.
        struct Cleanup(Place);

        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = uninstall_at(&self.0);
                let _ = fs::remove_dir_all(&self.0.folder);
            }
        }

        let source = stand_ins("install-elevated");
        let place = Cleanup(test_place("elevated"));
        // What Task Scheduler has under the name, in full; `None` if nothing.
        let query = || {
            let output = Command::new(system_directory().unwrap().join("schtasks.exe"))
                .args(["/Query", "/TN", &place.0.task, "/XML"])
                .output()
                .unwrap();
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
        };

        // A program is missing.
        let incomplete = TempDir::new("install-incomplete");
        fs::copy(
            source.path().join(PROGRAMS[0]),
            incomplete.path().join(PROGRAMS[0]),
        )
        .unwrap();
        match install_at(&place.0, incomplete.path()) {
            Err(InstallError::Missing(path)) => assert_eq!(path, incomplete.path().join(TRAY)),
            other => panic!("{other:?}"),
        }
        assert!(!place.0.folder.exists());

        let installed = install_at(&place.0, source.path()).unwrap();
        assert_eq!(installed.folder, place.0.folder);
        assert!(!installed.started);
        check(&place.0.folder, true).unwrap();
        for program in PROGRAMS {
            let file = place.0.folder.join(program);
            assert!(file.is_file(), "{}", file.display());
            check(&file, false).unwrap();
        }
        let registered = query().unwrap();
        // What is registered names the account, so it is not printed
        // when something is wrong with it.
        assert!(registered.contains("HighestAvailable"));
        assert!(registered.contains(&place.0.folder.join(TRAY).display().to_string()));
        assert!(registered.contains(&account().unwrap()));

        // Installing again, also from where it is installed, changes
        // nothing.
        install_at(&place.0, source.path()).unwrap();
        install_at(&place.0, &place.0.folder).unwrap();

        // A file in the folder that others may change is not installed
        // next to.
        let foreign = place.0.folder.join("foreign.txt");
        fs::write(&foreign, "").unwrap();
        let opened_up = Command::new(system_directory().unwrap().join("icacls.exe"))
            .arg(&foreign)
            .args(["/grant", "*S-1-5-32-545:(M)"])
            .output()
            .unwrap();
        assert!(opened_up.status.success());
        match install_at(&place.0, source.path()) {
            Err(InstallError::Unprotected { path, why }) => {
                assert_eq!(path, foreign);
                assert_eq!(why, Unprotected::AccessList);
            }
            other => panic!("{other:?}"),
        }
        fs::remove_file(&foreign).unwrap();

        let removed = uninstall_at(&place.0).unwrap();
        assert!(removed.task);
        assert!(removed.after_restart.is_empty(), "{removed:?}");
        assert!(removed.left.is_empty(), "{removed:?}");
        assert!(!place.0.folder.exists());
        assert_eq!(query(), None);

        // Removing what is not there is no error.
        let again = uninstall_at(&place.0).unwrap();
        assert!(!again.task);
        assert!(again.is_complete());

        // A folder that others were let into after installing: the task
        // goes all the same, and nothing in the folder is touched.
        install_at(&place.0, source.path()).unwrap();
        let opened_up = Command::new(system_directory().unwrap().join("icacls.exe"))
            .arg(&place.0.folder)
            .args(["/grant", "*S-1-5-32-545:(OI)(CI)(M)"])
            .output()
            .unwrap();
        assert!(opened_up.status.success());
        let removed = uninstall_at(&place.0).unwrap();
        assert!(removed.task);
        assert_eq!(query(), None);
        assert_eq!(
            removed.programs_kept,
            Some(ProgramsKept::Untrusted {
                path: place.0.folder.clone(),
                why: Unprotected::AccessList,
            })
        );
        assert!(!removed.is_complete());
        for program in PROGRAMS {
            assert!(place.0.folder.join(program).is_file());
        }
    }
}

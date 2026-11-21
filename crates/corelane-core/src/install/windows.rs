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
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_INVALID_NAME,
    ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION, GENERIC_WRITE, GetLastError, LocalFree,
};
use windows_sys::Win32::Globalization::{GetOEMCP, MultiByteToWideChar};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, MOVEFILE_DELAY_UNTIL_REBOOT,
    MoveFileExW,
};
use windows_sys::Win32::System::Console::GetConsoleOutputCP;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::FOLDERID_ProgramFiles;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, PostMessageW, WM_CLOSE};

use super::{
    Disarmed, Displaced, FOLDER_PROTECTION, Folder, HalfInstalled, InPlace, InstallError,
    Installed, Installing, Kept, Left, Listening, PROGRAMS, Removal, Removed, Stopped, TASK, TRAY,
    TRAY_WINDOW_CLASS, TRAY_WINDOW_TITLE, WhyLeft, install_with, remove, task,
};
use crate::apply::{Applier, Release};
use crate::datadir::{
    DataDir, Unprotected, inspect, is_administrator, judge_readable, judge_readable_directory, make,
};
use crate::journal::{Journal, JournalError, OnRecord, Reserved};
use crate::logfile::LogFile;
use crate::paths::known_folder;
use crate::process::{Image, System};
use crate::watch::Watcher;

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

/// What the folder next to it is called that programs are moved to when
/// they are in the way and cannot be removed: the name of the folder for
/// the programs, and this. See [`Aside`].
const ASIDE: &str = ".old";

/// How long corelane is given to stop when it is asked to.
const LEAVING: Duration = Duration::from_secs(15);

/// How long corelane is given to show that it has started.
const STARTING: Duration = Duration::from_secs(10);

/// How long the programs that run from the installed files are given to
/// end, once corelane has let go of what it holds while it works. The one
/// in the notification area does that a moment before its process ends.
const ENDING: Duration = Duration::from_secs(5);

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
    /// The folder next to it for programs that are in use: see [`Aside`].
    aside: PathBuf,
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
        Ok(Self::among(&programs, FOLDER, TASK, true))
    }

    /// The place for an installation called `name` in the folder
    /// `programs`.
    fn among(programs: &Path, name: &str, task: &str, live: bool) -> Self {
        Self {
            folder: programs.join(name),
            aside: programs.join(format!("{name}{ASIDE}")),
            task: task.to_owned(),
            live,
        }
    }

    /// What makes the folder ready that programs of this installation
    /// are moved out of the way to.
    ///
    /// For an installation that is not the one in use, which is one a
    /// test made, nothing is ordered to be removed when Windows is next
    /// started: such an order outlasts the test, and is carried out on
    /// whatever has the name by then.
    fn ready(&self) -> fn(&Path) -> Result<Aside, InstallError> {
        if self.live {
            Aside::ready
        } else {
            Aside::ready_without_orders
        }
    }
}

/// Installs the programs that are next to this one, and has Windows start
/// corelane whenever the account that runs this signs in.
///
/// # Errors
///
/// Returns an [`InstallError`] when this process has no administrator
/// rights, when a program is missing, when the folder or something in it
/// cannot be trusted, when corelane is running and does not stop, or when
/// a step fails. Nothing of the installation is changed, and corelane is
/// not stopped, before the rest is known to be in order; the programs are
/// then replaced together or not at all. What was done when a later step
/// fails stays done; installing again finishes it, and [`uninstall`]
/// undoes it. The error is then an [`InstallError::Partly`], which says
/// what is in place, and what became of a corelane that was running.
///
/// Where the folder or something in it cannot be trusted, a task that
/// starts corelane from it is removed, and the error says that too.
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
    install_with(&mut Install {
        place,
        source,
        data: DataDir::open()?,
        staged: Vec::new(),
        quiet: None,
        done: Done::default(),
    })
}

/// What installing has changed so far in the folder for the programs.
#[derive(Default)]
struct Done {
    /// The programs that are the new ones already.
    new: Vec<&'static str>,
    /// The programs that were installed before, are out of the folder,
    /// and could not be removed from where they are: see [`Aside::clear`].
    displaced: Vec<Displaced>,
    /// Where the programs are that were moved out of their places and
    /// could not be moved back: see [`swap`].
    stranded: Vec<PathBuf>,
}

impl Done {
    /// What is in `folder` now, for an installation that ends here.
    fn in_place(self, folder: &Path) -> HalfInstalled {
        let programs = PROGRAMS
            .into_iter()
            .map(|name| {
                let in_place = if self.new.contains(&name) {
                    InPlace::New
                } else if folder.join(name).is_file() {
                    InPlace::Old
                } else {
                    InPlace::Nothing
                };
                (name, in_place)
            })
            .collect();
        HalfInstalled {
            folder: folder.to_owned(),
            programs,
            displaced: self.displaced,
            stranded: self.stranded,
            stopped: Stopped::No,
            task: Disarmed::No,
        }
    }
}

/// What installing takes on Windows. The order is not decided here: see
/// [`install_with`].
struct Install<'p> {
    place: &'p Place,
    /// The folder the new programs are in.
    source: &'p Path,
    data: DataDir,
    /// The copies of the new programs, from when they are made until
    /// they are put in place. What is left of them goes with this.
    staged: Vec<Staged>,
    /// What keeps corelane from starting, while it is kept from it.
    quiet: Option<Quiet>,
    done: Done,
}

impl Installing for Install<'_> {
    fn judge(&mut self) -> Result<(), InstallError> {
        let folder = &self.place.folder;
        make(folder, FOLDER_PROTECTION).map_err(|code| InstallError::Os {
            doing: "creating the folder for the programs",
            code,
        })?;
        // Whether it was created just now or was there before, the folder
        // and everything in it are judged before anything in it is
        // touched: writing to a file that others can change, or to a
        // link, is what they would be waiting for.
        check(folder, true)?;
        check_contents(folder)
    }

    fn disarm(&mut self) -> Result<bool, InstallError> {
        disarm(&self.place.task)
    }

    fn stage(&mut self) -> Result<(), InstallError> {
        let folder = &self.place.folder;
        if same_place(self.source, folder) {
            // They are where they belong.
            return Ok(());
        }
        // Every copy is made and judged before anything that is installed
        // is touched, and before corelane is asked to leave: what goes
        // wrong with copying goes wrong while everything is as it was.
        for name in PROGRAMS {
            let staged = stage(name, &self.source.join(name), &folder.join(name))?;
            self.staged.push(staged);
        }
        Ok(())
    }

    fn quieten(&mut self) -> Result<bool, InstallError> {
        self.quiet = quieten(self.place, &self.data)?;
        Ok(self.quiet.as_ref().is_some_and(|quiet| quiet.stopped))
    }

    fn swap(&mut self) -> Result<Vec<Displaced>, InstallError> {
        let staged = std::mem::take(&mut self.staged);
        // Nothing is staged when the programs are installed from where
        // they are already. What was moved out of their way earlier is
        // still seen to below.
        if !staged.is_empty() {
            // That corelane has let go of the log does not say that its
            // process has ended, and other programs may run from these
            // files too. Most are gone in a moment. What still runs then
            // is moved out of its place like the rest, and stays where it
            // was moved to for as long as it runs.
            let programs: Vec<&Path> = staged.iter().map(|new| new.to.as_path()).collect();
            wait_for_end(&programs, ENDING);
        }
        swap(
            staged,
            &self.place.aside,
            self.place.ready(),
            &mut self.done,
        )?;
        Ok(self.done.displaced.clone())
    }

    fn register(&mut self) -> Result<(), InstallError> {
        register(self.place, &self.data)
    }

    fn start(&mut self) -> bool {
        // Only now may corelane start, and it is asked to.
        self.quiet = None;
        self.place.live && start(self.place)
    }

    fn in_place(&mut self) -> HalfInstalled {
        std::mem::take(&mut self.done).in_place(&self.place.folder)
    }

    fn folder(&self) -> PathBuf {
        self.place.folder.clone()
    }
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

    fn stop_listening(&mut self) -> Listening {
        // Only with the journal held: then no corelane runs, and none
        // starts and begins to listen while this one is being stopped.
        let (Some(data), Some(_)) = (&self.data, &self.quiet) else {
            return Listening::NotLeft;
        };
        match Watcher::stop_leftover(data.path()) {
            Ok(true) => Listening::Stopped,
            Ok(false) => Listening::NotLeft,
            Err(error) => Listening::NotStopped(error.to_string()),
        }
    }

    fn folder(&mut self) -> Result<Folder, InstallError> {
        folder_found(&self.place.folder)
    }

    fn record(&mut self) -> Result<OnRecord, InstallError> {
        match (&self.data, &self.quiet) {
            (Some(data), Some(quiet)) => quiet
                .journal
                .on_record()
                .map_err(|error| journal_error(error, data.path())),
            // No data directory, or one that is not this installation's
            // to look into, in a test.
            _ => Ok(OnRecord {
                listed: Ok(Vec::new()),
                set_aside: false,
            }),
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
        remove_programs(self.place, self.place.ready(), removed);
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
    /// Whether a corelane was running, and left when it was asked to.
    stopped: bool,
}

/// Sees to it that no corelane is running, and that none starts: the one
/// in the notification area is asked to leave, and what a corelane needs
/// is held from then on. `None` where there is nothing to quieten, in a
/// test.
fn quieten(place: &Place, data: &DataDir) -> Result<Option<Quiet>, InstallError> {
    if !place.live {
        return Ok(None);
    }
    let (log, stopped) = take_log(data)?;
    match Journal::reserve(data.path()) {
        Ok(journal) => Ok(Some(Quiet {
            journal,
            _log: log,
            stopped,
        })),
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

/// A copy of a program beside the place it is to take, under the name
/// `<program>.new`. It is removed when this is dropped, unless it has
/// been moved into that place by then.
struct Staged {
    /// Which of the programs it is.
    name: &'static str,
    /// Where the copy is.
    path: PathBuf,
    /// The place it is to take.
    to: PathBuf,
    /// The copy, open since it was made, with the right to move it. For
    /// as long as it is, Windows lets nobody open it who would not have
    /// it moved meanwhile, so nobody can keep it from taking its place.
    held: File,
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Puts a copy of `from` beside `to`, whose place it is to take, and
/// judges it. Moved into that place afterwards, it is there whole or not
/// at all.
fn stage(name: &'static str, from: &Path, to: &Path) -> Result<Staged, InstallError> {
    let staged = copy_beside(name, from, to)?;
    // Before it becomes the program: it must be as much out of reach as
    // the rest.
    check(&staged.path, false)?;
    Ok(staged)
}

/// Makes the copy for [`stage`], which judges it.
///
/// The copy is a new file, made here: nothing that is already there is
/// written into, and what Windows keeps beside the contents of a file,
/// such as the mark that it was downloaded, is not carried over.
fn copy_beside(name: &'static str, from: &Path, to: &Path) -> Result<Staged, InstallError> {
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
    let mut source = File::open(from).map_err(io("reading", from))?;
    // Fails if something is there after all. The right to move the file
    // is asked for along with the right to write it: see `Staged`.
    let copy = File::options()
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_WRITE | DELETE)
        .open(&beside)
        .map_err(io("creating", &beside))?;
    // From here on there is a copy to remove if this goes no further.
    let staged = Staged {
        name,
        path: beside,
        to: to.to_owned(),
        held: copy,
    };
    let mut copy = &staged.held;
    io::copy(&mut source, &mut copy).map_err(io("copying to", &staged.path))?;
    copy.sync_all().map_err(io("writing", &staged.path))?;
    Ok(staged)
}

/// Opens the program at `file` with the right to move it, and nothing
/// else; `None` if nothing is there. For as long as what is returned is
/// kept, Windows lets nobody open the file who would not have it moved
/// meanwhile. It fails where someone has it open that way already.
///
/// A program that is running can be opened so, and moved: whoever runs it
/// goes on running it from where it is then.
fn grip(file: &Path) -> io::Result<Option<File>> {
    match File::options().access_mode(DELETE).open(file) {
        Ok(held) => Ok(Some(held)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// A program that was installed before, for as long as a new one is
/// taking its place.
struct Old {
    /// Its place.
    to: PathBuf,
    /// Where it is while it is out of its place.
    aside: Option<PathBuf>,
    /// See [`grip`].
    _grip: File,
}

/// Puts every new program in its place, or none of them: never one
/// program of the new corelane beside one of the old.
///
/// The programs that are installed are first moved out of their places,
/// all of them, into the folder at `aside`, which `ready` makes: see
/// [`Aside`]. Only then do the new ones take the places, which are free
/// by then. Every step gives a file another name and nothing else, so it
/// can be taken back, and where one fails, those before it are, the last
/// first.
///
/// What could keep a step from being taken, or taken back, is someone
/// who has the file open and will not have it moved. So each file that
/// is to be moved is held here from before the first step until after
/// the last, which keeps such a one out: see [`grip`] and [`Staged`]. A
/// program that someone holds that way already is found before anything
/// is moved, and that is where this ends then.
///
/// `done` is told what is no longer as it was. After a failure that is
/// nothing, unless a step could not be taken back either.
fn swap(
    staged: Vec<Staged>,
    aside: &Path,
    ready: fn(&Path) -> Result<Aside, InstallError>,
    done: &mut Done,
) -> Result<(), InstallError> {
    let mut old = Vec::new();
    for new in &staged {
        if let Some(held) = grip(&new.to).map_err(io("replacing", &new.to))? {
            old.push(Old {
                to: new.to.clone(),
                aside: None,
                _grip: held,
            });
        }
    }
    let made = if old.is_empty() {
        None
    } else {
        Some(ready(aside)?)
    };
    let exchanged = exchange(&staged, &mut old, made.as_ref(), done);
    // Nothing is held any longer: what is removed next must not be.
    drop(old);
    drop(staged);
    if let Err(error) = exchanged {
        if let Some(made) = made {
            // Empty again, unless something could not be moved back.
            let _ = fs::remove_dir(&made.folder);
        }
        return Err(error);
    }
    // What was moved out just now, and what was moved out earlier and
    // nobody uses any more.
    let made = match made {
        Some(made) => Some(made),
        None if fs::symlink_metadata(aside).is_ok() => ready(aside).ok(),
        None => None,
    };
    if let Some(made) = made {
        done.displaced = made.clear();
        if done.displaced.is_empty() {
            // If something else is in it, it stays.
            let _ = fs::remove_dir(&made.folder);
        }
    }
    Ok(())
}

/// The steps of [`swap`] that change something, and their taking back.
fn exchange(
    staged: &[Staged],
    old: &mut [Old],
    aside: Option<&Aside>,
    done: &mut Done,
) -> Result<(), InstallError> {
    let failed = |doing, path: &Path, code: u32| {
        io(doing, path)(io::Error::from_raw_os_error(code.cast_signed()))
    };
    if let Some(aside) = aside {
        for at in 0..old.len() {
            match aside.take(&old[at].to) {
                Ok(path) => old[at].aside = Some(path),
                Err(code) => {
                    move_back(old, done);
                    return Err(failed("replacing", &old[at].to, code));
                }
            }
        }
    }
    for (at, new) in staged.iter().enumerate() {
        if let Err(code) = move_file(&new.path, &new.to) {
            // The new ones that are in place leave it again, for the old.
            for placed in staged[..at].iter().rev() {
                if move_file(&placed.to, &placed.path).is_err() {
                    done.new.push(placed.name);
                }
            }
            move_back(old, done);
            return Err(failed("putting in place", &new.to, code));
        }
    }
    done.new = staged.iter().map(|new| new.name).collect();
    Ok(())
}

/// Moves the programs that were moved out of their places back into
/// them, the last first. One that cannot be moved back is noted in `done`
/// where it is.
fn move_back(old: &mut [Old], done: &mut Done) {
    for old in old.iter_mut().rev() {
        let Some(aside) = old.aside.take() else {
            continue;
        };
        if move_file(&aside, &old.to).is_err() {
            done.stranded.push(aside);
        }
    }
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
    any_runs(&[path])
}

/// Whether a process of any of `programs` is running, as far as that can
/// be told: a process that cannot be looked at, or that was started by
/// another spelling of the path, is not found. A process without an
/// executable file is at no path, whatever its name.
fn any_runs(programs: &[&Path]) -> bool {
    let wanted: Vec<&str> = programs.iter().filter_map(|path| path.to_str()).collect();
    System.list().is_ok_and(|processes| {
        processes.into_iter().any(|pid| {
            System.details(pid).is_ok_and(|details| {
                matches!(
                    details.image,
                    Some(Image::Path(image))
                        if wanted.iter().any(|wanted| image.eq_ignore_ascii_case(wanted))
                )
            })
        })
    })
}

/// Waits until no process of any of `programs` is seen running, but no
/// longer than `patience`, and returns whether that came about. Nothing
/// may rest on the answer: see [`any_runs`].
fn wait_for_end(programs: &[&Path], patience: Duration) -> bool {
    let deadline = Instant::now() + patience;
    loop {
        if !any_runs(programs) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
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
    // It writes to the console it shares with this process, or would if
    // it were not read here instead, in the code page of that console.
    let said = said(&output.stdout, &output.stderr, output_code_page());
    if output.status.success() {
        Ok(said)
    } else {
        Err(InstallError::Scheduler { doing, said })
    }
}

/// What a program said, for a message: what it wrote to its two outputs
/// in `code_page`, on one line, and no longer than a message should be.
/// What is neither a letter nor a sign counts as a space between words.
fn said(output: &[u8], errors: &[u8], code_page: u32) -> String {
    let mut said = decoded(output, code_page);
    said.push_str(&decoded(errors, code_page));
    let said: String = said
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    said.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(400)
        .collect()
}

/// The code page that a program started by this one writes its text in:
/// that of the console they share. A process without a console has none,
/// and a program it starts gets a console of its own, which begins with
/// the code page Windows has for consoles on this machine.
fn output_code_page() -> u32 {
    // SAFETY: the call takes nothing, and gives zero without a console.
    match unsafe { GetConsoleOutputCP() } {
        // SAFETY: the call takes nothing.
        0 => unsafe { GetOEMCP() },
        code_page => code_page,
    }
}

/// Reads text that was written in `code_page`. A console on a Windows
/// that is not in English writes letters that are not UTF-8, and read as
/// UTF-8 they are lost.
///
/// What the code page has no character for comes out as the replacement
/// character. If Windows does not know the code page at all, the text is
/// read as UTF-8 as far as it is that.
fn decoded(bytes: &[u8], code_page: u32) -> String {
    let utf8 = || String::from_utf8_lossy(bytes).into_owned();
    let Ok(length @ 1..) = i32::try_from(bytes.len()) else {
        return utf8();
    };
    // SAFETY: `bytes` is valid for reads of `length` bytes. With no room
    // given, nothing is written and the room that is needed is returned.
    let needed =
        unsafe { MultiByteToWideChar(code_page, 0, bytes.as_ptr(), length, null_mut(), 0) };
    let Ok(room @ 1..) = usize::try_from(needed) else {
        return utf8();
    };
    let mut units = vec![0u16; room];
    // SAFETY: as above, and `units` is valid for writes of `needed`
    // units, which is how long it is.
    let written = unsafe {
        MultiByteToWideChar(
            code_page,
            0,
            bytes.as_ptr(),
            length,
            units.as_mut_ptr(),
            needed,
        )
    };
    match usize::try_from(written) {
        Ok(written @ 1..) => String::from_utf16_lossy(units.get(..written).unwrap_or(&units)),
        _ => utf8(),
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
///
/// That the log is free says that corelane has put everything back and
/// will change nothing more. It does not say that its process has ended:
/// that comes a moment later.
///
/// With the log comes whether one had it, and so was running.
fn take_log(data: &DataDir) -> Result<(LogFile, bool), InstallError> {
    let class: Vec<u16> = TRAY_WINDOW_CLASS.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = TRAY_WINDOW_TITLE.encode_utf16().chain([0]).collect();
    let deadline = Instant::now() + LEAVING;
    // The windows that were asked already. One that is starting has the
    // log before it has a window, so they are looked for again each time.
    let mut asked = Vec::new();
    let mut taken = false;
    loop {
        match LogFile::open(data.path()) {
            Ok(log) => return Ok((log, taken)),
            Err(error) if error.kind() == io::ErrorKind::ResourceBusy => taken = true,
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
            // SAFETY: posting takes no pointers.
            if !asked.contains(&window) && unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } != 0 {
                // One that could not be asked, as when its queue is full,
                // is asked again next time.
                asked.push(window);
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Removes the programs and their folder, which was found fit or is not
/// there. A program that is in use, this one if it is the installed one,
/// is moved out of the folder and goes when Windows is next started.
/// `ready` gives the folder it is moved to: see [`Aside::ready`]. What
/// is in that folder from before goes too, once nothing uses it.
fn remove_programs(
    place: &Place,
    ready: fn(&Path) -> Result<Aside, InstallError>,
    removed: &mut Removed,
) {
    // Made when the first program turns out to be in use.
    let mut aside = None;
    for name in PROGRAMS {
        for file in [
            place.folder.join(name),
            place.folder.join(format!("{name}.new")),
        ] {
            let error = match fs::remove_file(&file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => error,
                _ => continue,
            };
            let moved = aside
                .get_or_insert_with(|| ready(&place.aside))
                .as_ref()
                .is_ok_and(|aside| aside.take(&file).is_ok());
            if !moved {
                removed.left.push(Left {
                    path: file,
                    why: WhyLeft::Refused(error.to_string()),
                });
            }
        }
    }
    remove_folder(&place.folder, removed);

    // What was moved out just now, and what an installation moved out
    // earlier and nobody uses any more.
    let there = fs::symlink_metadata(&place.aside).is_ok();
    let aside = match aside {
        Some(aside) => aside,
        None if there => ready(&place.aside),
        None => return,
    };
    match aside {
        Ok(aside) => {
            let stay = aside.clear();
            if stay.is_empty() {
                remove_folder(&aside.folder, removed);
            }
            for Displaced {
                path,
                goes_at_restart,
            } in stay
            {
                if goes_at_restart {
                    removed.after_restart.push(path);
                } else {
                    // Out of its folder, but still there after a restart.
                    removed.left.push(Left {
                        path,
                        why: WhyLeft::SetAside,
                    });
                }
            }
        }
        // There, and not fit to remove anything from.
        Err(error) if there => {
            let why = match error {
                InstallError::Unprotected { why, .. } => format!("it cannot be trusted: {why}"),
                other => other.to_string(),
            };
            removed.left.push(Left {
                path: place.aside.clone(),
                why: WhyLeft::Refused(why),
            });
        }
        // It could not be made, and so the programs stayed where they
        // were, which is said above.
        Err(_) => {}
    }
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

/// A folder of corelane's own that programs are moved to, out of the
/// way.
///
/// A program that runs can be neither removed nor replaced, but it can be
/// moved to another name on its drive. So a program that is in the way,
/// of a newer one or of its folder being removed, is moved here, and is
/// removed from here: at once if Windows lets it be, and if not, as it
/// does not while the program still runs, when Windows is next started.
/// Why Windows did not is not found out, and nothing is said about it
/// that would need it.
///
/// The folder is next to the one for the programs. That puts it on the
/// same drive, which is as far as a program can be moved, and among the
/// machine's programs, where only administrators can make anything. It is
/// made with the protection the folder for the programs has and used only
/// if it is found that way, so nobody else can put anything into it, and
/// what is removed from it later by its name is what was put there under
/// that name. A program keeps the protection it had when it is moved, so
/// it is still only administrators who could change it while it waits.
struct Aside {
    folder: PathBuf,
    /// Has Windows remove a file, or a folder if it is empty then, when
    /// it is next started, and says whether Windows took the order.
    at_restart: fn(&Path) -> bool,
}

impl Aside {
    /// Makes the folder at `path` if there is none, and judges what is
    /// there as the folder for the programs is judged.
    fn ready(path: &Path) -> Result<Self, InstallError> {
        make(path, FOLDER_PROTECTION).map_err(|code| InstallError::Os {
            doing: "creating the folder that programs are moved out of the way to",
            code,
        })?;
        check(path, true)?;
        Ok(Self {
            folder: path.to_owned(),
            at_restart: remove_at_restart,
        })
    }

    /// As [`Aside::ready`], for a folder from which nothing is ordered to
    /// be removed when Windows is next started: what cannot be removed
    /// from it is said to stay. See [`Place::ready`].
    fn ready_without_orders(path: &Path) -> Result<Self, InstallError> {
        Ok(Self {
            at_restart: |_| false,
            ..Self::ready(path)?
        })
    }

    /// Moves `file` into the folder, under a name that nothing there has
    /// and that ends in its own, and returns where it is now. The error
    /// is the code Windows gave.
    fn take(&self, file: &Path) -> Result<PathBuf, u32> {
        let name = file
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or(ERROR_INVALID_NAME)?;
        for attempt in 0..100 {
            let aside = self
                .folder
                .join(format!("{}-{attempt}-{name}", std::process::id()));
            match move_file(file, &aside) {
                Ok(()) => return Ok(aside),
                Err(ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS) => {}
                Err(code) => return Err(code),
            }
        }
        Err(ERROR_ALREADY_EXISTS)
    }

    /// Whether a name in the folder is one [`Aside::take`] gives: that of
    /// a program of corelane's, or of a copy that was to become one,
    /// after something else. Nothing else is corelane's to remove.
    fn is_taken(name: &OsStr) -> bool {
        name.to_str().is_some_and(|name| {
            PROGRAMS.iter().any(|program| {
                name.ends_with(&format!("-{program}")) || name.ends_with(&format!("-{program}.new"))
            })
        })
    }

    /// Removes the programs in the folder that nothing uses any more,
    /// whenever they were moved there, and returns those that stay. They
    /// are ordered to be removed when Windows is next started, and the
    /// folder after them: Windows goes through its orders in the order it
    /// was given them, and removes a folder only if it is empty by then.
    ///
    /// A folder nothing stays in is left to whoever called to remove.
    fn clear(&self) -> Vec<Displaced> {
        let mut stay = Vec::new();
        for entry in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            if !Self::is_taken(&entry.file_name()) {
                continue;
            }
            let path = entry.path();
            match fs::remove_file(&path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => stay.push(Displaced {
                    goes_at_restart: (self.at_restart)(&path),
                    path,
                }),
                _ => {}
            }
        }
        if !stay.is_empty() {
            (self.at_restart)(&self.folder);
        }
        stay
    }
}

/// Moves a file to a name that nothing has, on the same drive. The error
/// is the code Windows gave.
///
/// Nothing that is there is replaced, and the file is not copied to
/// another drive, which would make a new file with whatever protection
/// the folder there hands out.
fn move_file(from: &Path, to: &Path) -> Result<(), u32> {
    let from: Vec<u16> = from.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: both paths end with a zero and outlive the call, which is
    // given none of the flags.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } != 0 {
        return Ok(());
    }
    // SAFETY: reads the calling thread's last error code.
    Err(unsafe { GetLastError() })
}

/// Has Windows remove a file, or a folder if it is empty then, when it is
/// next started. This is only ever asked for an [`Aside`] and for what
/// was moved into one: what is removed then is whatever has the name at
/// that time.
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
    use std::io::Read as _;

    use super::*;
    use crate::install::ProgramsKept;
    use crate::testing::TempDir;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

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

    /// A place of a test's own among the machine's programs. It is not
    /// the installation in use, so no corelane is stopped or started for
    /// it, and nothing in it is ordered to be removed at a restart.
    fn test_place(name: &str) -> Place {
        let name = format!("corelane-test-{name}-{}", std::process::id());
        let programs = known_folder(&FOLDERID_ProgramFiles).unwrap();
        Place::among(&programs, &name, &name, false)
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
        // The folder that programs are moved out of the way to is next
        // to it, and so on its drive and among the programs of the
        // machine as well.
        assert!(place.aside.ends_with("corelane.old"));
        assert_eq!(place.aside.parent(), place.folder.parent());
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
                // Every letter of it was read, in whatever language
                // Windows speaks here. Where that is English this shows
                // nothing, since every code page has those letters in
                // the same places: the test below does not depend on it.
                assert!(!said.contains(char::REPLACEMENT_CHARACTER), "{said}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn what_a_program_said_is_read_in_its_code_page_and_put_on_one_line() {
        // As a Windows in Polish writes it, with letters that are not
        // UTF-8, over several lines and to both outputs.
        let output = b"b\x88\xa5d:\r\n  \x88\xa2d\xab\t\x07 ";
        let errors = b"\r\nnie mo\xbena\r\n";
        assert_eq!(
            said(output, errors, 852),
            "b\u{142}\u{105}d: \u{142}\u{f3}d\u{17a} nie mo\u{17c}na"
        );
        // Read as if the console were another, they are other letters,
        // which is what reading every console as one did.
        assert_ne!(said(output, errors, 437), said(output, errors, 852));
        assert!(!said(output, errors, 852).contains(char::REPLACEMENT_CHARACTER));

        // Nothing said is nothing; much said is cut.
        assert_eq!(said(b"", b" \r\n", 852), "");
        assert_eq!(said(&[b'a'; 1000], b"", 852).chars().count(), 400);
    }

    #[test]
    fn text_is_read_in_the_code_page_it_was_written_in() {
        // What a console writes for the last letter of this word where
        // Windows is in English, and in central Europe.
        let written = b"caf\x82";
        assert_eq!(decoded(written, 437), "caf\u{e9}");
        assert_eq!(decoded(written, 852), "caf\u{e9}");
        // Read as UTF-8, which it is not, the letter was lost.
        assert_eq!(String::from_utf8_lossy(written), "caf\u{fffd}");
        // And it is another character where the code page is another.
        assert_eq!(decoded(written, 1252), "caf\u{201a}");
        assert_eq!(decoded(b"\x88\xa2d\xab", 852), "\u{142}\u{f3}d\u{17a}");

        // A console can be set to UTF-8 as well.
        assert_eq!(decoded("caf\u{e9}".as_bytes(), 65001), "caf\u{e9}");
        assert_eq!(decoded(written, 65001), "caf\u{fffd}");

        assert_eq!(decoded(b"", 437), "");
        // A code page Windows does not have leaves what is plain plain.
        assert_eq!(decoded(b"plain", 54321), "plain");
    }

    #[test]
    fn there_is_always_a_code_page_to_read_by() {
        let code_page = output_code_page();
        assert_ne!(code_page, 0);
        // Whatever it is, the letters every code page shares are read.
        assert_eq!(decoded(b"ERROR: 5", code_page), "ERROR: 5");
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
            stage(TRAY, &from, &to),
            Err(InstallError::Unprotected { path, .. }) if path == beside
        ));
        assert_eq!(fs::read_to_string(&to).unwrap(), "old");
        assert!(!beside.exists());

        // What cannot be read leaves no trace either.
        let missing = dir.path().join("missing.exe");
        assert!(matches!(
            stage(TRAY, &missing, &to),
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
        assert!(stage(TRAY, &from, &to).is_err());
        assert!(!beside.exists());
    }

    /// What `file` holds, if it is there.
    fn text_of(file: &Path) -> Option<String> {
        fs::read_to_string(file).ok()
    }

    /// What each of the programs in `folder` holds.
    fn programs_of(folder: &Path) -> [Option<String>; 2] {
        PROGRAMS.map(|name| text_of(&folder.join(name)))
    }

    /// What the programs hold that a test calls the old ones, and the
    /// new ones.
    fn held_by(which: &str) -> [Option<String>; 2] {
        PROGRAMS.map(|name| Some(format!("{which} {name}")))
    }

    /// A folder in `dir` with the old programs in it.
    fn installed_in(dir: &TempDir) -> PathBuf {
        let folder = dir.path().join("programs");
        fs::create_dir(&folder).unwrap();
        for name in PROGRAMS {
            fs::write(folder.join(name), format!("old {name}")).unwrap();
        }
        folder
    }

    /// A copy of each new program beside its place in `folder`, as
    /// installing has them when it begins to put them in place. They are
    /// not judged: among temporary files they would be refused.
    fn staged_in(dir: &TempDir, folder: &Path) -> Vec<Staged> {
        PROGRAMS
            .into_iter()
            .map(|name| {
                let from = dir.path().join(format!("new-{name}"));
                fs::write(&from, format!("new {name}")).unwrap();
                copy_beside(name, &from, &folder.join(name)).unwrap()
            })
            .collect()
    }

    /// Whether nothing is left of the copies [`staged_in`] made.
    fn no_copies_in(folder: &Path) -> bool {
        PROGRAMS
            .iter()
            .all(|name| !folder.join(format!("{name}.new")).exists())
    }

    /// Opens a file as a program does that reads it and will not have it
    /// moved or removed meanwhile.
    fn hold(file: &Path) -> io::Result<File> {
        File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(file)
    }

    #[test]
    fn a_copy_that_does_not_take_its_place_is_removed() {
        let dir = TempDir::new("install-staged");
        let from = dir.path().join("from.exe");
        let to = dir.path().join("to.exe");
        let beside = dir.path().join("to.exe.new");
        fs::write(&from, "new").unwrap();
        let staged = copy_beside(TRAY, &from, &to).unwrap();
        assert_eq!(staged.path, beside);
        assert_eq!(text_of(&beside).as_deref(), Some("new"));
        drop(staged);
        assert!(!beside.exists());
        // One that has taken its place is not there to remove, and what
        // is in its place is not touched.
        let staged = copy_beside(TRAY, &from, &to).unwrap();
        move_file(&staged.path, &staged.to).unwrap();
        drop(staged);
        assert_eq!(text_of(&to).as_deref(), Some("new"));
    }

    #[test]
    fn nobody_gets_to_keep_a_file_that_is_about_to_be_moved_where_it_is() {
        let dir = TempDir::new("install-held");
        let from = dir.path().join("from.exe");
        let to = dir.path().join("to.exe");
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        let sharing = Some(ERROR_SHARING_VIOLATION.cast_signed());

        // The copy of the new program, from when it was made.
        let staged = copy_beside(TRAY, &from, &to).unwrap();
        assert_eq!(hold(&staged.path).unwrap_err().raw_os_error(), sharing);
        // Whoever would have it moved is let in.
        assert_eq!(text_of(&staged.path).as_deref(), Some("new"));

        // The program that is installed, from when it was taken hold of.
        let held = grip(&to).unwrap().unwrap();
        assert_eq!(hold(&to).unwrap_err().raw_os_error(), sharing);
        assert_eq!(text_of(&to).as_deref(), Some("old"));
        drop(held);

        // One that someone holds already cannot be taken hold of, and
        // that is told before anything is moved.
        let holder = hold(&to).unwrap();
        assert_eq!(grip(&to).unwrap_err().raw_os_error(), sharing);
        drop(holder);
        // Nothing there is nothing to move; a folder is not moved.
        assert!(grip(&dir.path().join("missing.exe")).unwrap().is_none());
        grip(dir.path()).unwrap_err();
    }

    #[test]
    fn new_programs_take_free_places_and_the_places_of_old_ones() {
        let dir = TempDir::new("install-swap");
        let folder = dir.path().join("programs");
        let aside = dir.path().join("aside");
        fs::create_dir(&folder).unwrap();

        // Nothing is installed: nothing is moved out of the way, and no
        // folder is made to move it to.
        let mut done = Done::default();
        let nothing_to_move = |_: &Path| panic!("nothing is in the way");
        swap(staged_in(&dir, &folder), &aside, nothing_to_move, &mut done).unwrap();
        assert_eq!(programs_of(&folder), held_by("new"));
        assert_eq!(done.new, PROGRAMS);
        assert_eq!(done.displaced, []);
        assert!(no_copies_in(&folder));
        assert!(!aside.exists());

        // Over an older corelane that nothing uses: its programs are
        // gone afterwards, and so is the folder they went through.
        for name in PROGRAMS {
            fs::write(folder.join(name), format!("old {name}")).unwrap();
        }
        let mut done = Done::default();
        swap(
            staged_in(&dir, &folder),
            &aside,
            |path| Ok(given(path)),
            &mut done,
        )
        .unwrap();
        assert_eq!(programs_of(&folder), held_by("new"));
        assert_eq!(done.new, PROGRAMS);
        assert_eq!(done.displaced, []);
        assert!(no_copies_in(&folder));
        assert!(!aside.exists());
        assert_eq!(ordered(), Vec::<PathBuf>::new());
    }

    #[test]
    fn a_program_that_cannot_be_moved_leaves_every_program_as_it_was() {
        let dir = TempDir::new("install-swap-held");
        let folder = installed_in(&dir);
        let aside = dir.path().join("aside");
        // Someone reads the second program and will not have it moved.
        // Windows does not have such a file replaced either.
        let tray = folder.join(TRAY);
        let holder = hold(&tray).unwrap();

        let mut done = Done::default();
        let nothing_is_moved = |_: &Path| panic!("the first program was to be moved");
        match swap(
            staged_in(&dir, &folder),
            &aside,
            nothing_is_moved,
            &mut done,
        ) {
            Err(InstallError::Io {
                doing: "replacing",
                path,
                error,
            }) => {
                assert_eq!(path, tray);
                assert_eq!(
                    error.raw_os_error(),
                    Some(ERROR_SHARING_VIOLATION.cast_signed())
                );
            }
            other => panic!("{other:?}"),
        }
        // Not the first program new and the second old: both as they
        // were, and nothing left of what was to replace them.
        assert_eq!(programs_of(&folder), held_by("old"));
        assert_eq!(done.new, [""; 0]);
        assert_eq!(done.displaced, []);
        assert_eq!(done.stranded, Vec::<PathBuf>::new());
        assert!(no_copies_in(&folder));
        assert!(!aside.exists());

        // Nor are they moved where there is no folder that can be
        // trusted to move them to: one by the name is the account's own.
        drop(holder);
        fs::create_dir(&aside).unwrap();
        match swap(staged_in(&dir, &folder), &aside, Aside::ready, &mut done) {
            Err(InstallError::Unprotected { path, .. }) => assert_eq!(path, aside),
            other => panic!("{other:?}"),
        }
        assert_eq!(programs_of(&folder), held_by("old"));
        assert_eq!(done.new, [""; 0]);
        assert!(no_copies_in(&folder));
        assert!(aside.is_dir());
        fs::remove_dir(&aside).unwrap();

        // With neither in the way, the same installation goes through.
        swap(
            staged_in(&dir, &folder),
            &aside,
            |path| Ok(given(path)),
            &mut done,
        )
        .unwrap();
        assert_eq!(programs_of(&folder), held_by("new"));
    }

    #[test]
    fn what_was_moved_is_moved_back_when_a_new_program_does_not_take_its_place() {
        let dir = TempDir::new("install-swap-back");
        let folder = installed_in(&dir);
        let aside = dir.path().join("aside");
        let staged = staged_in(&dir, &folder);
        // What keeps the second new program from taking its place, after
        // both old ones were moved out and the first new one is in: here
        // its copy is gone.
        fs::remove_file(&staged[1].path).unwrap();

        let mut done = Done::default();
        match swap(staged, &aside, |path| Ok(given(path)), &mut done) {
            Err(InstallError::Io {
                doing: "putting in place",
                path,
                ..
            }) => assert_eq!(path, folder.join(TRAY)),
            other => panic!("{other:?}"),
        }
        assert_eq!(programs_of(&folder), held_by("old"));
        assert_eq!(done.new, [""; 0]);
        assert_eq!(done.displaced, []);
        assert_eq!(done.stranded, Vec::<PathBuf>::new());
        assert!(no_copies_in(&folder));
        // The folder the old ones went through is gone again, and
        // nothing was ordered to be removed later.
        assert!(!aside.exists());
        assert_eq!(ordered(), Vec::<PathBuf>::new());
    }

    thread_local! {
        /// What a test's [`Aside`] was asked to have removed when Windows
        /// is next started, in the order it was asked.
        static ORDERED: std::cell::RefCell<Vec<PathBuf>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn ordered() -> Vec<PathBuf> {
        ORDERED.with_borrow(Clone::clone)
    }

    /// The folder at `path` as an [`Aside`] that only notes what it is
    /// asked to have removed later. It is not judged: a folder for
    /// temporary files is the account's own, and would be refused.
    fn given(path: &Path) -> Aside {
        fs::create_dir_all(path).unwrap();
        Aside {
            folder: path.to_owned(),
            at_restart: |path| {
                ORDERED.with_borrow_mut(|ordered| ordered.push(path.to_owned()));
                true
            },
        }
    }

    /// As [`given`], where Windows does not take the order.
    fn given_no_order(path: &Path) -> Aside {
        Aside {
            at_restart: |_| false,
            ..given(path)
        }
    }

    #[test]
    fn a_program_that_is_running_is_moved_out_of_the_way_of_the_new_one() {
        let dir = TempDir::new("install-swap-running");
        let folder = installed_in(&dir);
        let aside = dir.path().join("aside");
        let tray = folder.join(TRAY);
        let any = system_directory().unwrap().join("cmd.exe");
        let old = fs::read(&any).unwrap();
        fs::copy(&any, &tray).unwrap();
        let running = Waiting::start(&tray, &system_directory().unwrap());

        // Windows does not have a running program replaced, which is
        // where installing over a corelane that was still leaving ended.
        let probe = dir.path().join("probe");
        fs::write(&probe, "new").unwrap();
        fs::rename(&probe, &tray).unwrap_err();
        assert_eq!(fs::read(&tray).unwrap(), old);

        let mut done = Done::default();
        swap(
            staged_in(&dir, &folder),
            &aside,
            |path| Ok(given(path)),
            &mut done,
        )
        .unwrap();
        assert_eq!(programs_of(&folder), held_by("new"));
        assert_eq!(done.new, PROGRAMS);
        assert!(no_copies_in(&folder));
        // The one that runs is whole, in the folder for such, and is to
        // go with that folder when Windows is next started. The one that
        // nothing used is gone.
        let [moved] = done.displaced.as_slice() else {
            panic!("{:?}", done.displaced);
        };
        assert!(moved.goes_at_restart);
        assert_eq!(moved.path.parent(), Some(aside.as_path()));
        assert_eq!(fs::read(&moved.path).unwrap(), old);
        assert_eq!(fs::read_dir(&aside).unwrap().count(), 1);
        assert_eq!(ordered(), [moved.path.clone(), aside.clone()]);

        // It stays for as long as it runs, and goes with the next
        // installation after that, which finds nothing in its way.
        drop(running);
        let mut done = Done::default();
        swap(
            staged_in(&dir, &folder),
            &aside,
            |path| Ok(given(path)),
            &mut done,
        )
        .unwrap();
        assert_eq!(done.displaced, []);
        assert!(!aside.exists());
    }

    #[test]
    fn programs_that_still_run_are_waited_for_but_not_for_long() {
        let dir = TempDir::new("install-wait");
        let program = dir.path().join("corelane-tray.exe");
        fs::copy(system_directory().unwrap().join("cmd.exe"), &program).unwrap();
        // Nothing runs from it: there is nothing to wait for.
        assert!(wait_for_end(&[&program], Duration::from_secs(30)));

        let running = Waiting::start(&program, &system_directory().unwrap());
        // By the spelling Windows has for it, which is the one that is
        // looked for.
        let Some(Image::Path(image)) = System.details(running.0.id()).unwrap().image else {
            panic!("a program with an executable file is known by its path");
        };
        let image = Path::new(&*image);
        let begun = Instant::now();
        assert!(!wait_for_end(
            &[&program, image],
            Duration::from_millis(300)
        ));
        assert!(begun.elapsed() >= Duration::from_millis(300));

        drop(running);
        assert!(wait_for_end(&[&program, image], Duration::from_secs(30)));
    }

    #[test]
    fn what_is_in_place_is_what_was_done_and_what_is_there() {
        let dir = TempDir::new("install-in-place");
        fs::write(dir.path().join(PROGRAMS[1]), "").unwrap();
        // Nothing was put in place: one program was there before, the
        // other was not.
        let now = Done::default().in_place(dir.path());
        assert_eq!(now.folder, dir.path());
        assert_eq!(
            now.programs,
            [(PROGRAMS[0], InPlace::Nothing), (PROGRAMS[1], InPlace::Old)]
        );
        // What became of a corelane that was running is not known here.
        assert_eq!(now.stopped, Stopped::No);
        assert!(!now.is_a_change());

        // The first was put in place, and the second failed.
        fs::write(dir.path().join(PROGRAMS[0]), "").unwrap();
        let aside = Displaced {
            path: dir.path().join("aside.exe"),
            goes_at_restart: true,
        };
        let stranded = dir.path().join("stranded.exe");
        let now = Done {
            new: vec![PROGRAMS[0]],
            displaced: vec![aside.clone()],
            stranded: vec![stranded.clone()],
        }
        .in_place(dir.path());
        assert_eq!(
            now.programs,
            [(PROGRAMS[0], InPlace::New), (PROGRAMS[1], InPlace::Old)]
        );
        assert_eq!(now.displaced, [aside]);
        assert_eq!(now.stranded, [stranded]);
        assert!(now.is_a_change());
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
        // A journal that could not be read was set aside here once, and
        // is still there, as it is until a person deletes it. It says
        // nothing about the journal of today.
        let set_aside = dir.path().join(crate::journal::DAMAGED);
        fs::write(&set_aside, "not a journal\n").unwrap();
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
        let found = journal.on_record().unwrap();
        assert_eq!(found.listed.unwrap().len(), 1);
        assert!(found.set_aside);
        let (journal, releases) = put_back(journal, dir.path()).unwrap();
        let releases = releases.unwrap();
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].process, target.key);
        assert_eq!(releases[0].outcome, Ok(Released::Restored));
        assert_eq!(System.read(target.key, Property::Priority), Ok(before));
        // Nothing is listed any more, what was set aside is as it was,
        // and the journal is held as before.
        let found = journal.on_record().unwrap();
        assert_eq!(found.listed, Ok(Vec::new()));
        assert!(found.set_aside);
        assert_eq!(fs::read_to_string(&set_aside).unwrap(), "not a journal\n");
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
        let found = journal.on_record().unwrap();
        assert_eq!(found.listed, Ok(Vec::new()));
        assert!(found.set_aside);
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
        let dir = TempDir::new("install-aside");
        let aside = given(&dir.path().join("aside"));
        let file = dir.path().join("corelane.exe");
        fs::write(&file, "program").unwrap();
        let first = aside.take(&file).unwrap();
        assert!(!file.exists());
        assert_eq!(first.parent(), Some(aside.folder.as_path()));
        assert_eq!(fs::read_to_string(&first).unwrap(), "program");
        let name = first.file_name().unwrap();
        assert!(
            name.to_str().unwrap().ends_with("-corelane.exe"),
            "{name:?}"
        );
        assert!(Aside::is_taken(name));

        // The next one gets another name, and the first is not replaced.
        fs::write(&file, "another").unwrap();
        let second = aside.take(&file).unwrap();
        assert_ne!(second, first);
        assert_eq!(fs::read_to_string(&first).unwrap(), "program");
        assert_eq!(fs::read_to_string(&second).unwrap(), "another");

        // What is not there is not moved.
        assert_eq!(aside.take(&file), Err(ERROR_FILE_NOT_FOUND));
    }

    #[test]
    fn programs_are_only_set_aside_where_nobody_else_can_put_anything() {
        // A folder by the name that is the account's own, as any folder
        // among temporary files is, is refused: someone else made it, and
        // could put anything into it.
        let dir = TempDir::new("install-aside-unfit");
        let path = dir.path().join("corelane.old");
        fs::create_dir(&path).unwrap();
        match Aside::ready(&path) {
            Err(InstallError::Unprotected { path: refused, .. }) => assert_eq!(refused, path),
            Err(other) => panic!("{other:?}"),
            Ok(_) => panic!("a folder of the account's own was taken"),
        }
        // So is a file by the name.
        fs::remove_dir(&path).unwrap();
        fs::write(&path, "").unwrap();
        assert!(matches!(
            Aside::ready(&path),
            Err(InstallError::Unprotected {
                why: Unprotected::NotADirectory,
                ..
            })
        ));
    }

    #[test]
    fn what_was_set_aside_goes_now_or_when_windows_is_next_started() {
        let dir = TempDir::new("install-aside-clear");
        let aside = given(&dir.path().join("aside"));
        let any = system_directory().unwrap().join("cmd.exe");
        // One that nothing uses, set aside by an installation long ago;
        // one that is running; and something that is not corelane's.
        let unused = aside.folder.join("1-0-corelane.exe");
        fs::write(&unused, "").unwrap();
        let used = aside.folder.join("1-0-corelane-tray.exe");
        fs::copy(&any, &used).unwrap();
        let foreign = aside.folder.join("notes.txt");
        fs::write(&foreign, "").unwrap();
        assert!(Aside::is_taken(unused.file_name().unwrap()));
        assert!(Aside::is_taken(OsStr::new("1-0-corelane.exe.new")));
        assert!(!Aside::is_taken(foreign.file_name().unwrap()));
        assert!(!Aside::is_taken(OsStr::new("corelane.exe")));

        let running = Waiting::start(&used, &system_directory().unwrap());
        let stay = aside.clear();
        assert_eq!(
            stay,
            [Displaced {
                path: used.clone(),
                goes_at_restart: true
            }]
        );
        assert!(!unused.exists());
        assert!(foreign.exists());
        // The program first and the folder after it, which is the order
        // Windows removes them in, and it removes a folder only once it
        // is empty.
        assert_eq!(ordered(), [used.clone(), aside.folder.clone()]);

        // Where Windows does not take the order, that is what is said.
        let no_order = given_no_order(&aside.folder);
        assert_eq!(
            no_order.clear(),
            [Displaced {
                path: used.clone(),
                goes_at_restart: false
            }]
        );

        // Nothing stays once nothing is in use, and then there is
        // nothing to order.
        drop(running);
        ORDERED.with_borrow_mut(Vec::clear);
        assert_eq!(aside.clear(), []);
        assert!(!used.exists());
        assert!(foreign.exists());
        assert_eq!(ordered(), Vec::<PathBuf>::new());
    }

    /// A place in a folder for temporary files, with nothing in it yet.
    fn place_in(dir: &TempDir) -> Place {
        Place::among(dir.path(), "corelane", "corelane-test", false)
    }

    #[test]
    fn a_program_that_is_in_use_goes_out_of_its_folder_and_the_folder_goes() {
        let dir = TempDir::new("install-remove-in-use");
        let place = place_in(&dir);
        fs::create_dir(&place.folder).unwrap();
        let any = system_directory().unwrap().join("cmd.exe");
        fs::write(place.folder.join(PROGRAMS[0]), "").unwrap();
        let tray = place.folder.join(TRAY);
        fs::copy(&any, &tray).unwrap();
        let running = Waiting::start(&tray, &system_directory().unwrap());

        let mut removed = Removed::default();
        remove_programs(&place, |path| Ok(given(path)), &mut removed);
        // The folder is gone at once. What runs is next to where it was,
        // and goes with the folder it is in when Windows is next started.
        assert!(!place.folder.exists());
        assert_eq!(removed.left, []);
        let [moved] = removed.after_restart.as_slice() else {
            panic!("{removed:?}");
        };
        assert_eq!(moved.parent(), Some(place.aside.as_path()));
        assert_eq!(fs::read(moved).unwrap(), fs::read(&any).unwrap());
        assert_eq!(ordered(), [moved.clone(), place.aside.clone()]);

        // Removing again, when it has ended, takes what is left.
        drop(running);
        let mut removed = Removed::default();
        remove_programs(&place, |path| Ok(given(path)), &mut removed);
        assert_eq!(removed.after_restart, Vec::<PathBuf>::new());
        assert_eq!(removed.left, []);
        assert!(!place.aside.exists());
    }

    #[test]
    fn a_program_that_is_in_use_and_cannot_be_moved_is_said_to_stay() {
        let dir = TempDir::new("install-remove-stays");
        let place = place_in(&dir);
        fs::create_dir(&place.folder).unwrap();
        let tray = place.folder.join(TRAY);
        fs::copy(system_directory().unwrap().join("cmd.exe"), &tray).unwrap();
        let _running = Waiting::start(&tray, &system_directory().unwrap());

        // The folder to move it to is there, and is the account's own, as
        // any folder among temporary files is. It cannot be trusted, so
        // nothing is moved into it and nothing is removed from it.
        fs::create_dir(&place.aside).unwrap();
        let earlier = place.aside.join("1-0-corelane.exe");
        fs::write(&earlier, "").unwrap();
        let mut removed = Removed::default();
        remove_programs(&place, Aside::ready, &mut removed);
        assert!(earlier.is_file());
        assert!(tray.is_file());
        let [program, folder, aside] = removed.left.as_slice() else {
            panic!("{removed:?}");
        };
        assert_eq!(program.path, tray);
        assert!(matches!(program.why, WhyLeft::Refused(_)));
        assert_eq!(folder.path, place.folder);
        assert_eq!(folder.why, WhyLeft::NotEmpty);
        // That folder stays as well, and is said to.
        assert_eq!(aside.path, place.aside);
        assert!(
            matches!(&aside.why, WhyLeft::Refused(why) if why.starts_with("it cannot be trusted")),
            "{aside:?}"
        );
        assert_eq!(removed.after_restart, Vec::<PathBuf>::new());

        // Where Windows does not take the order to remove it later, the
        // program is out of its folder, and said to stay where it is.
        fs::remove_file(&earlier).unwrap();
        let mut removed = Removed::default();
        remove_programs(&place, |path| Ok(given_no_order(path)), &mut removed);
        assert!(!place.folder.exists());
        let [moved] = removed.left.as_slice() else {
            panic!("{removed:?}");
        };
        assert_eq!(moved.path.parent(), Some(place.aside.as_path()));
        assert_eq!(moved.why, WhyLeft::SetAside);
    }

    /// A program that runs, and does nothing, until this is dropped.
    struct Waiting(std::process::Child);

    impl Waiting {
        /// Starts `program`, which is `cmd.exe` of Windows or a copy of
        /// it, with `folder` as its current folder, and returns once it
        /// runs there. A program takes its current folder, and keeps it
        /// from being removed, as it starts up, which is after Windows
        /// has said that it was started.
        fn start(program: &Path, folder: &Path) -> Self {
            // `pause` says that it waits, and then waits for a key that
            // never comes through the pipe.
            let mut child = Command::new(program)
                .args(["/c", "pause"])
                .current_dir(folder)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            // The first of what it says is enough: it runs by then.
            let mut said = [0];
            child
                .stdout
                .as_mut()
                .unwrap()
                .read_exact(&mut said)
                .unwrap();
            Self(child)
        }
    }

    impl Drop for Waiting {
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
        let inside = Waiting::start(&system_directory().unwrap().join("cmd.exe"), &folder);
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

    /// Removes what an elevated test installed, however it ends.
    struct Cleanup(Place);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = uninstall_at(&self.0);
            let _ = fs::remove_dir_all(&self.0.folder);
            let _ = fs::remove_dir_all(&self.0.aside);
        }
    }

    /// What Task Scheduler has under the name of `place`, in full; `None`
    /// if nothing.
    fn registered(place: &Place) -> Option<String> {
        let output = Command::new(system_directory().unwrap().join("schtasks.exe"))
            .args(["/Query", "/TN", &place.task, "/XML"])
            .output()
            .unwrap();
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Part of the elevated test below, which has installed to `place`
    /// and finds it installed again afterwards.
    fn a_file_others_can_change_is_not_installed_next_to(place: &Place, source: &Path) {
        // A file in the folder that others may change is not installed
        // next to, and the task that starts a program from that folder
        // is removed. The programs stay as they are.
        let foreign = place.folder.join("foreign.txt");
        fs::write(&foreign, "").unwrap();
        let opened_up = Command::new(system_directory().unwrap().join("icacls.exe"))
            .arg(&foreign)
            .args(["/grant", "*S-1-5-32-545:(M)"])
            .output()
            .unwrap();
        assert!(opened_up.status.success());
        match install_at(place, source) {
            Err(InstallError::Partly { error, now }) => {
                match *error {
                    InstallError::Unprotected { path, why } => {
                        assert_eq!(path, foreign);
                        assert_eq!(why, Unprotected::AccessList);
                    }
                    other => panic!("{other:?}"),
                }
                assert_eq!(now.task, Disarmed::Removed);
                assert_eq!(now.stopped, Stopped::No);
                assert!(
                    now.programs
                        .iter()
                        .all(|(_, program)| *program == InPlace::Old),
                    "{now:?}"
                );
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(registered(place), None);
        for program in PROGRAMS {
            assert!(!place.folder.join(format!("{program}.new")).exists());
        }
        // With no task left to remove, the refusal is all there is.
        assert!(matches!(
            install_at(place, source),
            Err(InstallError::Unprotected { .. })
        ));
        // Put right, the folder is installed into again, and the task is
        // back.
        fs::remove_file(&foreign).unwrap();
        install_at(place, source).unwrap();
        assert!(registered(place).is_some());
    }

    /// Part of the elevated test below, and the last: it leaves the
    /// programs in a folder that is not corelane's to remove from.
    fn a_folder_others_were_let_into_keeps_its_programs_and_loses_the_task(
        place: &Place,
        source: &Path,
    ) {
        // A folder that others were let into after installing: the task
        // goes all the same, and nothing in the folder is touched.
        install_at(place, source).unwrap();
        let opened_up = Command::new(system_directory().unwrap().join("icacls.exe"))
            .arg(&place.folder)
            .args(["/grant", "*S-1-5-32-545:(OI)(CI)(M)"])
            .output()
            .unwrap();
        assert!(opened_up.status.success());
        let removed = uninstall_at(place).unwrap();
        assert!(removed.task);
        assert_eq!(registered(place), None);
        assert_eq!(
            removed.programs_kept,
            Some(ProgramsKept::Untrusted {
                path: place.folder.clone(),
                why: Unprotected::AccessList,
            })
        );
        assert!(!removed.is_complete());
        for program in PROGRAMS {
            assert!(place.folder.join(program).is_file());
        }
        // Nor is such a folder installed into again.
        assert!(matches!(
            install_at(place, source),
            Err(InstallError::Unprotected { path, .. }) if path == place.folder
        ));
        assert_eq!(registered(place), None);
    }

    #[test]
    #[ignore = "needs administrator rights"]
    fn elevated_programs_are_installed_for_administrators_to_change_and_removed_again() {
        let source = stand_ins("install-elevated");
        let place = Cleanup(test_place("elevated"));
        let query = || registered(&place.0);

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
        assert_eq!(installed.displaced, []);
        check(&place.0.folder, true).unwrap();
        for program in PROGRAMS {
            let file = place.0.folder.join(program);
            assert!(file.is_file(), "{}", file.display());
            check(&file, false).unwrap();
        }
        let task = query().unwrap();
        // What is registered names the account, so it is not printed
        // when something is wrong with it.
        assert!(task.contains("HighestAvailable"));
        assert!(task.contains(&place.0.folder.join(TRAY).display().to_string()));
        assert!(task.contains(&account().unwrap()));

        // Installing again puts the same programs in the places of the
        // ones that are there, which go through the folder next to it and
        // are gone afterwards, and that folder with them. From where it
        // is installed, there is nothing to put anywhere.
        let again = install_at(&place.0, source.path()).unwrap();
        assert_eq!(again.displaced, []);
        assert!(!place.0.aside.exists());
        for program in PROGRAMS {
            assert_eq!(
                fs::read(place.0.folder.join(program)).unwrap(),
                fs::read(source.path().join(program)).unwrap()
            );
            assert!(!place.0.folder.join(format!("{program}.new")).exists());
        }
        install_at(&place.0, &place.0.folder).unwrap();

        a_file_others_can_change_is_not_installed_next_to(&place.0, source.path());

        let removed = uninstall_at(&place.0).unwrap();
        assert!(removed.task);
        assert!(removed.after_restart.is_empty(), "{removed:?}");
        assert!(removed.left.is_empty(), "{removed:?}");
        assert!(!place.0.folder.exists());
        assert!(!place.0.aside.exists());
        assert_eq!(query(), None);

        // Removing what is not there is no error.
        let again = uninstall_at(&place.0).unwrap();
        assert!(!again.task);
        assert!(again.is_complete());

        a_folder_others_were_let_into_keeps_its_programs_and_loses_the_task(
            &place.0,
            source.path(),
        );
    }
}

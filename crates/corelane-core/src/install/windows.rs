//! Installing and removing corelane on Windows.
//!
//! The folder is created together with its protection, and judged before
//! anything is put in it and again once everything is: the task that is
//! registered last runs what is in it with administrator rights, without
//! asking. Task Scheduler is told through `schtasks.exe`, started from
//! the Windows directory by its full path, and reads the task from a file
//! in the data directory, which only administrators can write to.

use std::ffi::{OsStr, OsString, c_void};
use std::fs;
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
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
    FOLDER_PROTECTION, InstallError, PROGRAMS, TASK, TRAY, TRAY_WINDOW_CLASS, TRAY_WINDOW_TITLE,
    task,
};
use crate::datadir::{
    DataDir, Unprotected, inspect, is_administrator, judge_readable, judge_readable_directory, make,
};
use crate::journal::{Journal, JournalError};
use crate::logfile::LogFile;
use crate::paths::known_folder;

/// Name of the folder for the programs, among the machine's programs.
const FOLDER: &str = "corelane";

/// How long corelane is given to stop when it is asked to.
const LEAVING: Duration = Duration::from_secs(15);

/// What came of installing.
#[derive(Debug)]
pub struct Installed {
    /// Where the programs are now.
    pub folder: PathBuf,
    /// Whether corelane was started. It starts by itself at the next
    /// sign-in either way.
    pub started: bool,
}

/// What came of removing.
#[derive(Debug, Default)]
pub struct Removed {
    /// Whether there was a task to remove.
    pub task: bool,
    /// What could not be removed while it is in use, and goes when
    /// Windows is next started: where it is now, which need not be where
    /// it was.
    pub after_restart: Vec<PathBuf>,
    /// What could not be removed and stays.
    pub left: Vec<PathBuf>,
    /// The data directory, if it was kept because it still says what to
    /// put back on running programs.
    pub data_kept: Option<PathBuf>,
}

/// Where corelane is installed, and under which name Windows starts it.
struct Place {
    folder: PathBuf,
    task: String,
    /// Whether this is the installation in use, whose program in the
    /// notification area is to be stopped and started. Not so in tests.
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
/// not stop, when the folder cannot be trusted, or when a step fails. What
/// was done up to then stays done; installing again finishes it, and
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
/// the data directory unless it still holds what is to be put back.
///
/// # Errors
///
/// Returns an [`InstallError`] when this process has no administrator
/// rights, when corelane is running and does not stop, or when a step
/// fails.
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
    if place.live {
        stop_tray(&data)?;
    }

    make(&place.folder, FOLDER_PROTECTION).map_err(|code| InstallError::Os {
        doing: "creating the folder for the programs",
        code,
    })?;
    // Whether it was created just now or was there before, it is judged
    // the same way, before anything is put in it.
    check(&place.folder, true)?;
    if !same_place(source, &place.folder) {
        for name in PROGRAMS {
            copy(&source.join(name), &place.folder.join(name))?;
        }
    }
    // And everything in it, now that nobody else can add to it: what was
    // there before, and what was just copied.
    let listing = "listing";
    for entry in fs::read_dir(&place.folder).map_err(io(listing, &place.folder))? {
        let entry = entry.map_err(io(listing, &place.folder))?;
        check(&entry.path(), false)?;
    }

    register(place, &data)?;
    let started = place.live
        && schtasks(
            "starting corelane",
            &[
                OsStr::new("/Run"),
                OsStr::new("/TN"),
                OsStr::new(&place.task),
            ],
        )
        .is_ok();
    Ok(Installed {
        folder: place.folder.clone(),
        started,
    })
}

fn uninstall_at(place: &Place) -> Result<Removed, InstallError> {
    if !is_administrator() {
        return Err(InstallError::NeedsAdministrator);
    }
    let data = DataDir::find()?;
    if place.live
        && let Some(data) = &data
    {
        stop_tray(data)?;
    }
    let mut removed = Removed::default();

    // The task first: from here on nothing starts what is being removed.
    let name = [OsStr::new("/TN"), OsStr::new(&place.task)];
    if schtasks(
        "looking for the task",
        &[&[OsStr::new("/Query")], &name[..]].concat(),
    )
    .is_ok()
    {
        schtasks(
            "removing the task",
            &[&[OsStr::new("/Delete")], &name[..], &[OsStr::new("/F")]].concat(),
        )?;
        removed.task = true;
    }

    remove_programs(&place.folder, &mut removed)?;
    if place.live
        && let Some(data) = data
    {
        remove_data(data, &mut removed)?;
    }
    Ok(removed)
}

/// Whether two paths lead to the same folder.
fn same_place(one: &Path, other: &Path) -> bool {
    match (fs::canonicalize(one), fs::canonicalize(other)) {
        (Ok(one), Ok(other)) => one == other,
        _ => false,
    }
}

/// Refuses what could be changed by someone who is not an administrator:
/// the folder for the programs, or something in it.
fn check(path: &Path, folder: bool) -> Result<(), InstallError> {
    let (attributes, protection) = inspect(path).map_err(|code| InstallError::Os {
        doing: "looking at what is installed",
        code,
    })?;
    // A link was looked at itself rather than followed, and is refused:
    // where it leads is up to whoever made it.
    let judged = if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        Err(Unprotected::Link)
    } else if folder && attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
        Err(Unprotected::NotADirectory)
    } else if folder {
        judge_readable_directory(&protection)
    } else {
        judge_readable(&protection)
    };
    judged.map_err(|why| InstallError::Unprotected {
        path: path.to_owned(),
        why,
    })
}

/// Puts a copy of `from` in the place of `to`. The copy is made beside it
/// and moved over it, so that what is there is either the old program or
/// the new one, whole.
fn copy(from: &Path, to: &Path) -> Result<(), InstallError> {
    let mut beside = to.as_os_str().to_owned();
    beside.push(".new");
    let beside = PathBuf::from(beside);
    fs::copy(from, &beside).map_err(io("copying to", &beside))?;
    // A file that was downloaded says so in a stream of its own, which is
    // copied along. Installing is the decision to trust it; left there,
    // Windows would ask again where nobody can answer.
    let mut mark = beside.as_os_str().to_owned();
    mark.push(":Zone.Identifier");
    let _ = fs::remove_file(PathBuf::from(mark));
    if let Err(error) = fs::rename(&beside, to) {
        let _ = fs::remove_file(&beside);
        return Err(io("replacing", to)(error));
    }
    Ok(())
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

/// Whether corelane is in the notification area: it is the one that has
/// the log.
fn tray_runs(data: &DataDir) -> bool {
    matches!(
        LogFile::open(data.path()),
        Err(error) if error.kind() == io::ErrorKind::ResourceBusy
    )
}

/// Asks the program in the notification area to leave, which puts back
/// everything it changed, and waits until it has.
///
/// Its window is found by its class, which any program can give a window
/// of its own. That costs such a program a closed window and nothing
/// else: whether corelane has left is read from the data directory, where
/// only corelane can hold the log.
fn stop_tray(data: &DataDir) -> Result<(), InstallError> {
    if !tray_runs(data) {
        return Ok(());
    }
    let class: Vec<u16> = TRAY_WINDOW_CLASS.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = TRAY_WINDOW_TITLE.encode_utf16().chain([0]).collect();
    let mut window = null_mut();
    loop {
        // SAFETY: both texts end with a zero and outlive the call.
        window = unsafe { FindWindowExW(null_mut(), window, class.as_ptr(), title.as_ptr()) };
        if window.is_null() {
            break;
        }
        // SAFETY: posting takes no pointers.
        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
    }
    let deadline = Instant::now() + LEAVING;
    while tray_runs(data) {
        if Instant::now() >= deadline {
            return Err(InstallError::StillRunning);
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Removes the programs and their folder. What is in use, this program if
/// it is the installed one, is moved out of the folder and goes when
/// Windows is next started.
fn remove_programs(folder: &Path, removed: &mut Removed) -> Result<(), InstallError> {
    let Ok((attributes, _)) = inspect(folder) else {
        // Nothing there.
        return Ok(());
    };
    // What a link leads to is not corelane's to remove.
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(InstallError::Unprotected {
            path: folder.to_owned(),
            why: Unprotected::Link,
        });
    }
    for name in PROGRAMS {
        for file in [folder.join(name), folder.join(format!("{name}.new"))] {
            match fs::remove_file(&file) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => match remove_later(&file) {
                    Some(now_at) => removed.after_restart.push(now_at),
                    None => return Err(io("removing", &file)(error)),
                },
            }
        }
    }
    if fs::remove_dir(folder).is_err() {
        // Something that is not corelane's is in it, or a program that
        // could not be moved out still is.
        removed.left.push(folder.to_owned());
    }
    Ok(())
}

/// Sees to it that a program that is running, and so cannot be removed,
/// is gone after the next start of Windows. Returns where it is until
/// then, or `None` if that could not be arranged.
///
/// A running program can be moved though, so it is moved out of the way
/// first, under a name of its own in the Windows folder for temporary
/// files. Its folder can then go at once, and what Windows removes later
/// is that one file and never a corelane installed again in the meantime.
/// The file keeps the protection it had, so it is still only
/// administrators who could change it while it waits.
fn remove_later(file: &Path) -> Option<PathBuf> {
    let name = file.file_name()?.to_str()?;
    let aside = system_directory()
        .ok()?
        .parent()?
        .join("Temp")
        .join(format!("corelane-removed-{}-{name}", std::process::id()));
    let now_at = if fs::rename(file, &aside).is_ok() {
        aside
    } else {
        // Another drive, perhaps. Then it waits where it is.
        file.to_owned()
    };
    let path: Vec<u16> = now_at.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the path ends with a zero and outlives the call; no new
    // name means removal.
    let arranged = unsafe { MoveFileExW(path.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) } != 0;
    arranged.then_some(now_at)
}

/// Removes the data directory, unless it still says what is to be put
/// back on running programs.
fn remove_data(data: DataDir, removed: &mut Removed) -> Result<(), InstallError> {
    let path = data.path().to_owned();
    match Journal::open(&path) {
        Err(JournalError::InUse) => return Err(InstallError::StillRunning),
        Err(JournalError::Full) => {}
        Err(JournalError::Io { doing, error }) => {
            return Err(InstallError::Io { doing, path, error });
        }
        Ok((journal, _)) => {
            if !journal.is_empty() {
                removed.data_kept = Some(path);
                return Ok(());
            }
        }
    }
    // Let go of, or it could not be removed.
    drop(data);
    let entries = fs::read_dir(&path).map_err(io("listing", &path))?;
    for entry in entries.flatten() {
        // corelane keeps files there and nothing else. A folder is not
        // its own, and stays, with the directory around it.
        let _ = fs::remove_file(entry.path());
    }
    if fs::remove_dir(&path).is_err() {
        removed.left.push(path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn a_copy_takes_the_place_of_what_was_there_whole() {
        let dir = TempDir::new("install-copy");
        let from = dir.path().join("from.exe");
        let to = dir.path().join("to.exe");
        fs::write(&from, "new").unwrap();
        fs::write(&to, "old").unwrap();
        copy(&from, &to).unwrap();
        assert_eq!(fs::read_to_string(&to).unwrap(), "new");
        assert!(!dir.path().join("to.exe.new").exists());

        // What cannot be copied leaves what was there as it was.
        let missing = dir.path().join("missing.exe");
        assert!(copy(&missing, &to).is_err());
        assert_eq!(fs::read_to_string(&to).unwrap(), "new");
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
        assert!(registered.contains("HighestAvailable"), "{registered}");
        assert!(
            registered.contains(&place.0.folder.join(TRAY).display().to_string()),
            "{registered}"
        );
        assert!(registered.contains(&account().unwrap()), "{registered}");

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
    }
}

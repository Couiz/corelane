//! Putting corelane where Windows starts it from when its owner signs in.
//!
//! Installing copies the programs to a folder of their own among the
//! machine's programs and registers a task that starts the one for the
//! notification area, with administrator rights, whenever the person who
//! installed it signs in. That task is why the folder matters: whoever
//! could change a program in it would have administrator rights at the
//! next sign-in, with nobody asked. So the folder is made with a
//! protection of corelane's choosing, and neither it nor anything in it is
//! used unless only administrators can change it.
//!
//! What the task says, and what is removed in which order, is decided
//! here, where no operating system is needed; copying files and talking to
//! Windows is in `windows`.

use std::fmt::{self, Write as _};
use std::io;
use std::path::{Path, PathBuf};

use crate::apply::Release;
use crate::datadir::{DataDirError, Unprotected};
#[cfg(any(windows, test))]
use crate::journal::OnRecord;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{Installation, Programs, install, installation, uninstall};

/// Name of the task Windows starts corelane by.
pub const TASK: &str = "corelane";

/// The program for the notification area, which the task starts.
pub const TRAY: &str = "corelane-tray.exe";

/// The programs that are installed.
pub const PROGRAMS: [&str; 2] = ["corelane.exe", TRAY];

/// Class of the window by which the program in the notification area is
/// found and asked to leave.
pub const TRAY_WINDOW_CLASS: &str = "corelane-tray";

/// Title of that window.
pub const TRAY_WINDOW_TITLE: &str = "corelane";

/// How the folder for the programs is protected, in the language Windows
/// has for it: owned by Administrators; full access for SYSTEM and for
/// Administrators, reading and running for the users of the machine, all
/// of it passed on to everything inside; nothing passed down from the
/// folder above.
#[cfg(windows)]
pub(crate) const FOLDER_PROTECTION: &str =
    "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";

/// Why the data directory was kept when corelane was removed: what is
/// true of the record in it. Each of these is a fact by itself, and more
/// than one may hold; the directory is kept when any does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Kept {
    /// Its journal lists changes that could not be put back on running
    /// programs.
    pub pending: bool,
    /// Its journal cannot be read: what it lists is not known.
    pub unreadable: bool,
    /// An earlier journal that could not be read was set aside in it, and
    /// is still there: what corelane had changed then is not known,
    /// whatever the journal lists now.
    pub set_aside: bool,
}

impl Kept {
    /// Whether there is a reason to keep the directory.
    #[must_use]
    pub fn holds(self) -> bool {
        self.pending || self.unreadable || self.set_aside
    }
}

/// What came of installing.
#[derive(Debug)]
pub struct Installed {
    /// Where the programs are now.
    pub folder: PathBuf,
    /// Whether corelane was started and is seen to be running. It starts
    /// by itself at the next sign-in either way.
    pub started: bool,
    /// The programs of an older corelane that could not be removed yet.
    pub displaced: Vec<Displaced>,
}

/// A program that was installed before, is out of the folder for the
/// programs, and could not be removed from where it was moved to.
///
/// That is what comes of a program that is still running: it can be
/// moved, but not removed. It is not the only way to get here, and
/// nothing here has found out which it was: Windows refuses to remove a
/// file for other reasons too, and what is said goes no further than
/// what is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Displaced {
    /// Where it is now.
    pub path: PathBuf,
    /// Whether Windows removes it when it is next started. If not, it
    /// stays there until someone deletes it.
    pub goes_at_restart: bool,
}

impl fmt::Display for Displaced {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "A program that was installed before could not be removed yet, as one that is \
             still running cannot. It is now {}",
            self.path.display()
        )?;
        f.write_str(if self.goes_at_restart {
            " and goes when Windows is next started."
        } else {
            ", and Windows did not take the order to remove it when it is next started: \
             delete it yourself later."
        })
    }
}

/// What is in the place of a program after an installation that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InPlace {
    /// The program that was being installed.
    New,
    /// What was there before installing began.
    Old,
    /// Nothing.
    Nothing,
}

/// What became of a corelane that was running when an installation began
/// which then failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stopped {
    /// None was asked to leave: none was running, or installing did not
    /// get as far as asking.
    #[default]
    No,
    /// It left when it was asked to, and the task that starts corelane
    /// was asked to start it again: it is seen to be running.
    StartedAgain,
    /// It left when it was asked to, and the task that starts corelane
    /// was asked to start it again, but it is not seen to be running:
    /// there may be no such task, or nothing for it to start.
    NotSeenToStart,
    /// It left when it was asked to, and nothing was asked to start it
    /// again: what it would be started from cannot be trusted.
    NotStarted,
}

/// What became of the task that starts corelane at sign-in when
/// installing found that others could change what it starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Disarmed {
    /// Nothing of the kind was found, and the task was not touched: if
    /// there was one, there still is.
    #[default]
    No,
    /// There was no task to remove.
    NoTask,
    /// It was removed.
    Removed,
    /// It could not be removed, and why.
    NotRemoved(String),
}

/// What is in place after an installation that failed part of the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HalfInstalled {
    /// The folder for the programs.
    pub folder: PathBuf,
    /// Each program by name, with what is in its place in the folder.
    pub programs: Vec<(&'static str, InPlace)>,
    /// The programs of an older corelane that are out of the folder and
    /// could not be removed yet.
    pub displaced: Vec<Displaced>,
    /// Where the programs of an older corelane are that were moved out
    /// of their places for the new ones and could not be moved back when
    /// those did not take the places after all.
    pub stranded: Vec<PathBuf>,
    /// What became of a corelane that was running.
    pub stopped: Stopped,
    /// What became of the task, where what it starts cannot be trusted.
    pub task: Disarmed,
}

impl HalfInstalled {
    /// Whether anything is, or for a while was, different from when
    /// installing began, or something is left to say beyond why it
    /// failed.
    #[must_use]
    pub fn is_a_change(&self) -> bool {
        self.stopped != Stopped::No
            || matches!(self.task, Disarmed::Removed | Disarmed::NotRemoved(_))
            || self.changed()
    }

    /// Whether what is in the folder for the programs, or next to it, is
    /// not what was there.
    fn changed(&self) -> bool {
        self.any_new() || !self.displaced.is_empty() || !self.stranded.is_empty()
    }

    fn any_new(&self) -> bool {
        self.programs
            .iter()
            .any(|(_, in_place)| *in_place == InPlace::New)
    }
}

impl fmt::Display for HalfInstalled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let folder = self.folder.display();
        let changed = self.changed();
        if changed {
            write!(f, "Installing stopped part of the way: in {folder}")?;
            for (at, (name, in_place)) in self.programs.iter().enumerate() {
                let last = at > 0 && at + 1 == self.programs.len();
                let joined = if last { " and " } else { ", " };
                let what = match in_place {
                    InPlace::New => "is the new program",
                    InPlace::Old => "is the one that was there before",
                    InPlace::Nothing => "is not there",
                };
                write!(f, "{joined}{name} {what}")?;
            }
            f.write_str(".")?;
            for stranded in &self.stranded {
                write!(
                    f,
                    " A program that was there before could not be moved back to its place, \
                     and is now {}.",
                    stranded.display()
                )?;
            }
            for displaced in &self.displaced {
                write!(f, " {displaced}")?;
            }
        } else {
            write!(f, "What is installed in {folder} was not changed")?;
        }
        match (&self.task, changed) {
            // Registering is the last step that can fail, so no failure
            // comes after it.
            (Disarmed::No | Disarmed::NoTask, true) => f.write_str(
                " No task was registered: if one was there before, it still is, and starts \
                 what is in that folder.",
            )?,
            (Disarmed::No | Disarmed::NoTask, false) => {
                f.write_str(", and neither was a task that starts it when you sign in.")?;
            }
            (Disarmed::Removed, _) => write!(
                f,
                "{} corelane no longer starts when you sign in: the task that started it, \
                 with administrator rights, was removed, because others could change what it \
                 starts.",
                if changed { "" } else { "." }
            )?,
            (Disarmed::NotRemoved(why), _) => write!(
                f,
                "{} The task that starts corelane with administrator rights when you sign in \
                 was to be removed, because others could change what it starts, and could \
                 not be: {why}. `corelane uninstall` removes it before anything else.",
                if changed { "" } else { "." }
            )?,
        }
        f.write_str(match self.stopped {
            Stopped::No => "",
            Stopped::StartedAgain => {
                " corelane was running and was asked to leave for this; it has been started \
                 again."
            }
            Stopped::NotSeenToStart => {
                " corelane was running and was asked to leave for this; it was not seen to \
                 start again when the task was asked to start it, so start it yourself."
            }
            Stopped::NotStarted => {
                " corelane was running and was asked to leave for this; it has not been \
                 started again."
            }
        })?;
        f.write_str(if self.task == Disarmed::No {
            " Run `corelane install` again to finish"
        } else {
            " Run `corelane install` again once that is put right"
        })
    }
}

/// What came of removing.
#[derive(Debug, Default)]
pub struct Removed {
    /// Whether there was a task to remove. It is gone.
    pub task: bool,
    /// What became of the listening for process starts that a corelane
    /// which was ended had left going.
    pub listening: Listening,
    /// What came of the changes that were still on record, with no
    /// corelane left to put them back: removing did that itself. Empty
    /// when nothing was on record, which is the rule.
    pub put_back: Vec<Release>,
    /// Why the programs were left where they are, if they were.
    pub programs_kept: Option<ProgramsKept>,
    /// The programs that could not be removed, as one that is still
    /// running cannot, and go when Windows is next started: where each
    /// is now, which is not where it was.
    pub after_restart: Vec<PathBuf>,
    /// What could not be removed and stays, and why.
    pub left: Vec<Left>,
    /// The data directory, if it was kept, and why.
    pub data_kept: Option<(PathBuf, Kept)>,
}

impl Removed {
    /// Whether nothing of corelane stays that removing is there to take
    /// away. What goes when Windows is next started counts as gone.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.programs_kept.is_none()
            && self.left.is_empty()
            && self.data_kept.is_none()
            && !matches!(self.listening, Listening::NotStopped(_))
    }
}

/// What became of the listening for process starts that a corelane left
/// going when it was ended without the chance to stop it. Windows keeps
/// such a session until it is stopped or restarted, and once corelane is
/// removed nothing is left that would stop it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Listening {
    /// None was left going.
    #[default]
    NotLeft,
    /// One was left going, and was stopped.
    Stopped,
    /// Whether one was left could not be told, or it could not be
    /// stopped; the text is why.
    NotStopped(String),
}

/// Something that could not be removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    /// Where it is.
    pub path: PathBuf,
    /// Why it stays.
    pub why: WhyLeft,
}

/// Why something could not be removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhyLeft {
    /// It is a folder that still holds something: what is not
    /// corelane's, which it does not remove, or what it could not remove.
    NotEmpty,
    /// It is a folder that is empty and in use. A program that has it as
    /// its current folder, such as a terminal opened in it, does that.
    InUse,
    /// It is a program that could not be removed, as one that is still
    /// running cannot. It was moved out of its folder, to here, but
    /// Windows did not take the order to remove it when it is next
    /// started.
    SetAside,
    /// Windows would not remove it; the text is what it said.
    Refused(String),
}

/// Why the programs were not removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgramsKept {
    /// Their folder could be changed by someone who is not an
    /// administrator, so what is in it is not known to be corelane's, and
    /// is not corelane's to remove.
    Untrusted {
        /// The folder.
        path: PathBuf,
        /// What is wrong with it.
        why: Unprotected,
    },
    /// Changes are on record that could not be put back. `corelane reset`
    /// tries them again, and it is one of the programs.
    ForReset,
}

/// What the folder for the programs is found to be when corelane is to be
/// removed from it.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Folder {
    /// There is none.
    Missing,
    /// Only administrators can change it: what is in it is corelane's.
    Fit,
    /// Others could change it.
    Unfit {
        /// The folder.
        path: PathBuf,
        /// What is wrong with it.
        why: Unprotected,
    },
}

/// What installing takes, one step at a time. The order is not decided
/// by whoever takes the steps: see [`install_with`].
#[cfg(any(windows, test))]
pub(crate) trait Installing {
    /// Makes the folder for the programs if there is none, and judges it
    /// and everything in it. The error is an
    /// [`InstallError::Unprotected`] where others could change it.
    fn judge(&mut self) -> Result<(), InstallError>;

    /// Removes the task that starts corelane at sign-in, and returns
    /// whether there was one.
    fn disarm(&mut self) -> Result<bool, InstallError>;

    /// Makes the copies of the new programs, beside the places they are
    /// to take, and judges them. Nothing that is installed is touched.
    fn stage(&mut self) -> Result<(), InstallError>;

    /// Sees to it that no corelane runs, and that none starts before
    /// [`Installing::start`]. Returns whether one was running, and left
    /// when it was asked to.
    fn quieten(&mut self) -> Result<bool, InstallError>;

    /// Puts the new programs in the places of the ones that are
    /// installed, all of them or none, and returns the old ones that
    /// could not be removed yet.
    fn swap(&mut self) -> Result<Vec<Displaced>, InstallError>;

    /// Has Windows start corelane when the account signs in.
    fn register(&mut self) -> Result<(), InstallError>;

    /// Lets corelane start again and asks the task to start it. Returns
    /// whether it is then seen to be running.
    fn start(&mut self) -> bool;

    /// What is in place now, for an installation that ends here without
    /// having come to its end.
    fn in_place(&mut self) -> HalfInstalled;

    /// The folder for the programs.
    fn folder(&self) -> PathBuf;
}

/// Installs, in the order that leaves the least undone when a step
/// fails.
///
/// Whatever can be found wrong without touching what is installed is
/// looked for first, with corelane still running: the folder and what is
/// in it are judged, and the new programs are copied next to the places
/// they are to take. Only then is corelane asked to leave, for the moment
/// it takes to exchange the programs and to register the task, and it is
/// started again after that.
///
/// A step that fails once corelane has left does not leave it stopped:
/// the task that was there is asked to start it again, and the error says
/// whether it did. What it starts is what is in the folder then, which is
/// what would be started at the next sign-in as well.
///
/// A folder that others can change is not installed into, and that is
/// not all: a task that is there starts a program from that folder with
/// administrator rights at the next sign-in, whether anything is
/// installed now or not. So the task is removed, as removing corelane
/// would, the error says that it was, and nothing is started from there.
#[cfg(any(windows, test))]
pub(crate) fn install_with(steps: &mut impl Installing) -> Result<Installed, InstallError> {
    let mut task = Disarmed::No;
    if let Err(error) = judge(steps, &mut task) {
        let now = HalfInstalled {
            task,
            ..steps.in_place()
        };
        return Err(InstallError::while_installing(error, now));
    }
    steps.stage()?;
    let stopped = steps.quieten()?;
    match put_in_place(steps, &mut task) {
        Ok(displaced) => Ok(Installed {
            folder: steps.folder(),
            started: steps.start(),
            displaced,
        }),
        Err(error) => {
            let mut now = steps.in_place();
            if stopped {
                now.stopped = if task != Disarmed::No {
                    Stopped::NotStarted
                } else if steps.start() {
                    Stopped::StartedAgain
                } else {
                    Stopped::NotSeenToStart
                };
            }
            now.task = task;
            Err(InstallError::while_installing(error, now))
        }
    }
}

/// The steps of installing that are taken with corelane kept from
/// running.
#[cfg(any(windows, test))]
fn put_in_place(
    steps: &mut impl Installing,
    task: &mut Disarmed,
) -> Result<Vec<Displaced>, InstallError> {
    let displaced = steps.swap()?;
    // And again, with what was just put there.
    judge(steps, task)?;
    steps.register()?;
    Ok(displaced)
}

/// Judges the folder for the programs, and removes the task if others
/// could change what it starts. `task` is told what became of it.
///
/// Only what this finds calls for that. Another folder that cannot be
/// trusted, such as the one programs in use are moved to, is not where
/// the task starts anything from.
#[cfg(any(windows, test))]
fn judge(steps: &mut impl Installing, task: &mut Disarmed) -> Result<(), InstallError> {
    let refused = match steps.judge() {
        Err(refused @ InstallError::Unprotected { .. }) => refused,
        other => return other,
    };
    *task = match steps.disarm() {
        Ok(true) => Disarmed::Removed,
        Ok(false) => Disarmed::NoTask,
        Err(error) => Disarmed::NotRemoved(error.to_string()),
    };
    Err(refused)
}

/// The steps of removing corelane, each of which takes Windows. Which of
/// them are taken, and in which order, is up to [`remove`].
#[cfg(any(windows, test))]
pub(crate) trait Removal {
    /// Removes the task that starts corelane at sign-in, and returns
    /// whether there was one.
    fn disarm(&mut self) -> Result<bool, InstallError>;

    /// Sees to it that no corelane runs, and that none starts before the
    /// rest is done.
    fn quieten(&mut self) -> Result<(), InstallError>;

    /// Stops the listening for process starts that a corelane which was
    /// ended left going, if it did. No corelane runs by now, so one that
    /// is going is nobody's.
    fn stop_listening(&mut self) -> Listening;

    /// Looks at the folder for the programs, and changes nothing.
    fn folder(&mut self) -> Result<Folder, InstallError>;

    /// What corelane has on record: what its journal lists as changed
    /// and not put back, and whether an earlier journal was set aside as
    /// unreadable. Nothing is moved, removed or written.
    fn record(&mut self) -> Result<OnRecord, InstallError>;

    /// Puts back what is on record, the way `corelane reset` does, and
    /// returns what came of each change; `None` if the record could not
    /// be read after all.
    fn put_back(&mut self) -> Result<Option<Vec<Release>>, InstallError>;

    /// Removes the programs and their folder, if they are there, and what
    /// was moved out of their way earlier, and notes what goes later or
    /// not at all.
    fn remove_programs(&mut self, removed: &mut Removed);

    /// Removes corelane's own files and the directory they are in, and
    /// notes what stays.
    fn remove_data(&mut self, removed: &mut Removed);

    /// Leaves corelane's own files where they are, and notes why.
    fn keep_data(&mut self, why: Kept, removed: &mut Removed);
}

/// Removes corelane, one step after the other.
///
/// The task goes first, before anything else is so much as looked at.
/// It is what starts a program from the folder with administrator rights
/// at the next sign-in, so nothing that is found afterwards may leave it
/// in place: least of all a folder that others can change, or a corelane
/// that will not stop. Removing it disturbs nothing, a running corelane
/// included.
///
/// A folder that others can change is then left exactly as it is, and
/// reported: there is no telling what is in it.
///
/// What is on record as changed and not put back is looked at before
/// anything else is removed. A corelane that left when asked has put
/// everything back; one that was ended has not, and nobody else will,
/// so it is done here. What could not be put back keeps the programs
/// installed as well as the record: `corelane reset` is one of them, and
/// is what tries again. A record that cannot be read keeps nothing but
/// itself: there is nothing in it that a program could act on.
///
/// What the journal lists now and whether an earlier one was set aside
/// are two facts, and each is gone by for what it says. A journal that
/// was set aside long ago is no reason to leave what the journal lists
/// today on running programs; and what was put back today does not make
/// the one that was set aside readable.
///
/// A corelane that was ended has also left Windows listening for process
/// starts on its behalf. That is stopped as soon as no corelane runs,
/// whatever the record says and whatever goes wrong afterwards: with the
/// programs gone, nothing would be left to stop it.
#[cfg(any(windows, test))]
pub(crate) fn remove(steps: &mut impl Removal) -> Result<Removed, InstallError> {
    let mut removed = Removed {
        task: steps.disarm()?,
        ..Removed::default()
    };
    match remove_the_rest(steps, &mut removed) {
        Ok(()) => Ok(removed),
        // Whoever reads why it failed must not take it that everything
        // is as it was.
        Err(error) if removed.task => Err(InstallError::TaskGone(Box::new(error))),
        Err(error) => Err(error),
    }
}

#[cfg(any(windows, test))]
fn remove_the_rest(steps: &mut impl Removal, removed: &mut Removed) -> Result<(), InstallError> {
    steps.quieten()?;
    removed.listening = steps.stop_listening();
    let folder = steps.folder()?;
    let on_record = steps.record()?;
    let mut kept = Kept {
        set_aside: on_record.set_aside,
        ..Kept::default()
    };
    match on_record.listed {
        Err(_) => kept.unreadable = true,
        Ok(listed) if listed.is_empty() => {}
        Ok(_) => match steps.put_back()? {
            // It was readable a moment ago and is not now: opening it has
            // set it aside.
            None => kept.set_aside = true,
            Some(releases) => {
                kept.pending = releases.iter().any(|release| release.outcome.is_err());
                removed.put_back = releases;
            }
        },
    }
    match folder {
        Folder::Unfit { path, why } => {
            removed.programs_kept = Some(ProgramsKept::Untrusted { path, why });
        }
        Folder::Fit if kept.pending => removed.programs_kept = Some(ProgramsKept::ForReset),
        // A folder that is gone may have been removed by an earlier
        // `uninstall`, which moved a program that was in use out of it:
        // that is removed now, if nothing uses it any more.
        Folder::Fit | Folder::Missing => steps.remove_programs(removed),
    }
    if kept.holds() {
        steps.keep_data(kept, removed);
    } else {
        steps.remove_data(removed);
    }
    Ok(())
}

/// Why a task could not be described.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskError {
    /// The account is not a security identifier, written `S-1-…`.
    Account,
    /// The program's path is not absolute, or not text.
    Program,
}

/// Writes `text` so that it stands for itself in XML.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// The task that starts `program` with administrator rights whenever
/// `account` signs in, in the form Task Scheduler reads.
///
/// `account` is a security identifier, such as `S-1-5-21-1-2-3-1001`. The
/// task runs as that account, in its own session, and only while it is
/// signed in: corelane places the programs of the person at the desk, and
/// shows them an icon.
///
/// # Errors
///
/// Returns a [`TaskError`] for an account that is not a security
/// identifier or a program whose path is not absolute text. Neither is
/// taken from a configuration; the checks keep a mistake in corelane from
/// turning into a task that says something else.
pub fn task(program: &Path, account: &str) -> Result<String, TaskError> {
    let numbers = account.strip_prefix("S-1-").ok_or(TaskError::Account)?;
    let well_formed = !numbers.is_empty()
        && numbers
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    if !well_formed {
        return Err(TaskError::Account);
    }
    let program = match program.to_str() {
        Some(text) if program.is_absolute() && !text.chars().any(char::is_control) => text,
        _ => return Err(TaskError::Program),
    };
    let program = escaped(program);

    let mut xml = String::new();
    // Written to the file as UTF-16, which is what this line says.
    let _ = writeln!(xml, r#"<?xml version="1.0" encoding="UTF-16"?>"#);
    let _ = write!(
        xml,
        r#"<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Starts corelane, which keeps games and background work on separate CPU cores, when its owner signs in.</Description>
    <URI>\{TASK}</URI>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{account}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{account}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{program}"</Command>
    </Exec>
  </Actions>
</Task>
"#
    );
    Ok(xml)
}

/// Why corelane could not be installed or removed.
#[derive(Debug)]
pub enum InstallError {
    /// It takes administrator rights.
    NeedsAdministrator,
    /// A program that is to be installed is not next to the one that was
    /// asked to install it.
    Missing(PathBuf),
    /// The folder for the programs, or something in it, could be changed
    /// by someone who is not an administrator.
    Unprotected {
        /// The folder, or what in it is at fault.
        path: PathBuf,
        /// What is wrong with it.
        why: Unprotected,
    },
    /// corelane is running and did not stop when asked.
    StillRunning,
    /// The data directory cannot be used.
    DataDir(DataDirError),
    /// Windows refused a step, with its error code.
    Os {
        /// What was being done.
        doing: &'static str,
        /// The Windows error code.
        code: u32,
    },
    /// A file operation failed.
    Io {
        /// What was being done.
        doing: &'static str,
        /// What it was done to.
        path: PathBuf,
        /// What went wrong.
        error: io::Error,
    },
    /// Task Scheduler refused; the text is what it said.
    Scheduler {
        /// What was being done.
        doing: &'static str,
        /// What `schtasks` printed.
        said: String,
    },
    /// Removing failed for the reason inside, after the task that starts
    /// corelane at sign-in had been removed.
    TaskGone(Box<InstallError>),
    /// Installing failed after it had changed something.
    Partly {
        /// Why it failed.
        error: Box<InstallError>,
        /// What is in place now.
        now: Box<HalfInstalled>,
    },
}

impl InstallError {
    /// Why installing failed, together with what is in place now if that
    /// is not what was in place when it began: whoever reads the one must
    /// not have to guess the other.
    #[cfg(any(windows, test))]
    pub(crate) fn while_installing(error: Self, now: HalfInstalled) -> Self {
        if now.is_a_change() {
            Self::Partly {
                error: Box::new(error),
                now: Box::new(now),
            }
        } else {
            error
        }
    }
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NeedsAdministrator => {
                f.write_str("this takes administrator rights; start it from an elevated terminal")
            }
            Self::Missing(path) => write!(
                f,
                "{} is not there; the programs of corelane must be next to each other to be \
                 installed",
                path.display()
            ),
            Self::Unprotected { path, why } => write!(
                f,
                "{} cannot be trusted: {why}. Windows will start what is installed with \
                 administrator rights, so corelane does not install where others could change \
                 it, and does not repair such a place. Delete it from an elevated prompt and \
                 try again",
                path.display()
            ),
            Self::StillRunning => f.write_str(
                "corelane is running and did not stop when asked; exit it from its icon, or \
                 stop `corelane run`, and try again",
            ),
            Self::DataDir(error) => error.fmt(f),
            Self::Os { doing, code } => write!(f, "{doing} failed (error {code})"),
            Self::Io { doing, path, error } => {
                write!(f, "{doing} {} failed: {error}", path.display())
            }
            Self::Scheduler { doing, said } => {
                write!(f, "{doing} failed; Task Scheduler said: {said}")
            }
            Self::TaskGone(error) => write!(
                f,
                "{error}. corelane no longer starts when you sign in: the task that started it \
                 was removed before this went wrong"
            ),
            Self::Partly { error, now } => write!(f, "{error}. {now}"),
        }
    }
}

impl std::error::Error for InstallError {}

impl From<DataDirError> for InstallError {
    fn from(error: DataDirError) -> Self {
        match error {
            DataDirError::NeedsAdministrator => Self::NeedsAdministrator,
            other => Self::DataDir(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::Released;
    use crate::journal::{Change, FormatError, FormatErrorKind};
    use crate::process::{PriorityClass, ProcessError, ProcessKey, Property, Value};

    const ACCOUNT: &str = "S-1-5-21-1111111111-2222222222-3333333333-1001";

    fn program() -> PathBuf {
        PathBuf::from(r"C:\Program Files\corelane\corelane-tray.exe")
    }

    /// What stands between the opening and the closing of an element.
    fn element<'x>(xml: &'x str, name: &str) -> &'x str {
        let open = format!("<{name}>");
        let start = xml.find(&open).unwrap_or_else(|| panic!("no {open}")) + open.len();
        let end = xml[start..].find(&format!("</{name}>")).unwrap() + start;
        &xml[start..end]
    }

    #[test]
    fn the_task_starts_the_program_for_the_one_who_installed_it() {
        let xml = task(&program(), ACCOUNT).unwrap();
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n<Task "));
        assert!(xml.ends_with("</Task>\n"));
        assert_eq!(
            element(&xml, "Command"),
            r#""C:\Program Files\corelane\corelane-tray.exe""#
        );
        // When that account signs in, as that account, at its desk.
        assert_eq!(element(&xml, "LogonTrigger").matches(ACCOUNT).count(), 1);
        assert_eq!(element(&xml, "Principals").matches(ACCOUNT).count(), 1);
        assert_eq!(xml.matches(ACCOUNT).count(), 2);
        assert_eq!(element(&xml, "LogonType"), "InteractiveToken");
        assert_eq!(element(&xml, "URI"), r"\corelane");
        assert!(!xml.contains("<Arguments>"));
    }

    #[test]
    fn the_task_runs_with_the_rights_and_the_priority_corelane_needs() {
        let xml = task(&program(), ACCOUNT).unwrap();
        // With administrator rights, and no question asked at sign-in.
        assert_eq!(element(&xml, "RunLevel"), "HighestAvailable");
        // What Task Scheduler starts otherwise runs below normal priority,
        // and so would everything corelane starts.
        assert_eq!(element(&xml, "Priority"), "4");
        // Never ended for running long, on battery, or for the machine
        // being in use.
        assert_eq!(element(&xml, "ExecutionTimeLimit"), "PT0S");
        assert_eq!(element(&xml, "DisallowStartIfOnBatteries"), "false");
        assert_eq!(element(&xml, "StopIfGoingOnBatteries"), "false");
        assert_eq!(element(&xml, "StopOnIdleEnd"), "false");
        assert_eq!(element(&xml, "RunOnlyIfIdle"), "false");
        // One corelane at a time.
        assert_eq!(element(&xml, "MultipleInstancesPolicy"), "IgnoreNew");
    }

    #[test]
    fn a_path_is_written_so_that_it_stands_for_itself() {
        let odd = PathBuf::from(r"C:\Tom & Jerry's <programs>\corelane-tray.exe");
        let xml = task(&odd, ACCOUNT).unwrap();
        assert_eq!(
            element(&xml, "Command"),
            r#""C:\Tom &amp; Jerry&apos;s &lt;programs&gt;\corelane-tray.exe""#
        );
        assert_eq!(escaped(r#"a "b""#), "a &quot;b&quot;");
    }

    #[test]
    fn only_an_absolute_path_and_a_security_identifier_make_a_task() {
        assert_eq!(
            task(Path::new("corelane-tray.exe"), ACCOUNT),
            Err(TaskError::Program)
        );
        assert_eq!(
            task(Path::new("C:\\a\nb\\corelane-tray.exe"), ACCOUNT),
            Err(TaskError::Program)
        );
        for account in [
            "",
            "S-1-",
            "S-1-5-",
            "S-1-5--32",
            "S-2-5-32",
            "s-1-5-32",
            "S-1-5-32</UserId><UserId>S-1-5-18",
            "Administrators",
            "S-1-5-21-1 ",
        ] {
            assert_eq!(
                task(&program(), account),
                Err(TaskError::Account),
                "{account:?}"
            );
        }
        assert!(task(&program(), "S-1-5-18").is_ok());
    }

    /// Steps that only note that they were taken, and come out the way
    /// the test says.
    struct Steps {
        taken: Vec<&'static str>,
        /// Whether there is a task, or why it cannot be removed.
        task: Result<bool, InstallError>,
        /// Whether corelane stops.
        stops: bool,
        listening: Listening,
        folder: Folder,
        record: OnRecord,
        /// What comes of putting back what is on record.
        put_back: Option<Vec<Release>>,
    }

    /// A record that lists nothing, with none set aside.
    fn clean() -> OnRecord {
        OnRecord {
            listed: Ok(Vec::new()),
            set_aside: false,
        }
    }

    /// A record that lists a change, with none set aside.
    fn listing() -> OnRecord {
        let change = Change::new(
            Value::Priority(PriorityClass::Normal),
            Value::Priority(PriorityClass::BelowNormal),
        );
        let process = ProcessKey {
            pid: 10,
            created: 1,
        };
        OnRecord {
            listed: Ok(vec![(process, Property::Priority, change)]),
            set_aside: false,
        }
    }

    /// A record that cannot be read, with none set aside.
    fn unreadable() -> OnRecord {
        OnRecord {
            listed: Err(FormatError {
                line: 0,
                kind: FormatErrorKind::MissingHeader,
            }),
            set_aside: false,
        }
    }

    impl Steps {
        /// An installation with nothing wrong with it.
        fn installed() -> Self {
            Self {
                taken: Vec::new(),
                task: Ok(true),
                stops: true,
                listening: Listening::NotLeft,
                folder: Folder::Fit,
                record: clean(),
                put_back: Some(Vec::new()),
            }
        }
    }

    impl Removal for Steps {
        fn disarm(&mut self) -> Result<bool, InstallError> {
            self.taken.push("disarm");
            std::mem::replace(&mut self.task, Ok(false))
        }

        fn quieten(&mut self) -> Result<(), InstallError> {
            self.taken.push("quieten");
            if self.stops {
                Ok(())
            } else {
                Err(InstallError::StillRunning)
            }
        }

        fn stop_listening(&mut self) -> Listening {
            self.taken.push("stop listening");
            self.listening.clone()
        }

        fn folder(&mut self) -> Result<Folder, InstallError> {
            self.taken.push("folder");
            Ok(self.folder.clone())
        }

        fn record(&mut self) -> Result<OnRecord, InstallError> {
            self.taken.push("record");
            Ok(self.record.clone())
        }

        fn put_back(&mut self) -> Result<Option<Vec<Release>>, InstallError> {
            self.taken.push("put back");
            Ok(self.put_back.clone())
        }

        fn remove_programs(&mut self, _: &mut Removed) {
            self.taken.push("remove programs");
        }

        fn remove_data(&mut self, _: &mut Removed) {
            self.taken.push("remove data");
        }

        fn keep_data(&mut self, why: Kept, removed: &mut Removed) {
            self.taken.push("keep data");
            removed.data_kept = Some((PathBuf::from(r"C:\ProgramData\corelane"), why));
        }
    }

    fn release(pid: u32, outcome: Result<Released, ProcessError>) -> Release {
        Release {
            process: ProcessKey { pid, created: 1 },
            property: Property::CpuSets,
            outcome,
        }
    }

    fn unfit() -> Folder {
        Folder::Unfit {
            path: PathBuf::from(r"C:\Program Files\corelane"),
            why: Unprotected::AccessList,
        }
    }

    #[test]
    fn the_task_is_removed_before_anything_else_is_looked_at() {
        let mut steps = Steps::installed();
        let removed = remove(&mut steps).unwrap();
        assert_eq!(
            steps.taken,
            [
                "disarm",
                "quieten",
                "stop listening",
                "folder",
                "record",
                "remove programs",
                "remove data"
            ]
        );
        assert!(removed.task);
        assert_eq!(removed.put_back, []);
        assert!(removed.is_complete());
    }

    #[test]
    fn what_is_on_record_is_put_back_before_the_programs_are_removed() {
        let put_back = vec![
            release(10, Ok(Released::Restored)),
            release(11, Ok(Released::Foreign)),
            release(12, Ok(Released::Gone)),
        ];
        let mut steps = Steps {
            record: listing(),
            put_back: Some(put_back.clone()),
            ..Steps::installed()
        };
        let removed = remove(&mut steps).unwrap();
        assert_eq!(
            steps.taken,
            [
                "disarm",
                "quieten",
                "stop listening",
                "folder",
                "record",
                "put back",
                "remove programs",
                "remove data"
            ]
        );
        // Every one of them was dealt with, so nothing is kept for it.
        assert_eq!(removed.put_back, put_back);
        assert!(removed.is_complete());
    }

    #[test]
    fn what_cannot_be_put_back_keeps_the_programs_that_can_try_again() {
        let put_back = vec![
            release(10, Ok(Released::Restored)),
            release(13, Err(ProcessError::Denied)),
        ];
        let mut steps = Steps {
            record: listing(),
            put_back: Some(put_back.clone()),
            ..Steps::installed()
        };
        let removed = remove(&mut steps).unwrap();
        // The task is gone; the programs and the record are not touched.
        assert_eq!(
            steps.taken,
            [
                "disarm",
                "quieten",
                "stop listening",
                "folder",
                "record",
                "put back",
                "keep data"
            ]
        );
        assert!(removed.task);
        assert_eq!(removed.put_back, put_back);
        assert_eq!(removed.programs_kept, Some(ProgramsKept::ForReset));
        assert_eq!(kept(&removed), Some(PENDING));
        assert!(!removed.is_complete());

        // A folder that cannot be trusted is not left for that reason:
        // nothing in it is said to be there to run.
        let mut steps = Steps {
            folder: unfit(),
            record: listing(),
            put_back: Some(put_back),
            ..Steps::installed()
        };
        let removed = remove(&mut steps).unwrap();
        assert!(matches!(
            removed.programs_kept,
            Some(ProgramsKept::Untrusted { .. })
        ));
        assert_eq!(kept(&removed), Some(PENDING));
    }

    const PENDING: Kept = Kept {
        pending: true,
        unreadable: false,
        set_aside: false,
    };

    const SET_ASIDE: Kept = Kept {
        pending: false,
        unreadable: false,
        set_aside: true,
    };

    /// Why the data directory was kept, if it was.
    fn kept(removed: &Removed) -> Option<Kept> {
        removed.data_kept.as_ref().map(|(_, why)| *why)
    }

    #[test]
    fn a_record_set_aside_earlier_does_not_keep_what_is_listed_now_from_being_put_back() {
        // Some journal was set aside as unreadable once, and nothing ever
        // removes that file. The journal of today can be read, and lists
        // what a corelane that was ended left changed.
        let put_back = vec![release(10, Ok(Released::Restored))];
        let mut steps = Steps {
            record: OnRecord {
                set_aside: true,
                ..listing()
            },
            put_back: Some(put_back.clone()),
            ..Steps::installed()
        };
        let removed = remove(&mut steps).unwrap();
        // What is listed is put back, and then the programs go. The
        // directory stays, for what was set aside and for nothing else.
        assert_eq!(
            steps.taken,
            [
                "disarm",
                "quieten",
                "stop listening",
                "folder",
                "record",
                "put back",
                "remove programs",
                "keep data"
            ]
        );
        assert_eq!(removed.put_back, put_back);
        assert_eq!(removed.programs_kept, None);
        assert_eq!(kept(&removed), Some(SET_ASIDE));

        // And when one of them cannot be put back, both facts hold: the
        // programs stay for the one, the directory for either.
        let mut steps = Steps {
            record: OnRecord {
                set_aside: true,
                ..listing()
            },
            put_back: Some(vec![release(13, Err(ProcessError::Denied))]),
            ..Steps::installed()
        };
        let removed = remove(&mut steps).unwrap();
        assert_eq!(removed.programs_kept, Some(ProgramsKept::ForReset));
        assert_eq!(
            kept(&removed),
            Some(Kept {
                pending: true,
                ..SET_ASIDE
            })
        );
    }

    #[test]
    fn listening_that_was_left_going_is_stopped_whatever_the_record_says() {
        let failed = vec![release(13, Err(ProcessError::Denied))];
        for (record, put_back) in [
            (clean(), Some(Vec::new())),
            (unreadable(), Some(Vec::new())),
            (listing(), Some(failed)),
            (listing(), None),
        ] {
            let mut steps = Steps {
                listening: Listening::Stopped,
                record,
                put_back,
                ..Steps::installed()
            };
            let removed = remove(&mut steps).unwrap();
            // Once no corelane runs, and before anything is looked at
            // that could keep the rest from being done.
            assert_eq!(steps.taken[..3], ["disarm", "quieten", "stop listening"]);
            assert_eq!(removed.listening, Listening::Stopped);
        }

        // That it was stopped keeps nothing; that it could not be is
        // something of corelane's that stays.
        let mut steps = Steps {
            listening: Listening::Stopped,
            ..Steps::installed()
        };
        assert!(remove(&mut steps).unwrap().is_complete());
        let mut steps = Steps {
            listening: Listening::NotStopped("Windows error 5".to_owned()),
            ..Steps::installed()
        };
        let removed = remove(&mut steps).unwrap();
        assert!(steps.taken.contains(&"remove programs"));
        assert!(!removed.is_complete());

        // While a corelane runs, what is listening is its own.
        let mut steps = Steps {
            stops: false,
            ..Steps::installed()
        };
        remove(&mut steps).unwrap_err();
        assert_eq!(steps.taken, ["disarm", "quieten"]);
    }

    #[test]
    fn a_record_that_was_set_aside_keeps_the_directory_when_nothing_is_listed() {
        let mut steps = Steps {
            record: OnRecord {
                set_aside: true,
                ..clean()
            },
            ..Steps::installed()
        };
        let removed = remove(&mut steps).unwrap();
        assert_eq!(
            steps.taken,
            [
                "disarm",
                "quieten",
                "stop listening",
                "folder",
                "record",
                "remove programs",
                "keep data"
            ]
        );
        assert_eq!(removed.programs_kept, None);
        assert_eq!(kept(&removed), Some(SET_ASIDE));
        assert!(!removed.is_complete());
    }

    #[test]
    fn a_record_that_cannot_be_read_is_kept_and_keeps_nothing_else() {
        // Found unreadable at once; or only when it was opened to be
        // worked from, which sets it aside.
        let not_read = Kept {
            unreadable: true,
            ..Kept::default()
        };
        for (record, put_back, looked_at, why) in [
            (unreadable(), Some(Vec::new()), vec!["record"], not_read),
            (listing(), None, vec!["record", "put back"], SET_ASIDE),
        ] {
            let mut steps = Steps {
                record,
                put_back,
                ..Steps::installed()
            };
            let removed = remove(&mut steps).unwrap();
            let mut taken = vec!["disarm", "quieten", "stop listening", "folder"];
            taken.extend(looked_at);
            taken.extend(["remove programs", "keep data"]);
            assert_eq!(steps.taken, taken);
            assert_eq!(removed.programs_kept, None);
            assert_eq!(kept(&removed), Some(why));
            assert!(!removed.is_complete());
        }
    }

    #[test]
    fn a_folder_others_can_change_is_left_as_it_is_with_the_task_gone() {
        let mut steps = Steps {
            folder: unfit(),
            ..Steps::installed()
        };
        let removed = remove(&mut steps).unwrap();
        // The task went first, and the programs were not touched.
        assert_eq!(
            steps.taken,
            [
                "disarm",
                "quieten",
                "stop listening",
                "folder",
                "record",
                "remove data"
            ]
        );
        assert!(removed.task);
        assert_eq!(
            removed.programs_kept,
            Some(ProgramsKept::Untrusted {
                path: PathBuf::from(r"C:\Program Files\corelane"),
                why: Unprotected::AccessList,
            })
        );
        assert!(!removed.is_complete());
    }

    #[test]
    fn a_corelane_that_does_not_stop_keeps_its_programs_but_not_its_task() {
        let mut steps = Steps {
            stops: false,
            folder: unfit(),
            ..Steps::installed()
        };
        let error = remove(&mut steps).unwrap_err();
        assert_eq!(steps.taken, ["disarm", "quieten"]);
        assert!(matches!(
            &error,
            InstallError::TaskGone(inner) if matches!(**inner, InstallError::StillRunning)
        ));
        // Why it failed, and that not everything is as it was.
        let said = error.to_string();
        assert!(said.starts_with("corelane is running and did not stop"));
        assert!(said.ends_with(
            "try again. corelane no longer starts when you sign in: the task that started it \
             was removed before this went wrong"
        ));

        // Where there was no task, nothing has changed, and nothing is
        // said about one.
        let mut steps = Steps {
            task: Ok(false),
            stops: false,
            ..Steps::installed()
        };
        assert!(matches!(
            remove(&mut steps),
            Err(InstallError::StillRunning)
        ));
    }

    #[test]
    fn nothing_is_removed_while_the_task_cannot_be() {
        let mut steps = Steps {
            task: Err(InstallError::Scheduler {
                doing: "removing the task",
                said: "no".to_owned(),
            }),
            ..Steps::installed()
        };
        assert!(matches!(
            remove(&mut steps),
            Err(InstallError::Scheduler { .. })
        ));
        assert_eq!(steps.taken, ["disarm"]);
    }

    #[test]
    fn where_there_is_no_folder_what_was_moved_out_of_it_is_still_removed() {
        let mut steps = Steps {
            task: Ok(false),
            folder: Folder::Missing,
            ..Steps::installed()
        };
        let removed = remove(&mut steps).unwrap();
        assert_eq!(
            steps.taken,
            [
                "disarm",
                "quieten",
                "stop listening",
                "folder",
                "record",
                "remove programs",
                "remove data"
            ]
        );
        assert!(!removed.task);
        assert!(removed.is_complete());
    }

    fn half_installed(programs: [InPlace; 2]) -> HalfInstalled {
        HalfInstalled {
            folder: PathBuf::from(r"C:\Program Files\corelane"),
            programs: PROGRAMS.into_iter().zip(programs).collect(),
            displaced: Vec::new(),
            stranded: Vec::new(),
            stopped: Stopped::No,
            task: Disarmed::No,
        }
    }

    fn denied() -> InstallError {
        InstallError::Io {
            doing: "replacing",
            path: PathBuf::from(r"C:\Program Files\corelane\corelane-tray.exe"),
            error: io::Error::from(io::ErrorKind::PermissionDenied),
        }
    }

    #[test]
    fn an_installation_that_failed_before_it_changed_anything_fails_as_before() {
        // Nothing was there and nothing is, or what was there still is.
        for programs in [[InPlace::Nothing; 2], [InPlace::Old; 2]] {
            let now = half_installed(programs);
            assert!(!now.is_a_change());
            assert!(matches!(
                InstallError::while_installing(InstallError::StillRunning, now),
                InstallError::StillRunning
            ));
        }
    }

    #[test]
    fn an_installation_that_failed_half_way_says_what_is_in_place() {
        let now = half_installed([InPlace::New, InPlace::Old]);
        assert!(now.is_a_change());
        let error = InstallError::while_installing(denied(), now);
        assert!(matches!(error, InstallError::Partly { .. }));
        assert_eq!(
            error.to_string(),
            "replacing C:\\Program Files\\corelane\\corelane-tray.exe failed: permission \
             denied. Installing stopped part of the way: in C:\\Program Files\\corelane, \
             corelane.exe is the new program and corelane-tray.exe is the one that was there \
             before. No task was registered: if one was there before, it still is, and starts \
             what is in that folder. Run `corelane install` again to finish"
        );

        // Both are the new ones, and it was registering that failed.
        let said = half_installed([InPlace::New; 2]).to_string();
        assert!(said.starts_with(
            "Installing stopped part of the way: in C:\\Program Files\\corelane, corelane.exe \
             is the new program and corelane-tray.exe is the new program. No task was registered"
        ));
    }

    #[test]
    fn what_became_of_a_corelane_that_was_asked_to_leave_is_said() {
        let now = HalfInstalled {
            stopped: Stopped::StartedAgain,
            ..half_installed([InPlace::Old; 2])
        };
        // It was away for a while, which is worth saying.
        assert!(now.is_a_change());
        assert_eq!(
            now.to_string(),
            "What is installed in C:\\Program Files\\corelane was not changed, and neither \
             was a task that starts it when you sign in. corelane was running and was asked \
             to leave for this; it has been started again. Run `corelane install` again to \
             finish"
        );
        let now = HalfInstalled {
            stopped: Stopped::NotSeenToStart,
            ..half_installed([InPlace::Old; 2])
        };
        assert!(now.is_a_change());
        assert_eq!(
            now.to_string(),
            "What is installed in C:\\Program Files\\corelane was not changed, and neither \
             was a task that starts it when you sign in. corelane was running and was asked \
             to leave for this; it was not seen to start again when the task was asked to \
             start it, so start it yourself. Run `corelane install` again to finish"
        );
    }

    /// Steps of an installation that note the order they are taken in,
    /// and fail where a test says.
    #[derive(Default)]
    struct Setup {
        taken: Vec<&'static str>,
        /// The step that fails, by the name it is noted under.
        fails: Option<&'static str>,
        /// The step that finds something others could change.
        refuses: Option<&'static str>,
        /// Whether there is a task, or the error asking gives.
        task: Option<bool>,
        /// Whether a corelane is running when installing begins.
        running: bool,
        /// Whether corelane is seen to start when it is asked to.
        starts: bool,
        /// Whether the new programs are in place.
        swapped: bool,
    }

    impl Setup {
        fn step(&mut self, name: &'static str) -> Result<(), InstallError> {
            self.taken.push(name);
            if self.fails == Some(name) {
                return Err(InstallError::Os {
                    doing: name,
                    code: 5,
                });
            }
            if self.refuses == Some(name) {
                return Err(InstallError::Unprotected {
                    path: self.folder(),
                    why: Unprotected::Owner,
                });
            }
            Ok(())
        }
    }

    impl Installing for Setup {
        fn judge(&mut self) -> Result<(), InstallError> {
            self.step(if self.swapped { "judge again" } else { "judge" })
        }

        fn disarm(&mut self) -> Result<bool, InstallError> {
            self.taken.push("disarm");
            self.task.ok_or(InstallError::Scheduler {
                doing: "removing the task",
                said: "it is still there".to_owned(),
            })
        }

        fn stage(&mut self) -> Result<(), InstallError> {
            self.step("stage")
        }

        fn quieten(&mut self) -> Result<bool, InstallError> {
            self.step("quieten")?;
            Ok(self.running)
        }

        fn swap(&mut self) -> Result<Vec<Displaced>, InstallError> {
            self.step("swap")?;
            self.swapped = true;
            Ok(Vec::new())
        }

        fn register(&mut self) -> Result<(), InstallError> {
            self.step("register")
        }

        fn start(&mut self) -> bool {
            self.taken.push("start");
            self.starts
        }

        fn in_place(&mut self) -> HalfInstalled {
            half_installed(if self.swapped {
                [InPlace::New; 2]
            } else {
                [InPlace::Old; 2]
            })
        }

        fn folder(&self) -> PathBuf {
            PathBuf::from(r"C:\Program Files\corelane")
        }
    }

    #[test]
    fn corelane_runs_on_until_the_new_programs_are_ready_to_take_their_places() {
        let mut steps = Setup {
            running: true,
            starts: true,
            ..Setup::default()
        };
        let installed = install_with(&mut steps).unwrap();
        // Judged and copied first; stopped only for the exchange and
        // the task; started again last.
        assert_eq!(
            steps.taken,
            [
                "judge",
                "stage",
                "quieten",
                "swap",
                "judge again",
                "register",
                "start"
            ]
        );
        assert!(installed.started);
        assert_eq!(installed.folder, steps.folder());
    }

    #[test]
    fn what_goes_wrong_before_the_exchange_leaves_corelane_running() {
        for (fails, taken) in [
            ("judge", &["judge"][..]),
            ("stage", &["judge", "stage"][..]),
        ] {
            let mut steps = Setup {
                fails: Some(fails),
                running: true,
                starts: true,
                ..Setup::default()
            };
            let error = install_with(&mut steps).unwrap_err();
            // It was never asked to leave, so there is nothing to say
            // about it, and nothing to start.
            assert_eq!(steps.taken, taken);
            assert!(
                matches!(error, InstallError::Os { doing, .. } if doing == fails),
                "{error:?}"
            );
        }
    }

    #[test]
    fn a_corelane_that_was_stopped_for_an_installation_that_failed_is_started_again() {
        // The exchange failed, which leaves the programs as they were;
        // what was put in place could not be trusted; the task could not
        // be registered.
        for (fails, new) in [("swap", false), ("judge again", true), ("register", true)] {
            for (starts, stopped) in [
                (true, Stopped::StartedAgain),
                (false, Stopped::NotSeenToStart),
            ] {
                let mut steps = Setup {
                    fails: Some(fails),
                    running: true,
                    starts,
                    ..Setup::default()
                };
                let error = install_with(&mut steps).unwrap_err();
                assert_eq!(steps.taken.last(), Some(&"start"), "{fails}");
                assert_eq!(steps.taken[steps.taken.len() - 2], fails);
                let InstallError::Partly { error, now } = error else {
                    panic!("{error:?}");
                };
                assert!(matches!(*error, InstallError::Os { doing, .. } if doing == fails));
                assert_eq!(now.stopped, stopped);
                let in_place = if new { InPlace::New } else { InPlace::Old };
                assert!(now.programs.iter().all(|(_, program)| *program == in_place));
            }
        }
    }

    #[test]
    fn nothing_is_started_that_was_not_running() {
        let mut steps = Setup {
            fails: Some("swap"),
            starts: true,
            ..Setup::default()
        };
        let error = install_with(&mut steps).unwrap_err();
        assert_eq!(steps.taken, ["judge", "stage", "quieten", "swap"]);
        // Nothing changed, and nothing was stopped: the error is all
        // there is to say.
        assert!(matches!(error, InstallError::Os { doing: "swap", .. }));
    }

    #[test]
    fn a_folder_others_can_change_costs_the_task_that_starts_from_it() {
        let mut steps = Setup {
            refuses: Some("judge"),
            task: Some(true),
            running: true,
            starts: true,
            ..Setup::default()
        };
        let error = install_with(&mut steps).unwrap_err();
        // Nothing is copied there, and corelane is not asked to leave.
        assert_eq!(steps.taken, ["judge", "disarm"]);
        let InstallError::Partly { error, now } = error else {
            panic!("{error:?}");
        };
        assert!(matches!(*error, InstallError::Unprotected { .. }));
        assert_eq!(now.task, Disarmed::Removed);
        assert_eq!(now.stopped, Stopped::No);
        assert_eq!(
            now.to_string(),
            "What is installed in C:\\Program Files\\corelane was not changed. corelane no \
             longer starts when you sign in: the task that started it, with administrator \
             rights, was removed, because others could change what it starts. Run `corelane \
             install` again once that is put right"
        );

        // With no task there, the refusal is all there is to say.
        let mut steps = Setup {
            refuses: Some("judge"),
            task: Some(false),
            ..Setup::default()
        };
        let error = install_with(&mut steps).unwrap_err();
        assert_eq!(steps.taken, ["judge", "disarm"]);
        assert!(matches!(error, InstallError::Unprotected { .. }));
    }

    #[test]
    fn a_task_that_cannot_be_removed_from_such_a_folder_is_said_to_be_there() {
        let mut steps = Setup {
            refuses: Some("judge"),
            task: None,
            ..Setup::default()
        };
        let error = install_with(&mut steps).unwrap_err();
        assert_eq!(steps.taken, ["judge", "disarm"]);
        let InstallError::Partly { now, .. } = &error else {
            panic!("{error:?}");
        };
        assert!(matches!(now.task, Disarmed::NotRemoved(_)));
        let said = error.to_string();
        assert!(said.starts_with(r"C:\Program Files\corelane cannot be trusted"));
        assert!(said.ends_with(
            "was not changed. The task that starts corelane with administrator rights when \
             you sign in was to be removed, because others could change what it starts, and \
             could not be: removing the task failed; Task Scheduler said: it is still \
             there. `corelane uninstall` removes it before anything else. Run `corelane \
             install` again once that is put right"
        ));
    }

    #[test]
    fn what_was_put_where_others_can_change_it_is_not_started() {
        // Found only with the new programs in place: something in the
        // folder that was not there, or not so, when it was first judged.
        for (task, disarmed) in [(true, Disarmed::Removed), (false, Disarmed::NoTask)] {
            let mut steps = Setup {
                refuses: Some("judge again"),
                task: Some(task),
                running: true,
                starts: true,
                ..Setup::default()
            };
            let error = install_with(&mut steps).unwrap_err();
            // No task is registered, and corelane is not started again.
            assert_eq!(
                steps.taken,
                ["judge", "stage", "quieten", "swap", "judge again", "disarm"]
            );
            let InstallError::Partly { error, now } = error else {
                panic!("{error:?}");
            };
            assert!(matches!(*error, InstallError::Unprotected { .. }));
            assert_eq!(now.task, disarmed);
            assert_eq!(now.stopped, Stopped::NotStarted);
            let said = now.to_string();
            assert!(said.contains("corelane-tray.exe is the new program."));
            assert!(said.contains("it has not been started again."));
            assert!(said.ends_with("Run `corelane install` again once that is put right"));
            assert_eq!(
                said.contains("corelane no longer starts when you sign in"),
                task
            );
        }
    }

    #[test]
    fn only_the_folder_the_task_starts_from_costs_the_task() {
        // The folder that programs in use are moved to cannot be
        // trusted: nothing is exchanged, and that is all.
        let mut steps = Setup {
            refuses: Some("swap"),
            task: Some(true),
            running: true,
            starts: true,
            ..Setup::default()
        };
        let error = install_with(&mut steps).unwrap_err();
        assert_eq!(steps.taken, ["judge", "stage", "quieten", "swap", "start"]);
        let InstallError::Partly { error, now } = error else {
            panic!("{error:?}");
        };
        assert!(matches!(*error, InstallError::Unprotected { .. }));
        assert_eq!(now.task, Disarmed::No);
        assert_eq!(now.stopped, Stopped::StartedAgain);
    }

    #[test]
    fn a_program_that_was_moved_out_of_the_way_is_said_to_be_where_it_is() {
        let aside = PathBuf::from(r"C:\Program Files\corelane.old\1-0-corelane-tray.exe");
        let goes = Displaced {
            path: aside.clone(),
            goes_at_restart: true,
        };
        // Why it could not be removed is not known, and not claimed: only
        // that this is what a program that still runs comes to.
        assert_eq!(
            goes.to_string(),
            "A program that was installed before could not be removed yet, as one that is \
             still running cannot. It is now C:\\Program \
             Files\\corelane.old\\1-0-corelane-tray.exe and goes when Windows is next started."
        );
        let stays = Displaced {
            path: aside.clone(),
            goes_at_restart: false,
        };
        assert!(stays.to_string().ends_with(
            "corelane-tray.exe, and Windows did not take the order to remove it when it is \
             next started: delete it yourself later."
        ));
        for said in [goes.to_string(), stays.to_string()] {
            assert!(!said.contains("in use"), "{said}");
        }

        // The new programs are in place, the task could not be
        // registered, and one of the old ones is still there.
        let now = HalfInstalled {
            displaced: vec![goes.clone()],
            ..half_installed([InPlace::New; 2])
        };
        assert!(now.is_a_change());
        let said = now.to_string();
        assert!(said.contains(&format!(
            "corelane-tray.exe is the new program. {goes} No task was registered"
        )));

        // The program that was moved out and could not be put back, when
        // the new one did not take its place either. That is another
        // thing than one that could not be removed, and is said so.
        let now = HalfInstalled {
            stranded: vec![aside],
            ..half_installed([InPlace::Old, InPlace::Nothing])
        };
        assert!(now.is_a_change());
        assert_eq!(
            now.to_string(),
            "Installing stopped part of the way: in C:\\Program Files\\corelane, corelane.exe \
             is the one that was there before and corelane-tray.exe is not there. A program \
             that was there before could not be moved back to its place, and is now \
             C:\\Program Files\\corelane.old\\1-0-corelane-tray.exe. No task was registered: \
             if one was there before, it still is, and starts what is in that folder. Run \
             `corelane install` again to finish"
        );
    }

    #[test]
    fn errors_say_what_to_do() {
        assert_eq!(
            InstallError::NeedsAdministrator.to_string(),
            "this takes administrator rights; start it from an elevated terminal"
        );
        let missing = InstallError::Missing(PathBuf::from(r"C:\build\corelane-tray.exe"));
        assert!(
            missing
                .to_string()
                .starts_with(r"C:\build\corelane-tray.exe is not there")
        );
        let unprotected = InstallError::Unprotected {
            path: PathBuf::from(r"C:\Program Files\corelane"),
            why: Unprotected::Owner,
        };
        assert!(
            unprotected
                .to_string()
                .contains("Delete it from an elevated prompt")
        );
        assert!(
            InstallError::StillRunning
                .to_string()
                .contains("exit it from its icon")
        );
        assert_eq!(
            InstallError::from(DataDirError::NeedsAdministrator).to_string(),
            InstallError::NeedsAdministrator.to_string()
        );
    }
}

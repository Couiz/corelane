//! The record of what corelane changed, kept on disk so that it can be
//! undone after a crash or a restart.
//!
//! For every property of every process corelane has changed, the journal
//! holds the value that was there before and the value corelane put there:
//!
//! ```text
//! corelane-journal 1
//! # <pid> <created> <property> <before> <applied> [<pending>]
//! 4242 133760000000000000 cpu-sets - 256,257
//! 4242 133760000000000000 priority normal below-normal above-normal
//! ```
//!
//! Knowing both is what lets a later run tell its own changes from someone
//! else's: a value is only put back while the process still has exactly what
//! corelane gave it.
//!
//! A third value is one corelane is in the middle of putting in place of
//! the second. Until that is settled the process may have either, and a run
//! that dies in between leaves a journal that says so.
//!
//! The file is replaced as a whole, through a scratch file that is flushed
//! and then renamed over it, so a reader finds either the old journal or the
//! new one and never half of each. Another program that has one of the two
//! open at that moment, as a scanner has a file that was just written, makes
//! Windows refuse the renaming; that passes, so it is tried again a few
//! times before a save is given up. A lock file keeps a second corelane from
//! working on the same journal.
//!
//! The directory that holds the journal must be one only administrators can
//! write to: what the journal says is acted on with corelane's rights.
//! Creating such a directory is the caller's business.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::fs::{self, File, TryLockError};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::thread;
use std::time::Duration;

use crate::process::{PriorityClass, ProcessKey, Property, Value};

const HEADER: &str = "corelane-journal";
const VERSION: &str = "1";
const NO_SETS: &str = "-";

/// Name of the journal inside its directory.
pub const JOURNAL: &str = "journal";
/// Where the next journal is written before it replaces the current one.
const SCRATCH: &str = "journal.new";
/// Where a journal that cannot be read is moved to: its name in the
/// directory.
///
/// corelane never removes it. For as long as it is there, what corelane
/// had changed when it was written is not known, whatever the journal next
/// to it lists: see [`Record::Damaged`]. It is for a person to delete it,
/// once the programs corelane had changed have been restarted.
pub const DAMAGED: &str = "journal.damaged";
/// Held open and locked for as long as a [`Journal`] lives.
const LOCK: &str = "lock";

/// Most changes a journal holds. A machine runs a few hundred processes and
/// corelane changes at most three things about each.
pub const MAX_CHANGES: usize = 8192;

/// Largest journal that is read, in bytes.
const MAX_JOURNAL_BYTES: u64 = 16 * 1024 * 1024;

/// How long a save waits before each further try at putting the new journal
/// in place of the old one, after a try that failed in a way that may pass.
///
/// A quarter of a second in all: whatever looks at a file that was just
/// written is done with it within moments, and a save runs on the thread
/// that places programs, which does nothing else meanwhile.
const REPLACE_AGAIN: [Duration; 5] = [
    Duration::from_millis(10),
    Duration::from_millis(20),
    Duration::from_millis(40),
    Duration::from_millis(80),
    Duration::from_millis(100),
];

/// One change corelane made: what a property was and what it was set to.
/// All values of a change are of the same property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The value the process had before corelane touched it, or would
    /// have had, where it is on record for what corelane did to the
    /// process that started it.
    pub before: Value,
    /// The value corelane gave it.
    pub applied: Value,
    /// A value corelane is about to put in place of `applied`. While this
    /// is set, the process has `applied` or this, and both are corelane's.
    pub pending: Option<Value>,
}

impl Change {
    /// A change that is not in the middle of being replaced.
    #[must_use]
    pub fn new(before: Value, applied: Value) -> Self {
        Self {
            before,
            applied,
            pending: None,
        }
    }

    /// Whether `value` is one corelane gave the process: the applied one,
    /// or the one that may have replaced it.
    #[must_use]
    pub fn is_ours(&self, value: &Value) -> bool {
        self.applied == *value || self.pending.as_ref() == Some(value)
    }
}

/// Why the journal could not be used.
#[derive(Debug)]
pub enum JournalError {
    /// Another corelane process holds the journal.
    InUse,
    /// The journal holds [`MAX_CHANGES`] changes and cannot take another.
    Full,
    /// A file operation failed.
    Io {
        /// What was being done, for the message.
        doing: &'static str,
        /// What went wrong.
        error: io::Error,
    },
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InUse => f.write_str("another corelane process is using the journal"),
            Self::Full => write!(f, "the journal already holds {MAX_CHANGES} changes"),
            Self::Io { doing, error } => write!(f, "{doing} failed: {error}"),
        }
    }
}

impl std::error::Error for JournalError {}

/// Why the text of a journal could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatError {
    /// One-based number of the offending line, or zero when the problem is
    /// with the journal as a whole.
    pub line: usize,
    /// What is wrong.
    pub kind: FormatErrorKind,
}

/// The ways the text of a journal can be wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatErrorKind {
    /// The file is larger than a journal can be, or is not text.
    Unreadable,
    /// The first meaningful line is not the `corelane-journal` header.
    MissingHeader,
    /// The journal was written in a format this build cannot read.
    UnsupportedVersion(String),
    /// A line has fewer than five fields or more than six.
    WrongFieldCount(usize),
    /// The process id or start time is not a number in range.
    InvalidNumber(String),
    /// The third field is not a property.
    UnknownProperty(String),
    /// A value is not one its property can have, or is not written the one
    /// way the journal writes it.
    InvalidValue(String),
    /// The same property of the same process is listed twice.
    Duplicate,
    /// The journal lists more than [`MAX_CHANGES`] changes.
    TooManyChanges,
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line > 0 {
            write!(f, "line {}: ", self.line)?;
        }
        match &self.kind {
            FormatErrorKind::Unreadable => f.write_str("the journal is too large or not text"),
            FormatErrorKind::MissingHeader => write!(f, "the journal does not start with {HEADER}"),
            FormatErrorKind::UnsupportedVersion(version) => {
                write!(f, "journal version {version:?} is not supported")
            }
            FormatErrorKind::WrongFieldCount(count) => {
                write!(f, "{count} fields where five or six belong")
            }
            FormatErrorKind::InvalidNumber(text) => write!(f, "{text:?} is not a number in range"),
            FormatErrorKind::UnknownProperty(text) => write!(f, "{text:?} is not a property"),
            FormatErrorKind::InvalidValue(text) => write!(f, "{text:?} is not a valid value"),
            FormatErrorKind::Duplicate => f.write_str("the same change is listed twice"),
            FormatErrorKind::TooManyChanges => {
                write!(f, "more than {MAX_CHANGES} changes are listed")
            }
        }
    }
}

impl std::error::Error for FormatError {}

fn property_word(property: Property) -> &'static str {
    match property {
        Property::CpuSets => "cpu-sets",
        Property::Priority => "priority",
    }
}

fn write_value(out: &mut String, value: &Value) {
    match value {
        Value::CpuSets(sets) if sets.ids().is_empty() => out.push_str(NO_SETS),
        Value::CpuSets(sets) => {
            for (at, id) in sets.ids().iter().enumerate() {
                let comma = if at == 0 { "" } else { "," };
                let _ = write!(out, "{comma}{id}");
            }
        }
        Value::Priority(class) => out.push_str(class.as_str()),
    }
}

/// Reads a value of `property`. Only the spelling [`write_value`] produces
/// is accepted, so that every value has exactly one; and since every
/// [`Value`] that can be built can be written, whatever was written can be
/// read.
fn read_value(property: Property, text: &str) -> Option<Value> {
    let value = match property {
        Property::CpuSets if text == NO_SETS => Value::cpu_sets([]),
        Property::CpuSets => {
            let ids = text
                .split(',')
                .map(|id| id.parse().ok())
                .collect::<Option<Vec<u32>>>()?;
            Value::cpu_sets(ids)
        }
        Property::Priority => Value::Priority(PriorityClass::from_word(text)?),
    };
    let mut canonical = String::new();
    write_value(&mut canonical, &value);
    (canonical == text).then_some(value)
}

/// Reads a number written the one way the journal writes it: no sign, no
/// leading zeros.
fn number<T: FromStr + ToString>(text: &str) -> Option<T> {
    text.parse()
        .ok()
        .filter(|number: &T| number.to_string() == text)
}

type Changes = BTreeMap<(ProcessKey, Property), Change>;

fn to_text(changes: &Changes) -> String {
    let mut out = format!(
        "{HEADER} {VERSION}\n# <pid> <created> <property> <before> <applied> [<pending>]\n"
    );
    for ((process, property), change) in changes {
        let _ = write!(
            out,
            "{} {} {} ",
            process.pid,
            process.created,
            property_word(*property)
        );
        write_value(&mut out, &change.before);
        out.push(' ');
        write_value(&mut out, &change.applied);
        if let Some(pending) = &change.pending {
            out.push(' ');
            write_value(&mut out, pending);
        }
        out.push('\n');
    }
    out
}

fn from_text(text: &str) -> Result<Changes, FormatError> {
    let mut lines = text
        .lines()
        .enumerate()
        .map(|(at, line)| (at + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'));

    let fail = |line: usize, kind: FormatErrorKind| Err(FormatError { line, kind });
    match lines
        .next()
        .map(|(line, text)| (line, text.split_once(' ')))
    {
        Some((_, Some((HEADER, VERSION)))) => {}
        Some((line, Some((HEADER, version)))) => {
            return fail(
                line,
                FormatErrorKind::UnsupportedVersion(version.to_owned()),
            );
        }
        Some((line, _)) => return fail(line, FormatErrorKind::MissingHeader),
        None => return fail(0, FormatErrorKind::MissingHeader),
    }

    let mut changes = Changes::new();
    for (line, text) in lines {
        // Taken one by one rather than collected: a line may be megabytes
        // of separators.
        let mut fields = text.split(' ');
        let mut next = || fields.next();
        let (Some(pid), Some(created), Some(property), Some(before), Some(applied)) =
            (next(), next(), next(), next(), next())
        else {
            return fail(
                line,
                FormatErrorKind::WrongFieldCount(text.split(' ').count()),
            );
        };
        let pending = next();
        if next().is_some() {
            return fail(
                line,
                FormatErrorKind::WrongFieldCount(text.split(' ').count()),
            );
        }
        let invalid = |text: &str| FormatErrorKind::InvalidNumber(text.to_owned());
        let Some(pid) = number::<u32>(pid) else {
            return fail(line, invalid(pid));
        };
        let Some(created) = number::<u64>(created) else {
            return fail(line, invalid(created));
        };
        let property = match property {
            "cpu-sets" => Property::CpuSets,
            "priority" => Property::Priority,
            other => return fail(line, FormatErrorKind::UnknownProperty(other.to_owned())),
        };
        let value = |text: &str| {
            read_value(property, text).ok_or_else(|| FormatError {
                line,
                kind: FormatErrorKind::InvalidValue(text.to_owned()),
            })
        };
        let change = Change {
            before: value(before)?,
            applied: value(applied)?,
            pending: pending.map(value).transpose()?,
        };
        if changes.len() == MAX_CHANGES {
            return fail(line, FormatErrorKind::TooManyChanges);
        }
        let key = (ProcessKey { pid, created }, property);
        if changes.insert(key, change).is_some() {
            return fail(line, FormatErrorKind::Duplicate);
        }
    }
    Ok(changes)
}

/// Whether a file operation failed in a way that may pass by itself within
/// moments: another program has the file open, and does not share it the way
/// the operation needs. Windows says so in three ways. Which one depends on
/// which of the files is open and how, and on what the other program does
/// with it.
#[cfg(windows)]
fn may_pass(error: &io::Error) -> bool {
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
    };

    error
        .raw_os_error()
        .and_then(|code| u32::try_from(code).ok())
        .is_some_and(|code| {
            matches!(
                code,
                ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION
            )
        })
}

/// Whether a file operation failed in a way that may pass by itself within
/// moments. Only Windows refuses to rename a file because someone has it
/// open.
#[cfg(not(windows))]
fn may_pass(_error: &io::Error) -> bool {
    false
}

/// Does `step` until it succeeds or fails for good. After a failure that
/// `may_pass`, it waits the next of `waits` and tries again; when none is
/// left, that failure is what comes of it.
fn persist<T>(
    waits: &[Duration],
    may_pass: impl Fn(&io::Error) -> bool,
    mut step: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    let mut waits = waits.iter();
    loop {
        match step() {
            Err(error) if may_pass(&error) => match waits.next() {
                Some(wait) => thread::sleep(*wait),
                None => return Err(error),
            },
            done => return done,
        }
    }
}

/// The changes a journal lists, each with the process and the property it
/// is about.
pub type Listed = Vec<(ProcessKey, Property, Change)>;

/// Takes the lock that keeps other corelane processes away from the
/// journal in `dir`.
fn lock(dir: &Path) -> Result<File, JournalError> {
    let io = |doing| move |error| JournalError::Io { doing, error };
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK))
        .map_err(io("opening the journal lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(TryLockError::WouldBlock) => Err(JournalError::InUse),
        Err(TryLockError::Error(error)) => Err(io("locking the journal")(error)),
    }
}

/// What a journal on disk says, without anything being done about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Record {
    /// Nothing is left to put back.
    Empty,
    /// It lists changes that are still to be put back.
    Pending,
    /// It cannot be read, or an earlier one that could not be read was
    /// set aside: what corelane changed then is not known.
    Damaged,
}

/// What a directory has on record, as someone finds it who only looks:
/// what its journal lists, and whether an earlier journal was set aside
/// as unreadable.
///
/// Everyone who has to say what is left to put back goes by this, so that
/// they say the same: nobody takes a directory for a clean slate that
/// holds a journal nobody could read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnRecord {
    /// What the journal lists just now, or what is wrong with it. A
    /// directory without a journal lists nothing.
    pub listed: Result<Listed, FormatError>,
    /// Whether a journal that could not be read was set aside here, as
    /// [`DAMAGED`], and is still there. What corelane had changed then is
    /// not known, whatever the journal lists now.
    pub set_aside: bool,
}

impl OnRecord {
    /// What it comes to.
    #[must_use]
    pub fn record(&self) -> Record {
        match &self.listed {
            _ if self.set_aside => Record::Damaged,
            Err(_) => Record::Damaged,
            Ok(listed) if listed.is_empty() => Record::Empty,
            Ok(_) => Record::Pending,
        }
    }
}

/// Opens a file of `dir` for reading by its name there; `None` if there is
/// no such file.
fn open_in(dir: &Path, name: &str) -> io::Result<Option<File>> {
    match File::open(dir.join(name)) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether a journal that could not be read was set aside in the directory
/// `open` opens the files of, and is still there. One that is there and
/// cannot be opened is an error: not a "no".
fn set_aside(open: impl FnOnce(&str) -> io::Result<Option<File>>) -> io::Result<bool> {
    Ok(open(DAMAGED)?.is_some())
}

/// Looks at what the directory `open` opens the files of has on record.
fn look(open: impl Fn(&str) -> io::Result<Option<File>>) -> io::Result<OnRecord> {
    // The journal first. Nothing is held here, so a corelane may start in
    // between and set an unreadable journal aside: it is then found either
    // here, as one that makes no sense, or below, as one that was set
    // aside. The other way round it could be missed in both places.
    let listed = match open(JOURNAL)? {
        None => Ok(Listed::new()),
        Some(file) => Journal::read_from(file)?.map(|changes| {
            changes
                .into_iter()
                .map(|((process, property), change)| (process, property, change))
                .collect()
        }),
    };
    Ok(OnRecord {
        listed,
        set_aside: set_aside(&open)?,
    })
}

/// The journal of a directory, held so that no corelane can use it, and
/// left exactly as it is.
///
/// This is for whoever must know that corelane is not placing programs,
/// and will not start to, while they do something else: installing or
/// removing it. Opening the journal would do as well, but that repairs
/// what it finds, which is for a corelane that is about to go to work.
#[derive(Debug)]
pub struct Reserved {
    dir: PathBuf,
    /// Released when this is dropped.
    _lock: File,
}

impl Reserved {
    /// What the directory has on record, each fact by itself: what its
    /// journal lists, and whether an earlier one was set aside. Nothing is
    /// moved, removed or written.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError::Io`] when the journal cannot be read at
    /// all.
    pub fn on_record(&self) -> Result<OnRecord, JournalError> {
        look(|name| open_in(&self.dir, name)).map_err(|error| JournalError::Io {
            doing: "reading the journal",
            error,
        })
    }

    /// What the journal says: what [`OnRecord`] comes to for its
    /// directory. Nothing is moved, removed or written.
    ///
    /// # Errors
    ///
    /// As for [`Reserved::on_record`].
    pub fn record(&self) -> Result<Record, JournalError> {
        self.on_record().map(|found| found.record())
    }
}

/// The journal of one directory, loaded and locked.
#[derive(Debug)]
pub struct Journal {
    dir: PathBuf,
    changes: Changes,
    /// Whether `changes` differs from what is on disk.
    unsaved: bool,
    /// Keeps other corelane processes out. Released when this is dropped.
    _lock: File,
}

impl Journal {
    /// Holds the journal kept in `dir`, which must exist, without reading
    /// or changing it: see [`Reserved`].
    ///
    /// # Errors
    ///
    /// Returns [`JournalError::InUse`] when a corelane process has the
    /// journal open, and [`JournalError::Io`] when the directory cannot be
    /// used.
    pub fn reserve(dir: &Path) -> Result<Reserved, JournalError> {
        Ok(Reserved {
            dir: dir.to_owned(),
            _lock: lock(dir)?,
        })
    }

    /// Opens the journal kept in `dir`, which must exist.
    ///
    /// A journal that cannot be read is moved aside and an empty one takes
    /// its place; the second value then says what was wrong with it. Nothing
    /// in it can be undone any more, which leaves the affected processes as
    /// they are until they exit.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError::InUse`] when another corelane process has the
    /// journal open, and [`JournalError::Io`] when the directory cannot be
    /// used.
    pub fn open(dir: &Path) -> Result<(Self, Option<FormatError>), JournalError> {
        let io = |doing| move |error| JournalError::Io { doing, error };
        let lock = lock(dir)?;

        // A scratch file is what a save leaves behind when it is cut short.
        // The journal next to it is still the last complete one.
        match fs::remove_file(dir.join(SCRATCH)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(io("removing an unfinished journal")(error));
            }
            _ => {}
        }

        let mut journal = Self {
            dir: dir.to_owned(),
            changes: Changes::new(),
            unsaved: false,
            _lock: lock,
        };
        let problem = match Self::read(&dir.join(JOURNAL)) {
            Ok(None) => return Ok((journal, None)),
            Ok(Some(Ok(changes))) => {
                journal.changes = changes;
                return Ok((journal, None));
            }
            Ok(Some(Err(problem))) => problem,
            Err(error) => return Err(io("reading the journal")(error)),
        };
        fs::rename(dir.join(JOURNAL), dir.join(DAMAGED))
            .map_err(io("moving a damaged journal aside"))?;
        Ok((journal, Some(problem)))
    }

    /// What a directory has on record just now, for someone who only
    /// wants to know. `open` is given the name of a file in the directory
    /// and opens it for reading, or says that there is no such file.
    /// Nothing is held and nothing is changed, so this does not get in the
    /// way of the corelane the journal belongs to, which replaces the file
    /// whole whenever it saves.
    ///
    /// # Errors
    ///
    /// Returns an error when a file of the record is there and cannot be
    /// opened or read. That the journal does not make sense is no error:
    /// it is what [`OnRecord::listed`] says then.
    pub fn peek(open: impl Fn(&str) -> io::Result<Option<File>>) -> io::Result<OnRecord> {
        look(open)
    }

    /// Whether a journal that could not be read was set aside in the
    /// directory of this one, when it was opened or earlier, and is still
    /// there: see [`DAMAGED`]. What this journal lists is then not all
    /// that corelane may have left changed.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError::Io`] when what is there by that name cannot
    /// be looked at.
    pub fn has_set_aside(&self) -> Result<bool, JournalError> {
        set_aside(|name| open_in(&self.dir, name)).map_err(|error| JournalError::Io {
            doing: "looking for a journal that was set aside",
            error,
        })
    }

    /// Reads the journal file: `None` when there is none, otherwise the
    /// changes it lists or what is wrong with it.
    fn read(path: &Path) -> io::Result<Option<Result<Changes, FormatError>>> {
        match File::open(path) {
            Ok(file) => Self::read_from(file).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Reads a journal that is open: the changes it lists, or what is
    /// wrong with it.
    fn read_from(file: File) -> io::Result<Result<Changes, FormatError>> {
        let mut bytes = Vec::new();
        file.take(MAX_JOURNAL_BYTES + 1).read_to_end(&mut bytes)?;
        let text = match String::from_utf8(bytes) {
            Ok(text) if text.len() as u64 <= MAX_JOURNAL_BYTES => text,
            _ => {
                return Ok(Err(FormatError {
                    line: 0,
                    kind: FormatErrorKind::Unreadable,
                }));
            }
        };
        Ok(from_text(&text))
    }

    /// How many changes the journal holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.changes.len()
    }

    /// Whether the journal holds no change at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Every change, ordered by process and property.
    pub fn changes(&self) -> impl Iterator<Item = (ProcessKey, Property, &Change)> {
        self.changes
            .iter()
            .map(|((process, property), change)| (*process, *property, change))
    }

    /// What corelane did to `property` of `process`, if anything.
    #[must_use]
    pub fn get(&self, process: ProcessKey, property: Property) -> Option<&Change> {
        self.changes.get(&(process, property))
    }

    /// Notes a change in memory, in place of any earlier one to the same
    /// property of the same process, which is returned. Nothing reaches the
    /// disk before [`Journal::save`].
    ///
    /// # Errors
    ///
    /// Returns [`JournalError::Full`] when the change would be one more than
    /// the journal holds.
    ///
    /// # Panics
    ///
    /// Panics when the two values of `change` are of different properties.
    pub fn record(
        &mut self,
        process: ProcessKey,
        change: Change,
    ) -> Result<Option<Change>, JournalError> {
        let property = change.before.property();
        let others = [Some(&change.applied), change.pending.as_ref()];
        assert!(
            others
                .iter()
                .flatten()
                .all(|value| value.property() == property),
            "one change, one property"
        );
        let key = (process, property);
        if self.changes.len() >= MAX_CHANGES && !self.changes.contains_key(&key) {
            return Err(JournalError::Full);
        }
        self.unsaved = true;
        Ok(self.changes.insert(key, change))
    }

    /// Drops what is noted about `property` of `process`, and returns it.
    pub fn forget(&mut self, process: ProcessKey, property: Property) -> Option<Change> {
        let change = self.changes.remove(&(process, property));
        self.unsaved |= change.is_some();
        change
    }

    /// Writes the journal to disk if it changed since it was last written.
    ///
    /// Putting the new journal in place of the old one is tried again for
    /// a moment when another program has one of them open, so this can take
    /// a quarter of a second longer than the writing does.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError::Io`] when the journal cannot be written, and
    /// [`JournalError::Full`] when it would be larger than a journal that
    /// can be read back. The journal on disk is then still the previous one.
    pub fn save(&mut self) -> Result<(), JournalError> {
        self.save_with(|new, journal| fs::rename(new, journal))
    }

    /// [`Journal::save`] with the step that puts the file that was written
    /// in place of the journal left to the caller. It is given the two
    /// paths, and is called again after a failure that may pass.
    fn save_with(
        &mut self,
        mut replace: impl FnMut(&Path, &Path) -> io::Result<()>,
    ) -> Result<(), JournalError> {
        if !self.unsaved {
            return Ok(());
        }
        let io = |doing| move |error| JournalError::Io { doing, error };
        // Never write a journal that would be refused when it is read back.
        let text = to_text(&self.changes);
        if text.len() as u64 > MAX_JOURNAL_BYTES {
            return Err(JournalError::Full);
        }
        let scratch = self.dir.join(SCRATCH);
        let mut file = File::create(&scratch).map_err(io("creating the journal"))?;
        file.write_all(text.as_bytes())
            .map_err(io("writing the journal"))?;
        // The data must be on the disk before the name points at it.
        file.sync_all().map_err(io("flushing the journal"))?;
        drop(file);
        let journal = self.dir.join(JOURNAL);
        persist(&REPLACE_AGAIN, may_pass, || replace(&scratch, &journal))
            .map_err(io("replacing the journal"))?;
        self.unsaved = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn key(pid: u32) -> ProcessKey {
        ProcessKey {
            pid,
            created: u64::from(pid) * 1000,
        }
    }

    fn sets(before: &[u32], applied: &[u32]) -> Change {
        Change::new(
            Value::cpu_sets(before.iter().copied()),
            Value::cpu_sets(applied.iter().copied()),
        )
    }

    fn priority(before: PriorityClass, applied: PriorityClass) -> Change {
        Change::new(Value::Priority(before), Value::Priority(applied))
    }

    fn open(dir: &TempDir) -> Journal {
        let (journal, problem) = Journal::open(dir.path()).unwrap();
        assert_eq!(problem, None);
        journal
    }

    const EXAMPLE: &str = "\
corelane-journal 1
# <pid> <created> <property> <before> <applied> [<pending>]
1 1000 cpu-sets - 256,257
1 1000 priority normal below-normal above-normal
2 2000 cpu-sets 256,257,258 -
";

    fn example() -> Vec<(ProcessKey, Change)> {
        vec![
            (key(1), sets(&[], &[256, 257])),
            (
                key(1),
                Change {
                    pending: Some(Value::Priority(PriorityClass::AboveNormal)),
                    ..priority(PriorityClass::Normal, PriorityClass::BelowNormal)
                },
            ),
            (key(2), sets(&[256, 257, 258], &[])),
        ]
    }

    #[test]
    fn a_value_is_ours_when_it_is_the_applied_or_the_pending_one() {
        let normal = Value::Priority(PriorityClass::Normal);
        let lower = Value::Priority(PriorityClass::BelowNormal);
        let higher = Value::Priority(PriorityClass::AboveNormal);
        let settled = Change::new(normal.clone(), lower.clone());
        assert!(settled.is_ours(&lower));
        assert!(!settled.is_ours(&normal));
        assert!(!settled.is_ours(&higher));

        let replacing = Change {
            pending: Some(higher.clone()),
            ..settled
        };
        assert!(replacing.is_ours(&lower));
        assert!(replacing.is_ours(&higher));
        assert!(!replacing.is_ours(&normal));
    }

    #[test]
    fn a_new_directory_holds_an_empty_journal() {
        let dir = TempDir::new("journal-empty");
        let journal = open(&dir);
        assert!(journal.is_empty());
        assert_eq!(journal.len(), 0);
        // Nothing is written until something changes.
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[test]
    fn changes_survive_being_saved_and_opened_again() {
        let dir = TempDir::new("journal-round-trip");
        let mut journal = open(&dir);
        for (process, change) in example() {
            assert!(journal.record(process, change).unwrap().is_none());
        }
        journal.save().unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join(JOURNAL)).unwrap(),
            EXAMPLE
        );
        drop(journal);

        let journal = open(&dir);
        let found: Vec<_> = journal
            .changes()
            .map(|(process, _, change)| (process, change.clone()))
            .collect();
        assert_eq!(found, example());
        assert_eq!(
            journal.get(key(2), Property::CpuSets),
            Some(&sets(&[256, 257, 258], &[]))
        );
        assert_eq!(journal.get(key(2), Property::Priority), None);
    }

    #[test]
    fn nothing_reaches_the_disk_before_save() {
        let dir = TempDir::new("journal-unsaved");
        let mut journal = open(&dir);
        journal.record(key(1), sets(&[], &[256])).unwrap();
        assert!(!dir.path().join(JOURNAL).exists());
        journal.save().unwrap();
        journal.forget(key(1), Property::CpuSets);
        assert!(
            fs::read_to_string(dir.path().join(JOURNAL))
                .unwrap()
                .contains("256")
        );
        journal.save().unwrap();
        assert!(
            !fs::read_to_string(dir.path().join(JOURNAL))
                .unwrap()
                .contains("256")
        );
    }

    #[test]
    fn recording_again_replaces_and_returns_the_earlier_change() {
        let dir = TempDir::new("journal-replace");
        let mut journal = open(&dir);
        journal.record(key(1), sets(&[], &[256])).unwrap();
        assert_eq!(
            journal.record(key(1), sets(&[], &[257])).unwrap(),
            Some(sets(&[], &[256]))
        );
        assert_eq!(journal.len(), 1);
        assert_eq!(
            journal.forget(key(1), Property::CpuSets),
            Some(sets(&[], &[257]))
        );
        assert_eq!(journal.forget(key(1), Property::CpuSets), None);
    }

    #[test]
    fn a_second_journal_on_the_same_directory_is_refused() {
        let dir = TempDir::new("journal-lock");
        let first = open(&dir);
        assert!(matches!(
            Journal::open(dir.path()),
            Err(JournalError::InUse)
        ));
        drop(first);
        let _second = open(&dir);
    }

    #[test]
    fn a_journal_can_be_looked_at_while_it_is_in_use() {
        let dir = TempDir::new("journal-peek");
        // The way someone who only looks opens a file of the directory.
        let peek = || {
            let found = Journal::peek(|name| open_in(dir.path(), name)).unwrap();
            assert!(!found.set_aside);
            found.listed
        };
        assert_eq!(peek(), Ok(vec![]));

        let mut journal = open(&dir);
        for (process, change) in example() {
            journal.record(process, change).unwrap();
        }
        // Not saved yet: what is on disk is what counts.
        assert_eq!(peek(), Ok(vec![]));
        journal.save().unwrap();
        let seen = peek().unwrap();
        let listed: Vec<_> = seen
            .iter()
            .map(|(process, _, change)| (*process, change.clone()))
            .collect();
        assert_eq!(listed, example());
        assert_eq!(seen[0].1, Property::CpuSets);
        assert_eq!(seen[1].1, Property::Priority);
        // The journal is still the one that has it.
        assert!(matches!(
            Journal::open(dir.path()),
            Err(JournalError::InUse)
        ));
        drop(journal);

        // One that makes no sense is said to, and left where it is.
        fs::write(dir.path().join(JOURNAL), "what is this\n").unwrap();
        assert!(peek().is_err());
        // What cannot be opened is an error, not an empty record.
        assert!(Journal::peek(|_| Err(io::Error::from(io::ErrorKind::PermissionDenied))).is_err());
        assert!(dir.path().join(JOURNAL).exists());
        assert!(!dir.path().join(DAMAGED).exists());
    }

    #[test]
    fn a_reserved_journal_keeps_everyone_out_and_is_left_as_it_is() {
        let dir = TempDir::new("journal-reserved");
        let reserved = Journal::reserve(dir.path()).unwrap();
        assert!(matches!(
            Journal::open(dir.path()),
            Err(JournalError::InUse)
        ));
        assert!(matches!(
            Journal::reserve(dir.path()),
            Err(JournalError::InUse)
        ));
        assert_eq!(reserved.record().unwrap(), Record::Empty);
        drop(reserved);

        // And the other way round.
        let journal = open(&dir);
        assert!(matches!(
            Journal::reserve(dir.path()),
            Err(JournalError::InUse)
        ));
        drop(journal);
        assert!(!dir.path().join(JOURNAL).exists());
    }

    #[test]
    fn a_reserved_journal_says_what_is_on_record_without_touching_it() {
        let dir = TempDir::new("journal-record");
        let file = dir.path().join(JOURNAL);

        // Changes that are still to be put back.
        fs::write(&file, EXAMPLE).unwrap();
        let reserved = Journal::reserve(dir.path()).unwrap();
        assert_eq!(reserved.record().unwrap(), Record::Pending);
        assert_eq!(fs::read_to_string(&file).unwrap(), EXAMPLE);

        // A journal with nothing in it.
        fs::write(&file, "corelane-journal 1\n").unwrap();
        assert_eq!(reserved.record().unwrap(), Record::Empty);

        // One that cannot be read stays where it is, unlike when it is
        // opened.
        fs::write(&file, "what is this\n").unwrap();
        assert_eq!(reserved.record().unwrap(), Record::Damaged);
        assert_eq!(fs::read_to_string(&file).unwrap(), "what is this\n");
        assert!(!dir.path().join(DAMAGED).exists());

        // One that was set aside earlier still counts, whatever the
        // journal says now.
        fs::remove_file(&file).unwrap();
        fs::write(dir.path().join(DAMAGED), "what was this\n").unwrap();
        assert_eq!(reserved.record().unwrap(), Record::Damaged);
    }

    #[test]
    fn a_journal_that_was_set_aside_is_no_clean_slate_to_anyone() {
        let dir = TempDir::new("journal-set-aside");
        let peek = || Journal::peek(|name| open_in(dir.path(), name)).unwrap();
        let reserved = || Journal::reserve(dir.path()).unwrap().record().unwrap();
        fs::write(dir.path().join(JOURNAL), "what is this\n").unwrap();

        // Whoever opens the journal sets it aside and is told so, now and
        // for as long as it is there.
        let (journal, problem) = Journal::open(dir.path()).unwrap();
        assert!(problem.is_some());
        assert!(journal.is_empty());
        assert!(journal.has_set_aside().unwrap());
        drop(journal);
        let (mut journal, problem) = Journal::open(dir.path()).unwrap();
        assert_eq!(problem, None);
        assert!(journal.has_set_aside().unwrap());

        // Whoever only looks finds no journal, and is not told that
        // nothing is left to put back.
        let found = peek();
        assert_eq!(found.listed, Ok(vec![]));
        assert!(found.set_aside);
        assert_eq!(found.record(), Record::Damaged);

        // What a later run lists is listed, and is not all there may be.
        journal.record(key(1), sets(&[], &[256])).unwrap();
        journal.save().unwrap();
        let found = peek();
        assert_eq!(found.listed.as_ref().map(Vec::len), Ok(1));
        assert!(found.set_aside);
        assert_eq!(found.record(), Record::Damaged);
        assert!(journal.has_set_aside().unwrap());
        drop(journal);
        // Whoever reserves the journal comes to the same.
        assert_eq!(reserved(), Record::Damaged);

        // It is settled by a person, who deletes the file. Nothing else
        // has removed it or changed it meanwhile.
        assert_eq!(
            fs::read_to_string(dir.path().join(DAMAGED)).unwrap(),
            "what is this\n"
        );
        fs::remove_file(dir.path().join(DAMAGED)).unwrap();
        let found = peek();
        assert!(!found.set_aside);
        assert_eq!(found.record(), Record::Pending);
        assert_eq!(reserved(), Record::Pending);
        assert!(!open(&dir).has_set_aside().unwrap());
    }

    #[test]
    fn what_is_on_record_comes_to_one_of_three_things() {
        let listed = |changes: &[(ProcessKey, Change)]| -> Listed {
            changes
                .iter()
                .map(|(process, change)| (*process, change.before.property(), change.clone()))
                .collect()
        };
        let unreadable = FormatError {
            line: 0,
            kind: FormatErrorKind::Unreadable,
        };
        let comes_to = |listed: Result<Listed, FormatError>, set_aside| {
            OnRecord { listed, set_aside }.record()
        };
        assert_eq!(comes_to(Ok(vec![]), false), Record::Empty);
        assert_eq!(comes_to(Ok(listed(&example())), false), Record::Pending);
        assert_eq!(comes_to(Err(unreadable.clone()), false), Record::Damaged);
        // One that was set aside counts whatever the journal says now.
        assert_eq!(comes_to(Ok(vec![]), true), Record::Damaged);
        assert_eq!(comes_to(Ok(listed(&example())), true), Record::Damaged);
        assert_eq!(comes_to(Err(unreadable), true), Record::Damaged);
    }

    #[test]
    fn a_journal_set_aside_that_cannot_be_looked_at_is_not_taken_for_none() {
        let dir = TempDir::new("journal-set-aside-unseen");
        fs::write(dir.path().join(JOURNAL), EXAMPLE).unwrap();
        let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
        // The journal can be read, and what may have been set aside cannot
        // be looked at: that is not known, and is not said to be nothing.
        let found = Journal::peek(|name| match name {
            DAMAGED => Err(denied()),
            name => open_in(dir.path(), name),
        });
        assert_eq!(found.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert!(set_aside(|_| Err(denied())).is_err());
    }

    #[test]
    fn a_directory_that_does_not_exist_is_an_error() {
        let dir = TempDir::new("journal-missing");
        assert!(matches!(
            Journal::open(&dir.path().join("nowhere")),
            Err(JournalError::Io { .. })
        ));
    }

    #[test]
    fn a_save_that_was_cut_short_leaves_the_last_complete_journal() {
        let dir = TempDir::new("journal-scratch");
        let mut journal = open(&dir);
        journal.record(key(1), sets(&[], &[256])).unwrap();
        journal.save().unwrap();
        drop(journal);
        // What a crash in the middle of the next save leaves behind.
        fs::write(dir.path().join(SCRATCH), "corelane-journal 1\n9 9000 cpu-s").unwrap();

        let journal = open(&dir);
        assert_eq!(journal.len(), 1);
        assert!(journal.get(key(1), Property::CpuSets).is_some());
        assert!(!dir.path().join(SCRATCH).exists());
    }

    #[test]
    fn a_damaged_journal_is_moved_aside_and_reported() {
        let dir = TempDir::new("journal-damaged");
        fs::write(
            dir.path().join(JOURNAL),
            "corelane-journal 1\n1 1000 cpu-sets -\n",
        )
        .unwrap();

        let (mut journal, problem) = Journal::open(dir.path()).unwrap();
        assert_eq!(
            problem,
            Some(FormatError {
                line: 2,
                kind: FormatErrorKind::WrongFieldCount(4)
            })
        );
        assert!(journal.is_empty());
        assert!(!dir.path().join(JOURNAL).exists());
        assert!(dir.path().join(DAMAGED).exists());

        // The empty journal is usable, and a second damaged one replaces
        // the first that was moved aside.
        journal.record(key(1), sets(&[], &[256])).unwrap();
        journal.save().unwrap();
        drop(journal);
        fs::write(dir.path().join(JOURNAL), [0xff, 0xfe]).unwrap();
        let (_, problem) = Journal::open(dir.path()).unwrap();
        assert_eq!(
            problem,
            Some(FormatError {
                line: 0,
                kind: FormatErrorKind::Unreadable
            })
        );
        assert_eq!(fs::read(dir.path().join(DAMAGED)).unwrap(), [0xff, 0xfe]);
    }

    #[test]
    fn the_journal_takes_no_more_than_it_may_hold() {
        let dir = TempDir::new("journal-full");
        let mut journal = open(&dir);
        for pid in 0..MAX_CHANGES {
            let pid = u32::try_from(pid).unwrap();
            journal.record(key(pid), sets(&[], &[256])).unwrap();
        }
        assert!(matches!(
            journal.record(key(u32::MAX), sets(&[], &[256])),
            Err(JournalError::Full)
        ));
        // Replacing a change that is already there is not one more.
        assert!(journal.record(key(0), sets(&[], &[257])).is_ok());
        journal.save().unwrap();
        drop(journal);
        assert_eq!(open(&dir).len(), MAX_CHANGES);
    }

    #[test]
    fn a_journal_too_large_to_read_back_is_never_written() {
        let dir = TempDir::new("journal-too-large");
        let mut journal = open(&dir);
        journal.record(key(u32::MAX), sets(&[], &[256])).unwrap();
        journal.save().unwrap();
        let small = fs::read_to_string(dir.path().join(JOURNAL)).unwrap();

        // CPU Set lists as long as on a machine with thousands of
        // processors, for thousands of processes.
        let many: Vec<u32> = (100_000..100_600).collect();
        for pid in 0..2500 {
            journal.record(key(pid), sets(&many, &many[1..])).unwrap();
        }
        assert!(matches!(journal.save(), Err(JournalError::Full)));
        assert_eq!(fs::read_to_string(dir.path().join(JOURNAL)).unwrap(), small);
        assert!(!dir.path().join(SCRATCH).exists());
    }

    #[test]
    fn a_step_is_tried_again_only_after_a_failure_that_may_pass() {
        let waits = [Duration::ZERO; 3];
        let passing = |error: &io::Error| error.kind() == io::ErrorKind::Interrupted;
        let interrupted = || io::Error::from(io::ErrorKind::Interrupted);
        // What a step that fails as `failures` says comes to, and how often
        // it was tried.
        let run = |failures: &mut dyn Iterator<Item = io::Error>| {
            let mut tries = 0;
            let outcome = persist(&waits, passing, || {
                tries += 1;
                failures.next().map_or(Ok(tries), Err)
            });
            (outcome.map_err(|error| error.kind()), tries)
        };

        // Nothing is tried twice that worked.
        assert_eq!(run(&mut std::iter::empty()), (Ok(1), 1));
        // What passes is waited out.
        assert_eq!(
            run(&mut std::iter::repeat_with(interrupted).take(3)),
            (Ok(4), 4)
        );
        // But not for ever: once for every wait, and the failure stands.
        assert_eq!(
            run(&mut std::iter::repeat_with(interrupted)),
            (Err(io::ErrorKind::Interrupted), 4)
        );
        // What does not pass is not tried again, whenever it comes.
        let lasting = || io::Error::from(io::ErrorKind::StorageFull);
        assert_eq!(
            run(&mut std::iter::once(lasting())),
            (Err(io::ErrorKind::StorageFull), 1)
        );
        assert_eq!(
            run(&mut [interrupted(), lasting()].into_iter()),
            (Err(io::ErrorKind::StorageFull), 2)
        );
    }

    #[test]
    fn a_save_takes_a_fraction_of_a_second_longer_at_most() {
        let longest: Duration = REPLACE_AGAIN.iter().sum();
        assert!(longest <= Duration::from_millis(500), "{longest:?}");
    }

    /// What Windows says when another program has a file open and in the
    /// way of a rename, and something it says that does not pass.
    #[cfg(windows)]
    mod refused {
        use windows_sys::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_DISK_FULL, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
        };

        pub(super) const FOR_A_MOMENT: [u32; 3] = [
            ERROR_ACCESS_DENIED,
            ERROR_SHARING_VIOLATION,
            ERROR_LOCK_VIOLATION,
        ];
        pub(super) const FOR_GOOD: u32 = ERROR_DISK_FULL;

        pub(super) fn error(code: u32) -> std::io::Error {
            std::io::Error::from_raw_os_error(i32::try_from(code).unwrap())
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_is_in_use_for_a_moment_is_a_failure_that_may_pass() {
        for code in refused::FOR_A_MOMENT {
            assert!(may_pass(&refused::error(code)), "{code}");
        }
        assert!(!may_pass(&refused::error(refused::FOR_GOOD)));
        assert!(!may_pass(&io::Error::from(io::ErrorKind::NotFound)));
        // An error that is not Windows' own has no code to go by.
        assert!(!may_pass(&io::Error::other("something else")));
    }

    #[cfg(windows)]
    #[test]
    fn a_save_outlasts_a_journal_that_is_in_use_for_a_moment() {
        for code in refused::FOR_A_MOMENT {
            let dir = TempDir::new("journal-in-use");
            let mut journal = open(&dir);
            journal.record(key(1), sets(&[], &[256])).unwrap();

            // Something looks at the file that was just written, and is
            // done with it by the third try.
            let mut tries = 0;
            journal
                .save_with(|new, journal| {
                    tries += 1;
                    if tries < 3 {
                        return Err(refused::error(code));
                    }
                    fs::rename(new, journal)
                })
                .unwrap();
            assert_eq!(tries, 3, "{code}");
            drop(journal);

            let journal = open(&dir);
            assert_eq!(
                journal.get(key(1), Property::CpuSets),
                Some(&sets(&[], &[256]))
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_save_gives_up_on_a_journal_that_stays_in_use_and_can_be_made_again() {
        let dir = TempDir::new("journal-kept-in-use");
        let mut journal = open(&dir);
        journal.record(key(1), sets(&[], &[256])).unwrap();
        journal.save().unwrap();
        journal.record(key(2), sets(&[], &[257])).unwrap();

        let mut tries = 0;
        let began = std::time::Instant::now();
        let failed = journal.save_with(|_, _| {
            tries += 1;
            Err(refused::error(refused::FOR_A_MOMENT[1]))
        });
        // The thread that places programs is not held up for long.
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(
            matches!(
                failed,
                Err(JournalError::Io {
                    doing: "replacing the journal",
                    ..
                })
            ),
            "{failed:?}"
        );
        assert_eq!(tries, REPLACE_AGAIN.len() + 1);
        // The journal on disk is still the one before.
        let on_disk = fs::read_to_string(dir.path().join(JOURNAL)).unwrap();
        assert!(on_disk.contains("256") && !on_disk.contains("257"));

        // What was not written is still to be written.
        journal.save().unwrap();
        drop(journal);
        assert_eq!(open(&dir).len(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn a_save_does_not_try_again_what_will_not_pass() {
        let dir = TempDir::new("journal-refused");
        let mut journal = open(&dir);
        journal.record(key(1), sets(&[], &[256])).unwrap();

        let mut tries = 0;
        let failed = journal.save_with(|_, _| {
            tries += 1;
            Err(refused::error(refused::FOR_GOOD))
        });
        assert!(matches!(failed, Err(JournalError::Io { .. })), "{failed:?}");
        assert_eq!(tries, 1);
    }

    #[test]
    #[should_panic(expected = "one change, one property")]
    fn a_change_cannot_mix_properties() {
        let dir = TempDir::new("journal-mixed");
        let mut journal = open(&dir);
        let mixed = Change::new(Value::cpu_sets([]), Value::Priority(PriorityClass::Normal));
        let _ = journal.record(key(1), mixed);
    }

    #[test]
    #[should_panic(expected = "one change, one property")]
    fn a_pending_value_cannot_be_of_another_property() {
        let dir = TempDir::new("journal-mixed-pending");
        let mut journal = open(&dir);
        let mixed = Change {
            pending: Some(Value::Priority(PriorityClass::Normal)),
            ..sets(&[], &[256])
        };
        let _ = journal.record(key(1), mixed);
    }

    fn problem(text: &str) -> (usize, FormatErrorKind) {
        let error = from_text(text).unwrap_err();
        (error.line, error.kind)
    }

    #[test]
    fn text_round_trips() {
        let changes = from_text(EXAMPLE).unwrap();
        assert_eq!(changes.len(), 3);
        assert_eq!(to_text(&changes), EXAMPLE);
        assert_eq!(
            to_text(&from_text("corelane-journal 1\n").unwrap())
                .lines()
                .count(),
            2
        );
    }

    #[test]
    fn blank_lines_and_comments_are_skipped() {
        let changes =
            from_text("\n# hello\ncorelane-journal 1\n\n  # x\n1 1000 priority idle high\r\n")
                .unwrap();
        assert_eq!(
            changes.get(&(key(1), Property::Priority)),
            Some(&priority(PriorityClass::Idle, PriorityClass::High))
        );
    }

    #[test]
    fn the_header_must_come_first_and_name_a_known_version() {
        assert_eq!(problem(""), (0, FormatErrorKind::MissingHeader));
        assert_eq!(
            problem("# only a comment\n"),
            (0, FormatErrorKind::MissingHeader)
        );
        assert_eq!(
            problem("1 1000 priority idle high\n"),
            (1, FormatErrorKind::MissingHeader)
        );
        assert_eq!(
            problem("corelane-journal\n"),
            (1, FormatErrorKind::MissingHeader)
        );
        assert_eq!(
            problem("\ncorelane-journal 2\n"),
            (2, FormatErrorKind::UnsupportedVersion("2".to_owned()))
        );
        assert_eq!(
            problem("corelane-journal 1 extra\n"),
            (1, FormatErrorKind::UnsupportedVersion("1 extra".to_owned()))
        );
    }

    #[test]
    fn lines_must_have_five_well_formed_fields() {
        let line = |text: &str| problem(&format!("corelane-journal 1\n{text}\n"));
        assert_eq!(
            line("1 1000 priority idle"),
            (2, FormatErrorKind::WrongFieldCount(4))
        );
        // A sixth field is a pending value, and must be one.
        assert_eq!(
            line("1 1000 priority idle high extra"),
            (2, FormatErrorKind::InvalidValue("extra".to_owned()))
        );
        assert_eq!(
            line("1 1000 priority idle high normal extra"),
            (2, FormatErrorKind::WrongFieldCount(7))
        );
        // Two separators in a row make an empty field, not a wider gap.
        assert_eq!(
            line("1  1000 priority idle high"),
            (2, FormatErrorKind::InvalidNumber(String::new()))
        );
        // A line that is mostly separators is counted, never collected.
        let gaps = format!("1{}2", " ".repeat(2_000_000));
        assert_eq!(
            line(&gaps),
            (2, FormatErrorKind::WrongFieldCount(2_000_001))
        );
        for bad in ["-1", "4294967296", "x", "+1", ""] {
            let text = format!("{bad} 1000 priority idle high");
            let expected = if bad.is_empty() {
                // A missing first field is a comment-less line that starts
                // with a space, which trimming turns into four fields.
                FormatErrorKind::WrongFieldCount(4)
            } else {
                FormatErrorKind::InvalidNumber(bad.to_owned())
            };
            assert_eq!(line(&text), (2, expected), "{bad:?}");
        }
        assert_eq!(
            line("1 18446744073709551616 priority idle high"),
            (
                2,
                FormatErrorKind::InvalidNumber("18446744073709551616".to_owned())
            )
        );
        assert_eq!(
            line("1 1000 sets - 256"),
            (2, FormatErrorKind::UnknownProperty("sets".to_owned()))
        );
    }

    #[test]
    fn values_have_exactly_one_spelling() {
        let value = |property: &str, text: &str| {
            let good = match property {
                "cpu-sets" => "-",
                _ => "normal",
            };
            problem(&format!(
                "corelane-journal 1\n1 1000 {property} {good} {text}\n"
            ))
        };
        for (property, text) in [
            ("cpu-sets", "256,"),
            ("cpu-sets", ",256"),
            ("cpu-sets", "257,256"),
            ("cpu-sets", "256,256"),
            ("cpu-sets", "0256"),
            ("cpu-sets", "+256"),
            ("cpu-sets", "4294967296"),
            ("cpu-sets", "none"),
            ("priority", "Normal"),
            ("priority", "32"),
            ("priority", "-"),
        ] {
            assert_eq!(
                value(property, text),
                (2, FormatErrorKind::InvalidValue(text.to_owned())),
                "{property} {text}"
            );
        }
        // The first value is checked the same way.
        assert_eq!(
            problem("corelane-journal 1\n1 1000 priority fast normal\n"),
            (2, FormatErrorKind::InvalidValue("fast".to_owned()))
        );
    }

    #[test]
    fn a_change_may_be_listed_only_once() {
        assert_eq!(
            problem(
                "corelane-journal 1\n1 1000 priority idle high\n1 1000 cpu-sets - 256\n1 1000 priority idle normal\n"
            ),
            (4, FormatErrorKind::Duplicate)
        );
        // The same id with another start time is another process.
        assert!(
            from_text("corelane-journal 1\n1 1000 priority idle high\n1 1001 priority idle high\n")
                .is_ok()
        );
    }

    #[test]
    fn the_number_of_changes_is_limited() {
        let mut text = String::from("corelane-journal 1\n");
        for pid in 0..=MAX_CHANGES {
            let _ = writeln!(text, "{pid} 1 priority idle high");
        }
        assert_eq!(
            problem(&text),
            (MAX_CHANGES + 2, FormatErrorKind::TooManyChanges)
        );
    }
}

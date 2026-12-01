//! What corelane reads from a process and what it may change on one.
//!
//! Two things, and nothing else: the default CPU Sets and the priority
//! class. [`Processes`] is the operating system as far as the rest of the
//! crate is concerned, so the code that decides what to change, and how to
//! undo it, can be tested against a stand-in.
//!
//! The hard affinity mask is deliberately not among them. Setting it on a
//! process also resets the affinity of every thread in it, and a program
//! that had pinned its own threads cannot be given that back: there is no
//! way to undo the change, and undoing is what this crate promises.

use std::fmt;
use std::sync::Arc;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{Details, System, session_of};

use crate::config::Priority;

/// A running process, told apart from every other process that has had or
/// will have the same id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProcessKey {
    /// The process id. Windows reuses ids once a process is gone.
    pub pid: u32,
    /// When the process was created, in the 100-nanosecond ticks since 1601
    /// that Windows records. Two processes that share an id never share
    /// this.
    pub created: u64,
}

impl fmt::Display for ProcessKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "process {}", self.pid)
    }
}

/// What Windows calls the program a process runs.
///
/// Nearly every process runs an executable file, and is known by the full
/// path of it. A few have none: Windows makes them itself, for work of its
/// own, and has a name for each and nothing more. `vmmemWSL`, the virtual
/// machine of WSL 2, is one of them; `Registry` and `MemCompression` are
/// others.
///
/// The two are kept apart because such a name is not a path and must never
/// be taken for one: a `path` rule is not for a process without a file,
/// and `[background]` never moves one. There is no way to the text of an
/// image but through one of the two, so whoever has an image in hand says
/// which of them it deals with, and what it does about the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Image {
    /// The full path of the executable in its ordinary form, such as
    /// `C:\Games\game.exe`.
    Path(Arc<str>),
    /// The name of a process that has no executable file, such as
    /// `vmmemWSL`. [`Image::without_file`] makes one only of a name that
    /// is not empty and has no `\` or `/` in it; a name that is otherwise
    /// matches no rule.
    Name(Arc<str>),
}

impl Image {
    /// What a process is known by, going by the two forms in which Windows
    /// names the program it runs: `usual`, the full path in the form paths
    /// usually have, and `native`, the form the kernel uses. Either is
    /// `None` when Windows will not say.
    ///
    /// The path in the usual form is what a process is known by wherever
    /// there is one. `native` is asked for only where there is none, which
    /// is the case for a process without an executable file, and
    /// [`Image::without_file`] says what it makes the process.
    #[must_use]
    pub fn known_by(
        usual: Option<String>,
        native: impl FnOnce() -> Option<String>,
    ) -> Option<Self> {
        match usual {
            Some(path) => Some(Self::Path(path.into())),
            None => Self::without_file(&native()?),
        }
    }

    /// What a process is known by when Windows has no path for it in the
    /// ordinary form, going by `native`: what Windows calls its program in
    /// the form the kernel uses.
    ///
    /// For a program that has an executable file, that form is a path as
    /// well, from the device up, such as
    /// `\Device\HarddiskVolume3\Windows\System32\foo.exe`. Only a name
    /// without a separator is the name of a process that has no file.
    /// Anything else leaves the process unknown: an empty name, which is
    /// what Windows has for `System`, and a path, which would be an
    /// ordinary program whose path Windows could not put in the usual
    /// form. No rule is tried on a guess at what such a program is.
    #[must_use]
    pub fn without_file(native: &str) -> Option<Self> {
        let bare = !native.is_empty() && !native.contains(['\\', '/']);
        bare.then(|| Self::Name(native.into()))
    }
}

/// Something about a process that corelane may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Property {
    /// The default CPU Sets: where the scheduler prefers to run the process.
    CpuSets,
    /// The priority class.
    Priority,
}

impl Property {
    /// Every property.
    pub const ALL: [Self; 2] = [Self::CpuSets, Self::Priority];
}

/// CPU Set identifiers in ascending order without repeats, so that two
/// lists naming the same sets are equal. An empty list means the process
/// has no CPU Sets of its own and runs anywhere.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CpuSetIds(Vec<u32>);

impl CpuSetIds {
    /// Takes identifiers in any order, with or without repeats.
    #[must_use]
    pub fn new(ids: impl IntoIterator<Item = u32>) -> Self {
        let mut ids: Vec<u32> = ids.into_iter().collect();
        ids.sort_unstable();
        ids.dedup();
        Self(ids)
    }

    /// The identifiers, ascending.
    #[must_use]
    pub fn ids(&self) -> &[u32] {
        &self.0
    }
}

/// The value of a [`Property`].
///
/// Every value that can be built is one a process can have, which is what
/// lets the journal promise to read back whatever it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// Default CPU Sets.
    CpuSets(CpuSetIds),
    /// The priority class.
    Priority(PriorityClass),
}

impl Value {
    /// CPU Sets from identifiers in any order.
    #[must_use]
    pub fn cpu_sets(ids: impl IntoIterator<Item = u32>) -> Self {
        Self::CpuSets(CpuSetIds::new(ids))
    }

    /// Which property this is a value of.
    #[must_use]
    pub fn property(&self) -> Property {
        match self {
            Self::CpuSets(_) => Property::CpuSets,
            Self::Priority(_) => Property::Priority,
        }
    }
}

/// A Windows priority class.
///
/// A configuration can only ask for the three in the middle (see
/// [`Priority`]); the others exist here because a process may already be in
/// one, and putting it back means naming it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriorityClass {
    /// `idle`
    Idle,
    /// `below-normal`
    BelowNormal,
    /// `normal`
    Normal,
    /// `above-normal`
    AboveNormal,
    /// `high`
    High,
    /// `realtime`
    Realtime,
}

impl PriorityClass {
    /// Every class, from the lowest to the highest.
    pub const ALL: [Self; 6] = [
        Self::Idle,
        Self::BelowNormal,
        Self::Normal,
        Self::AboveNormal,
        Self::High,
        Self::Realtime,
    ];

    /// The word for this class.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::BelowNormal => "below-normal",
            Self::Normal => "normal",
            Self::AboveNormal => "above-normal",
            Self::High => "high",
            Self::Realtime => "realtime",
        }
    }

    /// The class a word stands for.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|class| class.as_str() == word)
    }
}

impl From<Priority> for PriorityClass {
    fn from(priority: Priority) -> Self {
        match priority {
            Priority::BelowNormal => Self::BelowNormal,
            Priority::Normal => Self::Normal,
            Priority::AboveNormal => Self::AboveNormal,
        }
    }
}

/// Why a process could not be read or changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessError {
    /// The process has exited, or its id now belongs to another process.
    Gone,
    /// Windows refused: the process is protected, or guarded by something
    /// such as an anti-cheat driver, or corelane lacks the rights. A
    /// process that refuses even to be looked at cannot be told from one
    /// that had its id before it, so this does not say that the process
    /// that was meant is still there.
    Denied,
    /// The process has a value corelane has no name for, such as a priority
    /// class that is not one of the six, or was asked to take one Windows
    /// has no room for.
    Unsupported,
    /// Anything else, with the Windows error code.
    Os(u32),
}

impl fmt::Display for ProcessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gone => f.write_str("the process is gone"),
            Self::Denied => f.write_str("Windows denied access to the process"),
            Self::Unsupported => f.write_str("the value is not one corelane can handle"),
            Self::Os(code) => write!(f, "Windows error {code}"),
        }
    }
}

impl std::error::Error for ProcessError {}

/// What came of [`Processes::replace`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Replaced {
    /// The process had one of the expected values and has the new one now.
    Done,
    /// The process had this value, which was not expected, and was left
    /// alone.
    Found(Value),
}

/// The operating system's view of processes.
///
/// Every call names the process by its [`ProcessKey`] and fails with
/// [`ProcessError::Gone`] when that exact process no longer exists, so a
/// change can never land on a later process that inherited the id.
pub trait Processes {
    /// Reads the current value of `property`.
    ///
    /// # Errors
    ///
    /// Returns a [`ProcessError`] when the process is gone or cannot be
    /// read.
    fn read(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError>;

    /// Sets the property `value` belongs to, whatever it was.
    ///
    /// # Errors
    ///
    /// Returns a [`ProcessError`] when the process is gone, refuses the
    /// change, or cannot take this value.
    fn write(&self, process: ProcessKey, value: &Value) -> Result<(), ProcessError>;

    /// Sets the property `value` belongs to, but only if the process has
    /// one of the `expected` values.
    ///
    /// The look and the change happen as close together as the operating
    /// system allows, which is not at once: Windows cannot compare and set
    /// in one step. A change another program makes in the instant between
    /// the two is overwritten, and nothing done from here can prevent it.
    ///
    /// # Errors
    ///
    /// As for [`Processes::read`] and [`Processes::write`].
    fn replace(
        &self,
        process: ProcessKey,
        expected: &[&Value],
        value: &Value,
    ) -> Result<Replaced, ProcessError> {
        let current = self.read(process, value.property())?;
        if !expected.contains(&&current) {
            return Ok(Replaced::Found(current));
        }
        self.write(process, value)?;
        Ok(Replaced::Done)
    }
}

impl<P: Processes + ?Sized> Processes for &P {
    fn read(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError> {
        (**self).read(process, property)
    }

    fn write(&self, process: ProcessKey, value: &Value) -> Result<(), ProcessError> {
        (**self).write(process, value)
    }

    fn replace(
        &self,
        process: ProcessKey,
        expected: &[&Value],
        value: &Value,
    ) -> Result<Replaced, ProcessError> {
        (**self).replace(process, expected, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_sets_compare_equal_whatever_order_they_were_given_in() {
        assert_eq!(
            Value::cpu_sets([258, 256, 257, 256]),
            Value::cpu_sets([256, 257, 258])
        );
        assert_eq!(CpuSetIds::new([258, 256, 257, 256]).ids(), [256, 257, 258]);
        assert_eq!(Value::cpu_sets([]), Value::CpuSets(CpuSetIds::default()));
        assert_eq!(CpuSetIds::default().ids(), [0u32; 0]);
    }

    #[test]
    fn only_a_name_without_a_separator_is_the_name_of_a_process_without_a_file() {
        for name in ["vmmemWSL", "Registry", "MemCompression", "vmmem", "a b.c"] {
            assert_eq!(
                Image::without_file(name),
                Some(Image::Name(name.into())),
                "{name}"
            );
        }
        for native in [
            // What Windows has for `System` and `Secure System`.
            "",
            // An ordinary program, as the kernel names it.
            r"\Device\HarddiskVolume3\Windows\System32\foo.exe",
            r"\vmmemWSL",
            r"vmmemWSL\",
            "/bin/sh",
            "bin/sh",
        ] {
            assert_eq!(Image::without_file(native), None, "{native}");
        }
    }

    #[test]
    fn a_process_windows_has_no_path_for_is_known_by_its_bare_name() {
        let native = |name: &'static str| move || Some(name.to_owned());
        // No path in the usual form, which is what asking for the path of
        // `vmmemWSL` comes to, and a bare name in the kernel's form.
        assert_eq!(
            Image::known_by(None, native("vmmemWSL")),
            Some(Image::Name("vmmemWSL".into()))
        );
        // No path and no name to speak of: `System`, or an ordinary
        // program whose path could not be put in the usual form.
        assert_eq!(Image::known_by(None, native("")), None);
        assert_eq!(
            Image::known_by(None, native(r"\Device\HarddiskVolume3\Games\game.exe")),
            None
        );
        assert_eq!(Image::known_by(None, || None), None);
        // Where there is a path, that is what the process is known by, and
        // the kernel's form is not asked for.
        assert_eq!(
            Image::known_by(Some(r"C:\Games\game.exe".to_owned()), || {
                panic!("the kernel's form was asked for")
            }),
            Some(Image::Path(r"C:\Games\game.exe".into()))
        );
    }

    #[test]
    fn every_value_knows_its_property() {
        assert_eq!(Value::cpu_sets([1]).property(), Property::CpuSets);
        assert_eq!(
            Value::Priority(PriorityClass::Normal).property(),
            Property::Priority
        );
    }

    #[test]
    fn priority_classes_round_trip_through_their_words() {
        for class in PriorityClass::ALL {
            assert_eq!(PriorityClass::from_word(class.as_str()), Some(class));
        }
        assert_eq!(PriorityClass::from_word("High"), None);
        assert_eq!(PriorityClass::from_word(""), None);
    }

    #[test]
    fn a_configuration_can_only_ask_for_the_middle_classes() {
        assert_eq!(
            PriorityClass::from(Priority::BelowNormal),
            PriorityClass::BelowNormal
        );
        assert_eq!(PriorityClass::from(Priority::Normal), PriorityClass::Normal);
        assert_eq!(
            PriorityClass::from(Priority::AboveNormal),
            PriorityClass::AboveNormal
        );
    }
}

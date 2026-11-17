//! What corelane reads from a process and what it may change on one.
//!
//! Three things, and nothing else: the default CPU Sets, the hard affinity
//! mask and the priority class. [`Processes`] is the operating system as far
//! as the rest of the crate is concerned, so the code that decides what to
//! change, and how to undo it, can be tested against a stand-in.

use std::fmt;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::System;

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

/// Something about a process that corelane may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Property {
    /// The default CPU Sets: where the scheduler prefers to run the process.
    CpuSets,
    /// The hard affinity mask: where the process is able to run at all.
    Affinity,
    /// The priority class.
    Priority,
}

/// The value of a [`Property`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// CPU Set identifiers. Build it with [`Value::cpu_sets`], which keeps
    /// the list in one canonical order; an empty list means the process has
    /// no CPU Sets of its own and runs anywhere.
    CpuSets(Vec<u32>),
    /// One bit per logical processor of the process's processor group.
    Affinity(u64),
    /// The priority class.
    Priority(PriorityClass),
}

impl Value {
    /// CPU Sets from identifiers in any order, with repeats dropped, so that
    /// two values naming the same sets compare equal.
    #[must_use]
    pub fn cpu_sets(ids: impl IntoIterator<Item = u32>) -> Self {
        let mut ids: Vec<u32> = ids.into_iter().collect();
        ids.sort_unstable();
        ids.dedup();
        Self::CpuSets(ids)
    }

    /// Which property this is a value of.
    #[must_use]
    pub fn property(&self) -> Property {
        match self {
            Self::CpuSets(_) => Property::CpuSets,
            Self::Affinity(_) => Property::Affinity,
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
    /// such as an anti-cheat driver, or corelane lacks the rights.
    Denied,
    /// The value has no meaning on this machine: a hard affinity mask on a
    /// machine with more than one processor group, or one that names
    /// processors the machine does not have.
    Unsupported,
    /// Anything else, with the Windows error code.
    Os(u32),
}

impl fmt::Display for ProcessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gone => f.write_str("the process is gone"),
            Self::Denied => f.write_str("Windows denied access to the process"),
            Self::Unsupported => f.write_str("the value cannot be used on this machine"),
            Self::Os(code) => write!(f, "Windows error {code}"),
        }
    }
}

impl std::error::Error for ProcessError {}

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

    /// Sets the property `value` belongs to.
    ///
    /// # Errors
    ///
    /// Returns a [`ProcessError`] when the process is gone, refuses the
    /// change, or cannot take this value.
    fn write(&self, process: ProcessKey, value: &Value) -> Result<(), ProcessError>;
}

impl<P: Processes + ?Sized> Processes for &P {
    fn read(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError> {
        (**self).read(process, property)
    }

    fn write(&self, process: ProcessKey, value: &Value) -> Result<(), ProcessError> {
        (**self).write(process, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_sets_compare_equal_whatever_order_they_were_given_in() {
        assert_eq!(
            Value::cpu_sets([258, 256, 257, 256]),
            Value::CpuSets(vec![256, 257, 258])
        );
        assert_eq!(Value::cpu_sets([]), Value::CpuSets(Vec::new()));
    }

    #[test]
    fn every_value_knows_its_property() {
        assert_eq!(Value::cpu_sets([1]).property(), Property::CpuSets);
        assert_eq!(Value::Affinity(1).property(), Property::Affinity);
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

//! Changing processes in a way that can always be undone.
//!
//! An [`Applier`] is the only thing in corelane that changes a process. It
//! follows three rules:
//!
//! 1. **Write down, then change.** Before a process is touched, the journal
//!    on disk says what the value was and what it is about to become. When
//!    a value corelane set is replaced by another, the journal names both
//!    until the replacement is settled. If corelane dies at any point, the
//!    next run finds every value it could have left behind.
//! 2. **Undo only what is still ours.** A value is put back only if the
//!    process has exactly what corelane gave it. If the user or another
//!    program changed it since, it is theirs and stays as it is.
//! 3. **Remember the original.** When corelane changes a value it had set
//!    before, what gets put back in the end is still the value from before
//!    corelane's first change.
//!
//! The second rule has two limits, both of which come from having nothing
//! to go by but the value itself:
//!
//! - **A value is taken for corelane's when it equals one corelane set or
//!   was setting.** If another program gives a process the very value
//!   corelane gave it, corelane cannot tell and will undo it. The same goes
//!   for a value corelane was in the middle of setting when it was cut
//!   short. The journal names it as possibly in place for as long as that
//!   record stays unsettled, and a program that sets exactly that value in
//!   the meantime, while corelane runs or after it has exited, has it
//!   undone, even though corelane itself never got to write it.
//! - **Looking and changing are two steps.** Whether a value is still
//!   corelane's is looked at immediately before it is changed, but Windows
//!   cannot compare and change at once: a change another program makes in
//!   the instant between the two is overwritten.
//!
//! One kind of change is corelane's without corelane having made it.
//! Windows starts a process in the priority class of the process that
//! starts it when that class is below normal, so lowering a process lowers
//! everything it starts from then on. [`Applier::record_inherited`] puts
//! such a process on record as changed, with the class it would have
//! started in as the value to go back to. Nothing is written to the
//! process for that, and from there it is undone like any other change.

use std::collections::BTreeSet;
use std::fmt;

use crate::journal::{Change, Journal, JournalError};
use crate::process::{
    PriorityClass, ProcessError, ProcessKey, Processes, Property, Replaced, Value,
};

/// What came of asking for a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// The process has the value now, and corelane will put the old one
    /// back.
    Changed,
    /// corelane set this value earlier and it is still in place.
    Kept,
    /// The process had the value already, without corelane's doing. It is
    /// not corelane's to undo.
    AlreadySet,
}

/// Why a value was not applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyError {
    /// The process could not be read or changed.
    Process(ProcessError),
    /// The journal cannot take another change, and nothing is changed that
    /// could not be undone.
    JournalFull,
    /// The same property of the same process was asked for earlier in the
    /// same call.
    Repeated,
    /// Someone else changed the value while corelane was getting ready to.
    /// It was left as they set it.
    Interfered,
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Process(error) => error.fmt(f),
            Self::JournalFull => f.write_str("the journal has no room for another change"),
            Self::Repeated => f.write_str("the same value was asked for twice at once"),
            Self::Interfered => f.write_str("something else changed it at the same moment"),
        }
    }
}

impl std::error::Error for ApplyError {}

/// What came of undoing a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Released {
    /// The process has the value from before corelane's change again.
    Restored,
    /// Someone else changed the value after corelane did, so it was left
    /// alone.
    Foreign,
    /// The process no longer exists.
    Gone,
}

/// One change that was to be undone, and what came of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Release {
    /// The process that had been changed.
    pub process: ProcessKey,
    /// What had been changed about it.
    pub property: Property,
    /// What happened. After an error the change stays in the journal, to be
    /// tried again.
    pub outcome: Result<Released, ProcessError>,
}

/// Changes processes and keeps the journal of what it changed.
#[derive(Debug)]
pub struct Applier<P> {
    processes: P,
    journal: Journal,
}

/// The class a priority is, if it is one that a process hands on to what
/// it starts.
///
/// Windows gives a new process the class of its creator when that is idle
/// or below normal and the creator names none for it, and normal in every
/// other case. A class above normal is never handed on, and neither are
/// CPU Sets.
fn handed_on(value: &Value) -> Option<PriorityClass> {
    match value {
        Value::Priority(class @ (PriorityClass::Idle | PriorityClass::BelowNormal)) => Some(*class),
        Value::Priority(_) | Value::CpuSets(_) => None,
    }
}

/// A change that is in the journal and still has to be made.
struct Step {
    /// Position of the request in the caller's list.
    at: usize,
    /// What the process had when the change was planned.
    found: Value,
    /// The change corelane already had in place, if this replaces one.
    earlier: Option<Change>,
}

/// What one request comes to.
enum Plan {
    /// The process is not touched.
    Nothing(Applied),
    /// The process is changed.
    Change {
        found: Value,
        earlier: Option<Change>,
    },
}

impl<P: Processes> Applier<P> {
    /// Takes charge of `journal`. Changes it already lists stay where they
    /// are until they are released; a program that starts with a journal
    /// left by an earlier run should call [`Applier::release_all`] first.
    pub fn new(processes: P, journal: Journal) -> Self {
        Self { processes, journal }
    }

    /// The journal of the changes that are in place.
    pub fn journal(&self) -> &Journal {
        &self.journal
    }

    /// Reads the value the process has now.
    ///
    /// # Errors
    ///
    /// Returns the reason the process could not be read.
    pub fn current(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError> {
        self.processes.read(process, property)
    }

    /// Gives each process the value asked for, and returns what came of each
    /// request, in the order they were given.
    ///
    /// All changes of one call are written to the journal together before
    /// the first one is made, which is why many changes are best asked for
    /// at once.
    ///
    /// # Errors
    ///
    /// Returns a [`JournalError`] when the journal cannot be written. No
    /// process has been changed then.
    pub fn apply(
        &mut self,
        wanted: &[(ProcessKey, Value)],
    ) -> Result<Vec<Result<Applied, ApplyError>>, JournalError> {
        let mut outcomes = Vec::with_capacity(wanted.len());
        let mut steps = Vec::new();
        let mut seen = BTreeSet::new();

        for (at, (process, value)) in wanted.iter().enumerate() {
            let outcome = if seen.insert((*process, value.property())) {
                match self.plan(*process, value) {
                    Ok(Plan::Nothing(applied)) => Ok(applied),
                    Ok(Plan::Change { found, earlier }) => {
                        steps.push(Step { at, found, earlier });
                        Ok(Applied::Changed)
                    }
                    Err(error) => Err(error),
                }
            } else {
                Err(ApplyError::Repeated)
            };
            outcomes.push(outcome);
        }

        if let Err(error) = self.journal.save() {
            // Nothing was changed, so the journal must not claim otherwise.
            for step in steps {
                let (process, value) = &wanted[step.at];
                self.put_back(*process, value.property(), step.earlier);
            }
            return Err(error);
        }

        for step in steps {
            let (process, value) = &wanted[step.at];
            match self.processes.replace(*process, &[&step.found], value) {
                Ok(Replaced::Done) => self.settle(*process, value, step.earlier),
                Ok(Replaced::Found(_)) => {
                    self.put_back(*process, value.property(), step.earlier);
                    outcomes[step.at] = Err(ApplyError::Interfered);
                }
                Err(error) => {
                    self.put_back(*process, value.property(), step.earlier);
                    outcomes[step.at] = Err(ApplyError::Process(error));
                }
            }
        }

        // Brings the journal on disk up to date with how things turned out.
        // If this fails, the journal still describes every change as it was
        // before it was made: a first change by the value it was to set,
        // which is undone only if the process has it, and a replacement by
        // both the old value and the new. Either way nothing is lost, and
        // the next save catches up.
        let _ = self.journal.save();
        Ok(outcomes)
    }

    /// Decides what one request needs, and notes it in the journal in
    /// memory.
    fn plan(&mut self, process: ProcessKey, value: &Value) -> Result<Plan, ApplyError> {
        let property = value.property();
        let current = self
            .processes
            .read(process, property)
            .map_err(ApplyError::Process)?;

        // A change in the journal is still ours while the process has a
        // value corelane gave it. Whatever was pending, what the process
        // has now is what was applied. A change whose original value is
        // back in place has nothing left to undo.
        let ours = self
            .journal
            .get(process, property)
            .filter(|change| change.is_ours(&current) && change.before != current)
            .map(|change| Change::new(change.before.clone(), current.clone()));

        let Some(settled) = ours else {
            // Whatever the journal may say was overridden by someone else,
            // and what the process has now is what to go back to.
            self.journal.forget(process, property);
            if *value == current {
                return Ok(Plan::Nothing(Applied::AlreadySet));
            }
            let change = Change::new(current.clone(), value.clone());
            return match self.journal.record(process, change) {
                Ok(_) => Ok(Plan::Change {
                    found: current,
                    earlier: None,
                }),
                Err(_) => Err(ApplyError::JournalFull),
            };
        };

        if *value == current {
            self.note(process, settled);
            return Ok(Plan::Nothing(Applied::Kept));
        }
        // Until the new value is in place the process may have either, so
        // the journal names both.
        let replacing = Change {
            pending: Some(value.clone()),
            ..settled.clone()
        };
        self.note(process, replacing);
        Ok(Plan::Change {
            found: current,
            earlier: Some(settled),
        })
    }

    /// Puts `change` in the journal in memory unless it is there already,
    /// so that nothing is written to disk for nothing. Only used for a
    /// property that has an entry, which never makes the journal longer.
    fn note(&mut self, process: ProcessKey, change: Change) {
        if self.journal.get(process, change.before.property()) != Some(&change) {
            let _ = self.journal.record(process, change);
        }
    }

    /// Notes that a planned change was made.
    fn settle(&mut self, process: ProcessKey, value: &Value, earlier: Option<Change>) {
        // A first change is in the journal just as it turned out.
        let Some(earlier) = earlier else {
            return;
        };
        if earlier.before == *value {
            // Going back to the original is the end of corelane's change.
            self.journal.forget(process, value.property());
        } else {
            self.note(process, Change::new(earlier.before, value.clone()));
        }
    }

    /// Returns the journal in memory to what it said before a request that
    /// came to nothing.
    fn put_back(&mut self, process: ProcessKey, property: Property, earlier: Option<Change>) {
        match earlier {
            Some(change) => self.note(process, change),
            None => {
                self.journal.forget(process, property);
            }
        }
    }

    /// Puts on record that `process` has its priority class from
    /// `creator`, which has it from corelane, and returns whether it did.
    ///
    /// The caller says that `creator` started `process`, and that it did
    /// so after corelane gave `creator` the class it has on record. That
    /// cannot be seen from here. Everything else is looked at here, and
    /// the process goes on record only if all of it holds:
    ///
    /// - the journal holds a settled change to the priority of `creator`,
    ///   to a class a process hands on to what it starts: idle or below
    ///   normal;
    /// - `creator` is there, and has that class now;
    /// - `process` has exactly that class too;
    /// - nothing is on record about the priority of `process` yet.
    ///
    /// The value to go back to is the class `process` would have started
    /// in without corelane: the one `creator` had before, if that was one
    /// it would have handed on as well, and normal otherwise.
    ///
    /// The process is not written to: what is recorded is in place
    /// already. The journal is on disk when this returns `true`, so
    /// whatever is done about the process next finds the record there.
    ///
    /// A process that `creator` gave this very class on purpose, or that
    /// gave it to itself before it was looked at here, cannot be told from
    /// one that only took it over. It goes on record all the same, and
    /// that is the price of this.
    ///
    /// # Errors
    ///
    /// Returns a [`JournalError`] when the journal cannot be written.
    /// Nothing is on record about the process then.
    pub fn record_inherited(
        &mut self,
        process: ProcessKey,
        creator: ProcessKey,
    ) -> Result<bool, JournalError> {
        let Some(change) = self.inherited(process, creator) else {
            return Ok(false);
        };
        if self.journal.record(process, change).is_err() {
            // No room. The process is left as it is, as it would be for
            // any other change there is no room for.
            return Ok(false);
        }
        if let Err(error) = self.journal.save() {
            self.journal.forget(process, Property::Priority);
            return Err(error);
        }
        Ok(true)
    }

    /// The change to put on record for a process that has its priority
    /// class from `creator`, if it is shown to.
    fn inherited(&self, process: ProcessKey, creator: ProcessKey) -> Option<Change> {
        let lowered = self.journal.get(creator, Property::Priority)?;
        // A change in the middle of being replaced says the creator has
        // one of two classes, which is not knowing what it handed on.
        if lowered.pending.is_some() || self.journal.get(process, Property::Priority).is_some() {
            return None;
        }
        handed_on(&lowered.applied)?;
        let has = |process| self.processes.read(process, Property::Priority).ok();
        if has(creator)? != lowered.applied || has(process)? != lowered.applied {
            return None;
        }
        let otherwise = handed_on(&lowered.before).unwrap_or(PriorityClass::Normal);
        let before = Value::Priority(otherwise);
        // Corelane never changes a class into itself, but a journal is a
        // file, and a file can say anything.
        (before != lowered.applied).then(|| Change::new(before, lowered.applied.clone()))
    }

    /// Undoes every change to the given processes.
    ///
    /// # Errors
    ///
    /// Returns a [`JournalError`] when the journal cannot be written. The
    /// processes have been dealt with all the same, and the journal on disk
    /// lists changes that are no longer in place, which is harmless: they
    /// are found not to be corelane's when they are next looked at.
    pub fn release(&mut self, processes: &[ProcessKey]) -> Result<Vec<Release>, JournalError> {
        let processes: BTreeSet<ProcessKey> = processes.iter().copied().collect();
        self.release_where(|process, _| processes.contains(&process))
    }

    /// Undoes the changes to one property of the given processes, and
    /// leaves corelane's other changes to them in place.
    ///
    /// # Errors
    ///
    /// As for [`Applier::release`].
    pub fn release_property(
        &mut self,
        processes: &[ProcessKey],
        property: Property,
    ) -> Result<Vec<Release>, JournalError> {
        let processes: BTreeSet<ProcessKey> = processes.iter().copied().collect();
        self.release_where(|process, changed| changed == property && processes.contains(&process))
    }

    /// Undoes every change in the journal: what corelane does when it stops,
    /// and when it starts and finds changes left by a run that did not stop
    /// cleanly.
    ///
    /// # Errors
    ///
    /// As for [`Applier::release`].
    pub fn release_all(&mut self) -> Result<Vec<Release>, JournalError> {
        self.release_where(|_, _| true)
    }

    fn release_where(
        &mut self,
        chosen: impl Fn(ProcessKey, Property) -> bool,
    ) -> Result<Vec<Release>, JournalError> {
        let changes: Vec<(ProcessKey, Property, Change)> = self
            .journal
            .changes()
            .filter(|(process, property, _)| chosen(*process, *property))
            .map(|(process, property, change)| (process, property, change.clone()))
            .collect();

        let mut report = Vec::with_capacity(changes.len());
        for (process, property, change) in changes {
            let outcome = self.restore(process, &change);
            if outcome.is_ok() {
                self.journal.forget(process, property);
            }
            report.push(Release {
                process,
                property,
                outcome,
            });
        }
        self.journal.save()?;
        Ok(report)
    }

    fn restore(&self, process: ProcessKey, change: &Change) -> Result<Released, ProcessError> {
        // The process may have the value that was applied, or the one that
        // was about to take its place when a run died.
        let mut ours = vec![&change.applied];
        ours.extend(&change.pending);
        match self.processes.replace(process, &ours, &change.before) {
            Ok(Replaced::Done) => Ok(Released::Restored),
            Ok(Replaced::Found(_)) => Ok(Released::Foreign),
            Err(ProcessError::Gone) => Ok(Released::Gone),
            Err(error) => Err(error),
        }
    }

    /// Whether the operating system shows a process to be running: it is
    /// there to be looked at, and is the very process, not a later one
    /// with its id.
    #[must_use]
    pub fn is_running(&self, process: ProcessKey) -> bool {
        self.processes.read(process, Property::Priority).is_ok()
    }

    /// Whether the operating system says a process is gone. A process that
    /// cannot be looked at is not known to be.
    #[must_use]
    pub fn has_exited(&self, process: ProcessKey) -> bool {
        self.processes.read(process, Property::Priority) == Err(ProcessError::Gone)
    }

    /// Drops what the journal says about a process that has exited, without
    /// looking for the process. The journal on disk follows with the next
    /// change.
    pub fn forget_exited(&mut self, process: ProcessKey) {
        for property in Property::ALL {
            self.journal.forget(process, property);
        }
    }

    /// Drops the changes to processes that no longer exist, and returns how
    /// many processes that was. For a caller that is not told when
    /// processes exit.
    ///
    /// # Errors
    ///
    /// Returns a [`JournalError`] when the journal cannot be written.
    pub fn prune(&mut self) -> Result<usize, JournalError> {
        let listed: BTreeSet<(ProcessKey, Property)> = self
            .journal
            .changes()
            .map(|(process, property, _)| (process, property))
            .collect();
        let mut gone = BTreeSet::new();
        for (process, property) in listed {
            let exited = !gone.contains(&process)
                && self.processes.read(process, property) == Err(ProcessError::Gone);
            if exited {
                gone.insert(process);
            }
        }
        for process in &gone {
            self.forget_exited(*process);
        }
        self.journal.save()?;
        Ok(gone.len())
    }
}

#[cfg(test)]
mod tests;

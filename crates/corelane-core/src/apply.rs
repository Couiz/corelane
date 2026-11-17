//! Changing processes in a way that can always be undone.
//!
//! An [`Applier`] is the only thing in corelane that changes a process. It
//! follows three rules:
//!
//! 1. **Write down, then change.** Before a process is touched, the journal
//!    on disk says what the value was and what it is about to become. If
//!    corelane dies at any point, the next run finds every change it could
//!    have made.
//! 2. **Undo only what is still ours.** A value is put back only while the
//!    process has exactly what corelane gave it. If the user or another
//!    program changed it since, it is theirs and stays as it is.
//! 3. **Remember the original.** When corelane changes a value it had set
//!    before, what gets put back in the end is still the value from before
//!    corelane's first change.

use std::collections::BTreeSet;

use crate::journal::{Change, Journal, JournalError};
use crate::process::{ProcessError, ProcessKey, Processes, Property, Value};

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
}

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

/// A change that is in the journal and still has to be made.
struct Pending {
    /// Position of the request in the caller's list.
    at: usize,
    /// What the journal said before this request, to return to if the
    /// change cannot be made.
    earlier: Option<Change>,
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
        let mut pending = Vec::new();
        let mut seen = BTreeSet::new();

        for (at, (process, value)) in wanted.iter().enumerate() {
            let property = value.property();
            outcomes.push(if seen.insert((*process, property)) {
                self.plan(*process, value).map(|earlier| match earlier {
                    Plan::Nothing(applied) => applied,
                    Plan::Change(earlier) => {
                        pending.push(Pending { at, earlier });
                        Applied::Changed
                    }
                })
            } else {
                Err(ApplyError::Repeated)
            });
        }

        if let Err(error) = self.journal.save() {
            // Nothing was changed, so the journal must not claim otherwise.
            for step in pending {
                let (process, value) = &wanted[step.at];
                self.put_back(*process, value.property(), step.earlier);
            }
            return Err(error);
        }

        for step in pending {
            let (process, value) = &wanted[step.at];
            let property = value.property();
            match self.processes.write(*process, value) {
                // Asking for the original value again is a way of undoing
                // the change; there is nothing left to remember then.
                Ok(()) => {
                    let undone = self
                        .journal
                        .get(*process, property)
                        .is_some_and(|change| change.before == change.applied);
                    if undone {
                        self.journal.forget(*process, property);
                    }
                }
                Err(error) => {
                    self.put_back(*process, property, step.earlier);
                    outcomes[step.at] = Err(ApplyError::Process(error));
                }
            }
        }

        // Tidies away what came to nothing. If this fails the journal on
        // disk lists changes that were never made, which is harmless: a
        // change is only undone while the process has the value it names.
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

        // A change in the journal is only still ours while the process has
        // the value it names.
        let ours = self
            .journal
            .get(process, property)
            .filter(|change| change.applied == current)
            .cloned();
        if let Some(earlier) = ours {
            if *value == current {
                return Ok(Plan::Nothing(Applied::Kept));
            }
            let change = Change {
                before: earlier.before.clone(),
                applied: value.clone(),
            };
            // Replacing a change never makes the journal longer.
            let _ = self.journal.record(process, change);
            return Ok(Plan::Change(Some(earlier)));
        }

        // Whatever the journal may say was overridden by someone else, and
        // what the process has now is what to go back to.
        self.journal.forget(process, property);
        if *value == current {
            return Ok(Plan::Nothing(Applied::AlreadySet));
        }
        let change = Change {
            before: current,
            applied: value.clone(),
        };
        match self.journal.record(process, change) {
            Ok(_) => Ok(Plan::Change(None)),
            Err(_) => Err(ApplyError::JournalFull),
        }
    }

    /// Returns the journal in memory to what it said before a request.
    fn put_back(&mut self, process: ProcessKey, property: Property, earlier: Option<Change>) {
        match earlier {
            // The process still has the value of the earlier change.
            Some(change) => {
                let _ = self.journal.record(process, change);
            }
            None => {
                self.journal.forget(process, property);
            }
        }
    }

    /// Undoes every change to the given processes.
    ///
    /// # Errors
    ///
    /// Returns a [`JournalError`] when the journal cannot be written. The
    /// processes have been dealt with all the same, and the journal on disk
    /// lists changes that are no longer in place, which is harmless.
    pub fn release(&mut self, processes: &[ProcessKey]) -> Result<Vec<Release>, JournalError> {
        self.release_where(|process| processes.contains(&process))
    }

    /// Undoes every change in the journal: what corelane does when it stops,
    /// and when it starts and finds changes left by a run that did not stop
    /// cleanly.
    ///
    /// # Errors
    ///
    /// As for [`Applier::release`].
    pub fn release_all(&mut self) -> Result<Vec<Release>, JournalError> {
        self.release_where(|_| true)
    }

    fn release_where(
        &mut self,
        chosen: impl Fn(ProcessKey) -> bool,
    ) -> Result<Vec<Release>, JournalError> {
        let changes: Vec<(ProcessKey, Property, Change)> = self
            .journal
            .changes()
            .filter(|(process, _, _)| chosen(*process))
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
        let gone = |error| match error {
            ProcessError::Gone => Ok(Released::Gone),
            error => Err(error),
        };
        let current = match self.processes.read(process, change.applied.property()) {
            Ok(current) => current,
            Err(error) => return gone(error),
        };
        if current != change.applied {
            return Ok(Released::Foreign);
        }
        match self.processes.write(process, &change.before) {
            Ok(()) => Ok(Released::Restored),
            Err(error) => gone(error),
        }
    }

    /// Drops what the journal says about a process that has exited, without
    /// looking for the process. The journal on disk follows with the next
    /// change.
    pub fn forget_exited(&mut self, process: ProcessKey) {
        for property in [Property::CpuSets, Property::Affinity, Property::Priority] {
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

/// What one request comes to.
enum Plan {
    /// The process is not touched.
    Nothing(Applied),
    /// The process is changed; holds what the journal said before.
    Change(Option<Change>),
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::journal::MAX_CHANGES;
    use crate::process::PriorityClass;
    use crate::testing::TempDir;

    /// Processes that exist only in memory, with ways to make them fail.
    #[derive(Default)]
    struct Fake {
        values: RefCell<BTreeMap<(ProcessKey, Property), Value>>,
        /// Properties whose writes are refused.
        refused: RefCell<BTreeSet<(ProcessKey, Property)>>,
        /// Properties whose reads fail with something other than "gone".
        unreadable: RefCell<BTreeSet<(ProcessKey, Property)>>,
        /// Every write that was attempted, in order.
        writes: RefCell<Vec<(u32, Value)>>,
        /// The journal file, to look at from inside a write.
        journal: RefCell<Option<std::path::PathBuf>>,
        /// What the journal on disk said at the time of the latest write.
        journal_at_write: RefCell<String>,
    }

    fn key(pid: u32) -> ProcessKey {
        ProcessKey { pid, created: 77 }
    }

    fn sets(ids: &[u32]) -> Value {
        Value::cpu_sets(ids.iter().copied())
    }

    const NORMAL: Value = Value::Priority(PriorityClass::Normal);
    const ABOVE: Value = Value::Priority(PriorityClass::AboveNormal);
    const BELOW: Value = Value::Priority(PriorityClass::BelowNormal);

    impl Fake {
        /// A process as Windows starts it: no CPU Sets, every processor,
        /// normal priority.
        fn start(&self, pid: u32) -> ProcessKey {
            for value in [sets(&[]), Value::Affinity(0xffff), NORMAL] {
                self.set(pid, value);
            }
            key(pid)
        }

        /// Changes a value the way the user or another program would.
        fn set(&self, pid: u32, value: Value) {
            self.values
                .borrow_mut()
                .insert((key(pid), value.property()), value);
        }

        fn get(&self, pid: u32, property: Property) -> Value {
            self.values.borrow()[&(key(pid), property)].clone()
        }

        fn exit(&self, pid: u32) {
            self.values
                .borrow_mut()
                .retain(|(process, _), _| process.pid != pid);
        }

        fn refuse(&self, pid: u32, property: Property) {
            self.refused.borrow_mut().insert((key(pid), property));
        }

        fn allow(&self, pid: u32, property: Property) {
            self.refused.borrow_mut().remove(&(key(pid), property));
        }
    }

    impl Processes for Fake {
        fn read(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError> {
            if self.unreadable.borrow().contains(&(process, property)) {
                return Err(ProcessError::Denied);
            }
            self.values
                .borrow()
                .get(&(process, property))
                .cloned()
                .ok_or(ProcessError::Gone)
        }

        fn write(&self, process: ProcessKey, value: &Value) -> Result<(), ProcessError> {
            self.writes.borrow_mut().push((process.pid, value.clone()));
            if let Some(path) = self.journal.borrow().as_deref() {
                *self.journal_at_write.borrow_mut() = fs::read_to_string(path).unwrap_or_default();
            }
            let key = (process, value.property());
            if self.refused.borrow().contains(&key) {
                return Err(ProcessError::Denied);
            }
            match self.values.borrow_mut().get_mut(&key) {
                Some(slot) => {
                    *slot = value.clone();
                    Ok(())
                }
                None => Err(ProcessError::Gone),
            }
        }
    }

    fn applier<'f>(fake: &'f Fake, dir: &Path) -> Applier<&'f Fake> {
        let (journal, problem) = Journal::open(dir).unwrap();
        assert_eq!(problem, None);
        *fake.journal.borrow_mut() = Some(dir.join("journal"));
        Applier::new(fake, journal)
    }

    /// The journal on disk, without its two header lines.
    fn on_disk(dir: &Path) -> Vec<String> {
        fs::read_to_string(dir.join("journal"))
            .unwrap_or_default()
            .lines()
            .skip(2)
            .map(str::to_owned)
            .collect()
    }

    fn released(report: &[Release]) -> Vec<(u32, Property, Result<Released, ProcessError>)> {
        report
            .iter()
            .map(|release| (release.process.pid, release.property, release.outcome))
            .collect()
    }

    #[test]
    fn a_change_is_made_and_undone() {
        let dir = TempDir::new("apply-basic");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());

        let outcome = applier
            .apply(&[(game, sets(&[256, 257])), (game, ABOVE)])
            .unwrap();
        assert_eq!(outcome, [Ok(Applied::Changed), Ok(Applied::Changed)]);
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[256, 257]));
        assert_eq!(fake.get(1, Property::Priority), ABOVE);
        assert_eq!(
            on_disk(dir.path()),
            [
                "1 77 cpu-sets - 256,257",
                "1 77 priority normal above-normal"
            ]
        );

        let report = applier.release_all().unwrap();
        assert_eq!(
            released(&report),
            [
                (1, Property::CpuSets, Ok(Released::Restored)),
                (1, Property::Priority, Ok(Released::Restored)),
            ]
        );
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[]));
        assert_eq!(fake.get(1, Property::Priority), NORMAL);
        assert!(applier.journal().is_empty());
        assert_eq!(on_disk(dir.path()), [""; 0]);
    }

    #[test]
    fn the_journal_is_on_disk_before_the_process_is_touched() {
        let dir = TempDir::new("apply-write-ahead");
        let fake = Fake::default();
        let first = fake.start(1);
        let second = fake.start(2);
        let mut applier = applier(&fake, dir.path());

        applier
            .apply(&[(first, sets(&[256])), (second, sets(&[257]))])
            .unwrap();
        // Seen from inside the very last write: both changes were already
        // written down, including the one that had not been made yet.
        assert_eq!(
            fake.journal_at_write
                .borrow()
                .lines()
                .skip(2)
                .collect::<Vec<_>>(),
            ["1 77 cpu-sets - 256", "2 77 cpu-sets - 257"]
        );
        assert_eq!(fake.writes.borrow().len(), 2);
    }

    #[test]
    fn a_value_that_is_already_there_is_not_corelanes_to_undo() {
        let dir = TempDir::new("apply-already");
        let fake = Fake::default();
        let game = fake.start(1);
        fake.set(1, sets(&[256]));
        let mut applier = applier(&fake, dir.path());

        assert_eq!(
            applier.apply(&[(game, sets(&[256]))]).unwrap(),
            [Ok(Applied::AlreadySet)]
        );
        assert!(applier.journal().is_empty());
        assert!(fake.writes.borrow().is_empty());
        assert_eq!(applier.release_all().unwrap(), []);
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[256]));
    }

    #[test]
    fn asking_again_for_the_same_value_changes_nothing() {
        let dir = TempDir::new("apply-kept");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());

        applier.apply(&[(game, sets(&[256]))]).unwrap();
        assert_eq!(
            applier.apply(&[(game, sets(&[256]))]).unwrap(),
            [Ok(Applied::Kept)]
        );
        assert_eq!(fake.writes.borrow().len(), 1);
        assert_eq!(on_disk(dir.path()), ["1 77 cpu-sets - 256"]);
    }

    #[test]
    fn a_second_change_still_goes_back_to_the_original() {
        let dir = TempDir::new("apply-original");
        let fake = Fake::default();
        let game = fake.start(1);
        fake.set(1, sets(&[300]));
        let mut applier = applier(&fake, dir.path());

        applier.apply(&[(game, sets(&[256]))]).unwrap();
        applier.apply(&[(game, sets(&[257]))]).unwrap();
        assert_eq!(on_disk(dir.path()), ["1 77 cpu-sets 300 257"]);

        applier.release(&[game]).unwrap();
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[300]));
    }

    #[test]
    fn asking_for_the_original_value_undoes_the_change() {
        let dir = TempDir::new("apply-back");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());

        applier.apply(&[(game, ABOVE)]).unwrap();
        assert_eq!(
            applier.apply(&[(game, NORMAL)]).unwrap(),
            [Ok(Applied::Changed)]
        );
        assert_eq!(fake.get(1, Property::Priority), NORMAL);
        assert!(applier.journal().is_empty());
        assert_eq!(on_disk(dir.path()), [""; 0]);
    }

    #[test]
    fn a_value_someone_else_changed_is_left_alone() {
        let dir = TempDir::new("apply-foreign");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());

        applier
            .apply(&[(game, sets(&[256])), (game, ABOVE)])
            .unwrap();
        // The user moves the game elsewhere by hand.
        fake.set(1, sets(&[400]));

        let report = applier.release_all().unwrap();
        assert_eq!(
            released(&report),
            [
                (1, Property::CpuSets, Ok(Released::Foreign)),
                (1, Property::Priority, Ok(Released::Restored)),
            ]
        );
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[400]));
        assert_eq!(fake.get(1, Property::Priority), NORMAL);
        assert!(applier.journal().is_empty());
    }

    #[test]
    fn changing_a_value_someone_else_changed_goes_back_to_theirs() {
        let dir = TempDir::new("apply-retake");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());

        applier.apply(&[(game, sets(&[256]))]).unwrap();
        fake.set(1, sets(&[400]));
        assert_eq!(
            applier.apply(&[(game, sets(&[257]))]).unwrap(),
            [Ok(Applied::Changed)]
        );
        assert_eq!(on_disk(dir.path()), ["1 77 cpu-sets 400 257"]);

        applier.release_all().unwrap();
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[400]));
    }

    #[test]
    fn someone_else_setting_the_wanted_value_ends_corelanes_claim() {
        let dir = TempDir::new("apply-disown");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());

        applier.apply(&[(game, sets(&[256]))]).unwrap();
        fake.set(1, sets(&[257]));
        assert_eq!(
            applier.apply(&[(game, sets(&[257]))]).unwrap(),
            [Ok(Applied::AlreadySet)]
        );
        assert!(applier.journal().is_empty());
        assert_eq!(on_disk(dir.path()), [""; 0]);
    }

    #[test]
    fn a_refused_change_leaves_no_trace() {
        let dir = TempDir::new("apply-refused");
        let fake = Fake::default();
        let game = fake.start(1);
        let other = fake.start(2);
        fake.refuse(1, Property::CpuSets);
        let mut applier = applier(&fake, dir.path());

        let outcome = applier
            .apply(&[(game, sets(&[256])), (other, sets(&[256]))])
            .unwrap();
        assert_eq!(
            outcome,
            [
                Err(ApplyError::Process(ProcessError::Denied)),
                Ok(Applied::Changed)
            ]
        );
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[]));
        assert_eq!(on_disk(dir.path()), ["2 77 cpu-sets - 256"]);
    }

    #[test]
    fn a_refused_second_change_keeps_the_first_one_undoable() {
        let dir = TempDir::new("apply-refused-second");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());

        applier.apply(&[(game, sets(&[256]))]).unwrap();
        fake.refuse(1, Property::CpuSets);
        assert_eq!(
            applier.apply(&[(game, sets(&[257]))]).unwrap(),
            [Err(ApplyError::Process(ProcessError::Denied))]
        );
        // The process still has the first value, and the journal says so.
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[256]));
        assert_eq!(on_disk(dir.path()), ["1 77 cpu-sets - 256"]);

        fake.allow(1, Property::CpuSets);
        applier.release_all().unwrap();
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[]));
    }

    #[test]
    fn a_process_that_cannot_be_read_is_not_touched() {
        let dir = TempDir::new("apply-unreadable");
        let fake = Fake::default();
        let game = fake.start(1);
        fake.unreadable
            .borrow_mut()
            .insert((game, Property::CpuSets));
        let mut applier = applier(&fake, dir.path());

        assert_eq!(
            applier
                .apply(&[(game, sets(&[256])), (key(9), ABOVE)])
                .unwrap(),
            [
                Err(ApplyError::Process(ProcessError::Denied)),
                Err(ApplyError::Process(ProcessError::Gone))
            ]
        );
        assert!(fake.writes.borrow().is_empty());
        assert!(applier.journal().is_empty());
    }

    #[test]
    fn the_same_property_twice_in_one_call_is_refused_the_second_time() {
        let dir = TempDir::new("apply-repeated");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());

        assert_eq!(
            applier
                .apply(&[(game, sets(&[256])), (game, ABOVE), (game, sets(&[257]))])
                .unwrap(),
            [
                Ok(Applied::Changed),
                Ok(Applied::Changed),
                Err(ApplyError::Repeated)
            ]
        );
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[256]));
    }

    #[test]
    fn changes_left_by_a_run_that_died_are_undone_by_the_next() {
        let dir = TempDir::new("apply-crash");
        let fake = Fake::default();
        let game = fake.start(1);
        let background = fake.start(2);
        let mut first = applier(&fake, dir.path());
        first
            .apply(&[
                (game, sets(&[256])),
                (game, ABOVE),
                (background, sets(&[272])),
            ])
            .unwrap();
        // The run ends without undoing anything.
        drop(first);

        let mut second = applier(&fake, dir.path());
        assert_eq!(second.journal().len(), 3);
        let report = second.release_all().unwrap();
        assert!(report.iter().all(|r| r.outcome == Ok(Released::Restored)));
        for pid in [1, 2] {
            assert_eq!(fake.get(pid, Property::CpuSets), sets(&[]));
        }
        assert_eq!(fake.get(1, Property::Priority), NORMAL);
        assert_eq!(on_disk(dir.path()), [""; 0]);
    }

    #[test]
    fn a_run_that_died_between_writing_down_and_changing_undoes_nothing() {
        let dir = TempDir::new("apply-crash-early");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut first = applier(&fake, dir.path());
        first.apply(&[(game, sets(&[256]))]).unwrap();
        drop(first);
        // The journal as it was when the change had been written down but
        // not made, and a process to match.
        fake.set(1, sets(&[]));

        let mut second = applier(&fake, dir.path());
        assert_eq!(
            released(&second.release_all().unwrap()),
            [(1, Property::CpuSets, Ok(Released::Foreign))]
        );
        assert_eq!(fake.writes.borrow().len(), 1);
        assert!(second.journal().is_empty());
    }

    #[test]
    fn processes_that_are_gone_are_dropped_from_the_journal() {
        let dir = TempDir::new("apply-gone");
        let fake = Fake::default();
        let game = fake.start(1);
        let other = fake.start(2);
        let mut applier = applier(&fake, dir.path());
        applier
            .apply(&[(game, sets(&[256])), (game, ABOVE), (other, sets(&[256]))])
            .unwrap();
        fake.exit(1);

        assert_eq!(applier.prune().unwrap(), 1);
        assert_eq!(on_disk(dir.path()), ["2 77 cpu-sets - 256"]);

        fake.exit(2);
        assert_eq!(
            released(&applier.release_all().unwrap()),
            [(2, Property::CpuSets, Ok(Released::Gone))]
        );
        assert!(applier.journal().is_empty());
    }

    #[test]
    fn an_id_reused_by_another_process_is_not_touched() {
        let dir = TempDir::new("apply-reuse");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());
        applier.apply(&[(game, sets(&[256]))]).unwrap();

        // The game exits and a new process gets its id, with the very value
        // corelane had given the game.
        fake.exit(1);
        let newcomer = ProcessKey {
            pid: 1,
            created: 78,
        };
        fake.values
            .borrow_mut()
            .insert((newcomer, Property::CpuSets), sets(&[256]));

        assert_eq!(
            released(&applier.release_all().unwrap()),
            [(1, Property::CpuSets, Ok(Released::Gone))]
        );
        assert_eq!(
            fake.values.borrow()[&(newcomer, Property::CpuSets)],
            sets(&[256])
        );
    }

    #[test]
    fn a_change_that_cannot_be_undone_now_is_kept_for_later() {
        let dir = TempDir::new("apply-retry");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());
        applier
            .apply(&[(game, sets(&[256])), (game, ABOVE)])
            .unwrap();
        fake.refuse(1, Property::CpuSets);

        assert_eq!(
            released(&applier.release_all().unwrap()),
            [
                (1, Property::CpuSets, Err(ProcessError::Denied)),
                (1, Property::Priority, Ok(Released::Restored)),
            ]
        );
        assert_eq!(on_disk(dir.path()), ["1 77 cpu-sets - 256"]);

        fake.allow(1, Property::CpuSets);
        assert_eq!(
            released(&applier.release_all().unwrap()),
            [(1, Property::CpuSets, Ok(Released::Restored))]
        );
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[]));
    }

    #[test]
    fn only_the_named_processes_are_released() {
        let dir = TempDir::new("apply-release-some");
        let fake = Fake::default();
        let game = fake.start(1);
        let background = fake.start(2);
        let mut applier = applier(&fake, dir.path());
        applier
            .apply(&[
                (game, sets(&[256])),
                (background, sets(&[272])),
                (background, BELOW),
            ])
            .unwrap();

        let report = applier.release(&[background]).unwrap();
        assert_eq!(report.len(), 2);
        assert_eq!(fake.get(2, Property::CpuSets), sets(&[]));
        assert_eq!(fake.get(2, Property::Priority), NORMAL);
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[256]));
        assert_eq!(on_disk(dir.path()), ["1 77 cpu-sets - 256"]);
    }

    #[test]
    fn a_process_known_to_have_exited_is_forgotten_without_a_look() {
        let dir = TempDir::new("apply-forget");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());
        applier
            .apply(&[(game, sets(&[256])), (game, ABOVE)])
            .unwrap();
        let writes = fake.writes.borrow().len();

        applier.forget_exited(game);
        assert!(applier.journal().is_empty());
        assert_eq!(fake.writes.borrow().len(), writes);
        // The file follows with the next change.
        assert_eq!(on_disk(dir.path()).len(), 2);
        applier.apply(&[(fake.start(2), ABOVE)]).unwrap();
        assert_eq!(on_disk(dir.path()), ["2 77 priority normal above-normal"]);
    }

    #[test]
    fn nothing_is_changed_that_the_journal_has_no_room_for() {
        let dir = TempDir::new("apply-full");
        let fake = Fake::default();
        let mut wanted = Vec::new();
        for pid in 0..=MAX_CHANGES {
            let pid = u32::try_from(pid).unwrap();
            wanted.push((fake.start(pid), ABOVE));
        }
        let mut applier = applier(&fake, dir.path());

        let outcome = applier.apply(&wanted).unwrap();
        assert!(
            outcome[..MAX_CHANGES]
                .iter()
                .all(|o| *o == Ok(Applied::Changed))
        );
        assert_eq!(outcome[MAX_CHANGES], Err(ApplyError::JournalFull));
        let last = u32::try_from(MAX_CHANGES).unwrap();
        assert_eq!(fake.get(last, Property::Priority), NORMAL);
        assert_eq!(fake.writes.borrow().len(), MAX_CHANGES);
    }

    #[test]
    fn nothing_is_changed_when_the_journal_cannot_be_written() {
        let dir = TempDir::new("apply-unwritable");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());
        applier.apply(&[(game, sets(&[256]))]).unwrap();

        // A folder where the scratch file belongs makes every save fail.
        fs::create_dir(dir.path().join("journal.new")).unwrap();
        let writes = fake.writes.borrow().len();
        assert!(
            applier
                .apply(&[(game, sets(&[257])), (game, ABOVE)])
                .is_err()
        );
        assert_eq!(fake.writes.borrow().len(), writes);
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[256]));
        assert_eq!(fake.get(1, Property::Priority), NORMAL);

        // The first change is still known and can still be undone.
        fs::remove_dir(dir.path().join("journal.new")).unwrap();
        assert_eq!(
            released(&applier.release_all().unwrap()),
            [(1, Property::CpuSets, Ok(Released::Restored))]
        );
        assert_eq!(fake.get(1, Property::CpuSets), sets(&[]));
    }

    /// The whole path on a real process of our own: change it, die without
    /// undoing anything, and let the next run find and undo the changes.
    #[cfg(windows)]
    #[test]
    fn a_real_process_is_changed_and_put_back_by_a_later_run() {
        use crate::process::System;
        use crate::testing::{Target, another_priority, some_processors};

        let dir = TempDir::new("apply-real");
        let target = Target::start();
        let (ids, mask) = some_processors();
        let before = [Property::CpuSets, Property::Affinity, Property::Priority]
            .map(|property| System.read(target.key, property).unwrap());
        let wanted = [
            (target.key, Value::cpu_sets(ids)),
            (target.key, Value::Affinity(mask)),
            (target.key, another_priority(&before[2])),
        ];

        let (journal, problem) = Journal::open(dir.path()).unwrap();
        assert_eq!(problem, None);
        let mut first = Applier::new(System, journal);
        assert_eq!(first.apply(&wanted).unwrap(), [Ok(Applied::Changed); 3]);
        for (_, value) in &wanted {
            assert_eq!(
                System.read(target.key, value.property()).as_ref(),
                Ok(value)
            );
        }
        assert_eq!(first.apply(&wanted).unwrap(), [Ok(Applied::Kept); 3]);
        drop(first);

        let (journal, problem) = Journal::open(dir.path()).unwrap();
        assert_eq!(problem, None);
        assert_eq!(journal.len(), 3);
        let mut second = Applier::new(System, journal);
        let report = second.release_all().unwrap();
        assert_eq!(report.len(), 3);
        assert!(report.iter().all(|r| r.outcome == Ok(Released::Restored)));
        for value in &before {
            assert_eq!(
                System.read(target.key, value.property()).as_ref(),
                Ok(value)
            );
        }
        assert!(second.journal().is_empty());
    }
}

//! Tests of the applier against processes that exist only in memory, and
//! one against a real process.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::journal::MAX_CHANGES;
use crate::process::PriorityClass;
use crate::testing::TempDir;

type Values = BTreeMap<(ProcessKey, Property), Value>;

/// What one call asks for.
type Requests = Vec<(ProcessKey, Value)>;

/// The machine as a run would leave it if it died: the journal on disk and
/// what every process has.
#[derive(Clone)]
struct Moment {
    journal: String,
    values: Values,
}

/// Processes that exist only in memory, with ways to make them fail.
#[derive(Default)]
struct Fake {
    values: RefCell<Values>,
    /// Properties whose writes are refused.
    refused: RefCell<BTreeSet<(ProcessKey, Property)>>,
    /// Properties whose reads fail with something other than "gone".
    unreadable: RefCell<BTreeSet<(ProcessKey, Property)>>,
    /// Every write that was attempted, in order.
    writes: RefCell<Vec<(u32, Value)>>,
    /// How many reads there have been.
    reads: Cell<usize>,
    /// A change someone else makes just before the read with this number,
    /// counted from one.
    meddling: RefCell<Option<(usize, u32, Value)>>,
    /// The journal file, to look at from inside a write.
    journal: RefCell<Option<PathBuf>>,
    /// The machine right before and right after every write.
    moments: RefCell<Vec<Moment>>,
    /// Makes every save after the next write fail, by putting a folder
    /// where the journal's scratch file belongs.
    break_saves: Cell<bool>,
}

fn key(pid: u32) -> ProcessKey {
    ProcessKey { pid, created: 77 }
}

fn sets(ids: &[u32]) -> Value {
    Value::cpu_sets(ids.iter().copied())
}

fn mask(bits: u64) -> Value {
    Value::affinity(bits).unwrap()
}

const NORMAL: Value = Value::Priority(PriorityClass::Normal);
const ABOVE: Value = Value::Priority(PriorityClass::AboveNormal);
const BELOW: Value = Value::Priority(PriorityClass::BelowNormal);
const HIGH: Value = Value::Priority(PriorityClass::High);

impl Fake {
    /// A process as Windows starts it: no CPU Sets, every processor, normal
    /// priority.
    fn start(&self, pid: u32) -> ProcessKey {
        for value in [sets(&[]), mask(0xffff), NORMAL] {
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

    fn journal_file(&self) -> Option<PathBuf> {
        self.journal.borrow().clone()
    }

    /// Keeps the machine as it is now, unless the test said it has no use
    /// for that by taking the journal file away.
    fn remember(&self) {
        if self.journal.borrow().is_some() {
            self.moments.borrow_mut().push(self.moment());
        }
    }

    fn moment(&self) -> Moment {
        let journal = self
            .journal_file()
            .and_then(|path| fs::read_to_string(path).ok())
            .unwrap_or_default();
        Moment {
            journal,
            values: self.values.borrow().clone(),
        }
    }
}

impl Processes for Fake {
    fn read(&self, process: ProcessKey, property: Property) -> Result<Value, ProcessError> {
        self.reads.set(self.reads.get() + 1);
        let due = self
            .meddling
            .borrow()
            .as_ref()
            .is_some_and(|(at, _, _)| *at == self.reads.get());
        if due && let Some((_, pid, value)) = self.meddling.take() {
            self.set(pid, value);
        }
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
        self.remember();
        if self.break_saves.get()
            && let Some(path) = self.journal_file()
        {
            let _ = fs::create_dir(path.with_file_name("journal.new"));
        }
        let key = (process, value.property());
        let result = if self.refused.borrow().contains(&key) {
            Err(ProcessError::Denied)
        } else {
            match self.values.borrow_mut().get_mut(&key) {
                Some(slot) => {
                    *slot = value.clone();
                    Ok(())
                }
                None => Err(ProcessError::Gone),
            }
        };
        self.remember();
        result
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

/// What the next run makes of a machine found as in `moment`: it reads the
/// journal, undoes what it can, and leaves the processes like this.
fn recover(moment: &Moment) -> Values {
    let dir = TempDir::new("apply-recover");
    fs::write(dir.path().join("journal"), &moment.journal).unwrap();
    let fake = Fake::default();
    fake.values.borrow_mut().clone_from(&moment.values);
    let mut applier = applier(&fake, dir.path());
    applier.release_all().unwrap();
    assert!(applier.journal().is_empty());
    drop(applier);
    fake.values.into_inner()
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
    // Seen right before the very first write: both changes were already
    // written down, and neither had been made.
    let moments = fake.moments.borrow();
    assert_eq!(
        moments[0].journal.lines().skip(2).collect::<Vec<_>>(),
        ["1 77 cpu-sets - 256", "2 77 cpu-sets - 257"]
    );
    assert_eq!(moments[0].values[&(first, Property::CpuSets)], sets(&[]));
    assert_eq!(moments[0].values[&(second, Property::CpuSets)], sets(&[]));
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
fn asking_again_for_the_same_value_changes_nothing_not_even_the_journal() {
    let dir = TempDir::new("apply-kept");
    let fake = Fake::default();
    let game = fake.start(1);
    let mut applier = applier(&fake, dir.path());
    applier.apply(&[(game, sets(&[256]))]).unwrap();

    // Any attempt to save would fail now.
    fs::create_dir(dir.path().join("journal.new")).unwrap();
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
    assert_eq!(
        applier.apply(&[(game, sets(&[257]))]).unwrap(),
        [Ok(Applied::Changed)]
    );
    // While the second change was being made the journal named both
    // values; now that it is settled, only the one in place.
    assert_eq!(
        fake.moments.borrow()[2].journal.lines().nth(2),
        Some("1 77 cpu-sets 300 256 257")
    );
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
fn a_value_changed_between_the_look_and_the_change_is_left_alone() {
    let dir = TempDir::new("apply-interfered");
    let fake = Fake::default();
    let game = fake.start(1);
    let mut applier = applier(&fake, dir.path());

    // The first read plans the change; someone gets in before the second,
    // which is the look right before changing.
    *fake.meddling.borrow_mut() = Some((2, 1, sets(&[400])));
    assert_eq!(
        applier.apply(&[(game, sets(&[256]))]).unwrap(),
        [Err(ApplyError::Interfered)]
    );
    assert_eq!(fake.get(1, Property::CpuSets), sets(&[400]));
    assert!(fake.writes.borrow().is_empty());
    assert!(applier.journal().is_empty());
    assert_eq!(on_disk(dir.path()), [""; 0]);
}

#[test]
fn interference_with_a_replacement_leaves_their_value_for_good() {
    let dir = TempDir::new("apply-interfered-replacement");
    let fake = Fake::default();
    let game = fake.start(1);
    let mut applier = applier(&fake, dir.path());
    applier.apply(&[(game, ABOVE)]).unwrap();

    *fake.meddling.borrow_mut() = Some((fake.reads.get() + 2, 1, HIGH));
    assert_eq!(
        applier.apply(&[(game, BELOW)]).unwrap(),
        [Err(ApplyError::Interfered)]
    );
    // Theirs now; undoing finds that out and leaves it.
    assert_eq!(
        released(&applier.release_all().unwrap()),
        [(1, Property::Priority, Ok(Released::Foreign))]
    );
    assert_eq!(fake.get(1, Property::Priority), HIGH);
}

#[test]
fn a_value_changed_just_before_it_would_be_put_back_is_left_alone() {
    let dir = TempDir::new("apply-late-foreign");
    let fake = Fake::default();
    let game = fake.start(1);
    let mut applier = applier(&fake, dir.path());
    applier.apply(&[(game, BELOW)]).unwrap();

    // Undoing looks once, right before it changes; they get in before that.
    *fake.meddling.borrow_mut() = Some((fake.reads.get() + 1, 1, HIGH));
    let writes = fake.writes.borrow().len();
    assert_eq!(
        released(&applier.release_all().unwrap()),
        [(1, Property::Priority, Ok(Released::Foreign))]
    );
    assert_eq!(fake.get(1, Property::Priority), HIGH);
    assert_eq!(fake.writes.borrow().len(), writes);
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
    let mut applier = applier(&fake, dir.path());
    applier.apply(&[(game, sets(&[256]))]).unwrap();

    let before_write = fake.moments.borrow()[0].clone();
    assert_eq!(
        before_write.journal.lines().nth(2),
        Some("1 77 cpu-sets - 256")
    );
    assert_eq!(
        recover(&before_write)[&(game, Property::CpuSets)],
        sets(&[])
    );
}

#[test]
fn a_run_that_died_while_replacing_a_change_still_goes_back_to_the_original() {
    let dir = TempDir::new("apply-crash-replacing");
    let fake = Fake::default();
    let game = fake.start(1);
    let mut applier = applier(&fake, dir.path());
    applier.apply(&[(game, BELOW)]).unwrap();
    applier.apply(&[(game, ABOVE)]).unwrap();

    // The second change was one write. The run could have died right
    // before it, with the process still below normal, or right after.
    let moments = fake.moments.borrow();
    let (before, after) = (&moments[2], &moments[3]);
    assert_eq!(before.values[&(game, Property::Priority)], BELOW);
    assert_eq!(after.values[&(game, Property::Priority)], ABOVE);
    for moment in [before, after] {
        assert_eq!(
            moment.journal.lines().nth(2),
            Some("1 77 priority normal below-normal above-normal")
        );
        assert_eq!(recover(moment)[&(game, Property::Priority)], NORMAL);
    }
}

#[test]
fn a_replacement_whose_last_save_failed_is_still_undone() {
    for refuse in [false, true] {
        let dir = TempDir::new("apply-last-save");
        let fake = Fake::default();
        let game = fake.start(1);
        let mut applier = applier(&fake, dir.path());
        applier.apply(&[(game, BELOW)]).unwrap();

        // The save before the write works; every save after it fails.
        fake.break_saves.set(true);
        if refuse {
            fake.refuse(1, Property::Priority);
        }
        let outcome = applier.apply(&[(game, ABOVE)]).unwrap();
        let expected = if refuse {
            Err(ApplyError::Process(ProcessError::Denied))
        } else {
            Ok(Applied::Changed)
        };
        assert_eq!(outcome, [expected], "refused: {refuse}");
        // The disk still shows the replacement as unsettled.
        assert_eq!(
            on_disk(dir.path()),
            ["1 77 priority normal below-normal above-normal"]
        );

        // Whether the next run takes over or this one goes on, the
        // original comes back.
        assert_eq!(recover(&fake.moment())[&(game, Property::Priority)], NORMAL);
        fake.allow(1, Property::Priority);
        fake.break_saves.set(false);
        fs::remove_dir(dir.path().join("journal.new")).unwrap();
        applier.release_all().unwrap();
        assert_eq!(fake.get(1, Property::Priority), NORMAL, "refused: {refuse}");
        assert_eq!(on_disk(dir.path()), [""; 0]);
    }
}

/// The guarantee the journal exists for, checked wholesale: a run of
/// changes, replacements, returns to the original and refusals is cut short
/// at every write, on either side of it, and after every call. Whatever the
/// next run finds, it puts every property back to what it was before
/// corelane.
#[test]
fn the_original_comes_back_from_wherever_a_run_dies() {
    let dir = TempDir::new("apply-everywhere");
    let fake = Fake::default();
    let (game, other) = (fake.start(1), fake.start(2));
    let original = fake.values.borrow().clone();
    let mut applier = applier(&fake, dir.path());

    let script: Vec<(Requests, Option<Property>)> = vec![
        (
            vec![(game, sets(&[256])), (game, ABOVE), (other, sets(&[272]))],
            None,
        ),
        (
            vec![(game, sets(&[257])), (game, BELOW), (other, mask(0xf))],
            None,
        ),
        // The game refuses to have its CPU Sets replaced.
        (
            vec![(game, sets(&[258])), (other, sets(&[273]))],
            Some(Property::CpuSets),
        ),
        (
            vec![(game, sets(&[])), (game, NORMAL), (other, mask(0xff))],
            None,
        ),
        // The game refuses a first change.
        (
            vec![(game, ABOVE), (other, BELOW)],
            Some(Property::Priority),
        ),
        (vec![(game, sets(&[259])), (other, sets(&[]))], None),
    ];

    let mut moments = Vec::new();
    for (wanted, refused) in &script {
        if let Some(property) = refused {
            fake.refuse(1, *property);
        }
        applier.apply(wanted).unwrap();
        if let Some(property) = refused {
            fake.allow(1, *property);
        }
        moments.push(fake.moment());
    }
    moments.extend(fake.moments.borrow().iter().cloned());
    assert!(moments.len() > 30, "{} moments", moments.len());

    for (at, moment) in moments.iter().enumerate() {
        assert_eq!(
            recover(moment),
            original,
            "moment {at}:\n{}",
            moment.journal
        );
    }
}

#[test]
fn a_journal_left_in_the_middle_of_a_replacement_can_be_built_on() {
    let dir = TempDir::new("apply-resume");
    let fake = Fake::default();
    let game = fake.start(1);
    let mut first = applier(&fake, dir.path());
    first.apply(&[(game, BELOW)]).unwrap();
    fake.break_saves.set(true);
    first.apply(&[(game, ABOVE)]).unwrap();
    drop(first);
    fake.break_saves.set(false);
    fs::remove_dir(dir.path().join("journal.new")).unwrap();

    // The next run does not undo first; it asks for a value straight away,
    // and the original is still what it goes back to in the end.
    let mut second = applier(&fake, dir.path());
    assert_eq!(
        on_disk(dir.path()),
        ["1 77 priority normal below-normal above-normal"]
    );
    let idle = Value::Priority(PriorityClass::Idle);
    assert_eq!(
        second.apply(&[(game, idle.clone())]).unwrap(),
        [Ok(Applied::Changed)]
    );
    assert_eq!(fake.get(1, Property::Priority), idle);
    assert_eq!(on_disk(dir.path()), ["1 77 priority normal idle"]);

    second.release_all().unwrap();
    assert_eq!(fake.get(1, Property::Priority), NORMAL);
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
fn one_property_can_be_released_while_another_stays() {
    let dir = TempDir::new("apply-release-property");
    let fake = Fake::default();
    let app = fake.start(1);
    let other = fake.start(2);
    let mut applier = applier(&fake, dir.path());
    applier
        .apply(&[(app, sets(&[272])), (app, BELOW), (other, sets(&[272]))])
        .unwrap();

    let report = applier.release_property(&[app], Property::CpuSets).unwrap();
    assert_eq!(
        released(&report),
        [(1, Property::CpuSets, Ok(Released::Restored))]
    );
    assert_eq!(fake.get(1, Property::CpuSets), sets(&[]));
    assert_eq!(fake.get(1, Property::Priority), BELOW);
    assert_eq!(fake.get(2, Property::CpuSets), sets(&[272]));
    assert_eq!(
        on_disk(dir.path()),
        ["1 77 priority normal below-normal", "2 77 cpu-sets - 272"]
    );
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
    let (reads, writes) = (fake.reads.get(), fake.writes.borrow().len());

    applier.forget_exited(game);
    assert!(applier.journal().is_empty());
    assert_eq!(
        (fake.reads.get(), fake.writes.borrow().len()),
        (reads, writes)
    );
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
    // Looking at the journal from inside eight thousand writes would take a
    // while and prove nothing here.
    *fake.journal.borrow_mut() = None;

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
    assert_eq!(on_disk(dir.path()), ["1 77 cpu-sets - 256"]);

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
    let (some_sets, narrow) = some_processors();
    let before = [Property::CpuSets, Property::Affinity, Property::Priority]
        .map(|property| System.read(target.key, property).unwrap());
    let wanted = [
        (target.key, some_sets),
        (target.key, narrow),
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

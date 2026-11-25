//! The `corelane reset` command.
//!
//! corelane writes down every change it makes to a program before making
//! it. `reset` reads that record and puts the old values back: the way out
//! when corelane was stopped without getting to clean up after itself.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use corelane_core::apply::{Release, Released};
use corelane_core::process::Property;
use corelane_core::text::SETTLING_A_RECORD_SET_ASIDE;

const NOTHING: &str = "Nothing to put back: corelane has no changes in place.\n";

/// What a reset came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// What to tell the user.
    pub(crate) text: String,
    /// Whether nothing corelane changed is left: every change on record
    /// was dealt with, and no record is there that could not be read. What
    /// a reset could not put back is still on record, and another reset
    /// tries it again.
    pub(crate) complete: bool,
}

/// A record of corelane's changes that could not be read, and was set
/// aside.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug)]
pub(crate) struct SetAside {
    /// The file it was set aside as.
    pub(crate) file: PathBuf,
    /// What is wrong with it, if it was this reset that set it aside.
    pub(crate) problem: Option<String>,
}

impl Outcome {
    /// There was nothing to undo.
    fn nothing() -> Self {
        Self {
            text: NOTHING.to_owned(),
            complete: true,
        }
    }
}

/// `1 setting` or `3 settings`.
fn settings(count: usize) -> String {
    format!("{count} setting{}", if count == 1 { "" } else { "s" })
}

/// What is said about one kind of change.
fn name(property: Property) -> &'static str {
    match property {
        Property::CpuSets => "CPU Sets",
        Property::Priority => "priority",
    }
}

/// Says what came of undoing each change.
pub(crate) fn report(releases: &[Release]) -> Outcome {
    if releases.is_empty() {
        return Outcome::nothing();
    }
    let count = |wanted| {
        releases
            .iter()
            .filter(|release| release.outcome == Ok(wanted))
            .count()
    };
    let (restored, foreign, gone) = (
        count(Released::Restored),
        count(Released::Foreign),
        count(Released::Gone),
    );
    let failed: Vec<&Release> = releases
        .iter()
        .filter(|release| release.outcome.is_err())
        .collect();

    let mut text = String::new();
    if restored > 0 {
        let programs: BTreeSet<_> = releases
            .iter()
            .filter(|release| release.outcome == Ok(Released::Restored))
            .map(|release| release.process)
            .collect();
        let _ = writeln!(
            text,
            "Put back {} of {} program{}.",
            settings(restored),
            programs.len(),
            if programs.len() == 1 { "" } else { "s" }
        );
    }
    if foreign > 0 {
        let _ = writeln!(
            text,
            "Left {} alone: something else has changed {} since corelane did.",
            settings(foreign),
            if foreign == 1 { "it" } else { "them" }
        );
    }
    if gone > 0 {
        let _ = writeln!(
            text,
            "{} belonged to programs that have exited.",
            settings(gone)
        );
    }
    if !failed.is_empty() {
        let _ = writeln!(
            text,
            "Could not put back {}; run reset again to retry:",
            settings(failed.len())
        );
        for release in &failed {
            if let Err(error) = release.outcome {
                let _ = writeln!(
                    text,
                    "  {}, {}: {error}",
                    release.process,
                    name(release.property)
                );
            }
        }
    }
    Outcome {
        text,
        complete: failed.is_empty(),
    }
}

/// Says what came of undoing each change on record, and what there is to
/// say of a record that could not be read, if one is set aside.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn outcome(releases: &[Release], set_aside: Option<&SetAside>) -> Outcome {
    // Only a record that was read, with none set aside that was not, can
    // say that nothing is left.
    let Some(SetAside { file, problem }) = set_aside else {
        return report(releases);
    };
    let mut text = if releases.is_empty() {
        String::new()
    } else {
        report(releases).text
    };
    let file = file.display();
    let _ = match problem {
        Some(problem) => writeln!(
            text,
            "The record of corelane's changes could not be read ({problem}), so there is no \
             telling what is left to put back. It was set aside as {file}. \
             {SETTLING_A_RECORD_SET_ASIDE}"
        ),
        None => writeln!(
            text,
            "There is no telling what {} left to put back: an earlier record of corelane's \
             changes could not be read, and was set aside as {file}. \
             {SETTLING_A_RECORD_SET_ASIDE}",
            if releases.is_empty() { "is" } else { "else is" }
        ),
    };
    Outcome {
        text,
        complete: false,
    }
}

#[cfg(windows)]
pub(crate) use windows::run;

#[cfg(windows)]
mod windows {
    use std::path::Path;

    use corelane_core::apply::Applier;
    use corelane_core::datadir::{DataDir, DataDirError};
    use corelane_core::journal::{self, Journal, JournalError};
    use corelane_core::process::System;
    use corelane_core::watch::Watcher;

    use super::{Outcome, SetAside, outcome};

    const LEFTOVER_SESSION: &str =
        "Stopped listening for process starts, which an earlier run had left going.\n";

    /// Undoes every change on record on this machine.
    pub(crate) fn run() -> Result<Outcome, String> {
        match DataDir::find() {
            Ok(Some(dir)) => {
                let mut outcome = run_in(dir.path())?;
                // The journal was free, so no corelane is running, and a
                // session that is still going is one that was left behind.
                let stopped =
                    Watcher::stop_leftover(dir.path()).map_err(|error| error.to_string())?;
                if stopped {
                    outcome.text.push_str(LEFTOVER_SESSION);
                }
                Ok(outcome)
            }
            // corelane has never kept anything here.
            Ok(None) => Ok(Outcome::nothing()),
            Err(DataDirError::NeedsAdministrator) => {
                Err("reset needs administrator rights; run it from an elevated terminal".to_owned())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// Undoes every change in the journal kept in `dir`.
    pub(super) fn run_in(dir: &Path) -> Result<Outcome, String> {
        let (journal, problem) = match Journal::open(dir) {
            Ok(opened) => opened,
            Err(JournalError::InUse) => {
                return Err(
                    "corelane is running and looks after the programs it changed; exit it \
                     first, then run reset again"
                        .to_owned(),
                );
            }
            Err(error) => return Err(error.to_string()),
        };
        let mut applier = Applier::new(System, journal);
        let releases = applier.release_all().map_err(|error| {
            format!(
                "the programs were dealt with, but the record of changes could not be \
                 updated: {error}"
            )
        })?;
        // Opening sets an unreadable record aside and starts an empty one,
        // which lists nothing. That is no clean slate: not now, and not on
        // any later reset that finds the record still set aside.
        let unreadable = match problem {
            Some(problem) => Some(Some(problem.to_string())),
            None => applier
                .journal()
                .has_set_aside()
                .map_err(|error| error.to_string())?
                .then_some(None),
        };
        let set_aside = unreadable.map(|problem| SetAside {
            file: dir.join(journal::DAMAGED),
            problem,
        });
        Ok(outcome(&releases, set_aside.as_ref()))
    }

    #[cfg(test)]
    mod tests {
        use std::path::PathBuf;
        use std::process::{Child, Command, Stdio};

        use corelane_core::apply::Applied;
        use corelane_core::process::{PriorityClass, ProcessKey, Processes as _, Property, Value};
        use corelane_core::text::SETTLING_A_RECORD_SET_ASIDE;

        use super::super::NOTHING;
        use super::*;

        /// A directory of its own for one test, removed when the test ends.
        struct TempDir(PathBuf);

        impl TempDir {
            fn new(name: &str) -> Self {
                let path = std::env::temp_dir()
                    .join(format!("corelane-cli-test-{}-{name}", std::process::id()));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Self(path)
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        /// A process of our own that waits to be killed.
        struct Waiting(Child);

        impl Waiting {
            fn start() -> Self {
                // `pause` waits for a key that never comes through the pipe.
                let child = Command::new("cmd")
                    .args(["/c", "pause"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .spawn()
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

        /// A corelane that changes the priority of `process` and is gone
        /// without putting it back. Returns what the process had.
        fn leave_changed(dir: &Path, process: ProcessKey) -> Value {
            let before = System.read(process, Property::Priority).unwrap();
            let changed = if before == Value::Priority(PriorityClass::Idle) {
                Value::Priority(PriorityClass::BelowNormal)
            } else {
                Value::Priority(PriorityClass::Idle)
            };
            let (journal, _) = Journal::open(dir).unwrap();
            let mut applier = Applier::new(System, journal);
            assert_eq!(
                applier.apply(&[(process, changed.clone())]).unwrap(),
                [Ok(Applied::Changed)]
            );
            drop(applier);
            assert_eq!(System.read(process, Property::Priority), Ok(changed));
            before
        }

        #[test]
        fn an_empty_directory_has_nothing_to_put_back() {
            let temp = TempDir::new("empty");
            assert_eq!(run_in(&temp.0), Ok(Outcome::nothing()));
        }

        #[test]
        fn what_a_run_left_behind_is_put_back() {
            let temp = TempDir::new("left-behind");
            let waiting = Waiting::start();
            let process = System.key(waiting.0.id()).unwrap();
            let before = leave_changed(&temp.0, process);

            let outcome = run_in(&temp.0).unwrap();
            assert_eq!(outcome.text, "Put back 1 setting of 1 program.\n");
            assert!(outcome.complete);
            assert_eq!(System.read(process, Property::Priority), Ok(before));

            // Once is enough.
            assert_eq!(run_in(&temp.0).unwrap().text, NOTHING);
        }

        #[test]
        fn a_running_corelane_is_not_interfered_with() {
            let temp = TempDir::new("in-use");
            let _running = Journal::open(&temp.0).unwrap();
            let error = run_in(&temp.0).unwrap_err();
            assert!(error.starts_with("corelane is running"), "{error}");
        }

        #[test]
        fn a_record_that_cannot_be_read_is_no_clean_slate_until_it_is_deleted() {
            let temp = TempDir::new("damaged");
            let set_aside = temp.0.join("journal.damaged");
            std::fs::write(temp.0.join("journal"), "not a journal\n").unwrap();

            let outcome = run_in(&temp.0).unwrap();
            assert!(!outcome.complete);
            assert_eq!(
                outcome.text,
                format!(
                    "The record of corelane's changes could not be read (line 1: the journal \
                     does not start with corelane-journal), so there is no telling what is \
                     left to put back. It was set aside as {}. {SETTLING_A_RECORD_SET_ASIDE}\n",
                    set_aside.display()
                )
            );
            assert_eq!(
                std::fs::read_to_string(&set_aside).unwrap(),
                "not a journal\n"
            );

            // The record that took its place lists nothing. That is not
            // taken for nothing being left, however often reset is run.
            for _ in 0..2 {
                let outcome = run_in(&temp.0).unwrap();
                assert!(!outcome.complete);
                assert_eq!(
                    outcome.text,
                    format!(
                        "There is no telling what is left to put back: an earlier record of \
                         corelane's changes could not be read, and was set aside as {}. \
                         {SETTLING_A_RECORD_SET_ASIDE}\n",
                        set_aside.display()
                    )
                );
                assert!(!outcome.text.contains("Nothing to put back"));
                // Nor does reset delete it by itself.
                assert_eq!(
                    std::fs::read_to_string(&set_aside).unwrap(),
                    "not a journal\n"
                );
            }

            // It is settled by whoever deletes the file.
            std::fs::remove_file(&set_aside).unwrap();
            assert_eq!(run_in(&temp.0), Ok(Outcome::nothing()));
        }

        #[test]
        fn what_a_later_run_left_is_put_back_next_to_a_record_that_was_set_aside() {
            let temp = TempDir::new("set-aside-and-left-behind");
            std::fs::write(temp.0.join("journal.damaged"), "not a journal\n").unwrap();
            let waiting = Waiting::start();
            let process = System.key(waiting.0.id()).unwrap();
            let before = leave_changed(&temp.0, process);

            let outcome = run_in(&temp.0).unwrap();
            assert_eq!(System.read(process, Property::Priority), Ok(before));
            assert!(
                outcome.text.starts_with(
                    "Put back 1 setting of 1 program.\n\
                     There is no telling what else is left to put back: an earlier record"
                ),
                "{}",
                outcome.text
            );
            assert!(!outcome.complete);
        }
    }
}

#[cfg(test)]
mod tests {
    use corelane_core::process::{ProcessError, ProcessKey};

    use super::*;

    fn release(pid: u32, property: Property, outcome: Result<Released, ProcessError>) -> Release {
        Release {
            process: ProcessKey { pid, created: 1 },
            property,
            outcome,
        }
    }

    #[test]
    fn no_changes_is_said_plainly() {
        assert_eq!(
            report(&[]),
            Outcome {
                text: NOTHING.to_owned(),
                complete: true
            }
        );
    }

    #[test]
    fn programs_are_counted_once_however_many_settings_they_had() {
        let outcome = report(&[
            release(10, Property::CpuSets, Ok(Released::Restored)),
            release(10, Property::Priority, Ok(Released::Restored)),
            release(11, Property::CpuSets, Ok(Released::Restored)),
        ]);
        assert_eq!(outcome.text, "Put back 3 settings of 2 programs.\n");
        assert!(outcome.complete);
    }

    #[test]
    fn every_kind_of_outcome_gets_its_line() {
        let outcome = report(&[
            release(10, Property::CpuSets, Ok(Released::Restored)),
            release(11, Property::CpuSets, Ok(Released::Foreign)),
            release(12, Property::CpuSets, Ok(Released::Gone)),
            release(12, Property::Priority, Ok(Released::Gone)),
            release(13, Property::CpuSets, Err(ProcessError::Denied)),
            release(14, Property::Priority, Err(ProcessError::Os(87))),
        ]);
        assert_eq!(
            outcome.text,
            "Put back 1 setting of 1 program.\n\
             Left 1 setting alone: something else has changed it since corelane did.\n\
             2 settings belonged to programs that have exited.\n\
             Could not put back 2 settings; run reset again to retry:\n\
             \x20 process 13, CPU Sets: Windows denied access to the process\n\
             \x20 process 14, priority: Windows error 87\n"
        );
        assert!(!outcome.complete);
    }

    fn set_aside(problem: Option<&str>) -> SetAside {
        SetAside {
            file: PathBuf::from(r"C:\ProgramData\corelane\journal.damaged"),
            problem: problem.map(str::to_owned),
        }
    }

    #[test]
    fn with_every_record_read_a_reset_says_what_it_put_back() {
        assert_eq!(outcome(&[], None), Outcome::nothing());
        let restored = [release(10, Property::CpuSets, Ok(Released::Restored))];
        assert_eq!(outcome(&restored, None), report(&restored));
    }

    #[test]
    fn a_record_that_could_not_be_read_is_never_nothing_to_put_back() {
        const FILE: &str = r"C:\ProgramData\corelane\journal.damaged";

        // Set aside by this reset: what was wrong with it is known.
        let now = outcome(
            &[],
            Some(&set_aside(Some("line 3: the same change is listed twice"))),
        );
        assert_eq!(
            now.text,
            format!(
                "The record of corelane's changes could not be read (line 3: the same change \
                 is listed twice), so there is no telling what is left to put back. It was set \
                 aside as {FILE}. {SETTLING_A_RECORD_SET_ASIDE}\n"
            )
        );
        assert!(!now.complete);

        // Set aside earlier, and still there.
        let earlier = outcome(&[], Some(&set_aside(None)));
        assert_eq!(
            earlier.text,
            format!(
                "There is no telling what is left to put back: an earlier record of corelane's \
                 changes could not be read, and was set aside as {FILE}. \
                 {SETTLING_A_RECORD_SET_ASIDE}\n"
            )
        );
        assert!(!earlier.complete);

        // What a later record listed is put back and said, and is not all
        // there may be.
        let both = outcome(
            &[release(10, Property::CpuSets, Ok(Released::Restored))],
            Some(&set_aside(None)),
        );
        assert!(
            both.text.starts_with(
                "Put back 1 setting of 1 program.\nThere is no telling what else is left to \
                 put back: an earlier record"
            ),
            "{}",
            both.text
        );
        assert!(!both.complete);

        for said in [now, earlier, both] {
            assert!(!said.text.contains("Nothing to put back"), "{}", said.text);
            // How it is settled, and that corelane leaves that to a person.
            assert!(
                said.text
                    .contains("after Windows was restarted, delete that file")
            );
        }
    }

    #[test]
    fn several_left_alone_are_spoken_of_as_several() {
        let outcome = report(&[
            release(10, Property::CpuSets, Ok(Released::Foreign)),
            release(11, Property::CpuSets, Ok(Released::Foreign)),
        ]);
        assert_eq!(
            outcome.text,
            "Left 2 settings alone: something else has changed them since corelane did.\n"
        );
        assert!(outcome.complete);
    }
}

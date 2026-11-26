//! The `corelane reset` command.
//!
//! corelane writes down every change it makes to a program before making
//! it. `reset` reads that record and puts the old values back: the way out
//! when corelane was stopped without getting to clean up after itself.
//!
//! Once it holds the record, a reset says all of what it did and all of
//! what it could not do, and one failure does not keep the rest from being
//! done or from being said.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use corelane_core::apply::{Release, Released};
use corelane_core::process::Property;
use corelane_core::text::SETTLING_A_RECORD_SET_ASIDE;

const NOTHING: &str = "Nothing to put back: corelane has no changes in place.\n";

pub(crate) const LEFTOVER_SESSION: &str =
    "Stopped listening for process starts, which an earlier run had left going.\n";

/// What a reset came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// What to tell the user.
    pub(crate) text: String,
    /// Whether the reset did all it is for, so that nothing corelane
    /// changed is left: every change on record was dealt with, no record
    /// is there that could not be read, and nothing else failed. What a
    /// reset could not put back is still on record, and another reset
    /// tries it again.
    pub(crate) complete: bool,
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

/// What a reset did once it held the record, before it is put in words.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug)]
pub(crate) struct Done {
    /// What came of undoing each change on record; or why the record
    /// could not be brought up to date afterwards, when the programs have
    /// been dealt with all the same.
    pub(crate) released: Result<Vec<Release>, String>,
    /// The record that could not be read, if one is set aside; or why
    /// that could not be told.
    pub(crate) set_aside: Result<Option<SetAside>, String>,
    /// Whether listening for process starts, which a run that died had
    /// left going, was stopped; or why it could not be.
    pub(crate) session: Result<bool, String>,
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

/// Says what a reset did, and what it could not do.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn outcome(done: &Done) -> Outcome {
    let mut text = String::new();
    let mut complete = true;
    // What was put back is said whatever else there is to say.
    let anything_released = match &done.released {
        Ok(releases) if releases.is_empty() => false,
        Ok(releases) => {
            let said = report(releases);
            text.push_str(&said.text);
            complete &= said.complete;
            true
        }
        Err(error) => {
            let _ = writeln!(
                text,
                "The programs were dealt with, but the record of changes could not be \
                 updated: {error}"
            );
            complete = false;
            true
        }
    };
    match &done.set_aside {
        // Only a record that was read, with none set aside that was not,
        // can say that nothing is left.
        Ok(None) if anything_released => {}
        Ok(None) => text.push_str(NOTHING),
        Ok(Some(SetAside { file, problem })) => {
            let file = file.display();
            let _ = match problem {
                Some(problem) => writeln!(
                    text,
                    "The record of corelane's changes could not be read ({problem}), so there \
                     is no telling what is left to put back. It was set aside as {file}. \
                     {SETTLING_A_RECORD_SET_ASIDE}"
                ),
                None => writeln!(
                    text,
                    "There is no telling what {} left to put back: an earlier record of \
                     corelane's changes could not be read, and was set aside as {file}. \
                     {SETTLING_A_RECORD_SET_ASIDE}",
                    if anything_released { "else is" } else { "is" }
                ),
            };
            complete = false;
        }
        Err(error) => {
            let _ = writeln!(
                text,
                "Whether an earlier record of corelane's changes was set aside as unreadable \
                 could not be told, so there is no telling whether this is all: {error}"
            );
            complete = false;
        }
    }
    match &done.session {
        Ok(true) => text.push_str(LEFTOVER_SESSION),
        Ok(false) => {}
        Err(error) => {
            let _ = writeln!(
                text,
                "Could not stop listening for process starts, in case an earlier run left \
                 that going: {error}"
            );
            complete = false;
        }
    }
    Outcome { text, complete }
}

#[cfg(windows)]
pub(crate) use windows::run;

#[cfg(windows)]
mod windows {
    use std::fmt::Display;
    use std::path::Path;

    use corelane_core::apply::Applier;
    use corelane_core::datadir::{DataDir, DataDirError};
    use corelane_core::journal::{self, Journal, JournalError};
    use corelane_core::process::System;
    use corelane_core::watch::Watcher;

    use super::{Done, Outcome, SetAside, outcome};

    /// Undoes every change on record on this machine.
    pub(crate) fn run() -> Result<Outcome, String> {
        match DataDir::find() {
            Ok(Some(dir)) => run_in(dir.path(), || Watcher::stop_leftover(dir.path())),
            // corelane has never kept anything here.
            Ok(None) => Ok(Outcome::nothing()),
            Err(DataDirError::NeedsAdministrator) => {
                Err("reset needs administrator rights; run it from an elevated terminal".to_owned())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// Undoes every change in the journal kept in `dir`, and has
    /// `stop_leftover` stop the listening for process starts that a run
    /// which died left going; it says whether there was any.
    ///
    /// An error is a reset that could not begin: it did not get to hold
    /// the journal, and has done nothing. From then on everything is done
    /// that can be, and all of it is in what is returned.
    pub(super) fn run_in<E: Display>(
        dir: &Path,
        stop_leftover: impl FnOnce() -> Result<bool, E>,
    ) -> Result<Outcome, String> {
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
        // The journal is held from here to the end, inside the applier.
        let mut applier = Applier::new(System, journal);
        let released = applier.release_all().map_err(|error| error.to_string());
        // Opening sets an unreadable record aside and starts an empty one,
        // which lists nothing. That is no clean slate: not now, and not on
        // any later reset that finds the record still set aside.
        let unreadable = match problem {
            Some(problem) => Ok(Some(Some(problem.to_string()))),
            None => match applier.journal().has_set_aside() {
                Ok(true) => Ok(Some(None)),
                Ok(false) => Ok(None),
                Err(error) => Err(error.to_string()),
            },
        };
        let set_aside = unreadable.map(|found| {
            found.map(|problem| SetAside {
                file: dir.join(journal::DAMAGED),
                problem,
            })
        });
        // The journal was free, so no corelane is running, and a session
        // that is still going is one that was left behind. It is stopped
        // whatever came of the rest.
        let session = stop_leftover().map_err(|error| error.to_string());
        // Not let go of before: a corelane that started in between would
        // run into the stopping, or the stopping into it.
        drop(applier);
        Ok(outcome(&Done {
            released,
            set_aside,
            session,
        }))
    }

    #[cfg(test)]
    mod tests {
        use std::path::PathBuf;
        use std::process::{Child, Command, Stdio};

        use corelane_core::apply::Applied;
        use corelane_core::process::{PriorityClass, ProcessKey, Processes as _, Property, Value};
        use corelane_core::text::SETTLING_A_RECORD_SET_ASIDE;

        use super::super::{LEFTOVER_SESSION, NOTHING};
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

        /// A reset in `dir` that finds nothing left listening for process
        /// starts.
        fn reset(dir: &Path) -> Result<Outcome, String> {
            run_in(dir, || Ok::<_, String>(false))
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
            assert_eq!(reset(&temp.0), Ok(Outcome::nothing()));
        }

        #[test]
        fn what_a_run_left_behind_is_put_back() {
            let temp = TempDir::new("left-behind");
            let waiting = Waiting::start();
            let process = System.key(waiting.0.id()).unwrap();
            let before = leave_changed(&temp.0, process);

            let outcome = reset(&temp.0).unwrap();
            assert_eq!(outcome.text, "Put back 1 setting of 1 program.\n");
            assert!(outcome.complete);
            assert_eq!(System.read(process, Property::Priority), Ok(before));

            // Once is enough.
            assert_eq!(reset(&temp.0).unwrap().text, NOTHING);
        }

        #[test]
        fn a_running_corelane_is_not_interfered_with() {
            let temp = TempDir::new("in-use");
            let _running = Journal::open(&temp.0).unwrap();
            // Its session is not one that was left behind, and is not
            // looked for.
            let error = run_in(&temp.0, || -> Result<bool, String> {
                panic!("the session of a corelane that runs was to be stopped")
            })
            .unwrap_err();
            assert!(error.starts_with("corelane is running"), "{error}");
        }

        #[test]
        fn a_record_that_cannot_be_read_is_no_clean_slate_until_it_is_deleted() {
            let temp = TempDir::new("damaged");
            let set_aside = temp.0.join("journal.damaged");
            std::fs::write(temp.0.join("journal"), "not a journal\n").unwrap();

            let outcome = reset(&temp.0).unwrap();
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
                let outcome = reset(&temp.0).unwrap();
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
            assert_eq!(reset(&temp.0), Ok(Outcome::nothing()));
        }

        #[test]
        fn what_a_later_run_left_is_put_back_next_to_a_record_that_was_set_aside() {
            let temp = TempDir::new("set-aside-and-left-behind");
            std::fs::write(temp.0.join("journal.damaged"), "not a journal\n").unwrap();
            let waiting = Waiting::start();
            let process = System.key(waiting.0.id()).unwrap();
            let before = leave_changed(&temp.0, process);

            let outcome = reset(&temp.0).unwrap();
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

        #[test]
        fn what_was_left_listening_is_stopped_while_the_journal_is_held() {
            // Whatever the record is like: empty, unreadable, or set aside
            // earlier.
            for (name, journal, set_aside) in [
                ("session-empty", None, None),
                ("session-damaged", Some("not a journal\n"), None),
                ("session-set-aside", None, Some("not a journal\n")),
            ] {
                let temp = TempDir::new(name);
                if let Some(text) = journal {
                    std::fs::write(temp.0.join("journal"), text).unwrap();
                }
                if let Some(text) = set_aside {
                    std::fs::write(temp.0.join("journal.damaged"), text).unwrap();
                }
                let mut asked = false;
                let outcome = run_in(&temp.0, || -> Result<bool, String> {
                    asked = true;
                    // A corelane that starts now is kept out, so the
                    // session that is stopped cannot be its own.
                    assert!(
                        matches!(Journal::open(&temp.0), Err(JournalError::InUse)),
                        "{name}: the journal was let go of before the session was stopped"
                    );
                    Ok(true)
                })
                .unwrap();
                assert!(asked, "{name}");
                assert!(
                    outcome.text.ends_with(LEFTOVER_SESSION),
                    "{name}: {outcome:?}"
                );
                assert_eq!(outcome.complete, journal.is_none() && set_aside.is_none());
                // And let go of afterwards.
                assert!(Journal::open(&temp.0).is_ok(), "{name}");
            }
        }

        #[test]
        fn a_session_that_cannot_be_stopped_does_not_cost_the_report() {
            let temp = TempDir::new("session-failed");
            let waiting = Waiting::start();
            let process = System.key(waiting.0.id()).unwrap();
            let before = leave_changed(&temp.0, process);

            let outcome = run_in(&temp.0, || Err::<bool, _>("Windows said no")).unwrap();
            assert_eq!(System.read(process, Property::Priority), Ok(before));
            assert_eq!(
                outcome.text,
                "Put back 1 setting of 1 program.\n\
                 Could not stop listening for process starts, in case an earlier run left that \
                 going: Windows said no\n"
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

    /// A reset in which nothing went wrong and nothing was found.
    fn done() -> Done {
        Done {
            released: Ok(Vec::new()),
            set_aside: Ok(None),
            session: Ok(false),
        }
    }

    /// A record that was set aside: by this reset, for the problem it
    /// had, or earlier.
    fn set_aside(problem: Option<&str>) -> SetAside {
        SetAside {
            file: PathBuf::from(r"C:\ProgramData\corelane\journal.damaged"),
            problem: problem.map(str::to_owned),
        }
    }

    #[test]
    fn a_reset_with_nothing_to_do_says_so() {
        assert_eq!(outcome(&done()), Outcome::nothing());
        // What was put back is said as before.
        let restored = Done {
            released: Ok(vec![release(10, Property::CpuSets, Ok(Released::Restored))]),
            ..done()
        };
        assert_eq!(
            outcome(&restored),
            Outcome {
                text: "Put back 1 setting of 1 program.\n".to_owned(),
                complete: true
            }
        );
    }

    #[test]
    fn a_record_that_could_not_be_read_is_never_nothing_to_put_back() {
        const FILE: &str = r"C:\ProgramData\corelane\journal.damaged";

        // Set aside by this reset: what was wrong with it is known.
        let now = outcome(&Done {
            set_aside: Ok(Some(set_aside(Some(
                "line 3: the same change is listed twice",
            )))),
            ..done()
        });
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
        let earlier = outcome(&Done {
            set_aside: Ok(Some(set_aside(None))),
            ..done()
        });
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
        let both = outcome(&Done {
            released: Ok(vec![release(10, Property::CpuSets, Ok(Released::Restored))]),
            set_aside: Ok(Some(set_aside(None))),
            ..done()
        });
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

        // Not known whether one is there is not known either.
        let unknown = outcome(&Done {
            set_aside: Err("Access is denied.".to_owned()),
            ..done()
        });
        assert_eq!(
            unknown.text,
            "Whether an earlier record of corelane's changes was set aside as unreadable could \
             not be told, so there is no telling whether this is all: Access is denied.\n"
        );
        assert!(!unknown.complete);
    }

    #[test]
    fn what_was_left_listening_is_said_with_the_rest() {
        let stopped = outcome(&Done {
            session: Ok(true),
            ..done()
        });
        assert_eq!(stopped.text, format!("{NOTHING}{LEFTOVER_SESSION}"));
        assert!(stopped.complete);

        // With a record that could not be read as well.
        let unreadable = outcome(&Done {
            set_aside: Ok(Some(set_aside(Some("line 1")))),
            session: Ok(true),
            ..done()
        });
        assert!(
            unreadable
                .text
                .starts_with("The record of corelane's changes could not be")
        );
        assert!(unreadable.text.ends_with(LEFTOVER_SESSION));
        assert!(!unreadable.complete);
    }

    #[test]
    fn one_failure_does_not_cost_what_else_there_is_to_say() {
        // Stopping failed after settings were put back.
        let unstopped = outcome(&Done {
            released: Ok(vec![
                release(10, Property::CpuSets, Ok(Released::Restored)),
                release(11, Property::Priority, Err(ProcessError::Denied)),
            ]),
            session: Err("Windows error 5".to_owned()),
            ..done()
        });
        assert_eq!(
            unstopped.text,
            "Put back 1 setting of 1 program.\n\
             Could not put back 1 setting; run reset again to retry:\n\
             \x20 process 11, priority: Windows denied access to the process\n\
             Could not stop listening for process starts, in case an earlier run left that \
             going: Windows error 5\n"
        );
        assert!(!unstopped.complete);

        // With nothing on record, it is still a reset that did not do all
        // it is for.
        let only = outcome(&Done {
            session: Err("Windows error 5".to_owned()),
            ..done()
        });
        assert!(only.text.starts_with(NOTHING));
        assert!(!only.complete);

        // The record could not be brought up to date: nothing is said to
        // be left or not left, and the session is dealt with all the same.
        let unsaved = outcome(&Done {
            released: Err("writing the journal failed: the disk is full".to_owned()),
            session: Ok(true),
            ..done()
        });
        assert_eq!(
            unsaved.text,
            format!(
                "The programs were dealt with, but the record of changes could not be updated: \
                 writing the journal failed: the disk is full\n{LEFTOVER_SESSION}"
            )
        );
        assert!(!unsaved.complete);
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

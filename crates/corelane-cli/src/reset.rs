//! The `corelane reset` command.
//!
//! corelane writes down every change it makes to a program before making
//! it. `reset` reads that record and puts the old values back: the way out
//! when corelane was stopped without getting to clean up after itself.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use corelane_core::apply::{Release, Released};
use corelane_core::process::Property;

const NOTHING: &str = "Nothing to put back: corelane has no changes in place.\n";

/// What a reset came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// What to tell the user.
    pub(crate) text: String,
    /// Whether every change was dealt with. If not, the ones that were not
    /// are still on record, and another reset tries them again.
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

#[cfg(windows)]
pub(crate) use windows::run;

#[cfg(windows)]
mod windows {
    use std::path::Path;

    use corelane_core::apply::Applier;
    use corelane_core::datadir::{DataDir, DataDirError};
    use corelane_core::journal::{Journal, JournalError};
    use corelane_core::process::System;
    use corelane_core::watch::Watcher;

    use super::{Outcome, report};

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
        // Opening has set an unreadable record aside and started an empty
        // one. Going on would report that there is nothing to put back,
        // when the truth is that there is no telling.
        if let Some(problem) = problem {
            return Err(format!(
                "the record of corelane's changes could not be read ({problem}), so nothing \
                 could be put back. Whatever corelane had changed stays as it is until those \
                 programs are restarted. The record was moved to {}",
                dir.join("journal.damaged").display()
            ));
        }
        let releases = Applier::new(System, journal)
            .release_all()
            .map_err(|error| {
                format!(
                    "the programs were dealt with, but the record of changes could not be \
                     updated: {error}"
                )
            })?;
        Ok(report(&releases))
    }

    #[cfg(test)]
    mod tests {
        use std::path::PathBuf;
        use std::process::{Child, Command, Stdio};

        use corelane_core::apply::Applied;
        use corelane_core::process::{PriorityClass, Processes as _, Property, Value};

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
            let before = System.read(process, Property::Priority).unwrap();
            let changed = if before == Value::Priority(PriorityClass::Idle) {
                Value::Priority(PriorityClass::BelowNormal)
            } else {
                Value::Priority(PriorityClass::Idle)
            };

            // A corelane that changes the process and is gone without
            // putting anything back.
            let (journal, _) = Journal::open(&temp.0).unwrap();
            let mut applier = Applier::new(System, journal);
            assert_eq!(
                applier.apply(&[(process, changed.clone())]).unwrap(),
                [Ok(Applied::Changed)]
            );
            drop(applier);
            assert_eq!(System.read(process, Property::Priority), Ok(changed));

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
        fn a_record_that_cannot_be_read_is_a_failure_and_is_kept() {
            let temp = TempDir::new("damaged");
            std::fs::write(temp.0.join("journal"), "not a journal\n").unwrap();
            let error = run_in(&temp.0).unwrap_err();
            assert!(
                error.starts_with(
                    "the record of corelane's changes could not be read (line 1: the journal \
                     does not start with corelane-journal), so nothing could be put back."
                ),
                "{error}"
            );
            assert!(error.ends_with("journal.damaged"), "{error}");
            assert_eq!(
                std::fs::read_to_string(temp.0.join("journal.damaged")).unwrap(),
                "not a journal\n"
            );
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

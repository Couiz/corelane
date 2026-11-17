//! The `corelane run` command.
//!
//! The engine does the work. What is here says what it did, one line for
//! each thing worth knowing.

use corelane_core::apply::{Applied, ApplyError, Release, Released};
use corelane_core::engine::{Notice, Source};
use corelane_core::process::{ProcessError, ProcessKey, Property, Value};
use corelane_core::topology::{LogicalProcessor, Topology};

use crate::topology::cpu_list;

/// What a process is called in a line: the file name of its executable and
/// its id, or its id alone when the executable is not known.
fn program(process: ProcessKey, image: Option<&str>) -> String {
    let name = image
        .and_then(|image| image.rsplit(['\\', '/']).next())
        .filter(|name| !name.is_empty());
    match name {
        Some(name) => format!("{name} ({})", process.pid),
        None => process.to_string(),
    }
}

fn property(property: Property) -> &'static str {
    match property {
        Property::CpuSets => "cores",
        Property::Priority => "priority",
    }
}

/// A value as people know it: the processors by the numbers Task Manager
/// shows, the priority by its name.
fn value(value: &Value, topology: &Topology) -> String {
    match value {
        Value::Priority(class) => format!("priority {}", class.as_str()),
        Value::CpuSets(ids) if ids.ids().is_empty() => "any CPU".to_owned(),
        Value::CpuSets(ids) => {
            let mut processors: Vec<&LogicalProcessor> = topology
                .processors()
                .iter()
                .filter(|processor| ids.ids().contains(&processor.id.0))
                .collect();
            if processors.len() != ids.ids().len() {
                // Sets this processor does not have: nothing to translate.
                let ids: Vec<String> = ids.ids().iter().map(u32::to_string).collect();
                return format!("CPU Sets {}", ids.join(","));
            }
            processors.sort_by_key(|processor| (processor.group, processor.index));
            format!("CPUs {}", cpu_list(&processors, topology.is_multi_group()))
        }
    }
}

fn source(source: Source) -> String {
    match source {
        Source::Rule { line } => format!("rule on line {line}"),
        Source::Game { line } => format!("started by a game, rule on line {line}"),
        Source::Background => "background".to_owned(),
    }
}

/// What came of putting a value back, if it is worth a line.
fn release(release: &Release, who: &str, left_by_earlier_run: bool) -> Option<String> {
    let what = property(release.property);
    let earlier = if left_by_earlier_run {
        " from an earlier run"
    } else {
        ""
    };
    match release.outcome {
        Ok(Released::Restored) => Some(format!("{who}: {what}{earlier} put back")),
        Ok(Released::Foreign) => Some(format!(
            "{who}: {what}{earlier} left as something else has set it since"
        )),
        // It took what it had with it.
        Ok(Released::Gone) => None,
        Err(error) => Some(format!(
            "{who}: could not put back the {what}{earlier}: {error}"
        )),
    }
}

/// What the engine did, as a line for the user; `None` for what is not
/// worth one.
pub(crate) fn notice(notice: &Notice, topology: &Topology) -> Option<String> {
    match notice {
        Notice::Recovered(recovered) => release(recovered, &program(recovered.process, None), true),
        Notice::Placed {
            process,
            image,
            source: why,
            value: what,
            outcome,
        } => {
            let who = program(*process, image.as_deref());
            let what = value(what, topology);
            match outcome {
                Ok(Applied::Changed) => Some(format!("{who}: {what} ({})", source(*why))),
                // Nothing changed: it had the value already, or it exited
                // before it could be placed.
                Ok(Applied::Kept | Applied::AlreadySet)
                | Err(ApplyError::Process(ProcessError::Gone)) => None,
                Err(error) => Some(format!(
                    "{who}: could not set {what} ({}): {error}",
                    source(*why)
                )),
            }
        }
        Notice::Released {
            release: released,
            image,
        } => release(
            released,
            &program(released.process, image.as_deref()),
            false,
        ),
        Notice::BackgroundOn => Some("[background] applies from now on".to_owned()),
        Notice::BackgroundOff => Some("[background] no longer applies".to_owned()),
    }
}

#[cfg(windows)]
pub(crate) use windows::serve;

#[cfg(windows)]
mod windows {
    use std::time::Duration;

    use corelane_core::config::Config;
    use corelane_core::datadir::DataDirError;
    use corelane_core::run::{self, Inbox, Report, RunError};
    use corelane_core::topology::Topology;

    use corelane_core::output::Lines;

    use super::notice;

    /// How long the last lines are waited for when everything is over.
    const LAST_WORDS: Duration = Duration::from_secs(2);

    /// A report as a line for the user; `None` for what is not worth one.
    fn line(report: &Report, topology: &Topology) -> Option<String> {
        match report {
            Report::DamagedJournal(problem) => Some(format!(
                "warning: the record of an earlier run could not be read ({problem}) and was \
                 set aside; what it listed cannot be put back, and stays as it is until those \
                 programs are restarted"
            )),
            Report::Ready { processes } => Some(format!(
                "corelane is running and has looked at {processes} processes. Press Ctrl+C to \
                 stop."
            )),
            Report::LostReports => Some(
                "Windows dropped reports of programs starting or exiting; looking at every \
                 process again"
                    .to_owned(),
            ),
            Report::Paused => Some("paused: everything is put back".to_owned()),
            Report::Resumed => Some("going on: looking at every process".to_owned()),
            Report::Reloaded => Some("the configuration was read again".to_owned()),
            Report::Notice(what) => notice(what, topology),
        }
    }

    /// Places programs as `config` says until Ctrl+C, saying what happens
    /// on standard output and what went wrong on standard error. Returns
    /// whether all went well.
    pub(crate) fn serve(config: Config, topology: &Topology) -> bool {
        match serve_until_stopped(config, topology) {
            Ok(()) => true,
            Err(message) => {
                // By now everything is put back, and a reader that is
                // stuck must not keep the program from ending: this is not
                // waited for either.
                if let Ok(mut errors) = Lines::to(std::io::stderr()) {
                    errors.say(format!("error: {message}"));
                    let _ = errors.finish(LAST_WORDS);
                }
                false
            }
        }
    }

    fn serve_until_stopped(config: Config, topology: &Topology) -> Result<(), String> {
        let inbox = Inbox::new();
        run::stop_on_break(inbox.remote())
            .map_err(|error| format!("could not listen for Ctrl+C: {error}"))?;
        let mut lines = Lines::to(std::io::stdout())
            .map_err(|error| format!("could not start writing output: {error}"))?;
        let served = run::serve(config, &inbox, |report| {
            if let Some(line) = line(&report, topology) {
                lines.say(line);
            }
        });
        if served.is_ok() {
            lines.say("corelane has stopped.".to_owned());
        }
        // Everything is put back by now. A reader that is stuck does not
        // keep the program from ending.
        let _ = lines.finish(LAST_WORDS);
        match served {
            Ok(()) => Ok(()),
            Err(RunError::DataDir(DataDirError::NeedsAdministrator)) => {
                Err("run needs administrator rights; start it from an elevated terminal".to_owned())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    #[cfg(test)]
    mod tests {
        use corelane_core::engine::Notice;
        use corelane_core::journal::{FormatError, FormatErrorKind};

        use super::*;

        fn this_machine() -> Topology {
            corelane_core::topology::detect().unwrap()
        }

        #[test]
        fn every_report_that_matters_has_a_line() {
            let topology = this_machine();
            assert_eq!(
                line(&Report::Ready { processes: 312 }, &topology).unwrap(),
                "corelane is running and has looked at 312 processes. Press Ctrl+C to stop."
            );
            let damaged = Report::DamagedJournal(FormatError {
                line: 3,
                kind: FormatErrorKind::Duplicate,
            });
            assert!(
                line(&damaged, &topology).unwrap().starts_with(
                    "warning: the record of an earlier run could not be read (line 3:"
                )
            );
            assert!(line(&Report::LostReports, &topology).is_some());
            assert_eq!(
                line(&Report::Notice(Notice::BackgroundOff), &topology).unwrap(),
                "[background] no longer applies"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use corelane_core::process::PriorityClass;

    use super::*;

    /// Sixteen cores with two logical processors each, the second half of
    /// them without the large cache: CPUs 0-15 are `cache`.
    fn topology() -> Topology {
        Topology::from_dump(include_str!(
            "../../corelane-core/fixtures/topology/amd-ryzen-9-9950x3d.txt"
        ))
        .unwrap()
    }

    fn process(pid: u32) -> ProcessKey {
        ProcessKey { pid, created: 1 }
    }

    /// The CPU Sets of the processors numbered `from` to `to`.
    fn cpus(topology: &Topology, from: u8, to: u8) -> Value {
        Value::cpu_sets(
            topology
                .processors()
                .iter()
                .filter(|processor| (from..=to).contains(&processor.index))
                .map(|processor| processor.id.0),
        )
    }

    fn placed(
        topology: &Topology,
        image: Option<&str>,
        source: Source,
        value: Value,
        outcome: Result<Applied, ApplyError>,
    ) -> Option<String> {
        notice(
            &Notice::Placed {
                process: process(1234),
                image: image.map(Arc::from),
                source,
                value,
                outcome,
            },
            topology,
        )
    }

    #[test]
    fn a_placement_names_the_program_the_processors_and_the_reason() {
        let topology = topology();
        assert_eq!(
            placed(
                &topology,
                Some(r"C:\Games\Shooter\game.exe"),
                Source::Rule { line: 12 },
                cpus(&topology, 0, 15),
                Ok(Applied::Changed)
            )
            .unwrap(),
            "game.exe (1234): CPUs 0-15 (rule on line 12)"
        );
        assert_eq!(
            placed(
                &topology,
                Some("D:/Games/helper.exe"),
                Source::Game { line: 12 },
                Value::Priority(PriorityClass::AboveNormal),
                Ok(Applied::Changed)
            )
            .unwrap(),
            "helper.exe (1234): priority above-normal (started by a game, rule on line 12)"
        );
        assert_eq!(
            placed(
                &topology,
                None,
                Source::Background,
                cpus(&topology, 16, 31),
                Ok(Applied::Changed)
            )
            .unwrap(),
            "process 1234: CPUs 16-31 (background)"
        );
    }

    #[test]
    fn a_placement_that_changed_nothing_has_no_line() {
        let topology = topology();
        for outcome in [
            Ok(Applied::Kept),
            Ok(Applied::AlreadySet),
            Err(ApplyError::Process(ProcessError::Gone)),
        ] {
            assert_eq!(
                placed(
                    &topology,
                    Some("game.exe"),
                    Source::Background,
                    cpus(&topology, 0, 3),
                    outcome
                ),
                None,
                "{outcome:?}"
            );
        }
    }

    #[test]
    fn a_placement_that_failed_says_why() {
        let topology = topology();
        assert_eq!(
            placed(
                &topology,
                Some("game.exe"),
                Source::Rule { line: 3 },
                cpus(&topology, 0, 3),
                Err(ApplyError::Process(ProcessError::Denied))
            )
            .unwrap(),
            "game.exe (1234): could not set CPUs 0-3 (rule on line 3): Windows denied access to \
             the process"
        );
    }

    #[test]
    fn values_are_written_the_way_people_know_them() {
        let topology = topology();
        assert_eq!(value(&Value::cpu_sets([]), &topology), "any CPU");
        assert_eq!(value(&cpus(&topology, 2, 2), &topology), "CPUs 2");
        // Sets this processor does not have stay what they are.
        assert_eq!(value(&Value::cpu_sets([7, 5]), &topology), "CPU Sets 5,7");
        assert_eq!(
            value(&Value::Priority(PriorityClass::Idle), &topology),
            "priority idle"
        );
    }

    #[test]
    fn putting_back_says_what_came_of_it() {
        let topology = topology();
        let released = |outcome| {
            notice(
                &Notice::Released {
                    release: Release {
                        process: process(77),
                        property: Property::CpuSets,
                        outcome,
                    },
                    image: Some(Arc::from(r"C:\Apps\browser.exe")),
                },
                &topology,
            )
        };
        assert_eq!(
            released(Ok(Released::Restored)).unwrap(),
            "browser.exe (77): cores put back"
        );
        assert_eq!(
            released(Ok(Released::Foreign)).unwrap(),
            "browser.exe (77): cores left as something else has set it since"
        );
        assert_eq!(released(Ok(Released::Gone)), None);
        assert_eq!(
            released(Err(ProcessError::Denied)).unwrap(),
            "browser.exe (77): could not put back the cores: Windows denied access to the process"
        );
    }

    #[test]
    fn what_an_earlier_run_left_is_named_as_such() {
        let topology = topology();
        let recovered = Notice::Recovered(Release {
            process: process(77),
            property: Property::Priority,
            outcome: Ok(Released::Restored),
        });
        assert_eq!(
            notice(&recovered, &topology).unwrap(),
            "process 77: priority from an earlier run put back"
        );
    }

    #[test]
    fn the_background_switching_has_a_line() {
        let topology = topology();
        assert_eq!(
            notice(&Notice::BackgroundOn, &topology).unwrap(),
            "[background] applies from now on"
        );
    }
}

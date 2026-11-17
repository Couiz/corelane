//! What corelane did, in words: one line for each thing worth knowing.
//!
//! Whoever runs the engine gets [`Notice`]s from it. Here they become the
//! lines a person reads, on a console or in a log, with processors written
//! by the numbers Task Manager shows.

use std::fmt::Write as _;
use std::path::Path;

use crate::apply::{Applied, ApplyError, Release, Released};
use crate::config::{ConfigError, ConfigErrorKind, ReadError};
use crate::engine::{Notice, Source};
use crate::process::{ProcessError, ProcessKey, Property, Value};
use crate::topology::{LogicalProcessor, Topology};

/// Writes processor numbers compactly, for example `0-3,8,10`.
///
/// The numbers are the ones Task Manager shows. With more than one processor
/// group each group's processors are prefixed with it, for example
/// `g0:0-63 g1:0-15`.
#[must_use]
pub fn cpu_list(processors: &[&LogicalProcessor], multi_group: bool) -> String {
    let mut out = String::new();
    let mut previous_group = None;
    let mut rest = processors;
    while let Some(first) = rest.first() {
        // Longest run of consecutive processors in the same group. It
        // includes `first` itself, so it is never empty.
        let run = rest
            .iter()
            .zip(first.index..=u8::MAX)
            .take_while(|(p, index)| p.group == first.group && p.index == *index)
            .count();
        let last = rest[run - 1];

        if multi_group && previous_group != Some(first.group) {
            if previous_group.is_some() {
                out.push(' ');
            }
            let _ = write!(out, "g{}:", first.group);
        } else if previous_group.is_some() {
            out.push(',');
        }
        previous_group = Some(first.group);

        let _ = match run {
            1 => write!(out, "{}", first.index),
            _ => write!(out, "{}-{}", first.index, last.index),
        };
        rest = &rest[run..];
    }
    out
}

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

/// What was seen of a process that corelane has on record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sighting<'a> {
    /// It is running; its executable, if that could be read.
    Running(Option<&'a str>),
    /// No process was seen that is the one on record: it has exited, or
    /// could not be looked at.
    NotSeen,
}

/// What corelane has on record about a process, as a line: the program,
/// the cores or the priority corelane gave it, and what it had begun to
/// give it instead, if the record says so.
#[must_use]
pub fn on_record(
    process: ProcessKey,
    seen: Sighting<'_>,
    change: &crate::journal::Change,
    topology: &Topology,
) -> String {
    let mut line = match seen {
        Sighting::Running(image) => program(process, image),
        Sighting::NotSeen => format!("{process} (not seen running)"),
    };
    let _ = write!(line, ": {}", value(&change.applied, topology));
    if let Some(pending) = &change.pending {
        let _ = write!(
            line,
            ", with a change to {} begun",
            value(pending, topology)
        );
    }
    line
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
#[must_use]
pub fn notice(notice: &Notice, topology: &Topology) -> Option<String> {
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

/// What happened while serving, as a line for the user; `None` for what is
/// not worth one.
#[cfg(windows)]
#[must_use]
pub fn report(report: &crate::run::Report, topology: &Topology) -> Option<String> {
    use crate::run::Report;

    match report {
        Report::DamagedJournal(problem) => Some(format!(
            "warning: the record of an earlier run could not be read ({problem}) and was set \
             aside; what it listed cannot be put back, and stays as it is until those programs \
             are restarted"
        )),
        Report::Ready { processes } => Some(format!(
            "corelane is running and has looked at {processes} processes."
        )),
        Report::LostReports => Some(
            "Windows dropped reports of programs starting or exiting; looking at every process \
             again"
                .to_owned(),
        ),
        Report::Paused => Some("paused: everything is put back".to_owned()),
        Report::Resumed => Some("going on: looking at every process".to_owned()),
        Report::Reloaded => Some("the configuration was read again".to_owned()),
        Report::Notice(what) => notice(what, topology),
    }
}

/// Says why a configuration file could not be read.
#[must_use]
pub fn unreadable(path: &Path, error: &ReadError) -> String {
    let name = path.display();
    match error {
        ReadError::NotFound | ReadError::Io(_) => format!("cannot read {name}: {error}"),
        // These begin with "it is".
        ReadError::NotAFile | ReadError::Protected | ReadError::TooLarge | ReadError::NotText => {
            let what = error.to_string();
            format!("{name} {}", what.strip_prefix("it ").unwrap_or(&what))
        }
    }
}

/// Lists the problems of a file that is not a valid configuration.
#[must_use]
pub fn problems(name: &str, errors: &[ConfigError]) -> String {
    let mut out = String::new();
    for error in errors {
        let _ = writeln!(out, "{name}: {error}");
    }
    let _ = writeln!(
        out,
        "{} found; nothing in this file would be applied",
        match total(errors) {
            1 => "1 problem".to_owned(),
            count => format!("{count} problems"),
        }
    );
    out
}

/// How many problems a file has, counting the ones that were left out of the
/// list because there were too many.
fn total(errors: &[ConfigError]) -> usize {
    errors
        .iter()
        .map(|error| match error.kind {
            ConfigErrorKind::More(left_out) => left_out,
            _ => 1,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::config::Config;
    use crate::process::PriorityClass;
    use crate::topology::testing::CAPTURED_RYZEN_9950X3D;

    use super::*;

    /// Sixteen cores with two logical processors each, the second half of
    /// them without the large cache: CPUs 0-15 are `cache`.
    fn topology() -> Topology {
        Topology::from_dump(CAPTURED_RYZEN_9950X3D).unwrap()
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

    #[cfg(windows)]
    #[test]
    fn every_report_that_matters_has_a_line() {
        use crate::journal::{FormatError, FormatErrorKind};
        use crate::run::Report;

        let topology = topology();
        assert_eq!(
            report(&Report::Ready { processes: 312 }, &topology).unwrap(),
            "corelane is running and has looked at 312 processes."
        );
        let damaged = Report::DamagedJournal(FormatError {
            line: 3,
            kind: FormatErrorKind::Duplicate,
        });
        assert!(
            report(&damaged, &topology)
                .unwrap()
                .starts_with("warning: the record of an earlier run could not be read (line 3:")
        );
        assert!(report(&Report::LostReports, &topology).is_some());
        assert_eq!(
            report(&Report::Paused, &topology).unwrap(),
            "paused: everything is put back"
        );
        assert_eq!(
            report(&Report::Resumed, &topology).unwrap(),
            "going on: looking at every process"
        );
        assert_eq!(
            report(&Report::Reloaded, &topology).unwrap(),
            "the configuration was read again"
        );
        assert_eq!(
            report(&Report::Notice(Notice::BackgroundOff), &topology).unwrap(),
            "[background] no longer applies"
        );
    }

    #[test]
    fn lists_every_problem_with_its_position() {
        let errors = Config::parse("rules = 1\n[[rule]]\nname = 'a.exe'\n").unwrap_err();
        assert_eq!(
            problems("my.toml", &errors),
            "my.toml: line 1, column 1: unknown key 'rules' in the top of the file; expected \
             schema, rule, background or hotkeys\n\
             my.toml: line 2, column 1: [[rule]] needs 'cores'\n\
             2 problems found; nothing in this file would be applied\n"
        );
        assert!(problems("my.toml", &errors[..1]).contains("1 problem found"));
    }

    #[test]
    fn counts_the_problems_that_were_too_many_to_list() {
        let mut text = String::new();
        for n in 0..250 {
            let _ = writeln!(text, "x{n} = 0");
        }
        let errors = Config::parse(&text).unwrap_err();
        let listed = problems("my.toml", &errors);
        assert_eq!(listed.lines().count(), 102);
        assert!(listed.contains("my.toml: line 101, column 1: 150 more problems are not listed\n"));
        assert!(listed.ends_with("250 problems found; nothing in this file would be applied\n"));
    }

    /// Reads a configuration file, giving up once it is larger than any
    /// configuration may be.
    fn read(path: &Path) -> Result<String, String> {
        crate::config::read(path).map_err(|error| unreadable(path, &error))
    }

    #[test]
    fn reads_only_files_that_can_be_configurations() {
        let folder = std::env::temp_dir().join(format!("corelane-text-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();

        let good = folder.join("good.toml");
        std::fs::write(&good, "schema = 1\n").unwrap();
        assert_eq!(read(&good), Ok("schema = 1\n".to_owned()));

        let binary = folder.join("binary.toml");
        std::fs::write(&binary, [0xff, 0xfe, b's', 0]).unwrap();
        assert!(read(&binary).unwrap_err().ends_with("save it as UTF-8"));

        let huge = folder.join("huge.toml");
        std::fs::write(&huge, vec![b'#'; crate::config::MAX_CONFIG_BYTES + 1]).unwrap();
        assert!(read(&huge).unwrap_err().contains("is larger than 1024 KiB"));

        assert!(
            read(&folder.join("missing.toml"))
                .unwrap_err()
                .ends_with("missing.toml: there is no such file")
        );
        // A folder is not a file; how that shows differs between systems.
        let not_a_file = read(&folder).unwrap_err();
        assert!(
            not_a_file.starts_with("cannot read")
                || not_a_file.ends_with("is not an ordinary file"),
            "{not_a_file}"
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn what_is_on_record_about_a_process_is_a_line_of_its_own() {
        use crate::journal::Change;

        let topology = topology();
        let cores = Change::new(Value::cpu_sets([]), cpus(&topology, 2, 15));
        let running = Sighting::Running(Some(r"C:\Games\game.exe"));
        assert_eq!(
            on_record(process(1234), running, &cores, &topology),
            "game.exe (1234): CPUs 2-15"
        );
        // Running, but its executable could not be read.
        assert_eq!(
            on_record(process(1234), Sighting::Running(None), &cores, &topology),
            format!("{}: CPUs 2-15", process(1234))
        );
        // A process that was not seen is said not to have been, which is
        // not to say that it has exited.
        assert_eq!(
            on_record(process(1234), Sighting::NotSeen, &cores, &topology),
            format!("{} (not seen running): CPUs 2-15", process(1234))
        );
        // A change that the record says was begun.
        let replacing = Change {
            pending: Some(Value::Priority(PriorityClass::Normal)),
            ..Change::new(
                Value::Priority(PriorityClass::Normal),
                Value::Priority(PriorityClass::AboveNormal),
            )
        };
        assert_eq!(
            on_record(
                process(1234),
                Sighting::Running(Some("game.exe")),
                &replacing,
                &topology
            ),
            "game.exe (1234): priority above-normal, with a change to priority normal begun"
        );
    }

    #[test]
    fn cpu_lists_collapse_runs() {
        let dump = "\
corelane-topology 1
cpu 1 0 0 0 0 - -
cpu 2 0 1 1 0 - -
cpu 3 0 2 2 0 - -
cpu 4 0 5 5 0 - -
cpu 5 0 7 7 0 - -
cpu 6 0 8 8 0 - -
cpu 7 0 63 63 0 - -
";
        let topology = Topology::from_dump(dump).unwrap();
        let all: Vec<_> = topology.processors().iter().collect();
        assert_eq!(cpu_list(&all, false), "0-2,5,7-8,63");
        assert_eq!(cpu_list(&all, true), "g0:0-2,5,7-8,63");
        assert_eq!(cpu_list(&[], false), "");
    }
}

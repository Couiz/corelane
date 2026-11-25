//! The `corelane doctor` command.
//!
//! It looks for what keeps corelane from doing its work, on this machine
//! and in what corelane itself has left on it, and says what to do about
//! each thing it finds. Like `status` it only looks, and what it could not
//! find out it says it could not: it gives no advice about that.

use std::fmt::Write as _;

use crate::status::{self, Configured, Programs, Remedy, Seen, Unread};

/// What a processor has for corelane to tell apart.
#[derive(Debug)]
pub(crate) struct Processor {
    /// What it is called; empty if Windows gives it no name.
    pub(crate) name: String,
    /// The CPUs of `cache` and of `freq`, if its cores differ in cache.
    pub(crate) cache: Option<(String, String)>,
    /// The CPUs of `p-cores` and of `e-cores`, if its cores differ in
    /// efficiency class.
    pub(crate) hybrid: Option<(String, String)>,
}

/// Whether Game Mode is on for the account this runs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GameMode {
    On,
    Off,
    /// The account has no setting of its own, which leaves it on.
    Unset,
}

/// How AMD's service for processors with 3D V-Cache stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Optimizer {
    Running,
    Stopped,
    Absent,
}

/// What was found on this machine.
#[derive(Debug)]
pub(crate) struct Found {
    /// What `status` finds.
    pub(crate) seen: Seen,
    /// The processor, or why it could not be read.
    pub(crate) processor: Result<Processor, String>,
    /// The lines of a valid configuration that name only cores this
    /// processor does not have. Empty when either is not known.
    pub(crate) inactive: Vec<usize>,
    /// Game Mode, or why it could not be told.
    pub(crate) game_mode: Result<GameMode, String>,
    /// AMD's service, or why it could not be told.
    pub(crate) optimizer: Result<Optimizer, String>,
    /// The CPUs that were parked when Windows was asked, `None` if none
    /// was; or why it could not be told.
    pub(crate) parked: Result<Option<String>, String>,
}

/// What `doctor` says, and how much of it needs putting right.
#[derive(Debug)]
pub(crate) struct Report {
    pub(crate) text: String,
    pub(crate) problems: usize,
}

/// `1 setting`, `2 settings`.
fn settings(count: usize) -> String {
    match count {
        1 => "1 setting".to_owned(),
        count => format!("{count} settings"),
    }
}

/// What is said about the processor.
fn processor(found: &Found) -> String {
    let processor = match &found.processor {
        Ok(processor) => processor,
        Err(why) => return format!("Processor: it could not be read ({why})."),
    };
    let name = match processor.name.as_str() {
        "" => "it has no name",
        name => name,
    };
    let mut line = format!("Processor: {name}.");
    if let Some((cache, freq)) = &processor.cache {
        let _ = write!(line, " `cache` is CPUs {cache}, `freq` is CPUs {freq}.");
    }
    if let Some((fast, slow)) = &processor.hybrid {
        let _ = write!(line, " `p-cores` is CPUs {fast}, `e-cores` is CPUs {slow}.");
    }
    if processor.cache.is_none() && processor.hybrid.is_none() {
        line.push_str(" Its cores all have the same cache and the same efficiency class.");
    }
    line
}

/// The service AMD installs for processors with 3D V-Cache, by its name.
const OPTIMIZER: &str = "AMD 3D V-Cache Performance Optimizer";

/// What is said about what parks cores.
fn parking(found: &Found) -> String {
    let mut out = String::new();
    out.push_str(match &found.game_mode {
        Ok(GameMode::On) => "Game Mode is on for the account this runs as.\n",
        Ok(GameMode::Off) => "Game Mode is off for the account this runs as.\n",
        Ok(GameMode::Unset) => {
            "Game Mode has no setting of its own for the account this runs as, and Windows \
             has it on by default.\n"
        }
        Err(_) => "",
    });
    if let Err(why) = &found.game_mode {
        let _ = writeln!(out, "Whether Game Mode is on could not be told ({why}).");
    }
    match &found.optimizer {
        Ok(Optimizer::Running) => {
            let _ = writeln!(out, "{OPTIMIZER} is running.");
        }
        Ok(Optimizer::Stopped) => {
            let _ = writeln!(out, "{OPTIMIZER} is installed, and not running.");
        }
        Ok(Optimizer::Absent) => {
            let _ = writeln!(out, "{OPTIMIZER} is not installed.");
        }
        Err(why) => {
            let _ = writeln!(
                out,
                "Whether {OPTIMIZER} is running could not be told ({why})."
            );
        }
    }
    match &found.parked {
        Ok(None) => out.push_str("No CPUs were parked when Windows was asked.\n"),
        Ok(Some(cpus)) => {
            let _ = writeln!(
                out,
                "CPUs {cpus} were parked when Windows was asked: it keeps work off them \
                 while it can."
            );
        }
        Err(why) => {
            let _ = writeln!(out, "Which CPUs are parked could not be told ({why}).");
        }
    }
    out
}

/// What is said about what corelane has on record.
fn record(seen: &Seen) -> String {
    match &seen.on_record {
        None => "What corelane has on record as changed and not put back can only be told \
                 from an elevated terminal."
            .to_owned(),
        Some(Err(unread)) => format!(
            "What corelane has on record as changed and not put back could not be read: {}",
            unread.why()
        ),
        // A record nobody could read is no clean slate, and what a later
        // one lists is not all there may be.
        Some(Ok(lines)) if lines.is_empty() && seen.set_aside.is_some() => {
            "What corelane has on record as changed and not put back is not known: an earlier \
             record could not be read and was set aside."
                .to_owned()
        }
        Some(Ok(lines)) if lines.is_empty() => {
            "Nothing is on record as changed by corelane and not put back.".to_owned()
        }
        Some(Ok(lines)) => format!(
            "On record as changed by corelane and not put back: {}, which `corelane status` \
             lists.{}",
            settings(lines.len()),
            if seen.set_aside.is_some() {
                " That may not be all: an earlier record could not be read and was set aside."
            } else {
                ""
            }
        ),
    }
}

/// What needs putting right, each with what to do about it.
fn problems(found: &Found) -> Vec<String> {
    let seen = &found.seen;
    let mut problems = Vec::new();
    if found.processor.is_err() {
        problems.push(
            "The processor could not be read, and corelane places nothing on one it cannot \
             read."
                .to_owned(),
        );
    }
    match &seen.configuration {
        // The file corelane takes when it is not given one. What a
        // corelane that runs was started with is another matter.
        Configured::Nowhere(_) | Configured::Unreadable(_) => problems.push(
            "The configuration where corelane looks for one could not be read, and corelane \
             does not start with one it cannot read."
                .to_owned(),
        ),
        Configured::Invalid(_) => problems.push(
            "The configuration where corelane looks for one has problems, and corelane does \
             not start with it: `corelane validate` lists them."
                .to_owned(),
        ),
        Configured::Missing(_) | Configured::Valid(..) => {}
    }
    // A corelane that starts goes through everything in its data
    // directory, and refuses all of it for one file others can change or
    // read.
    let remedies: Vec<&Remedy> = [
        seen.on_record.as_ref().and_then(|read| read.as_ref().err()),
        seen.lately.as_ref().err(),
    ]
    .into_iter()
    .flatten()
    .filter_map(Unread::remedy)
    .collect();
    if let Some(first) = remedies.first() {
        // What others were able to change is not made good by keeping
        // them from reading something else.
        let remedy = remedies
            .iter()
            .find(|remedy| ***remedy == Remedy::Delete)
            .unwrap_or(first);
        problems.push(match remedy {
            Remedy::Delete => "corelane does not use a data directory that is not protected \
                               the way it leaves one, and does not start while that is in its \
                               place: deleting it from an elevated terminal lets corelane make \
                               a new one."
                .to_owned(),
            // Deleting it would cost the log, and a record of changes not
            // yet put back, for nothing.
            Remedy::TakeEntryAway(directory) => format!(
                "corelane does not use a data directory that someone other than Administrators \
                 and SYSTEM can read, and does not start while that is so. Nothing in it needs \
                 deleting: from an elevated terminal, `icacls \"{directory}\"` shows who the \
                 entry is for, and `icacls \"{directory}\" /remove:g <who> /T` takes it away, \
                 from the files in it too.",
                directory = directory.display()
            ),
        });
        // Nor does `corelane reset` use it.
        return problems;
    }
    if let Some(file) = &seen.set_aside {
        problems.push(format!(
            "An earlier record of corelane's changes could not be read and was set aside as \
             {}, so there is no telling what is left to put back. For as long as that file is \
             there, `corelane reset` says so and `corelane uninstall` keeps corelane's files. {}",
            file.display(),
            corelane_core::text::SETTLING_A_RECORD_SET_ASIDE
        ));
    }
    match &seen.on_record {
        Some(Ok(lines)) if !lines.is_empty() => {
            // Whoever runs puts them back when it stops. With nobody
            // running, nobody will.
            let nobody =
                seen.unlisted.is_none() && seen.trays.is_empty() && seen.terminals.is_empty();
            if nobody {
                problems.push(format!(
                    "{} on record as changed and not put back, and no corelane was seen \
                     running that would put {} back: `corelane reset` does, from an elevated \
                     terminal.",
                    match lines.len() {
                        1 => "1 setting is".to_owned(),
                        count => format!("{count} settings are"),
                    },
                    if lines.len() == 1 { "it" } else { "them" },
                ));
            }
        }
        Some(Err(Unread::Damaged(_))) => problems.push(
            "What corelane has on record makes no sense, so nothing can be put back from it. \
             The next corelane to start, or `corelane reset`, sets the record aside as \
             `journal.damaged` and says so."
                .to_owned(),
        ),
        // Not read is not known: there is nothing to put right in that.
        _ => {}
    }
    problems
}

/// What is worth knowing, each with what to do about it.
fn notes(found: &Found) -> Vec<String> {
    let seen = &found.seen;
    let mut notes = Vec::new();
    if matches!(seen.configuration, Configured::Missing(_)) {
        notes.push(
            "There is no configuration where corelane looks for one when it is not given a \
             file: `corelane init` creates one there to start from. What a corelane that is \
             running was started with is not known here."
                .to_owned(),
        );
    }
    if !found.inactive.is_empty() {
        let lines: Vec<String> = found.inactive.iter().map(ToString::to_string).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let (which, they) = match lines.len() {
            1 => ("Line", "names"),
            _ => ("Lines", "name"),
        };
        notes.push(format!(
            "{which} {} of the configuration {they} only cores this processor does not have, \
             so nothing is done about {}: `corelane validate` shows why.",
            status::listed(&lines),
            if lines.len() == 1 { "it" } else { "them" },
        ));
    }
    // Game Mode by itself parks nothing. It is the two together that do.
    let game_mode = matches!(found.game_mode, Ok(GameMode::On | GameMode::Unset));
    if game_mode && matches!(found.optimizer, Ok(Optimizer::Running)) {
        notes.push(
            "Game Mode is on and AMD 3D V-Cache Performance Optimizer is running. Together \
             they are made to park the cores with less cache while a game runs, which is what \
             corelane does away with: what corelane places on those cores may not get to run \
             there. Game Mode is switched off in Settings, under Gaming."
                .to_owned(),
        );
    }
    if let Some(rivals) = status::rivals(seen) {
        notes.push(rivals);
    }
    let half = matches!(
        (seen.programs, seen.task),
        (Some(Programs::Part), _)
            | (Some(Programs::All), Some(false))
            | (Some(Programs::Missing), Some(true))
    );
    if half {
        notes.push(
            "Only part of what `corelane install` puts in place is there. Running it again \
             puts the rest there, and `corelane uninstall` removes what is there."
                .to_owned(),
        );
    }
    notes
}

/// Says what was found and what to do about it, for a person.
pub(crate) fn report(found: &Found) -> Report {
    let seen = &found.seen;
    let mut out = String::new();
    let _ = writeln!(out, "{}", processor(found));
    let _ = writeln!(out, "Configuration: {}", seen.configuration.sentence());
    out.push_str(&status::running(seen));
    let _ = writeln!(out, "{}", status::installation(seen));
    out.push_str(&parking(found));
    let _ = writeln!(out, "{}", record(seen));
    if let Err(unread) = &seen.lately {
        let _ = writeln!(out, "Its log could not be read: {}", unread.why());
    }

    let problems = problems(found);
    let notes = notes(found);
    if problems.is_empty() && notes.is_empty() {
        out.push_str("\nNothing was found that needs doing.\n");
    }
    for (title, items) in [("To put right:", &problems), ("Worth knowing:", &notes)] {
        if items.is_empty() {
            continue;
        }
        let _ = write!(out, "\n{title}\n\n");
        for item in items {
            let _ = writeln!(out, "  - {item}");
        }
    }
    Report {
        text: corelane_core::text::plain_lines(&out),
        problems: problems.len(),
    }
}

#[cfg(windows)]
pub(crate) use windows::look;

#[cfg(windows)]
mod windows {
    use corelane_core::config::Placement;
    use corelane_core::machine;
    use corelane_core::text::cpu_list;
    use corelane_core::topology::{self, Group, LogicalProcessor, Topology};

    use super::{Found, GameMode, Optimizer, Processor};
    use crate::status::{self, Configured};

    /// Looks at this machine. Nothing is changed and nothing is held.
    pub(crate) fn look() -> Found {
        let seen = status::look();
        let topology = topology::detect();
        let inactive = match (&seen.configuration, &topology) {
            (Configured::Valid(_, config), Ok(topology)) => {
                let plan = config.resolve(topology);
                let does_nothing =
                    |placement: &Placement<'_>| matches!(placement, Placement::Inactive { .. });
                let rules = config.rules().iter().zip(&plan.rules);
                let mut lines: Vec<usize> = rules
                    .filter(|(_, placement)| does_nothing(placement))
                    .map(|(rule, _)| rule.line)
                    .collect();
                if let (Some(background), Some(placement)) = (config.background(), &plan.background)
                    && does_nothing(placement)
                {
                    lines.push(background.line);
                }
                lines
            }
            _ => Vec::new(),
        };
        let windows_error = |code: u32| format!("Windows error {code}");
        Found {
            inactive,
            game_mode: machine::game_mode()
                .map(|found| match found {
                    machine::GameMode::On => GameMode::On,
                    machine::GameMode::Off => GameMode::Off,
                    machine::GameMode::Unset => GameMode::Unset,
                })
                .map_err(windows_error),
            optimizer: machine::cache_optimizer()
                .map(|found| match found {
                    machine::Service::Running => Optimizer::Running,
                    machine::Service::Stopped => Optimizer::Stopped,
                    machine::Service::Absent => Optimizer::Absent,
                })
                .map_err(windows_error),
            parked: parked(topology.as_ref().ok()),
            processor: topology.as_ref().map(describe).map_err(ToString::to_string),
            seen,
        }
    }

    /// What `topology` has for corelane to tell apart.
    fn describe(topology: &Topology) -> Processor {
        let cpus = |group: Group| {
            let selection = topology.resolve(group.into()).ok()?;
            Some(cpu_list(selection.processors(), topology.is_multi_group()))
        };
        let pair = |one: Group, other: Group| Some((cpus(one)?, cpus(other)?));
        Processor {
            name: topology.name().to_owned(),
            cache: pair(Group::Cache, Group::Freq),
            hybrid: pair(Group::PCores, Group::ECores),
        }
    }

    /// The CPUs that are parked just now, as they are written everywhere
    /// else; `None` if none is.
    fn parked(topology: Option<&Topology>) -> Result<Option<String>, String> {
        let topology = topology.ok_or("the processor could not be read")?;
        let parked = topology::parked().map_err(|error| error.to_string())?;
        let parked: Vec<&LogicalProcessor> = topology
            .processors()
            .iter()
            .filter(|processor| parked.contains(&processor.id))
            .collect();
        Ok((!parked.is_empty()).then(|| cpu_list(&parked, topology.is_multi_group())))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use corelane_core::config::Config;

    use super::*;

    fn valid() -> Configured {
        Configured::Valid(
            "config.toml".to_owned(),
            Config::parse("[[rule]]\nname = \"a.exe\"\ncores = \"cache\"\n").unwrap(),
        )
    }

    /// A machine with nothing to say about: corelane installed and at
    /// work on a processor it was made for, looked at with administrator
    /// rights.
    fn found() -> Found {
        Found {
            seen: Seen {
                elevated: true,
                trays: vec![r"C:\Program Files\corelane\corelane-tray.exe".to_owned()],
                folder: Some(PathBuf::from(r"C:\Program Files\corelane")),
                programs: Some(Programs::All),
                task: Some(true),
                configuration: valid(),
                on_record: Some(Ok(vec!["game.exe (1234): CPUs 0-15".to_owned()])),
                ..Seen::default()
            },
            processor: Ok(Processor {
                name: "A Processor".to_owned(),
                cache: Some(("0-15".to_owned(), "16-31".to_owned())),
                hybrid: None,
            }),
            inactive: Vec::new(),
            game_mode: Ok(GameMode::Off),
            optimizer: Ok(Optimizer::Running),
            parked: Ok(None),
        }
    }

    /// The parts of a report after what was found: what needs putting
    /// right, and what is worth knowing.
    fn advice(found: &Found) -> (Vec<String>, Vec<String>) {
        (problems(found), notes(found))
    }

    #[test]
    fn a_machine_with_nothing_wrong() {
        let report = report(&found());
        assert_eq!(report.problems, 0);
        assert_eq!(
            report.text,
            "Processor: A Processor. `cache` is CPUs 0-15, `freq` is CPUs 16-31.\n\
             Configuration: config.toml is valid: 1 rule.\n\
             corelane-tray.exe, which puts corelane in the notification area, is running \
             (C:\\Program Files\\corelane\\corelane-tray.exe).\n\
             Its programs are in C:\\Program Files\\corelane. Windows has an entry for a task \
             named corelane.\n\
             Game Mode is off for the account this runs as.\n\
             AMD 3D V-Cache Performance Optimizer is running.\n\
             No CPUs were parked when Windows was asked.\n\
             On record as changed by corelane and not put back: 1 setting, which `corelane \
             status` lists.\n\
             \n\
             Nothing was found that needs doing.\n"
        );
    }

    #[test]
    fn what_needs_doing_comes_after_what_was_found() {
        let wrong = Found {
            seen: Seen {
                rivals: vec!["CPU Set Setter"],
                configuration: Configured::Invalid("config.toml".to_owned()),
                ..found().seen
            },
            game_mode: Ok(GameMode::On),
            ..found()
        };
        let report = report(&wrong);
        assert_eq!(report.problems, 1);
        let (_, after) = report
            .text
            .split_once("status` lists.\n")
            .expect("the record is the last thing found");
        assert_eq!(
            after,
            "\nTo put right:\n\
             \n  - The configuration where corelane looks for one has problems, and corelane \
             does not start with it: `corelane validate` lists them.\n\
             \nWorth knowing:\n\
             \n  - Game Mode is on and AMD 3D V-Cache Performance Optimizer is running. \
             Together they are made to park the cores with less cache while a game runs, which \
             is what corelane does away with: what corelane places on those cores may not get \
             to run there. Game Mode is switched off in Settings, under Gaming.\n  \
             - CPU Set Setter is running as well. If it sets cores on the same programs, \
             corelane and such a program undo each other's work: use one at a time.\n"
        );
        assert!(!report.text.contains("Nothing was found"));
    }

    #[test]
    fn the_processor_is_said_by_what_it_has_to_tell_apart() {
        let line = |described: Result<Processor, String>| {
            processor(&Found {
                processor: described,
                ..found()
            })
        };
        assert_eq!(
            line(Ok(Processor {
                name: String::new(),
                cache: None,
                hybrid: Some(("0-7".to_owned(), "8-15".to_owned())),
            })),
            "Processor: it has no name. `p-cores` is CPUs 0-7, `e-cores` is CPUs 8-15."
        );
        assert_eq!(
            line(Ok(Processor {
                name: "Plain".to_owned(),
                cache: None,
                hybrid: None,
            })),
            "Processor: Plain. Its cores all have the same cache and the same efficiency class."
        );
        assert_eq!(
            line(Err("Windows would not say".to_owned())),
            "Processor: it could not be read (Windows would not say)."
        );
        let unread = Found {
            processor: Err("Windows would not say".to_owned()),
            ..found()
        };
        assert_eq!(
            problems(&unread),
            [
                "The processor could not be read, and corelane places nothing on one it cannot \
              read."
            ]
        );
    }

    #[test]
    fn game_mode_matters_only_with_what_parks_cores_because_of_it() {
        let with = |game_mode, optimizer| Found {
            game_mode,
            optimizer,
            ..found()
        };
        let parks = |found: &Found| notes(found).iter().any(|note| note.contains("park"));

        assert!(parks(&with(Ok(GameMode::On), Ok(Optimizer::Running))));
        // Never switched off is on.
        assert!(parks(&with(Ok(GameMode::Unset), Ok(Optimizer::Running))));
        assert!(!parks(&with(Ok(GameMode::Off), Ok(Optimizer::Running))));
        assert!(!parks(&with(Ok(GameMode::On), Ok(Optimizer::Stopped))));
        assert!(!parks(&with(Ok(GameMode::On), Ok(Optimizer::Absent))));
        // What is not known is not advised about, and is said not to be
        // known.
        let unknown = with(Err("error 5".to_owned()), Err("error 5".to_owned()));
        assert!(!parks(&unknown));
        assert!(!parks(&with(Ok(GameMode::On), Err("error 5".to_owned()))));
        assert!(!parks(&with(
            Err("error 5".to_owned()),
            Ok(Optimizer::Running)
        )));
        assert_eq!(
            parking(&unknown),
            "Whether Game Mode is on could not be told (error 5).\n\
             Whether AMD 3D V-Cache Performance Optimizer is running could not be told (error \
             5).\n\
             No CPUs were parked when Windows was asked.\n"
        );

        assert_eq!(
            parking(&Found {
                optimizer: Ok(Optimizer::Absent),
                parked: Ok(Some("16-31".to_owned())),
                ..with(Ok(GameMode::Unset), Ok(Optimizer::Absent))
            }),
            "Game Mode has no setting of its own for the account this runs as, and Windows \
             has it on by default.\n\
             AMD 3D V-Cache Performance Optimizer is not installed.\n\
             CPUs 16-31 were parked when Windows was asked: it keeps work off them while it \
             can.\n"
        );
        assert_eq!(
            parking(&Found {
                parked: Err("Windows would not say".to_owned()),
                ..with(Ok(GameMode::On), Ok(Optimizer::Stopped))
            }),
            "Game Mode is on for the account this runs as.\n\
             AMD 3D V-Cache Performance Optimizer is installed, and not running.\n\
             Which CPUs are parked could not be told (Windows would not say).\n"
        );
    }

    #[test]
    fn what_is_left_on_record_needs_someone_to_put_it_back() {
        let with = |seen: Seen| Found { seen, ..found() };
        let left = |found: &Found| problems(found).iter().any(|item| item.contains("reset"));

        // A corelane that runs puts back what it changed when it stops.
        assert!(!left(&found()));
        let terminal = with(Seen {
            trays: Vec::new(),
            terminals: vec![4242],
            ..found().seen
        });
        assert!(!left(&terminal));

        let nobody = with(Seen {
            trays: Vec::new(),
            ..found().seen
        });
        assert_eq!(
            problems(&nobody),
            [
                "1 setting is on record as changed and not put back, and no corelane was seen \
              running that would put it back: `corelane reset` does, from an elevated \
              terminal."
            ]
        );
        let several = with(Seen {
            trays: Vec::new(),
            on_record: Some(Ok(vec!["a".to_owned(), "b".to_owned()])),
            ..found().seen
        });
        assert_eq!(
            problems(&several),
            [
                "2 settings are on record as changed and not put back, and no corelane was seen \
              running that would put them back: `corelane reset` does, from an elevated \
              terminal."
            ]
        );
        assert!(record(&several.seen).contains(": 2 settings, which"));

        // Whether one runs is not known: nothing is said about it.
        let unlisted = with(Seen {
            trays: Vec::new(),
            unlisted: Some("access is denied".to_owned()),
            ..found().seen
        });
        assert!(!left(&unlisted));
        // Nothing on record, nothing to put back.
        let clean = with(Seen {
            trays: Vec::new(),
            on_record: Some(Ok(Vec::new())),
            ..found().seen
        });
        assert_eq!(advice(&clean), (vec![], vec![]));
        assert_eq!(
            record(&clean.seen),
            "Nothing is on record as changed by corelane and not put back."
        );

        // Not looked at, and not read.
        let ordinary = with(Seen {
            elevated: false,
            trays: Vec::new(),
            on_record: None,
            ..found().seen
        });
        assert_eq!(problems(&ordinary), Vec::<String>::new());
        assert_eq!(
            record(&ordinary.seen),
            "What corelane has on record as changed and not put back can only be told from an \
             elevated terminal."
        );
    }

    #[test]
    fn a_record_that_was_not_read_is_not_one_that_is_wrong() {
        let with = |seen: Seen| Found { seen, ..found() };

        // Not read is not known, whether a corelane runs or not: it is
        // said, and is nothing to put right.
        for trays in [found().seen.trays, Vec::new()] {
            let unread = with(Seen {
                trays,
                on_record: Some(Err(Unread::Unknown(
                    "corelane's files were removed while they were being read".to_owned(),
                ))),
                ..found().seen
            });
            assert_eq!(advice(&unread), (vec![], vec![]));
            assert_eq!(report(&unread).problems, 0);
            assert_eq!(
                record(&unread.seen),
                "What corelane has on record as changed and not put back could not be read: \
                 corelane's files were removed while they were being read"
            );
        }

        // What was read and is wrong is.
        let damaged = with(Seen {
            on_record: Some(Err(Unread::Damaged(
                "the record makes no sense (line 3)".to_owned(),
            ))),
            ..found().seen
        });
        assert_eq!(
            problems(&damaged),
            [
                "What corelane has on record makes no sense, so nothing can be put back from it. \
                 The next corelane to start, or `corelane reset`, sets the record aside as \
                 `journal.damaged` and says so."
            ]
        );
        let refused = with(Seen {
            on_record: Some(Err(Unread::Refused(
                "it belongs to someone else".to_owned(),
                Remedy::Delete,
            ))),
            ..found().seen
        });
        assert_eq!(
            problems(&refused),
            [
                "corelane does not use a data directory that is not protected the way it leaves \
                 one, and does not start while that is in its place: deleting it from an \
                 elevated terminal lets corelane make a new one."
            ]
        );
        assert_eq!(report(&refused).problems, 1);

        // One file of the directory that others can change is enough,
        // whichever it is: a corelane that starts refuses the directory
        // for it. `corelane reset` does too, so it is not what to do.
        let exposed = || {
            Unread::Refused(
                "log.txt is not out of the reach of others: its list".to_owned(),
                Remedy::Delete,
            )
        };
        let log = with(Seen {
            trays: Vec::new(),
            lately: Err(exposed()),
            ..found().seen
        });
        assert_eq!(problems(&log), problems(&refused));
        let said = report(&log);
        assert_eq!(said.problems, 1);
        assert!(said.text.contains(
            "\nIts log could not be read: log.txt is not out of the reach of others: its list\n"
        ));
        assert!(!said.text.contains("corelane reset"));
        // A log that was only not read is said, and no more.
        let unread = with(Seen {
            lately: Err(Unread::Unknown("it is in use".to_owned())),
            ..found().seen
        });
        assert_eq!(advice(&unread), (vec![], vec![]));
        assert!(
            report(&unread)
                .text
                .contains("\nIts log could not be read: it is in use\n")
        );
    }

    #[test]
    fn a_data_directory_others_can_only_read_is_not_for_deleting() {
        let with = |seen: Seen| Found { seen, ..found() };
        let changed = || {
            Unread::Refused(
                "journal is not out of the reach of others: its list".to_owned(),
                Remedy::Delete,
            )
        };
        let for_deleting = problems(&with(Seen {
            on_record: Some(Err(changed())),
            ..found().seen
        }));
        assert_eq!(for_deleting.len(), 1);
        assert!(for_deleting[0].contains("deleting it from an elevated terminal"));

        // What others can read and were never able to change is refused
        // as well, and is not for deleting: that would cost the log and
        // the record for nothing.
        let read = || {
            Unread::Refused(
                "log.txt is not out of the reach of others: they can read it".to_owned(),
                Remedy::TakeEntryAway(PathBuf::from(r"C:\ProgramData\corelane")),
            )
        };
        let only_read = with(Seen {
            lately: Err(read()),
            ..found().seen
        });
        assert_eq!(
            problems(&only_read),
            [
                "corelane does not use a data directory that someone other than Administrators \
                 and SYSTEM can read, and does not start while that is so. Nothing in it needs \
                 deleting: from an elevated terminal, `icacls \"C:\\ProgramData\\corelane\"` \
                 shows who the entry is for, and `icacls \"C:\\ProgramData\\corelane\" \
                 /remove:g <who> /T` takes it away, from the files in it too."
            ]
        );
        assert_eq!(report(&only_read).problems, 1);
        // One thing others were able to change, and none of it can be
        // trusted, whatever else they can only read.
        let both = with(Seen {
            on_record: Some(Err(changed())),
            lately: Err(read()),
            ..found().seen
        });
        assert_eq!(problems(&both), for_deleting);
        let both = with(Seen {
            on_record: Some(Err(read())),
            lately: Err(changed()),
            ..found().seen
        });
        assert_eq!(problems(&both), for_deleting);
    }

    #[test]
    fn a_record_that_was_set_aside_is_for_a_person_to_settle() {
        let with = |seen: Seen| Found { seen, ..found() };
        let file = || Some(PathBuf::from(r"C:\ProgramData\corelane\journal.damaged"));
        let settle = "An earlier record of corelane's changes could not be read and was set \
                      aside as C:\\ProgramData\\corelane\\journal.damaged, so there is no telling \
                      what is left to put back. For as long as that file is there, `corelane \
                      reset` says so and `corelane uninstall` keeps corelane's files. Whatever \
                      that record listed stays as corelane left it until those programs are \
                      restarted. Once they have been, for instance after Windows was restarted, \
                      delete that file: corelane does not delete it by itself.";

        // The record that took its place lists nothing, which is not
        // taken for nothing being left.
        let set_aside = with(Seen {
            on_record: Some(Ok(Vec::new())),
            set_aside: file(),
            ..found().seen
        });
        assert_eq!(problems(&set_aside), [settle]);
        assert_eq!(
            record(&set_aside.seen),
            "What corelane has on record as changed and not put back is not known: an earlier \
             record could not be read and was set aside."
        );
        let said = report(&set_aside);
        assert_eq!(said.problems, 1);
        assert!(!said.text.contains("Nothing is on record"));
        assert!(!said.text.contains("Nothing was found that needs doing"));

        // What a corelane that runs has changed since is on record, and
        // is not all there may be.
        let at_work = with(Seen {
            set_aside: file(),
            ..found().seen
        });
        assert_eq!(problems(&at_work), [settle]);
        assert_eq!(
            record(&at_work.seen),
            "On record as changed by corelane and not put back: 1 setting, which `corelane \
             status` lists. That may not be all: an earlier record could not be read and was \
             set aside."
        );
        // With nobody running, what is on record wants putting back as
        // well.
        let nobody = with(Seen {
            trays: Vec::new(),
            set_aside: file(),
            ..found().seen
        });
        let both = problems(&nobody);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0], settle);
        assert!(both[1].contains("`corelane reset` does"), "{}", both[1]);

        // Without one, nothing of this is said.
        assert!(!report(&found()).text.contains("set aside"));
    }

    #[test]
    fn a_configuration_corelane_cannot_start_with_needs_putting_right() {
        let with = |configuration| Found {
            seen: Seen {
                configuration,
                ..found().seen
            },
            ..found()
        };
        // The file corelane takes when it is given none. A corelane that
        // runs may have been given one: nothing is said about what it
        // places.
        let missing = "There is no configuration where corelane looks for one when it is not \
                       given a file: `corelane init` creates one there to start from. What a \
                       corelane that is running was started with is not known here.";
        assert_eq!(
            advice(&with(Configured::Missing("config.toml".to_owned()))),
            (vec![], vec![missing.to_owned()])
        );
        let in_a_terminal = Found {
            seen: Seen {
                trays: Vec::new(),
                terminals: vec![4242],
                configuration: Configured::Missing("config.toml".to_owned()),
                ..found().seen
            },
            ..found()
        };
        assert_eq!(advice(&in_a_terminal), (vec![], vec![missing.to_owned()]));
        assert!(!report(&in_a_terminal).text.contains("nothing to place"));
        for unread in [
            Configured::Nowhere(5),
            Configured::Unreadable("config.toml could not be read".to_owned()),
        ] {
            assert_eq!(
                advice(&with(unread)),
                (
                    vec![
                        "The configuration where corelane looks for one could not be read, \
                         and corelane does not start with one it cannot read."
                            .to_owned()
                    ],
                    vec![]
                )
            );
        }

        let inactive = |lines: &[usize]| {
            notes(&Found {
                inactive: lines.to_vec(),
                ..found()
            })
        };
        assert_eq!(
            inactive(&[12]),
            [
                "Line 12 of the configuration names only cores this processor does not have, so \
              nothing is done about it: `corelane validate` shows why."
            ]
        );
        assert_eq!(
            inactive(&[12, 20, 31]),
            [
                "Lines 12, 20 and 31 of the configuration name only cores this processor does \
              not have, so nothing is done about them: `corelane validate` shows why."
            ]
        );
    }

    #[test]
    fn an_installation_that_is_half_there_is_worth_knowing() {
        let half = |programs, task| {
            let found = Found {
                seen: Seen {
                    programs,
                    task,
                    ..found().seen
                },
                ..found()
            };
            notes(&found).iter().any(|note| note.contains("Only part"))
        };
        assert!(half(Some(Programs::Part), Some(true)));
        assert!(half(Some(Programs::Part), None));
        assert!(half(Some(Programs::All), Some(false)));
        assert!(half(Some(Programs::Missing), Some(true)));
        // All of it, none of it, and what is not known.
        assert!(!half(Some(Programs::All), Some(true)));
        assert!(!half(Some(Programs::Missing), Some(false)));
        assert!(!half(Some(Programs::All), None));
        assert!(!half(Some(Programs::Missing), None));
        assert!(!half(None, Some(true)));
        assert!(!half(None, Some(false)));
    }

    #[test]
    fn what_others_wrote_cannot_take_over_the_terminal() {
        let found = Found {
            processor: Ok(Processor {
                name: "A\u{1b}[2JProcessor".to_owned(),
                cache: None,
                hybrid: None,
            }),
            ..found()
        };
        let text = report(&found).text;
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'));
        assert!(text.contains("A\u{fffd}[2JProcessor"));
    }

    #[test]
    fn nor_can_what_acts_without_being_a_control_character() {
        // A separator of lines and a direction for the text that follows.
        let separated = Found {
            seen: Seen {
                trays: vec!["C:\\x\u{2028}y\u{202e}z\\corelane-tray.exe".to_owned()],
                ..found().seen
            },
            ..found()
        };
        let text = report(&separated).text;
        assert!(text.contains("(C:\\x\u{fffd}y\u{fffd}z\\corelane-tray.exe).\n"));
    }
}

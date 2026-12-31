//! What corelane did, in words: one line for each thing worth knowing.
//!
//! Whoever runs the engine gets [`Notice`]s from it. Here they become the
//! lines a person reads, on a console or in a log, with processors written
//! by the numbers Task Manager shows.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use crate::apply::{Applied, ApplyError, Release, Released};
use crate::config::{ConfigError, ConfigErrorKind, ReadError};
use crate::engine::{Notice, Source};
use crate::process::{Image, ProcessError, ProcessKey, Property, Value};
use crate::topology::{LogicalProcessor, Topology, ranges};

/// Writes processor numbers compactly, for example `0-3,8,10`.
///
/// The numbers are the ones Task Manager shows. With more than one processor
/// group each group's processors are prefixed with it, for example
/// `g0:0-63 g1:0-15`.
#[must_use]
pub fn cpu_list(processors: &[&LogicalProcessor], multi_group: bool) -> String {
    let groups = processors.chunk_by(|a, b| a.group == b.group);
    let lists = groups.filter_map(|run| {
        let list = ranges(run.iter().map(|p| usize::from(p.index)));
        let group = run.first()?.group;
        Some(if multi_group {
            format!("g{group}:{list}")
        } else {
            list
        })
    });
    lists
        .collect::<Vec<_>>()
        .join(if multi_group { " " } else { "," })
}

/// The physical cores that processors belong to, by the numbers the core map
/// shows, for example `1-7`. There is none to tell where every core has a
/// single logical processor, since the numbers are the same then, nor with
/// more than one processor group, where there is no core map.
#[must_use]
pub fn core_list(processors: &[&LogicalProcessor], topology: &Topology) -> Option<String> {
    if topology.is_multi_group() || topology.core_count() == topology.processors().len() {
        return None;
    }
    let numbers = topology.core_numbers();
    let cores: BTreeSet<usize> = processors
        .iter()
        .filter_map(|p| numbers.get(&(p.group, p.core)).copied())
        .collect();
    Some(ranges(cores))
}

/// Whether Windows has a device of this name, and so no file, whatever
/// ending it is given.
pub(crate) fn is_device(name: &str) -> bool {
    let first = name.split('.').next().unwrap_or_default();
    let first = first.trim_end().to_ascii_uppercase();
    if let Some(port) = first
        .strip_prefix("COM")
        .or_else(|| first.strip_prefix("LPT"))
    {
        let mut number = port.chars();
        // Windows takes the raised figures for figures.
        let is_number = |c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³');
        return number.next().is_some_and(is_number) && number.next().is_none();
    }
    matches!(
        &*first,
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    )
}

/// What is shown in place of a character that is not to be shown.
const REPLACEMENT: char = '\u{fffd}';

/// Whether a character acts on whatever shows it, in place of being shown:
/// a control character, a line or paragraph separator, or a format
/// character.
///
/// The names of programs and the lines of a log are not corelane's own
/// words. Whoever can name a file can put any of these in the name, and a
/// terminal, a log or a window that is given one obeys it: an escape
/// sequence moves the cursor or rewrites what is on the screen, a line
/// break begins a line corelane never wrote, and a control for the
/// direction of text shows a name as another one.
///
/// These are the general categories `Cc`, `Zl`, `Zp` and `Cf` of Unicode
/// 16, with the code points that are kept free inside the blocks of
/// format characters, so that a later Unicode does not get one past this.
pub(crate) fn acts(character: char) -> bool {
    // `Cc`: the C0 controls, DEL and the C1 controls, among them the
    // escape and the one-character form of the sequence introducer.
    character.is_control()
        || matches!(
            character,
            // Soft hyphen.
            '\u{ad}'
            // Signs of Arabic, Syriac and Kaithi that are drawn around
            // what follows them.
            | '\u{600}'..='\u{605}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{890}'..='\u{891}'
            | '\u{8e2}'
            | '\u{110bd}'
            | '\u{110cd}'
            // Arabic letter mark, which sets the direction of text.
            | '\u{61c}'
            // Mongolian vowel separator.
            | '\u{180e}'
            // Zero width space, joiners and marks of direction.
            | '\u{200b}'..='\u{200f}'
            // Line and paragraph separator, embeddings and overrides of
            // direction.
            | '\u{2028}'..='\u{202e}'
            // Word joiner, invisible operators, isolates of direction and
            // the deprecated format characters.
            | '\u{2060}'..='\u{206f}'
            // Byte order mark.
            | '\u{feff}'
            // Interlinear annotation.
            | '\u{fff9}'..='\u{fffb}'
            // Controls of Egyptian hieroglyphs, of shorthand and of
            // musical notation.
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            // Tags, which are not shown at all.
            | '\u{e0000}'..='\u{e007f}'
        )
}

/// One line of text that came from outside corelane, as it is safe to
/// show: on a terminal, in a log, in a window. Every control and format
/// character, line breaks among them, is replaced by U+FFFD, so that what
/// was given is shown as one line and does nothing else.
///
/// Letters of every script stay, so a name reads as it is written. Where
/// the reader must be able to tell exactly which characters a name has,
/// [`crate::foreign`] writes it out instead.
#[must_use]
pub fn plain(text: &str) -> String {
    text.chars()
        .map(|character| {
            if acts(character) {
                REPLACEMENT
            } else {
                character
            }
        })
        .collect()
}

/// As [`plain`], with at most so many characters. What is cut off leaves an
/// ellipsis.
pub(crate) fn short(text: &str, most: usize) -> String {
    let plain = plain(text);
    if plain.chars().count() > most {
        let start = plain.chars().take(most.saturating_sub(1));
        start.chain(['…']).collect()
    } else {
        plain
    }
}

/// As [`plain`], for a text of several lines: the line feeds that end its
/// lines stay. Whatever is put into such a text from outside corelane and
/// must not begin a line of its own goes through [`plain`] first.
#[must_use]
pub fn plain_lines(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '\n' => '\n',
            other if acts(other) => REPLACEMENT,
            other => other,
        })
        .collect()
}

/// What a process is called in a line: the file name of its executable and
/// its id, or its id alone when the executable is not known. A process
/// that has no executable file is called by the name Windows knows it by,
/// which is all of it: nothing is cut off as a folder would be.
///
/// The name is whatever the file was called by whoever put it there, or
/// whatever Windows calls a process it made itself, and the line goes to a
/// terminal with administrator rights, to the log and to a window: either
/// is shown as [`plain`] text.
fn program(process: ProcessKey, image: Option<&Image>) -> String {
    let name = image.and_then(|image| match image {
        Image::Path(path) => path.rsplit(['\\', '/']).next(),
        Image::Name(name) => Some(name.as_ref()),
    });
    match name.filter(|name| !name.is_empty()) {
        Some(name) => format!("{} ({})", plain(name), process.pid),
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
    /// It is running; what Windows calls the program it runs, if that
    /// could be read.
    Running(Option<&'a Image>),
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
        Source::Game { line } => format!("started by a main program, rule on line {line}"),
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
            let who = program(*process, image.as_ref());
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
        } => release(released, &program(released.process, image.as_ref()), false),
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
             aside as {} in corelane's data directory; what it listed cannot be put back, and \
             stays as it is until those programs are restarted. `corelane doctor` says where \
             that file is and when to delete it",
            crate::journal::DAMAGED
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
        Report::Roster(_) | Report::Reasserted(_) => None,
        Report::Notice(what) => notice(what, topology),
    }
}

/// What there is to do about a record of corelane's changes that could not
/// be read and was set aside, for whoever has just been told which file
/// that is: `corelane reset`, `corelane doctor`. corelane leaves the file
/// where it is, because only a person can know that the programs it was
/// about have been restarted.
pub const SETTLING_A_RECORD_SET_ASIDE: &str = "Whatever that record listed stays as corelane left \
    it until those programs are restarted. Once they have been, for instance after Windows was \
    restarted, delete that file: corelane does not delete it by itself.";

/// Says why a configuration file could not be read.
#[must_use]
pub fn unreadable(path: &Path, error: &ReadError) -> String {
    let name = path.display();
    match error {
        ReadError::NotFound | ReadError::Io(_) => format!("cannot read {name}: {error}"),
        // These begin with "it is".
        ReadError::NotAFile
        | ReadError::Protected
        | ReadError::TooLarge(_)
        | ReadError::NotText => {
            let what = error.to_string();
            format!("{name} {}", what.strip_prefix("it ").unwrap_or(&what))
        }
    }
}

/// That Windows gave this code when it was asked for the folder of the
/// person's settings, which is where the configuration and the skins are.
#[must_use]
pub fn no_settings_folder(code: u32) -> String {
    format!("Windows would not say where your application settings are (error {code:#010x})")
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

/// The first problem of a file on one line, and how many more there are.
#[must_use]
pub fn first_problem(errors: &[ConfigError]) -> String {
    let first = errors.first().map(ToString::to_string).unwrap_or_default();
    match total(errors).saturating_sub(1) {
        0 => first,
        more => format!("{first} (and {more} more)"),
    }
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
    use crate::config::Config;
    use crate::process::PriorityClass;
    use crate::topology::testing::{self, CAPTURED_RYZEN_9950X3D};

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

    /// The program whose executable is at `path`.
    fn at(path: &str) -> Image {
        Image::Path(path.into())
    }

    /// A process without an executable file, which Windows knows by `name`.
    fn named(name: &str) -> Image {
        Image::Name(name.into())
    }

    fn placed(
        topology: &Topology,
        image: Option<Image>,
        source: Source,
        value: Value,
        outcome: Result<Applied, ApplyError>,
    ) -> Option<String> {
        notice(
            &Notice::Placed {
                process: process(1234),
                image,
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
                Some(at(r"C:\Games\Shooter\game.exe")),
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
                Some(at("D:/Games/helper.exe")),
                Source::Game { line: 12 },
                Value::Priority(PriorityClass::AboveNormal),
                Ok(Applied::Changed)
            )
            .unwrap(),
            "helper.exe (1234): priority above-normal (started by a main program, rule on line 12)"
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
    fn what_acts_on_whatever_shows_it_is_replaced() {
        // Every one of these can be in the name of a file.
        for (acting, what) in [
            ('\u{1b}', "escape"),
            ('\u{7}', "bell"),
            ('\r', "carriage return"),
            ('\n', "line feed"),
            ('\t', "tab"),
            ('\u{7f}', "delete"),
            ('\u{85}', "next line"),
            ('\u{9b}', "control sequence introducer"),
            ('\u{9d}', "operating system command"),
            ('\u{ad}', "soft hyphen"),
            ('\u{61c}', "Arabic letter mark"),
            ('\u{200b}', "zero width space"),
            ('\u{200e}', "left-to-right mark"),
            ('\u{2028}', "line separator"),
            ('\u{2029}', "paragraph separator"),
            ('\u{202a}', "left-to-right embedding"),
            ('\u{202e}', "right-to-left override"),
            ('\u{2066}', "left-to-right isolate"),
            ('\u{2069}', "pop directional isolate"),
            ('\u{feff}', "byte order mark"),
            ('\u{fff9}', "interlinear annotation anchor"),
            ('\u{e0001}', "language tag"),
            ('\u{e007f}', "cancel tag"),
        ] {
            assert_eq!(
                plain(&format!("a{acting}b")),
                "a\u{fffd}b",
                "{what} ({:#x})",
                u32::from(acting)
            );
        }
        // The ends of each range of format characters, and what is next to
        // them and is shown.
        for (first, last) in [
            ('\u{600}', '\u{605}'),
            ('\u{890}', '\u{891}'),
            ('\u{200b}', '\u{200f}'),
            ('\u{2028}', '\u{202e}'),
            ('\u{2060}', '\u{206f}'),
            ('\u{fff9}', '\u{fffb}'),
            ('\u{13430}', '\u{1343f}'),
            ('\u{1bca0}', '\u{1bca3}'),
            ('\u{1d173}', '\u{1d17a}'),
            ('\u{e0000}', '\u{e007f}'),
        ] {
            let before = char::from_u32(u32::from(first) - 1).unwrap();
            let after = char::from_u32(u32::from(last) + 1).unwrap();
            assert!(acts(first) && acts(last), "{first:?} to {last:?}");
            assert!(
                !acts(before) && !acts(after),
                "around {first:?} to {last:?}"
            );
        }
    }

    #[test]
    fn what_is_only_shown_stays_as_it_is() {
        // Letters of any script, spaces that take up room, signs and
        // pictures are what a name is made of.
        let shown = "Zażółć gęślą jaźń 游戏 ゲーム لعبة \u{a0}\u{3000} (x86)-v1.2_final 🎮.exe";
        assert_eq!(plain(shown), shown);
        assert_eq!(plain_lines(shown), shown);
        assert_eq!(plain(""), "");
        // What stands in for a character that could not be read is one
        // already.
        assert_eq!(plain("a\u{fffd}b"), "a\u{fffd}b");
    }

    #[test]
    fn a_text_of_several_lines_keeps_its_line_feeds_and_nothing_else() {
        assert_eq!(
            plain_lines("one\ntwo\r\nthree\u{2028}four\u{1b}[2J\n"),
            "one\ntwo\u{fffd}\nthree\u{fffd}four\u{fffd}[2J\n"
        );
        // One line is one line, whatever is in it.
        assert_eq!(plain("one\ntwo"), "one\u{fffd}two");
    }

    #[test]
    fn the_name_of_a_program_cannot_take_over_what_shows_it() {
        let topology = topology();
        // An escape sequence that clears the screen, a line that corelane
        // never wrote, and a name shown backwards as another one.
        for (image, shown) in [
            (
                "C:\\Games\\a\u{1b}[2J\u{9b}2Jb.exe",
                "a\u{fffd}[2J\u{fffd}2Jb.exe",
            ),
            (
                "C:\\Games\\a.exe (1): cores put back\nb.exe",
                "a.exe (1): cores put back\u{fffd}b.exe",
            ),
            (
                "C:\\Games\\a\u{2028}b\u{2029}c.exe",
                "a\u{fffd}b\u{fffd}c.exe",
            ),
            ("C:\\Games\\game\u{202e}txt.exe", "game\u{fffd}txt.exe"),
        ] {
            let line = placed(
                &topology,
                Some(at(image)),
                Source::Background,
                Value::Priority(PriorityClass::Idle),
                Ok(Applied::Changed),
            )
            .unwrap();
            assert_eq!(line, format!("{shown} (1234): priority idle (background)"));
            assert!(!line.chars().any(acts), "{line:?}");
        }
        // The same name wherever a program is named: when it is put back,
        // and in what is on record.
        let image = at("C:\\Games\\a\u{1b}b.exe");
        let released = notice(
            &Notice::Released {
                release: Release {
                    process: process(77),
                    property: Property::Priority,
                    outcome: Ok(Released::Restored),
                },
                image: Some(image.clone()),
            },
            &topology,
        );
        assert_eq!(released.unwrap(), "a\u{fffd}b.exe (77): priority put back");
        let change = crate::journal::Change::new(
            Value::Priority(PriorityClass::Normal),
            Value::Priority(PriorityClass::Idle),
        );
        assert_eq!(
            on_record(
                process(77),
                Sighting::Running(Some(&image)),
                &change,
                &topology
            ),
            "a\u{fffd}b.exe (77): priority idle"
        );
    }

    #[test]
    fn the_name_of_a_process_without_a_file_cannot_take_over_what_shows_it() {
        let topology = topology();
        // Windows makes these processes and names them, and still the name
        // is not corelane's own words: it is shown like a file name.
        let image = named("vmmem\u{1b}[2J\nWSL\u{202e}");
        let shown = "vmmem\u{fffd}[2J\u{fffd}WSL\u{fffd}";

        let line = placed(
            &topology,
            Some(image.clone()),
            Source::Rule { line: 3 },
            Value::Priority(PriorityClass::Idle),
            Ok(Applied::Changed),
        )
        .unwrap();
        assert_eq!(
            line,
            format!("{shown} (1234): priority idle (rule on line 3)")
        );
        assert!(!line.chars().any(acts), "{line:?}");

        let refused = placed(
            &topology,
            Some(image.clone()),
            Source::Rule { line: 3 },
            Value::Priority(PriorityClass::Idle),
            Err(ApplyError::Process(ProcessError::Denied)),
        )
        .unwrap();
        assert!(refused.starts_with(&format!("{shown} (1234): could not set")));
        assert!(!refused.chars().any(acts), "{refused:?}");

        let released = notice(
            &Notice::Released {
                release: Release {
                    process: process(77),
                    property: Property::Priority,
                    outcome: Ok(Released::Restored),
                },
                image: Some(image.clone()),
            },
            &topology,
        );
        assert_eq!(
            released.unwrap(),
            format!("{shown} (77): priority put back")
        );
        let change = crate::journal::Change::new(
            Value::Priority(PriorityClass::Normal),
            Value::Priority(PriorityClass::Idle),
        );
        assert_eq!(
            on_record(
                process(77),
                Sighting::Running(Some(&image)),
                &change,
                &topology
            ),
            format!("{shown} (77): priority idle")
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
                    Some(at("game.exe")),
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
                Some(at("game.exe")),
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
    fn a_process_without_an_executable_file_is_called_by_its_name() {
        let topology = topology();
        assert_eq!(
            placed(
                &topology,
                Some(named("vmmemWSL")),
                Source::Rule { line: 3 },
                cpus(&topology, 16, 31),
                Ok(Applied::Changed)
            )
            .unwrap(),
            "vmmemWSL (1234): CPUs 16-31 (rule on line 3)"
        );
        // One a rule names that Windows does not let anybody change.
        assert_eq!(
            placed(
                &topology,
                Some(named("Registry")),
                Source::Rule { line: 3 },
                cpus(&topology, 16, 31),
                Err(ApplyError::Process(ProcessError::Denied))
            )
            .unwrap(),
            "Registry (1234): could not set CPUs 16-31 (rule on line 3): Windows denied access \
             to the process"
        );

        // Putting back names it the same way.
        let put_back = Notice::Released {
            release: Release {
                process: process(1234),
                property: Property::CpuSets,
                outcome: Ok(Released::Restored),
            },
            image: Some(named("vmmemWSL")),
        };
        assert_eq!(
            notice(&put_back, &topology).unwrap(),
            "vmmemWSL (1234): cores put back"
        );
    }

    #[test]
    fn a_process_is_called_by_its_id_alone_when_nothing_names_it() {
        assert_eq!(
            program(process(8), Some(&at(r"C:\Program Files\Tool\tool.exe"))),
            "tool.exe (8)"
        );
        assert_eq!(
            program(process(8), Some(&named("MemCompression"))),
            "MemCompression (8)"
        );
        assert_eq!(program(process(8), None), "process 8");
        // A path that ends in no file and a name that is empty say nothing.
        assert_eq!(program(process(8), Some(&at(r"C:\Tools\"))), "process 8");
        assert_eq!(program(process(8), Some(&named(""))), "process 8");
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
                    image: Some(at(r"C:\Apps\browser.exe")),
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
        let said = report(&damaged, &topology).unwrap();
        assert!(
            said.starts_with("warning: the record of an earlier run could not be read (line 3:"),
            "{said}"
        );
        // Whoever reads this in a log has the name of the file to look
        // for, and where to ask what to do about it.
        assert!(
            said.ends_with(
                "and was set aside as journal.damaged in corelane's data directory; what it \
                 listed cannot be put back, and stays as it is until those programs are \
                 restarted. `corelane doctor` says where that file is and when to delete it"
            ),
            "{said}"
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
        let first = first_problem(&errors);
        assert!(first.starts_with("line 1, column 1: "), "{first}");
        assert!(first.ends_with(" (and 249 more)"), "{first}");
        assert_eq!(first_problem(&errors[..1]), errors[0].to_string());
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
        let game = at(r"C:\Games\game.exe");
        let running = Sighting::Running(Some(&game));
        assert_eq!(
            on_record(process(1234), running, &cores, &topology),
            "game.exe (1234): CPUs 2-15"
        );
        // Running, and without an executable file: called by its name.
        let machine = named("vmmemWSL");
        assert_eq!(
            on_record(
                process(1234),
                Sighting::Running(Some(&machine)),
                &cores,
                &topology
            ),
            "vmmemWSL (1234): CPUs 2-15"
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
                Sighting::Running(Some(&game)),
                &replacing,
                &topology
            ),
            "game.exe (1234): priority above-normal, with a change to priority normal begun"
        );
    }

    #[test]
    fn cores_are_listed_as_the_map_counts_them() {
        let list = |topology: &Topology, group: &str| {
            let selection = topology.resolve(group.parse().unwrap()).unwrap();
            core_list(selection.processors(), topology)
        };
        let x3d = testing::ryzen_9950x3d();
        assert_eq!(list(&x3d, "2-15").as_deref(), Some("1-7"));
        assert_eq!(list(&x3d, "freq").as_deref(), Some("8-15"));
        // Half a core counts.
        assert_eq!(list(&x3d, "0,3,8-9").as_deref(), Some("0-1,4"));
        assert_eq!(list(&testing::two_groups(), "all"), None);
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
        // A run ends with its group.
        let more = "cpu 8 1 0 0 0 - -\ncpu 9 1 1 1 0 - -\n";
        let topology = Topology::from_dump(&format!("{dump}{more}")).unwrap();
        let all: Vec<_> = topology.processors().iter().collect();
        assert_eq!(cpu_list(&all, true), "g0:0-2,5,7-8,63 g1:0-1");
    }
}

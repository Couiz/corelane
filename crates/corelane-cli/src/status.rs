//! The `corelane status` command.
//!
//! It only looks, and says no more than it saw. Nothing is held while it
//! looks, so asking how corelane is doing never gets in the way of a
//! corelane that is starting, working, or being removed. And what could
//! not be found out is said to be unknown, not taken for a "no".

use std::fmt::Write as _;
use std::path::PathBuf;

/// How much of corelane's programs is where they are installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Programs {
    All,
    /// Some and not others: an installation that was cut short.
    Part,
    Missing,
}

/// What was found out about corelane on this machine.
#[derive(Debug)]
pub(crate) struct Seen {
    /// Why the processes of the machine could not be listed, if they
    /// could not.
    pub(crate) unlisted: Option<String>,
    /// Where each `corelane-tray.exe` that runs was started from.
    pub(crate) trays: Vec<String>,
    /// The ids of other `corelane.exe` processes.
    pub(crate) terminals: Vec<u32>,
    /// Other programs that are running and may set cores on programs
    /// too, by the names people know them by.
    pub(crate) rivals: Vec<&'static str>,
    /// The folder corelane's programs are installed in, if Windows says
    /// where programs go.
    pub(crate) folder: Option<PathBuf>,
    /// How much of the programs is in it; `None` when that could not be
    /// told.
    pub(crate) programs: Option<Programs>,
    /// Whether a task of corelane's name is registered; `None` when that
    /// could not be told.
    pub(crate) task: Option<bool>,
    /// What there is to say about the configuration, in a sentence.
    pub(crate) configuration: String,
    /// What corelane has on record as changed and not put back, a line
    /// for each setting, or why that could not be read; `None` when only
    /// an administrator can tell.
    pub(crate) on_record: Option<Result<Vec<String>, String>>,
    /// The last lines of the log, oldest first, or why they could not be
    /// read.
    pub(crate) lately: Result<Vec<String>, String>,
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            unlisted: None,
            trays: Vec::new(),
            terminals: Vec::new(),
            rivals: Vec::new(),
            folder: None,
            programs: None,
            task: None,
            configuration: String::new(),
            on_record: None,
            lately: Ok(Vec::new()),
        }
    }
}

/// `a`, `a and b`, or `a, b and c`.
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What is said about the installation.
fn installation(seen: &Seen) -> String {
    const PUT_RIGHT: &str = "`corelane install` puts that right.";
    const ELEVATED: &str = "can only be told from an elevated terminal.";
    let Some(folder) = &seen.folder else {
        return "Whether it is installed could not be told: Windows would not say where \
                programs are installed."
            .to_owned();
    };
    let folder = folder.display();
    match (seen.programs, seen.task) {
        (None, _) => format!("Whether its programs are in {folder} could not be told."),
        (Some(Programs::All), Some(true)) => format!(
            "Its programs are in {folder}, and a task named corelane is registered with \
             Windows, as `corelane install` leaves it to start corelane at sign-in."
        ),
        (Some(Programs::All), Some(false)) => format!(
            "Its programs are in {folder}, but no task is registered to start it at sign-in. \
             {PUT_RIGHT}"
        ),
        (Some(Programs::All), None) => format!(
            "Its programs are in {folder}. Whether a task is registered to start it at sign-in \
             {ELEVATED}"
        ),
        (Some(Programs::Part), _) => format!(
            "Only some of its programs are in {folder}: an installation that was cut short. \
             {PUT_RIGHT}"
        ),
        (Some(Programs::Missing), Some(true)) => format!(
            "A task named corelane is registered with Windows, but its programs are not in \
             {folder}. {PUT_RIGHT}"
        ),
        (Some(Programs::Missing), Some(false)) => "It is not installed.".to_owned(),
        (Some(Programs::Missing), None) => format!(
            "Its programs are not installed. Whether a task is still registered to start it \
             {ELEVATED}"
        ),
    }
}

/// Says what was found, for a person.
pub(crate) fn report(seen: &Seen) -> String {
    let mut out = String::new();
    match (&seen.unlisted, seen.trays.as_slice()) {
        (Some(why), _) => {
            let _ = writeln!(out, "Whether corelane is running could not be told: {why}.");
        }
        (None, []) => out.push_str("No corelane was seen running.\n"),
        (None, trays) => {
            for from in trays {
                let _ = writeln!(
                    out,
                    "corelane-tray.exe, which puts corelane in the notification area, is \
                     running ({from})."
                );
            }
        }
    }
    for process in &seen.terminals {
        let _ = writeln!(
            out,
            "Another corelane.exe is running (process {process}). If that is `corelane run`, \
             it is placing programs."
        );
    }
    let _ = writeln!(out, "{}", installation(seen));
    let _ = writeln!(out, "Configuration: {}", seen.configuration);

    out.push('\n');
    match &seen.on_record {
        None => out.push_str(
            "What corelane has changed and not put back can only be told from an elevated \
             terminal.\n",
        ),
        Some(Err(why)) => {
            let _ = writeln!(
                out,
                "What corelane has changed and not put back could not be read: {why}"
            );
        }
        Some(Ok(lines)) if lines.is_empty() => {
            out.push_str("Nothing is on record as changed by corelane and not put back.\n");
        }
        Some(Ok(lines)) => {
            out.push_str("On record as changed by corelane and not put back:\n\n");
            for line in lines {
                let _ = writeln!(out, "  {line}");
            }
        }
    }
    match &seen.lately {
        Ok(lines) if lines.is_empty() => {}
        Ok(lines) => {
            out.push_str("\nLately, from its log:\n\n");
            for line in lines {
                let _ = writeln!(out, "  {line}");
            }
        }
        Err(why) => {
            let _ = writeln!(out, "\nIts log could not be read: {why}");
        }
    }
    if !seen.rivals.is_empty() {
        let (verb, it) = match seen.rivals.len() {
            1 => ("is", "it sets"),
            _ => ("are", "they set"),
        };
        let _ = writeln!(
            out,
            "\n{} {verb} running as well. If {it} cores on the same programs, corelane and \
             such a program undo each other's work: use one at a time.",
            listed(&seen.rivals)
        );
    }
    // Names of programs and lines of the log are not corelane's own words,
    // and go to a terminal.
    out.chars()
        .map(|character| match character {
            '\n' => '\n',
            other if other.is_control() => '\u{fffd}',
            other => other,
        })
        .collect()
}

/// The program people know a running executable by, if it is one that
/// sets cores on other programs. `name` is the file name in lower case.
#[cfg_attr(not(windows), allow(dead_code))]
fn rival(name: &str) -> Option<&'static str> {
    match name {
        "cpusetsetter.exe" => Some("CPU Set Setter"),
        "processlasso.exe" | "processgovernor.exe" => Some("Process Lasso"),
        _ => None,
    }
}

#[cfg(windows)]
pub(crate) use windows::look;

#[cfg(windows)]
mod windows {
    use std::path::Path;

    use corelane_core::config::{self, Config, ReadError};
    use corelane_core::datadir::{DataDir, is_administrator};
    use corelane_core::journal::Journal;
    use corelane_core::process::System;
    use corelane_core::{install, logfile, paths, text, topology};

    use super::{Programs, Seen, rival};
    use crate::validate;

    /// How many lines of the log are shown.
    const LATELY: usize = 5;

    /// Looks at this machine. Nothing is changed and nothing is held.
    pub(crate) fn look() -> Seen {
        let mut seen = Seen::default();
        match System.list() {
            Ok(processes) => running(&processes, &mut seen),
            Err(error) => seen.unlisted = Some(error.to_string()),
        }

        if let Some(installation) = install::installation() {
            seen.folder = Some(installation.folder);
            seen.programs = installation.programs.map(|programs| match programs {
                install::Programs::All => Programs::All,
                install::Programs::Part => Programs::Part,
                install::Programs::Missing => Programs::Missing,
            });
            seen.task = installation.task;
        }
        seen.configuration = configuration();

        // The rest is in a directory only administrators can read. It is
        // found without being kept in place: whoever removes corelane
        // meanwhile must be able to remove it.
        if is_administrator() {
            match DataDir::locate() {
                Ok(Some(data)) => {
                    seen.on_record = Some(on_record(&data));
                    seen.lately = logfile::tail(&data, LATELY).map_err(|error| error.to_string());
                }
                // corelane has not run here, or has been removed.
                Ok(None) => seen.on_record = Some(Ok(Vec::new())),
                Err(error) => seen.on_record = Some(Err(error.to_string())),
            }
        }
        seen
    }

    /// Notes which of the processes that run are corelane's, or of a
    /// program that does what corelane does. A process that cannot be
    /// looked at is none of them as far as this can tell: they are
    /// programs of the same account, which can be.
    fn running(processes: &[u32], seen: &mut Seen) {
        let this = std::process::id();
        for &pid in processes {
            let Some(image) = System.details(pid).ok().and_then(|details| details.image) else {
                continue;
            };
            let name = image
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            match name.as_str() {
                "corelane-tray.exe" => seen.trays.push(image),
                "corelane.exe" if pid != this => seen.terminals.push(pid),
                other => {
                    if let Some(rival) = rival(other)
                        && !seen.rivals.contains(&rival)
                    {
                        seen.rivals.push(rival);
                    }
                }
            }
        }
    }

    /// What there is to say about the account's configuration.
    fn configuration() -> String {
        let file = match paths::config_file() {
            Ok(file) => file,
            Err(code) => {
                return format!(
                    "Windows would not say where your application settings are (error \
                     {code:#010x})."
                );
            }
        };
        let name = file.display().to_string();
        match config::read_own(&file) {
            Err(ReadError::NotFound) => {
                format!("there is none yet. `corelane init` creates one, as {name}.")
            }
            Err(error) => format!("{}.", text::unreadable(&file, &error)),
            Ok(text) => match Config::parse(&text) {
                Ok(config) => validate::summary(&name, &config),
                Err(_) => format!(
                    "{name} has problems, so nothing in it is used. `corelane validate` lists \
                     them."
                ),
            },
        }
    }

    /// What the journal lists, a line for each setting: what corelane
    /// changed, or was about to change, and has not put back. That is what
    /// corelane works from; it is not looked up on the programs
    /// themselves.
    fn on_record(data: &Path) -> Result<Vec<String>, String> {
        let changes = Journal::peek(data)
            .map_err(|error| error.to_string())?
            .map_err(|problem| format!("the record makes no sense ({problem})"))?;
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        let topology = topology::detect()
            .map_err(|error| format!("the processor could not be read: {error}"))?;
        Ok(changes
            .iter()
            .map(|(process, _, change)| {
                // The name of the program, if the process is still the one
                // the journal means.
                let image = System
                    .details(process.pid)
                    .ok()
                    .filter(|details| details.process == *process)
                    .and_then(|details| details.image);
                text::on_record(*process, image.as_deref(), change, &topology)
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        PathBuf::from(r"C:\Program Files\corelane")
    }

    fn seen() -> Seen {
        Seen {
            folder: Some(folder()),
            programs: Some(Programs::Missing),
            configuration: "config.toml is valid: 2 rules.".to_owned(),
            ..Seen::default()
        }
    }

    #[test]
    fn a_machine_corelane_was_never_on() {
        assert_eq!(
            report(&seen()),
            "No corelane was seen running.\n\
             Its programs are not installed. Whether a task is still registered to start it \
             can only be told from an elevated terminal.\n\
             Configuration: config.toml is valid: 2 rules.\n\
             \n\
             What corelane has changed and not put back can only be told from an elevated \
             terminal.\n"
        );
        let elevated = Seen {
            task: Some(false),
            on_record: Some(Ok(vec![])),
            ..seen()
        };
        assert_eq!(
            report(&elevated),
            "No corelane was seen running.\n\
             It is not installed.\n\
             Configuration: config.toml is valid: 2 rules.\n\
             \n\
             Nothing is on record as changed by corelane and not put back.\n"
        );
    }

    #[test]
    fn an_installed_corelane_at_work() {
        let found = Seen {
            trays: vec![r"C:\Program Files\corelane\corelane-tray.exe".to_owned()],
            programs: Some(Programs::All),
            task: Some(true),
            on_record: Some(Ok(vec![
                "game.exe (1234): CPUs 2-15".to_owned(),
                "game.exe (1234): priority above-normal".to_owned(),
            ])),
            lately: Ok(vec![
                "2026-11-17 14:03:22 game.exe (1234): CPUs 2-15".to_owned(),
            ]),
            ..seen()
        };
        assert_eq!(
            report(&found),
            "corelane-tray.exe, which puts corelane in the notification area, is running \
             (C:\\Program Files\\corelane\\corelane-tray.exe).\n\
             Its programs are in C:\\Program Files\\corelane, and a task named corelane is \
             registered with Windows, as `corelane install` leaves it to start corelane at \
             sign-in.\n\
             Configuration: config.toml is valid: 2 rules.\n\
             \n\
             On record as changed by corelane and not put back:\n\
             \n  game.exe (1234): CPUs 2-15\n  game.exe (1234): priority above-normal\n\
             \nLately, from its log:\n\
             \n  2026-11-17 14:03:22 game.exe (1234): CPUs 2-15\n"
        );
    }

    #[test]
    fn what_could_not_be_found_out_is_not_taken_for_a_no() {
        let unlisted = Seen {
            unlisted: Some("access is denied".to_owned()),
            ..seen()
        };
        assert!(
            report(&unlisted)
                .starts_with("Whether corelane is running could not be told: access is denied.\n")
        );

        let nowhere = Seen {
            folder: None,
            programs: None,
            ..seen()
        };
        assert!(report(&nowhere).contains(
            "\nWhether it is installed could not be told: Windows would not say where programs \
             are installed.\n"
        ));
        let unseen = Seen {
            programs: None,
            task: Some(true),
            ..seen()
        };
        assert!(report(&unseen).contains(
            "\nWhether its programs are in C:\\Program Files\\corelane could not be told.\n"
        ));

        let unread = Seen {
            on_record: Some(Err("it is in use".to_owned())),
            lately: Err("access is denied".to_owned()),
            ..seen()
        };
        let text = report(&unread);
        assert!(text.contains(
            "\nWhat corelane has changed and not put back could not be read: it is in use\n"
        ));
        assert!(text.ends_with("\nIts log could not be read: access is denied\n"));
    }

    #[test]
    fn what_is_running_is_said_whichever_way_it_runs() {
        let terminal = Seen {
            terminals: vec![4242],
            ..seen()
        };
        assert!(report(&terminal).starts_with(
            "No corelane was seen running.\n\
             Another corelane.exe is running (process 4242). If that is `corelane run`, it is \
             placing programs.\n"
        ));

        let two = Seen {
            trays: vec![
                r"C:\a\corelane-tray.exe".to_owned(),
                r"D:\b\corelane-tray.exe".to_owned(),
            ],
            ..seen()
        };
        let text = report(&two);
        assert!(text.contains(r"is running (C:\a\corelane-tray.exe)."));
        assert!(text.contains(r"is running (D:\b\corelane-tray.exe)."));
    }

    #[test]
    fn an_installation_that_is_half_there_is_said_to_be() {
        let line = |programs, task| {
            let found = Seen {
                programs: Some(programs),
                task,
                ..seen()
            };
            installation(&found)
        };
        assert_eq!(
            line(Programs::All, Some(false)),
            "Its programs are in C:\\Program Files\\corelane, but no task is registered to \
             start it at sign-in. `corelane install` puts that right."
        );
        assert_eq!(
            line(Programs::All, None),
            "Its programs are in C:\\Program Files\\corelane. Whether a task is registered to \
             start it at sign-in can only be told from an elevated terminal."
        );
        assert_eq!(
            line(Programs::Part, Some(true)),
            "Only some of its programs are in C:\\Program Files\\corelane: an installation \
             that was cut short. `corelane install` puts that right."
        );
        assert_eq!(line(Programs::Part, None), line(Programs::Part, Some(true)));
        assert_eq!(
            line(Programs::Missing, Some(true)),
            "A task named corelane is registered with Windows, but its programs are not in \
             C:\\Program Files\\corelane. `corelane install` puts that right."
        );
        assert_eq!(line(Programs::Missing, Some(false)), "It is not installed.");
    }

    #[test]
    fn other_programs_that_may_set_cores_are_named() {
        assert_eq!(rival("cpusetsetter.exe"), Some("CPU Set Setter"));
        assert_eq!(rival("processlasso.exe"), Some("Process Lasso"));
        assert_eq!(rival("processgovernor.exe"), Some("Process Lasso"));
        assert_eq!(rival("corelane.exe"), None);

        let one = Seen {
            rivals: vec!["CPU Set Setter"],
            ..seen()
        };
        assert!(report(&one).ends_with(
            "\nCPU Set Setter is running as well. If it sets cores on the same programs, \
             corelane and such a program undo each other's work: use one at a time.\n"
        ));
        let two = Seen {
            rivals: vec!["CPU Set Setter", "Process Lasso"],
            ..seen()
        };
        assert!(report(&two).contains(
            "\nCPU Set Setter and Process Lasso are running as well. If they set cores on the \
             same programs"
        ));
        assert_eq!(listed(&["a", "b", "c"]), "a, b and c");
        assert_eq!(listed(&[]), "");
    }

    #[test]
    fn what_others_wrote_cannot_take_over_the_terminal() {
        let found = Seen {
            trays: vec!["C:\\x\u{1b}[2J\\corelane-tray.exe".to_owned()],
            lately: Ok(vec!["a line\u{7}with a bell\r".to_owned()]),
            ..seen()
        };
        let text = report(&found);
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'));
        assert!(text.contains("C:\\x\u{fffd}[2J\\corelane-tray.exe"));
        assert!(text.contains("a line\u{fffd}with a bell\u{fffd}\n"));
    }
}

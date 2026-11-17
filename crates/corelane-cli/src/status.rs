//! The `corelane status` command.
//!
//! It only looks. Nothing is held while it does, so asking how corelane is
//! doing never gets in corelane's way.

use std::fmt::Write as _;
use std::path::PathBuf;

/// What was found out about corelane on this machine.
#[derive(Debug, Default)]
pub(crate) struct Seen {
    /// Where the corelane in the notification area was started from, for
    /// each that runs.
    pub(crate) trays: Vec<String>,
    /// The ids of other `corelane.exe` processes: a `corelane run` in a
    /// terminal, most likely.
    pub(crate) terminals: Vec<u32>,
    /// Other programs that are running and set cores on programs too, by
    /// the names people know them by.
    pub(crate) rivals: Vec<&'static str>,
    /// The folder corelane is installed in, if it is.
    pub(crate) installed: Option<PathBuf>,
    /// Whether Windows starts corelane at sign-in; `None` when that
    /// cannot be told.
    pub(crate) at_sign_in: Option<bool>,
    /// What there is to say about the configuration, in a sentence.
    pub(crate) configuration: String,
    /// What corelane has in place, a line for each setting, or why that
    /// could not be read; `None` when only an administrator can tell.
    pub(crate) in_place: Option<Result<Vec<String>, String>>,
    /// The last lines of the log, oldest first.
    pub(crate) lately: Vec<String>,
}

/// `a`, `a and b`, or `a, b and c`.
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Says what was found, for a person.
pub(crate) fn report(seen: &Seen) -> String {
    let mut out = String::new();
    match seen.trays.as_slice() {
        [] if seen.terminals.is_empty() => out.push_str("corelane is not running.\n"),
        [] => out.push_str("corelane is not in the notification area.\n"),
        [from, ..] => {
            let _ = writeln!(out, "corelane is in the notification area ({from}).");
        }
    }
    for process in &seen.terminals {
        let _ = writeln!(
            out,
            "Another corelane.exe is running (process {process}). If that is `corelane run`, \
             it is placing programs."
        );
    }

    let _ = match (&seen.installed, seen.at_sign_in) {
        (Some(folder), Some(true)) => writeln!(
            out,
            "It is installed in {} and starts whenever you sign in.",
            folder.display()
        ),
        (Some(folder), Some(false)) => writeln!(
            out,
            "Its programs are in {}, but Windows is not set to start it. `corelane install` \
             puts that right.",
            folder.display()
        ),
        (Some(folder), None) => writeln!(
            out,
            "Its programs are in {}. Whether it starts when you sign in can only be told from \
             an elevated terminal.",
            folder.display()
        ),
        (None, Some(true)) => writeln!(
            out,
            "Windows is set to start it when you sign in, but its programs are not where they \
             belong. `corelane install` puts that right."
        ),
        (None, _) => writeln!(
            out,
            "It is not installed, so it does not start when you sign in."
        ),
    };
    let _ = writeln!(out, "Configuration: {}", seen.configuration);

    out.push('\n');
    match &seen.in_place {
        None => out.push_str(
            "What it has in place just now can only be told from an elevated terminal.\n",
        ),
        Some(Err(why)) => {
            let _ = writeln!(
                out,
                "What it has in place just now could not be read: {why}"
            );
        }
        Some(Ok(lines)) if lines.is_empty() => out.push_str("Nothing is in place just now.\n"),
        Some(Ok(lines)) => {
            out.push_str("In place just now:\n\n");
            for line in lines {
                let _ = writeln!(out, "  {line}");
            }
        }
    }
    if !seen.lately.is_empty() {
        out.push_str("\nLately:\n\n");
        for line in &seen.lately {
            let _ = writeln!(out, "  {line}");
        }
    }
    if !seen.rivals.is_empty() {
        let (verb, it) = match seen.rivals.len() {
            1 => ("is", "It sets"),
            _ => ("are", "They set"),
        };
        let _ = writeln!(
            out,
            "\n{} {verb} running as well. {it} cores on programs too, and corelane and \
             another such program undo each other's work: use one at a time.",
            listed(&seen.rivals)
        );
    }
    out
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
    use corelane_core::config::{self, Config, ReadError};
    use corelane_core::datadir::{DataDir, is_administrator};
    use corelane_core::journal::Journal;
    use corelane_core::process::System;
    use corelane_core::{install, logfile, paths, text, topology};

    use super::{Seen, rival};
    use crate::validate;

    /// How many lines of the log are shown.
    const LATELY: usize = 5;

    /// Looks at this machine. Nothing is changed and nothing is held.
    pub(crate) fn look() -> Seen {
        let mut seen = Seen::default();
        let this = std::process::id();
        for pid in System.list().unwrap_or_default() {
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

        let installation = install::installation();
        seen.installed = installation.folder;
        seen.at_sign_in = installation.task;
        seen.configuration = configuration();

        // The rest is in a directory only administrators can read.
        if is_administrator() {
            match DataDir::find() {
                Ok(Some(data)) => {
                    seen.in_place = Some(in_place(&data));
                    seen.lately = logfile::tail(data.path(), LATELY).unwrap_or_default();
                }
                // corelane has not run here, or has been removed.
                Ok(None) => seen.in_place = Some(Ok(Vec::new())),
                Err(error) => seen.in_place = Some(Err(error.to_string())),
            }
        }
        seen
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

    /// What the journal says corelane has in place, a line for each
    /// setting.
    fn in_place(data: &DataDir) -> Result<Vec<String>, String> {
        let changes = Journal::peek(data.path())
            .map_err(|error| error.to_string())?
            .map_err(|problem| format!("the record of it makes no sense ({problem})"))?;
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
                text::holds(*process, image.as_deref(), &change.applied, &topology)
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen() -> Seen {
        Seen {
            configuration: "config.toml is valid: 2 rules.".to_owned(),
            ..Seen::default()
        }
    }

    #[test]
    fn a_machine_corelane_was_never_on() {
        assert_eq!(
            report(&seen()),
            "corelane is not running.\n\
             It is not installed, so it does not start when you sign in.\n\
             Configuration: config.toml is valid: 2 rules.\n\
             \n\
             What it has in place just now can only be told from an elevated terminal.\n"
        );
    }

    #[test]
    fn an_installed_corelane_at_work() {
        let folder = PathBuf::from(r"C:\Program Files\corelane");
        let found = Seen {
            trays: vec![r"C:\Program Files\corelane\corelane-tray.exe".to_owned()],
            installed: Some(folder),
            at_sign_in: Some(true),
            in_place: Some(Ok(vec![
                "game.exe (1234): CPUs 2-15".to_owned(),
                "game.exe (1234): priority above-normal".to_owned(),
            ])),
            lately: vec!["2026-11-17 14:03:22 game.exe (1234): CPUs 2-15".to_owned()],
            ..seen()
        };
        assert_eq!(
            report(&found),
            "corelane is in the notification area \
             (C:\\Program Files\\corelane\\corelane-tray.exe).\n\
             It is installed in C:\\Program Files\\corelane and starts whenever you sign in.\n\
             Configuration: config.toml is valid: 2 rules.\n\
             \n\
             In place just now:\n\
             \n  game.exe (1234): CPUs 2-15\n  game.exe (1234): priority above-normal\n\
             \nLately:\n\
             \n  2026-11-17 14:03:22 game.exe (1234): CPUs 2-15\n"
        );
    }

    #[test]
    fn what_is_running_is_said_whichever_way_it_runs() {
        let terminal = Seen {
            terminals: vec![4242],
            in_place: Some(Ok(vec![])),
            ..seen()
        };
        let text = report(&terminal);
        assert!(text.starts_with(
            "corelane is not in the notification area.\n\
             Another corelane.exe is running (process 4242). If that is `corelane run`, it is \
             placing programs.\n"
        ));
        assert!(text.contains("\nNothing is in place just now.\n"));

        let unreadable = Seen {
            in_place: Some(Err("it is in use".to_owned())),
            ..seen()
        };
        assert!(
            report(&unreadable)
                .contains("\nWhat it has in place just now could not be read: it is in use\n")
        );
    }

    #[test]
    fn an_installation_that_is_half_there_is_said_to_be() {
        let folder = PathBuf::from(r"C:\Program Files\corelane");
        let line = |installed: Option<&PathBuf>, at_sign_in| {
            let found = Seen {
                installed: installed.cloned(),
                at_sign_in,
                ..seen()
            };
            report(&found).lines().nth(1).unwrap().to_owned()
        };
        assert_eq!(
            line(Some(&folder), Some(false)),
            "Its programs are in C:\\Program Files\\corelane, but Windows is not set to start \
             it. `corelane install` puts that right."
        );
        assert_eq!(
            line(Some(&folder), None),
            "Its programs are in C:\\Program Files\\corelane. Whether it starts when you sign \
             in can only be told from an elevated terminal."
        );
        assert_eq!(
            line(None, Some(true)),
            "Windows is set to start it when you sign in, but its programs are not where they \
             belong. `corelane install` puts that right."
        );
        assert_eq!(
            line(None, Some(false)),
            "It is not installed, so it does not start when you sign in."
        );
    }

    #[test]
    fn other_programs_that_set_cores_are_named() {
        assert_eq!(rival("cpusetsetter.exe"), Some("CPU Set Setter"));
        assert_eq!(rival("processlasso.exe"), Some("Process Lasso"));
        assert_eq!(rival("processgovernor.exe"), Some("Process Lasso"));
        assert_eq!(rival("corelane.exe"), None);

        let one = Seen {
            rivals: vec!["CPU Set Setter"],
            ..seen()
        };
        assert!(report(&one).ends_with(
            "\nCPU Set Setter is running as well. It sets cores on programs too, and corelane \
             and another such program undo each other's work: use one at a time.\n"
        ));
        let two = Seen {
            rivals: vec!["CPU Set Setter", "Process Lasso"],
            ..seen()
        };
        assert!(report(&two).contains(
            "\nCPU Set Setter and Process Lasso are running as well. They set cores on programs \
             too"
        ));
        assert_eq!(listed(&["a", "b", "c"]), "a, b and c");
        assert_eq!(listed(&[]), "");
    }
}

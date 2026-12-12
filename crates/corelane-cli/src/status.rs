//! The `corelane status` command.
//!
//! It only looks, and says no more than it saw. Nothing is held while it
//! looks, so asking how corelane is doing never gets in the way of a
//! corelane that is starting, working, or being removed. And what could
//! not be found out is said to be unknown, not taken for a "no".

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use corelane_core::config::Config;
use corelane_core::datadir::{Exposed, Unprotected};
use corelane_core::text;

use crate::validate;

/// What was found of the account's configuration.
#[derive(Debug)]
pub(crate) enum Configured {
    /// Windows would not say where the account's settings are, with the
    /// code it gave.
    Nowhere(u32),
    /// There is no file where the configuration goes, which is named.
    Missing(String),
    /// There is a file, and it could not be read: why, as a sentence
    /// without its full stop.
    Unreadable(String),
    /// The file, which is named, has problems.
    Invalid(String),
    /// The file, which is named, is valid.
    Valid(String, Config),
}

impl Configured {
    /// What there is to say about it, in a sentence.
    pub(crate) fn sentence(&self) -> String {
        match self {
            Self::Nowhere(code) => format!(
                "Windows would not say where your application settings are (error {code:#010x})."
            ),
            Self::Missing(name) => {
                format!("there is none yet. `corelane init` creates one, as {name}.")
            }
            Self::Unreadable(why) => format!("{why}."),
            // What a corelane that runs is using is not known here: only
            // what the file is like now.
            Self::Invalid(name) => format!(
                "{name} has problems, which `corelane validate` lists. A corelane that is \
                 running keeps the configuration it has."
            ),
            Self::Valid(name, config) => validate::summary(name, config),
        }
    }
}

/// How much of corelane's programs is where they are installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Programs {
    All,
    /// Some and not others.
    Part,
    Missing,
}

/// What it takes before corelane uses a data directory it refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Remedy {
    /// Someone else was able to change it, or what is made in it: nothing
    /// in it can be told from what they put there, so it is deleted.
    Delete,
    /// Someone else can read it and was never able to change it: the entry
    /// that lets them is taken out of the access list of the directory
    /// here, and nothing is lost.
    TakeEntryAway(PathBuf),
}

impl Remedy {
    /// What it takes when this is what is wrong with the directory at
    /// `directory`, or with a file in it.
    fn against(why: Unprotected, directory: &Path) -> Self {
        match why {
            Unprotected::ReadByOthers => Self::TakeEntryAway(directory.to_owned()),
            _ => Self::Delete,
        }
    }
}

/// Why what corelane has on record could not be given.
#[derive(Debug)]
pub(crate) enum Unread {
    /// The data directory is one corelane refuses to use; why, and what it
    /// takes before corelane does.
    Refused(String, Remedy),
    /// The record is there and makes no sense; how.
    Damaged(String),
    /// It could not be read, which says nothing about what is in it; why.
    Unknown(String),
}

impl Unread {
    /// Why a file of the data directory at `directory` could not be read.
    /// One that was looked at and is not out of the reach of others is
    /// refused, as the whole directory is by a corelane that starts;
    /// anything else says nothing about the file.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn of(error: &std::io::Error, directory: &Path) -> Self {
        let why = error.to_string();
        match error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<Exposed>())
        {
            Some(exposed) => Self::Refused(why, Remedy::against(exposed.why, directory)),
            None => Self::Unknown(why),
        }
    }

    /// Why, in words.
    pub(crate) fn why(&self) -> &str {
        match self {
            Self::Refused(why, _) | Self::Damaged(why) | Self::Unknown(why) => why,
        }
    }

    /// What it takes before corelane uses its data directory, if this is
    /// about a directory it refuses.
    pub(crate) fn remedy(&self) -> Option<&Remedy> {
        match self {
            Self::Refused(_, remedy) => Some(remedy),
            Self::Damaged(_) | Self::Unknown(_) => None,
        }
    }
}

/// What was found out about corelane on this machine.
#[derive(Debug)]
pub(crate) struct Seen {
    /// Whether the look was taken with administrator rights.
    pub(crate) elevated: bool,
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
    /// Whether Windows keeps a task by corelane's name; `None` when that
    /// could not be told. It is not known what such a task starts.
    pub(crate) task: Option<bool>,
    /// What was found of the configuration.
    pub(crate) configuration: Configured,
    /// What corelane has on record as changed and not put back, a line
    /// for each setting, or why that could not be read; `None` when only
    /// an administrator can tell.
    pub(crate) on_record: Option<Result<Vec<String>, Unread>>,
    /// The file an earlier record was set aside as because it could not
    /// be read, if there is one. What corelane had changed then is not
    /// known, whatever `on_record` lists.
    pub(crate) set_aside: Option<PathBuf>,
    /// The last lines of the log, oldest first, or why they could not be
    /// read.
    pub(crate) lately: Result<Vec<String>, Unread>,
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            elevated: false,
            unlisted: None,
            trays: Vec::new(),
            terminals: Vec::new(),
            rivals: Vec::new(),
            folder: None,
            programs: None,
            task: None,
            configuration: Configured::Missing(String::new()),
            on_record: None,
            set_aside: None,
            lately: Ok(Vec::new()),
        }
    }
}

/// `a`, `a and b`, or `a, b and c`.
pub(crate) fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What is said about the installation: what is where `corelane install`
/// puts it, and no more. Whether anything starts corelane at sign-in is
/// not something this can tell.
pub(crate) fn installation(seen: &Seen) -> String {
    let Some(folder) = &seen.folder else {
        return "Whether it is installed could not be told: Windows would not say where \
                programs are installed."
            .to_owned();
    };
    let folder = folder.display();
    let mut line = match seen.programs {
        None => format!("Whether its programs are in {folder} could not be told."),
        Some(Programs::All) => format!("Its programs are in {folder}."),
        Some(Programs::Part) => format!("Not all of its programs are in {folder}."),
        Some(Programs::Missing) => format!("Its programs are not in {folder}."),
    };
    line.push_str(match (seen.task, seen.elevated) {
        (Some(true), _) => " Windows has an entry for a task named corelane.",
        (Some(false), _) => " Windows has no entry for a task named corelane.",
        (None, true) => {
            " Whether Windows has an entry for a task named corelane could not be told."
        }
        (None, false) => {
            " Whether Windows has an entry for a task named corelane could not be told \
             without administrator rights."
        }
    });
    let lacking = matches!(seen.programs, Some(Programs::Part | Programs::Missing))
        || seen.task == Some(false);
    if lacking {
        line.push_str(" `corelane install` puts both there.");
    }
    line
}

/// What is said about which corelane runs, a line for each thing seen.
pub(crate) fn running(seen: &Seen) -> String {
    let mut out = String::new();
    if let Some(why) = &seen.unlisted {
        let _ = writeln!(out, "Whether corelane is running could not be told: {why}.");
    } else if seen.trays.is_empty() && seen.terminals.is_empty() {
        out.push_str("No corelane was seen running.\n");
    }
    for from in &seen.trays {
        // Where it was started from is a path anyone may have made: it
        // stays within its line.
        let _ = writeln!(
            out,
            "corelane-tray.exe, which puts corelane in the notification area, is running \
             ({}).",
            text::plain(from)
        );
    }
    for process in &seen.terminals {
        let _ = writeln!(
            out,
            "Another corelane.exe is running (process {process}). It may be `corelane run`."
        );
    }
    out
}

/// What is said when other programs that may set cores are running as
/// well; nothing when none was seen.
pub(crate) fn rivals(seen: &Seen) -> Option<String> {
    let (verb, it) = match seen.rivals.len() {
        0 => return None,
        1 => ("is", "it sets"),
        _ => ("are", "they set"),
    };
    Some(format!(
        "{} {verb} running as well. If {it} cores on the same programs, corelane and such a \
         program undo each other's work: use one at a time.",
        listed(&seen.rivals)
    ))
}

/// What is said of a record that was set aside as `file`, after a colon.
fn set_aside(file: &Path) -> String {
    format!(
        "an earlier record of its changes could not be read, and was set aside as {}. \
         `corelane doctor` says what to do about it.",
        file.display()
    )
}

/// Says what was found, for a person.
pub(crate) fn report(seen: &Seen) -> String {
    let mut out = running(seen);
    let _ = writeln!(out, "{}", installation(seen));
    let _ = writeln!(out, "Configuration: {}", seen.configuration.sentence());

    out.push('\n');
    match &seen.on_record {
        None => out.push_str(
            "What corelane has changed and not put back can only be told from an elevated \
             terminal.\n",
        ),
        Some(Err(unread)) => {
            let _ = writeln!(
                out,
                "What corelane has changed and not put back could not be read: {}",
                unread.why()
            );
        }
        // A record nobody could read is no clean slate, and what a later
        // one lists is not all there may be.
        Some(Ok(lines)) if lines.is_empty() => match &seen.set_aside {
            None => {
                out.push_str("Nothing is on record as changed by corelane and not put back.\n");
            }
            Some(file) => {
                let _ = writeln!(
                    out,
                    "What corelane has changed and not put back is not known: {}",
                    set_aside(file)
                );
            }
        },
        Some(Ok(lines)) => {
            out.push_str("On record as changed by corelane and not put back:\n\n");
            for line in lines {
                let _ = writeln!(out, "  {line}");
            }
            if let Some(file) = &seen.set_aside {
                let _ = writeln!(out, "\nThat may not be all: {}", set_aside(file));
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
        Err(unread) => {
            let _ = writeln!(out, "\nIts log could not be read: {}", unread.why());
        }
    }
    if let Some(rivals) = rivals(seen) {
        let _ = writeln!(out, "\n{rivals}");
    }
    // Names of programs and lines of the log are not corelane's own words.
    text::plain_lines(&out)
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
    use corelane_core::datadir::{DataDir, DataDirError, Located, is_administrator};
    use corelane_core::journal::{self, Journal};
    use corelane_core::process::{Image, System};
    use corelane_core::text::Sighting;
    use corelane_core::{install, logfile, paths, text, topology};

    use super::{Configured, Programs, Remedy, Seen, Unread, rival};

    /// How many lines of the log are shown.
    const LATELY: usize = 5;

    /// Looks at this machine. Nothing is changed and nothing is held.
    pub(crate) fn look() -> Seen {
        let mut seen = Seen {
            elevated: is_administrator(),
            ..Seen::default()
        };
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

        // The rest is in a directory only administrators can read.
        if seen.elevated {
            match DataDir::locate() {
                Ok(Some(data)) => records(&data, &mut seen),
                // corelane has not run here, or has been removed.
                Ok(None) => seen.on_record = Some(Ok(Vec::new())),
                Err(error) => {
                    let said = error.to_string();
                    seen.on_record = Some(Err(match error {
                        // The directory itself: `locate` looks no further.
                        DataDirError::Unprotected { path, why } => {
                            Unread::Refused(said, Remedy::against(why, &path))
                        }
                        _ => Unread::Unknown(said),
                    }));
                }
            }
        }
        seen
    }

    /// Notes which of the processes that run are corelane's, or of a
    /// program that does what corelane does. A process that cannot be
    /// looked at is none of them as far as this can tell: they are
    /// programs of the same account, which can be. Nor is a process that
    /// has no executable file, whatever Windows calls it: corelane and
    /// its like are programs in files.
    fn running(processes: &[u32], seen: &mut Seen) {
        let this = std::process::id();
        for &pid in processes {
            let image = System.details(pid).ok().and_then(|details| details.image);
            let Some(Image::Path(image)) = image else {
                continue;
            };
            let name = image
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            match name.as_str() {
                "corelane-tray.exe" => seen.trays.push(image.to_string()),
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

    /// What is found of the account's configuration.
    fn configuration() -> Configured {
        let file = match paths::config_file() {
            Ok(file) => file,
            Err(code) => return Configured::Nowhere(code),
        };
        let name = file.display().to_string();
        match config::read_own(&file) {
            Err(ReadError::NotFound) => Configured::Missing(name),
            Err(error) => Configured::Unreadable(text::unreadable(&file, &error)),
            Ok(text) => match Config::parse(&text) {
                Ok(config) => Configured::Valid(name, config),
                Err(_) => Configured::Invalid(name),
            },
        }
    }

    /// Notes what corelane keeps in its data directory: what it has on
    /// record, whether an earlier record was set aside, and the last lines
    /// of its log.
    ///
    /// The directory is not kept in place while it is read, so that
    /// whoever removes corelane meanwhile can remove it; and once it is
    /// removed, anyone can make another by its name. So each file is
    /// opened in the directory that was judged and not by a path, and is
    /// read from there or not at all.
    fn records(data: &Located, seen: &mut Seen) {
        let (on_record, set_aside) = match Journal::peek(|name| data.open(name)) {
            Ok(found) => {
                // The path is only what the file is called to a person.
                let set_aside = found.set_aside.then(|| data.path().join(journal::DAMAGED));
                (on_record(found.listed), set_aside)
            }
            Err(error) => (Err(Unread::of(&error, data.path())), None),
        };
        let lately = logfile::tail_with(|name| data.open(name), LATELY)
            .map_err(|error| Unread::of(&error, data.path()));
        // What Windows says of a file in a directory that is gone is not
        // what went wrong.
        if (on_record.is_err() || lately.is_err()) && data.is_removed() {
            let removed = "corelane's files were removed while they were being read";
            seen.on_record = Some(Err(Unread::Unknown(removed.to_owned())));
            return;
        }
        seen.on_record = Some(on_record);
        seen.set_aside = set_aside;
        seen.lately = lately;
    }

    /// What the journal lists, a line for each setting: what corelane
    /// changed, or had begun to change, and has not put back. That is what
    /// corelane works from; it is not looked up on the programs
    /// themselves.
    fn on_record(
        listed: Result<journal::Listed, journal::FormatError>,
    ) -> Result<Vec<String>, Unread> {
        let changes = listed
            .map_err(|problem| Unread::Damaged(format!("the record makes no sense ({problem})")))?;
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        let topology = topology::detect().map_err(|error| {
            Unread::Unknown(format!("the processor could not be read: {error}"))
        })?;
        Ok(changes
            .iter()
            .map(|(process, _, change)| {
                // Only a process that is the one the record means was
                // seen: another may have its number by now.
                let details = System
                    .details(process.pid)
                    .ok()
                    .filter(|details| details.process == *process);
                let seen = match &details {
                    Some(details) => Sighting::Running(details.image.as_ref()),
                    None => Sighting::NotSeen,
                };
                text::on_record(*process, seen, change, &topology)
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
        let two_rules = "[[rule]]\nname = \"a.exe\"\ncores = \"all\"\n\n\
                         [[rule]]\nname = \"b.exe\"\ncores = \"all\"\n";
        Seen {
            folder: Some(folder()),
            programs: Some(Programs::Missing),
            configuration: Configured::Valid(
                "config.toml".to_owned(),
                Config::parse(two_rules).unwrap(),
            ),
            ..Seen::default()
        }
    }

    #[test]
    fn a_file_that_was_looked_at_and_refused_is_told_from_one_that_was_not_read() {
        use std::io;

        let directory = Path::new(r"C:\ProgramData\corelane");
        let exposed = |why| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                Exposed {
                    name: "journal".to_owned(),
                    why,
                },
            )
        };

        // What `Located::open` gives for a file others can change, which
        // a corelane that starts refuses the whole directory for. Nothing
        // in that directory can be trusted after it.
        let changed = exposed(Unprotected::AccessList);
        let Unread::Refused(why, remedy) = Unread::of(&changed, directory) else {
            panic!("a file that was refused was taken for one that was not read");
        };
        assert!(
            why.starts_with("journal is not out of the reach of others: "),
            "{why}"
        );
        assert_eq!(remedy, Remedy::Delete);

        // A file others can only read is refused too, and takes less to
        // put right: nobody was able to put anything in it.
        let read = Unread::of(&exposed(Unprotected::ReadByOthers), directory);
        assert_eq!(
            read.remedy(),
            Some(&Remedy::TakeEntryAway(directory.to_owned()))
        );
        // Whatever else is wrong with it, they were able to.
        for why in [
            Unprotected::Link,
            Unprotected::NotADirectory,
            Unprotected::Owner,
            Unprotected::NoAccessList,
            Unprotected::NotPassedOn,
        ] {
            assert_eq!(
                Unread::of(&exposed(why), directory).remedy(),
                Some(&Remedy::Delete),
                "{why:?}"
            );
        }

        // Windows not letting the file be opened is of the same kind, and
        // says nothing about the file.
        let denied = io::Error::from_raw_os_error(5);
        assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);
        for unread in [
            denied,
            io::Error::from(io::ErrorKind::ResourceBusy),
            io::Error::new(io::ErrorKind::PermissionDenied, "something else"),
        ] {
            let unread = Unread::of(&unread, directory);
            assert!(matches!(unread, Unread::Unknown(_)), "{unread:?}");
            assert_eq!(unread.remedy(), None);
        }
    }

    #[test]
    fn what_was_found_of_the_configuration_is_a_sentence() {
        let line = |configuration| {
            let found = Seen {
                configuration,
                ..seen()
            };
            let text = report(&found);
            text.lines()
                .find(|line| line.starts_with("Configuration: "))
                .unwrap()
                .to_owned()
        };
        assert_eq!(
            line(Configured::Nowhere(0x8007_0005)),
            "Configuration: Windows would not say where your application settings are (error \
             0x80070005)."
        );
        assert_eq!(
            line(Configured::Missing("config.toml".to_owned())),
            "Configuration: there is none yet. `corelane init` creates one, as config.toml."
        );
        assert_eq!(
            line(Configured::Unreadable(
                "config.toml could not be read".to_owned()
            )),
            "Configuration: config.toml could not be read."
        );
        // What the file is like now, and not what a corelane that runs
        // is using.
        assert_eq!(
            line(Configured::Invalid("config.toml".to_owned())),
            "Configuration: config.toml has problems, which `corelane validate` lists. A \
             corelane that is running keeps the configuration it has."
        );
    }

    #[test]
    fn a_machine_corelane_was_never_on() {
        assert_eq!(
            report(&seen()),
            "No corelane was seen running.\n\
             Its programs are not in C:\\Program Files\\corelane. Whether Windows has an entry \
             for a task named corelane could not be told without administrator rights. \
             `corelane install` puts both there.\n\
             Configuration: config.toml is valid: 2 rules.\n\
             \n\
             What corelane has changed and not put back can only be told from an elevated \
             terminal.\n"
        );
        let elevated = Seen {
            elevated: true,
            task: Some(false),
            on_record: Some(Ok(vec![])),
            ..seen()
        };
        assert_eq!(
            report(&elevated),
            "No corelane was seen running.\n\
             Its programs are not in C:\\Program Files\\corelane. Windows has no entry for a \
             task named corelane. `corelane install` puts both there.\n\
             Configuration: config.toml is valid: 2 rules.\n\
             \n\
             Nothing is on record as changed by corelane and not put back.\n"
        );
    }

    #[test]
    fn an_installed_corelane_at_work() {
        let found = Seen {
            elevated: true,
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
             Its programs are in C:\\Program Files\\corelane. Windows has an entry for a task \
             named corelane.\n\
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
            "\nWhether its programs are in C:\\Program Files\\corelane could not be told. \
             Windows has an entry for a task named corelane.\n"
        ));

        let unread = Seen {
            on_record: Some(Err(Unread::Unknown("it is in use".to_owned()))),
            lately: Err(Unread::Unknown("access is denied".to_owned())),
            ..seen()
        };
        let text = report(&unread);
        assert!(text.contains(
            "\nWhat corelane has changed and not put back could not be read: it is in use\n"
        ));
        assert!(text.ends_with("\nIts log could not be read: access is denied\n"));
    }

    #[test]
    fn a_record_that_was_set_aside_is_not_taken_for_a_clean_slate() {
        let file = || Some(PathBuf::from(r"C:\ProgramData\corelane\journal.damaged"));

        // The record that took its place lists nothing.
        let set_aside = Seen {
            elevated: true,
            on_record: Some(Ok(Vec::new())),
            set_aside: file(),
            ..seen()
        };
        let text = report(&set_aside);
        assert!(
            text.ends_with(
                "\n\nWhat corelane has changed and not put back is not known: an earlier \
                 record of its changes could not be read, and was set aside as \
                 C:\\ProgramData\\corelane\\journal.damaged. `corelane doctor` says what to do \
                 about it.\n"
            ),
            "{text}"
        );
        assert!(!text.contains("Nothing is on record"));

        // What a later run has changed is listed, and is not all there
        // may be.
        let listed = Seen {
            elevated: true,
            on_record: Some(Ok(vec!["game.exe (1234): CPUs 2-15".to_owned()])),
            set_aside: file(),
            ..seen()
        };
        assert!(report(&listed).ends_with(
            "\nOn record as changed by corelane and not put back:\n\
             \n  game.exe (1234): CPUs 2-15\n\
             \nThat may not be all: an earlier record of its changes could not be read, and \
             was set aside as C:\\ProgramData\\corelane\\journal.damaged. `corelane doctor` \
             says what to do about it.\n"
        ));
    }

    #[test]
    fn what_is_running_is_said_whichever_way_it_runs() {
        // A corelane in a terminal is a corelane: it is not said that none
        // was seen, nor what it is doing, which is not known.
        let terminal = Seen {
            terminals: vec![4242],
            ..seen()
        };
        let text = report(&terminal);
        assert!(
            text.starts_with(
                "Another corelane.exe is running (process 4242). It may be `corelane run`.\n\
                 Its programs are not in"
            ),
            "{text}"
        );
        assert!(!text.contains("No corelane was seen running"));

        let two = Seen {
            trays: vec![
                r"C:\a\corelane-tray.exe".to_owned(),
                r"D:\b\corelane-tray.exe".to_owned(),
            ],
            terminals: vec![4242],
            ..seen()
        };
        let text = report(&two);
        assert!(text.contains(r"is running (C:\a\corelane-tray.exe)."));
        assert!(text.contains(r"is running (D:\b\corelane-tray.exe)."));
        assert!(text.contains("Another corelane.exe is running (process 4242)."));
        assert!(!text.contains("No corelane was seen running"));

        // What could not be listed is not added to by a "no".
        let unlisted = Seen {
            unlisted: Some("access is denied".to_owned()),
            ..seen()
        };
        assert!(!report(&unlisted).contains("No corelane was seen running"));
    }

    #[test]
    fn what_is_there_of_an_installation_is_said_and_no_more() {
        const FOLDER: &str = r"C:\Program Files\corelane";
        const ENTRY: &str = "Windows has an entry for a task named corelane.";
        const NO_ENTRY: &str = "Windows has no entry for a task named corelane.";
        const BOTH: &str = "`corelane install` puts both there.";
        const UNTOLD: &str =
            "Whether Windows has an entry for a task named corelane could not be told";
        let line = |programs, task, elevated| {
            let found = Seen {
                elevated,
                programs,
                task,
                ..seen()
            };
            installation(&found)
        };

        assert_eq!(
            line(Some(Programs::All), Some(true), true),
            format!("Its programs are in {FOLDER}. {ENTRY}")
        );
        assert_eq!(
            line(Some(Programs::All), Some(false), true),
            format!("Its programs are in {FOLDER}. {NO_ENTRY} {BOTH}")
        );
        assert_eq!(
            line(Some(Programs::Part), Some(true), true),
            format!("Not all of its programs are in {FOLDER}. {ENTRY} {BOTH}")
        );
        assert_eq!(
            line(Some(Programs::Missing), Some(true), true),
            format!("Its programs are not in {FOLDER}. {ENTRY} {BOTH}")
        );
        assert_eq!(
            line(Some(Programs::Missing), Some(false), true),
            format!("Its programs are not in {FOLDER}. {NO_ENTRY} {BOTH}")
        );

        // What could not be told is said so, and is nothing to put right;
        // an elevated terminal is only pointed to where there was none.
        assert_eq!(
            line(Some(Programs::All), None, true),
            format!("Its programs are in {FOLDER}. {UNTOLD}.")
        );
        assert_eq!(
            line(Some(Programs::All), None, false),
            format!("Its programs are in {FOLDER}. {UNTOLD} without administrator rights.")
        );
        assert_eq!(
            line(None, Some(true), true),
            format!("Whether its programs are in {FOLDER} could not be told. {ENTRY}")
        );

        // Nothing here says that corelane starts at sign-in, or does not.
        for programs in [
            None,
            Some(Programs::All),
            Some(Programs::Part),
            Some(Programs::Missing),
        ] {
            for task in [None, Some(true), Some(false)] {
                let said = line(programs, task, true);
                assert!(!said.contains("sign"), "{said}");
                assert!(!said.contains("registered"), "{said}");
            }
        }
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

        // Nor by what is no control character to Unicode and acts all the
        // same: a separator of lines, a direction for the text that
        // follows, the one-character form of an escape sequence.
        let found = Seen {
            trays: vec!["C:\\x\u{2028}y\u{202e}z\\corelane-tray.exe".to_owned()],
            lately: Ok(vec!["a line\u{9b}2Jwith\u{2029}more\u{200f}".to_owned()]),
            on_record: Some(Ok(vec!["a\u{2066}b.exe (1234): CPUs 2-15".to_owned()])),
            ..seen()
        };
        let text = report(&found);
        assert!(text.contains("(C:\\x\u{fffd}y\u{fffd}z\\corelane-tray.exe).\n"));
        assert!(text.contains("  a line\u{fffd}2Jwith\u{fffd}more\u{fffd}\n"));
        assert!(text.contains("  a\u{fffd}b.exe (1234): CPUs 2-15\n"));
    }

    #[test]
    fn where_a_program_runs_from_cannot_begin_a_line_of_its_own() {
        let honest = Seen {
            trays: vec![r"C:\x\corelane-tray.exe".to_owned()],
            ..seen()
        };
        let forged = Seen {
            trays: vec!["C:\\x\nNo corelane was seen running.\n\\corelane-tray.exe".to_owned()],
            ..seen()
        };
        let text = report(&forged);
        assert_eq!(text.lines().count(), report(&honest).lines().count());
        assert!(text.contains(
            "(C:\\x\u{fffd}No corelane was seen running.\u{fffd}\\corelane-tray.exe).\n"
        ));
    }
}

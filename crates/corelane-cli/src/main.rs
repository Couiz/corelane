//! Command-line interface for corelane.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use corelane_core::config::Config;
use corelane_core::topology::Topology;

mod reset;
mod topology;
mod validate;

const USAGE: &str = "\
Keep games and background work on separate CPU cores.

Usage: corelane <COMMAND>

Commands:
  topology  Show this processor's layout and the core groups it provides
  validate  Check a configuration file and show what it does on this processor
  reset     Put back everything corelane changed on running programs

Options:
  -h, --help     Print this help
  -V, --version  Print the version
";

const VALIDATE_USAGE: &str = "\
Check a configuration file and show what it does on this processor.

Nothing is changed: the file is only read.

Usage: corelane validate <FILE>

Options:
  -h, --help  Print this help
";

const RESET_USAGE: &str = "\
Put back everything corelane changed on running programs.

Each program gets back the CPU Sets and the priority it had before corelane
changed them, unless something else has changed them since. This is the way
out when corelane was stopped without getting to clean up after itself.

Needs an elevated terminal, and corelane itself must not be running.

Usage: corelane reset

Options:
  -h, --help  Print this help
";

const TOPOLOGY_USAGE: &str = "\
Show this processor's layout and the core groups it provides.

Usage: corelane topology [OPTIONS]

Options:
      --dump  Print the layout in the text format used for test fixtures
  -h, --help  Print this help
";

/// What the command line asked for.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Help,
    Version,
    TopologyHelp,
    Topology { dump: bool },
    ValidateHelp,
    Validate { file: PathBuf },
    ResetHelp,
    Reset,
}

/// A command line that could not be understood.
#[derive(Debug, PartialEq, Eq)]
enum UsageError {
    UnknownArgument(String),
    /// `validate` was not told which file to check.
    MissingFile,
}

/// Parses the arguments that follow the program name.
fn parse<I>(args: I) -> Result<Command, UsageError>
where
    I: IntoIterator<Item = OsString>,
{
    let mut args = args.into_iter();
    let mut command = Command::Help;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::Help),
            Some("-V" | "--version") => command = Command::Version,
            // A command takes every argument after it, so an option that
            // came before it would be silently dropped.
            Some("topology") if command == Command::Help => return parse_topology(args),
            Some("validate") if command == Command::Help => return parse_validate(args),
            Some("reset") if command == Command::Help => return parse_reset(args),
            _ => return Err(unknown(&arg)),
        }
    }
    Ok(command)
}

/// Parses the arguments that follow `validate`: one file.
fn parse_validate<I>(args: I) -> Result<Command, UsageError>
where
    I: IntoIterator<Item = OsString>,
{
    let mut file = None;
    for arg in args {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::ValidateHelp),
            Some(option) if option.starts_with('-') => return Err(unknown(&arg)),
            _ if file.is_some() => return Err(unknown(&arg)),
            _ => file = Some(PathBuf::from(arg)),
        }
    }
    file.map(|file| Command::Validate { file })
        .ok_or(UsageError::MissingFile)
}

/// Parses the arguments that follow `reset`, which takes none of its own.
fn parse_reset<I>(args: I) -> Result<Command, UsageError>
where
    I: IntoIterator<Item = OsString>,
{
    match args.into_iter().next() {
        None => Ok(Command::Reset),
        Some(arg) => match arg.to_str() {
            Some("-h" | "--help") => Ok(Command::ResetHelp),
            _ => Err(unknown(&arg)),
        },
    }
}

/// Parses the arguments that follow `topology`.
fn parse_topology<I>(args: I) -> Result<Command, UsageError>
where
    I: IntoIterator<Item = OsString>,
{
    let mut dump = false;
    for arg in args {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::TopologyHelp),
            Some("--dump") => dump = true,
            _ => return Err(unknown(&arg)),
        }
    }
    Ok(Command::Topology { dump })
}

fn unknown(arg: &OsString) -> UsageError {
    UsageError::UnknownArgument(arg.to_string_lossy().into_owned())
}

/// Reads this machine's topology.
#[cfg(windows)]
fn detect() -> Result<Topology, String> {
    corelane_core::topology::detect()
        .map_err(|error| format!("could not read the processor topology: {error}"))
}

/// Reads this machine's topology.
#[cfg(not(windows))]
fn detect() -> Result<Topology, String> {
    Err("reading the processor topology is only supported on Windows".to_owned())
}

/// Reads this machine's topology and renders it.
fn topology_text(dump: bool) -> Result<String, String> {
    let topology = detect()?;
    Ok(if dump {
        topology.to_dump()
    } else {
        topology::render(&topology)
    })
}

/// Checks a configuration file. The report goes to standard output and
/// problems go to standard error, so a script can tell them apart.
fn validate(file: &Path) -> ExitCode {
    let name = file.display().to_string();
    let text = match validate::read(file) {
        Ok(text) => text,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    match Config::parse(&text) {
        Ok(config) => {
            let topology = detect();
            let topology = topology.as_ref().map_err(String::as_str);
            print(&validate::report(&name, &config, topology))
        }
        Err(errors) => {
            eprint!("{}", validate::problems(&name, &errors));
            ExitCode::FAILURE
        }
    }
}

/// Puts back everything corelane changed. The result goes to standard
/// output, and the exit code says whether anything is left to retry.
#[cfg(windows)]
fn reset() -> ExitCode {
    match reset::run() {
        Ok(outcome) => {
            if let Some(warning) = &outcome.warning {
                eprintln!("warning: {warning}");
            }
            let printed = print(&outcome.text);
            if outcome.complete {
                printed
            } else {
                ExitCode::FAILURE
            }
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Puts back everything corelane changed.
#[cfg(not(windows))]
fn reset() -> ExitCode {
    eprintln!("error: reset is only supported on Windows");
    ExitCode::FAILURE
}

/// Writes to standard output. A reader that went away, as in
/// `corelane topology | more` closed early, is not an error worth reporting.
fn print(text: &str) -> ExitCode {
    match std::io::stdout().write_all(text.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn main() -> ExitCode {
    match parse(std::env::args_os().skip(1)) {
        Ok(Command::Help) => print(USAGE),
        Ok(Command::Version) => print(&format!("corelane {}\n", corelane_core::VERSION)),
        Ok(Command::TopologyHelp) => print(TOPOLOGY_USAGE),
        Ok(Command::Topology { dump }) => match topology_text(dump) {
            Ok(text) => print(&text),
            Err(message) => {
                eprintln!("error: {message}");
                ExitCode::FAILURE
            }
        },
        Ok(Command::ValidateHelp) => print(VALIDATE_USAGE),
        Ok(Command::Validate { file }) => validate(&file),
        Ok(Command::ResetHelp) => print(RESET_USAGE),
        Ok(Command::Reset) => reset(),
        Err(UsageError::UnknownArgument(arg)) => {
            eprintln!("error: unknown argument '{arg}'\n\n{USAGE}");
            ExitCode::from(2)
        }
        Err(UsageError::MissingFile) => {
            eprintln!("error: validate needs a configuration file\n\n{VALIDATE_USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Result<Command, UsageError> {
        parse(args.iter().map(OsString::from))
    }

    fn unknown_argument(arg: &str) -> Result<Command, UsageError> {
        Err(UsageError::UnknownArgument(arg.to_owned()))
    }

    #[test]
    fn no_arguments_shows_help() {
        assert_eq!(parse_strs(&[]), Ok(Command::Help));
    }

    #[test]
    fn version_flags_are_recognised() {
        assert_eq!(parse_strs(&["--version"]), Ok(Command::Version));
        assert_eq!(parse_strs(&["-V"]), Ok(Command::Version));
    }

    #[test]
    fn help_wins_over_version() {
        assert_eq!(parse_strs(&["--version", "--help"]), Ok(Command::Help));
    }

    #[test]
    fn unknown_argument_is_reported() {
        assert_eq!(
            parse_strs(&["--frobnicate"]),
            unknown_argument("--frobnicate")
        );
        assert_eq!(
            parse_strs(&["--version", "extra"]),
            unknown_argument("extra")
        );
    }

    #[test]
    fn topology_command_is_recognised() {
        assert_eq!(
            parse_strs(&["topology"]),
            Ok(Command::Topology { dump: false })
        );
        assert_eq!(
            parse_strs(&["topology", "--dump"]),
            Ok(Command::Topology { dump: true })
        );
        assert_eq!(
            parse_strs(&["topology", "--dump", "--help"]),
            Ok(Command::TopologyHelp)
        );
    }

    #[test]
    fn topology_rejects_what_it_does_not_understand() {
        assert_eq!(
            parse_strs(&["topology", "--json"]),
            unknown_argument("--json")
        );
        assert_eq!(parse_strs(&["topology", "-V"]), unknown_argument("-V"));
    }

    #[test]
    fn validate_takes_one_file() {
        assert_eq!(
            parse_strs(&["validate", "my config.toml"]),
            Ok(Command::Validate {
                file: PathBuf::from("my config.toml")
            })
        );
        assert_eq!(
            parse_strs(&["validate", "a.toml", "--help"]),
            Ok(Command::ValidateHelp)
        );
        assert_eq!(parse_strs(&["validate"]), Err(UsageError::MissingFile));
        assert_eq!(
            parse_strs(&["validate", "a.toml", "b.toml"]),
            unknown_argument("b.toml")
        );
        assert_eq!(
            parse_strs(&["validate", "--strict", "a.toml"]),
            unknown_argument("--strict")
        );
    }

    #[test]
    fn reset_takes_nothing_but_a_request_for_help() {
        assert_eq!(parse_strs(&["reset"]), Ok(Command::Reset));
        assert_eq!(parse_strs(&["reset", "--help"]), Ok(Command::ResetHelp));
        assert_eq!(parse_strs(&["reset", "-h"]), Ok(Command::ResetHelp));
        assert_eq!(parse_strs(&["reset", "--all"]), unknown_argument("--all"));
        assert_eq!(parse_strs(&["reset", "4242"]), unknown_argument("4242"));
    }

    #[test]
    fn a_command_after_an_option_is_rejected() {
        assert_eq!(
            parse_strs(&["--version", "topology"]),
            unknown_argument("topology")
        );
    }

    #[cfg(windows)]
    #[test]
    fn topology_text_describes_this_machine() {
        let dump = topology_text(true).unwrap();
        let topology = corelane_core::topology::Topology::from_dump(&dump).unwrap();
        assert_eq!(topology_text(false), Ok(topology::render(&topology)));
    }
}

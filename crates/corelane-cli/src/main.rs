//! Command-line interface for corelane.

use std::ffi::OsString;
use std::io::Write as _;
use std::process::ExitCode;

mod topology;

const USAGE: &str = "\
Keep games and background work on separate CPU cores.

Usage: corelane <COMMAND>

Commands:
  topology  Show this processor's layout and the core groups it provides

Options:
  -h, --help     Print this help
  -V, --version  Print the version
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
}

/// A command line that could not be understood.
#[derive(Debug, PartialEq, Eq)]
enum UsageError {
    UnknownArgument(String),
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
            _ => return Err(unknown(&arg)),
        }
    }
    Ok(command)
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

/// Reads this machine's topology and renders it.
#[cfg(windows)]
fn topology_text(dump: bool) -> Result<String, String> {
    let topology = corelane_core::topology::detect()
        .map_err(|error| format!("could not read the processor topology: {error}"))?;
    Ok(if dump {
        topology.to_dump()
    } else {
        topology::render(&topology)
    })
}

/// Reads this machine's topology and renders it.
#[cfg(not(windows))]
fn topology_text(_dump: bool) -> Result<String, String> {
    Err("reading the processor topology is only supported on Windows".to_owned())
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
        Err(UsageError::UnknownArgument(arg)) => {
            eprintln!("error: unknown argument '{arg}'\n\n{USAGE}");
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

//! Command-line interface for corelane.

use std::ffi::OsString;
use std::process::ExitCode;

const USAGE: &str = "\
Keep games and background work on separate CPU cores.

Usage: corelane [OPTIONS]

Options:
  -h, --help     Print this help
  -V, --version  Print the version
";

/// What the command line asked for.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Help,
    Version,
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
    let mut command = Command::Help;
    for arg in args {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::Help),
            Some("-V" | "--version") => command = Command::Version,
            _ => {
                return Err(UsageError::UnknownArgument(
                    arg.to_string_lossy().into_owned(),
                ));
            }
        }
    }
    Ok(command)
}

fn main() -> ExitCode {
    match parse(std::env::args_os().skip(1)) {
        Ok(Command::Help) => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(Command::Version) => {
            println!("corelane {}", corelane_core::VERSION);
            ExitCode::SUCCESS
        }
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
            Err(UsageError::UnknownArgument("--frobnicate".to_owned()))
        );
    }

    #[test]
    fn unknown_argument_is_reported_even_after_version() {
        assert_eq!(
            parse_strs(&["--version", "extra"]),
            Err(UsageError::UnknownArgument("extra".to_owned()))
        );
    }
}

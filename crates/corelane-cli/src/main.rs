//! Command-line interface for corelane.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use corelane_core::config::{Config, ReadError, STARTER};
use corelane_core::text;
use corelane_core::topology::Topology;

/// Says what went wrong, on standard error, and a line feed after it.
///
/// What a command comes to is its exit code. That is given whether or not
/// this could be written: with nobody left to read, as when the program
/// that was reading has gone, the standard macro would stop this one, and
/// its exit code would be that of a crash.
macro_rules! complain {
    ($($said:tt)*) => {{
        let _ = writeln!(std::io::stderr(), $($said)*);
    }};
}

/// As [`complain!`], for a text that brings its own line feeds.
macro_rules! complain_with {
    ($($said:tt)*) => {{
        let _ = write!(std::io::stderr(), $($said)*);
    }};
}

mod doctor;
mod init;
mod install;
mod reset;
mod run;
mod skin;
mod status;
mod topology;
mod validate;
#[cfg(windows)]
mod verify;

const USAGE: &str = "\
Keep games and background work on separate CPU cores.

Usage: corelane <COMMAND>

Commands:
  topology  Show this processor's layout and the core groups it provides
  init      Create a configuration to start from
  validate  Check a configuration and show what it does on this processor
  run       Place programs as a configuration says, until stopped
  status    Show whether corelane is running, and what is known of it
  doctor    Look for what keeps corelane from doing its work
  reset     Put back everything corelane changed on running programs
  skin      Make and check skins, which say what corelane looks like
  install   Install corelane and start it whenever you sign in
  uninstall Remove what install put in place
  verify    Check that downloaded files are a release, as its makers signed it

Options:
  -h, --help     Print this help
  -V, --version  Print the version
";

const INIT_USAGE: &str = "\
Create a configuration to start from.

The file is corelane\\config.toml among your application settings, where
`validate` and `run` look when they are not given a file. It explains every
kind of rule and switches none of them on. A configuration that is there
already is left as it is.

Run it from an ordinary terminal, not from one that was elevated. Where
every terminal has administrator rights, as with User Account Control
switched off, any of them will do.

Usage: corelane init

Options:
  -h, --help  Print this help
";

const VALIDATE_USAGE: &str = "\
Check a configuration and show what it does on this processor.

Nothing is changed: the file is only read. Without FILE, the configuration
that `corelane init` creates is checked.

Usage: corelane validate [FILE]

Options:
  -h, --help  Print this help
";

const RUN_USAGE: &str = "\
Place programs as a configuration says, until stopped.

corelane watches programs start and exit, and gives each one the cores and
the priority the configuration asks for. Press Ctrl+C to stop: everything it
changed is then put back.

Without FILE, the configuration that `corelane init` creates is used.

Needs an elevated terminal. Only one corelane can run at a time.

The exit code is 1 when it could not start or could not go on, and when
something could not be put back: that stays on record, and `corelane reset`
tries it again.

Usage: corelane run [FILE]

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

const STATUS_USAGE: &str = "\
Show whether corelane is running, and what is known of it.

Says whether a corelane is running, whether its programs and a task by its
name are where `corelane install` puts them, whether your configuration is
valid, and whether another program that may set cores is running as well.

From an elevated terminal it also lists what corelane has on record as
changed and not put back, and the last lines of its log.

It only looks: nothing is changed, and what it could not find out it says it
could not.

Usage: corelane status

Options:
  -h, --help  Print this help
";

const DOCTOR_USAGE: &str = "\
Look for what keeps corelane from doing its work.

Looks at the processor, your configuration, whether a corelane is running
and what `corelane install` put in place, at Game Mode and what else on this
machine parks cores, and at other programs that may set cores. From an
elevated terminal it also looks at what corelane has on record as changed
and not put back.

Then it lists what needs putting right and what is worth knowing, each with
what to do about it. It only looks: nothing is changed, and it gives no
advice about what it could not find out.

The exit code is 1 when something needs putting right.

Usage: corelane doctor

Options:
  -h, --help  Print this help
";

const INSTALL_USAGE: &str = "\
Install corelane and start it whenever you sign in.

The programs next to this one are copied to a folder of their own among the
programs of this computer, which only administrators can change, and Windows
is told to start corelane in the notification area, with administrator
rights, whenever you sign in. It is started right away as well.

Run it again to install a newer corelane over an older one.

Needs an elevated terminal.

Usage: corelane install

Options:
  -h, --help  Print this help
";

const UNINSTALL_USAGE: &str = "\
Remove what install put in place.

The task that starts corelane goes first, whatever else is found. Then
corelane is stopped, which puts back everything it changed, and its
programs and its own files are removed. Changes that a corelane which was
ended left on record are put back first; the programs stay if one cannot
be. Your configuration is left where it is.

Needs an elevated terminal.

Usage: corelane uninstall

Options:
  -h, --help  Print this help
";

const VERIFY_USAGE: &str = "\
Check that downloaded files are a release, as its makers signed it.

FOLDER is where the files are: corelane.manifest and corelane.manifest.sig,
which come with every release of corelane, and the files of the release, or
those of them you have. Without FOLDER, the current folder is looked at.

The signature on the manifest is checked with the key that is built into this
corelane, and each file against what the manifest says of it. Nothing is
changed and nothing is run.

FOLDER is on a hard disk of this machine, or a drive like one: not on a
network drive, not behind a drive letter that stands for a folder, and with
no link on the way to it.

Only the files the release names are opened. Windows can make a program load
what lies beside it, so what else FOLDER holds is listed by name and warned
about: keep the files of a release in a folder that holds nothing else.

The exit code is 0 when the manifest is signed, at least one file the
release names was read and is that file, and each of the others either is
too or was not there when it was looked for, and writing this out did not
fail. It answers for the files the release names: what else FOLDER holds
does not change it.

Usage: corelane verify [FOLDER]

Options:
  -h, --help  Print this help
";

const SKIN_USAGE: &str = "\
Make and check skins, which say what the icon and the core map look like.

A skin is a small text file in a folder among your application settings. The
menu of corelane's icon lists the skins and changes from one to another.

Usage: corelane skin new [NAME] [--from SKIN]
       corelane skin check [SKIN]
       corelane skin folder

  new     Create a skin that looks like SKIN, with every setting explained.
          Without --from it looks like corelane's own. Run it from an
          ordinary terminal, not from one that was elevated
  check   Say what is wrong with a skin and what is hard to read in it.
          SKIN is a name, or a file that ends in .toml. Without it, all
          skins in the folder are checked
  folder  Create the folder if it is missing, and print where it is

SKIN is corelane, classic, or the name of a file in the folder without the
.toml at its end.

The exit code is 1 when a skin cannot be used.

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
    InitHelp,
    Init,
    ValidateHelp,
    Validate { file: Option<PathBuf> },
    RunHelp,
    Run { file: Option<PathBuf> },
    StatusHelp,
    Status,
    DoctorHelp,
    Doctor,
    ResetHelp,
    Reset,
    InstallHelp,
    Install,
    UninstallHelp,
    Uninstall,
    VerifyHelp,
    Verify { folder: Option<PathBuf> },
    SkinHelp,
    Skin(skin::Skin),
}

/// A command line that could not be understood.
#[derive(Debug, PartialEq, Eq)]
enum UsageError {
    UnknownArgument(String),
}

/// The commands that take a file or a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileCommand {
    Validate,
    Run,
    Verify,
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
            Some("validate") if command == Command::Help => {
                return parse_file(args, FileCommand::Validate);
            }
            Some("run") if command == Command::Help => return parse_file(args, FileCommand::Run),
            Some("reset") if command == Command::Help => {
                return parse_bare(args, Command::Reset, Command::ResetHelp);
            }
            Some("status") if command == Command::Help => {
                return parse_bare(args, Command::Status, Command::StatusHelp);
            }
            Some("doctor") if command == Command::Help => {
                return parse_bare(args, Command::Doctor, Command::DoctorHelp);
            }
            Some("install") if command == Command::Help => {
                return parse_bare(args, Command::Install, Command::InstallHelp);
            }
            Some("uninstall") if command == Command::Help => {
                return parse_bare(args, Command::Uninstall, Command::UninstallHelp);
            }
            Some("verify") if command == Command::Help => {
                return parse_file(args, FileCommand::Verify);
            }
            Some("skin") if command == Command::Help => {
                return match skin::parse(args) {
                    Ok(Some(skin)) => Ok(Command::Skin(skin)),
                    Ok(None) => Ok(Command::SkinHelp),
                    Err(arg) => Err(unknown(&arg)),
                };
            }
            Some("init") if command == Command::Help => {
                return parse_bare(args, Command::Init, Command::InitHelp);
            }
            _ => return Err(unknown(&arg)),
        }
    }
    Ok(command)
}

/// Parses the arguments that follow a command that takes at most one file.
fn parse_file<I>(args: I, command: FileCommand) -> Result<Command, UsageError>
where
    I: IntoIterator<Item = OsString>,
{
    let mut file = None;
    for arg in args {
        match arg.to_str() {
            Some("-h" | "--help") => {
                return Ok(match command {
                    FileCommand::Validate => Command::ValidateHelp,
                    FileCommand::Run => Command::RunHelp,
                    FileCommand::Verify => Command::VerifyHelp,
                });
            }
            Some(option) if option.starts_with('-') => return Err(unknown(&arg)),
            _ if file.is_some() => return Err(unknown(&arg)),
            _ => file = Some(PathBuf::from(arg)),
        }
    }
    Ok(match command {
        FileCommand::Validate => Command::Validate { file },
        FileCommand::Run => Command::Run { file },
        FileCommand::Verify => Command::Verify { folder: file },
    })
}

/// Parses the arguments that follow a command that takes none of its own.
fn parse_bare<I>(args: I, command: Command, help: Command) -> Result<Command, UsageError>
where
    I: IntoIterator<Item = OsString>,
{
    match args.into_iter().next() {
        None => Ok(command),
        Some(arg) => match arg.to_str() {
            Some("-h" | "--help") => Ok(help),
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

/// Reads a configuration file. What is wrong with one that cannot be used
/// goes to standard error, and the caller gets nothing.
fn load(file: &ConfigFile) -> Option<Config> {
    let (file, named) = match file {
        ConfigFile::Named(file) => (file.as_path(), true),
        ConfigFile::Usual(file) => (file.as_path(), false),
    };
    // The usual file is in a place its owner controls, and is read as one
    // the account must be able to read by itself.
    let read = if named {
        corelane_core::config::read
    } else {
        corelane_core::config::read_own
    };
    let text = match read(file) {
        Ok(text) => text,
        // Nobody asked for this file by name, so that it is missing is no
        // mistake of theirs: say how to get one.
        Err(ReadError::NotFound) if !named => {
            complain!(
                "error: there is no configuration at {}; create one with `corelane init`, or \
                 name a file",
                file.display()
            );
            return None;
        }
        Err(error) => {
            complain!("error: {}", text::unreadable(file, &error));
            return None;
        }
    };
    match Config::parse(&text) {
        Ok(config) => Some(config),
        Err(errors) => {
            complain_with!("{}", text::problems(&file.display().to_string(), &errors));
            None
        }
    }
}

/// Where the configuration is kept when no file is named, or why that
/// cannot be told.
#[cfg(windows)]
fn usual_config() -> Result<PathBuf, String> {
    corelane_core::paths::config_file().map_err(|code| {
        format!("Windows would not say where your application settings are (error {code:#010x})")
    })
}

/// Where the configuration is kept when no file is named, or why that
/// cannot be told.
#[cfg(not(windows))]
fn usual_config() -> Result<PathBuf, String> {
    Err("there is no usual place for a configuration on this system".to_owned())
}

/// The configuration file a command is to work on.
#[derive(Debug, PartialEq, Eq)]
enum ConfigFile {
    /// The one that was named.
    Named(PathBuf),
    /// The one `corelane init` creates, since none was named.
    Usual(PathBuf),
}

/// The file a command is to work on. Whether it is there shows when it is
/// read, not before: what is at a path can change in between. What is
/// wrong when no file can be told goes to standard error.
fn config_file(named: Option<PathBuf>) -> Option<ConfigFile> {
    if let Some(file) = named {
        return Some(ConfigFile::Named(file));
    }
    match usual_config() {
        Ok(file) => Some(ConfigFile::Usual(file)),
        Err(message) => {
            complain!("error: {message}; name a configuration file");
            None
        }
    }
}

/// Whether this process was elevated, and so has rights the other programs
/// of its account do not have; or why that could not be told.
#[cfg(windows)]
fn elevated_from_limited() -> std::io::Result<bool> {
    corelane_core::config::elevated_from_limited()
}

/// Whether this process was elevated, and so has rights the other programs
/// of its account do not have; or why that could not be told.
#[cfg(not(windows))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the same shape as where Windows is asked"
)]
fn elevated_from_limited() -> std::io::Result<bool> {
    Ok(false)
}

/// Creates a configuration to start from where `validate` and `run` look
/// for one.
fn init() -> ExitCode {
    if let Some(why) = init::refusal("init", elevated_from_limited()) {
        complain!("error: {why}");
        return ExitCode::FAILURE;
    }
    let file = match usual_config() {
        Ok(file) => file,
        Err(message) => {
            complain!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    match init::create(&file, STARTER) {
        Ok(()) => print(&init::created(&file)),
        Err(message) => {
            complain!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Where the skins of the account are kept, or why that cannot be told.
#[cfg(windows)]
fn skins_folder() -> Result<PathBuf, String> {
    corelane_core::paths::skins_folder().map_err(|code| {
        format!("Windows would not say where your application settings are (error {code:#010x})")
    })
}

/// Where the skins of the account are kept, or why that cannot be told.
#[cfg(not(windows))]
fn skins_folder() -> Result<PathBuf, String> {
    Err("there is no usual place for skins on this system".to_owned())
}

/// Makes or checks skins.
fn skin(command: skin::Skin) -> ExitCode {
    let done = skins_folder().and_then(|folder| match command {
        skin::Skin::New { name, from } => {
            if let Some(why) = init::refusal("skin new", elevated_from_limited()) {
                return Err(why);
            }
            let file = skin::create(&folder, name, from.as_deref())?;
            Ok(print(&skin::created(&file)))
        }
        skin::Skin::Check { skin } => {
            let checked = skin::check(&folder, skin)?;
            complain_with!("{}", checked.bad);
            let printed = print(&checked.good);
            Ok(if checked.bad.is_empty() {
                printed
            } else {
                ExitCode::FAILURE
            })
        }
        skin::Skin::Folder => {
            // One that is there is only named, from any terminal.
            if !folder.is_dir() {
                if let Some(why) = init::refusal("skin folder", elevated_from_limited()) {
                    return Err(why);
                }
                skin::make_folder(&folder)?;
            }
            Ok(print(&format!("{}\n", folder.display())))
        }
    });
    done.unwrap_or_else(|why| {
        complain!("error: {why}");
        ExitCode::FAILURE
    })
}

/// Checks a configuration file. The report goes to standard output and
/// problems go to standard error, so a script can tell them apart.
fn validate(file: Option<PathBuf>) -> ExitCode {
    let Some(file) = config_file(file) else {
        return ExitCode::FAILURE;
    };
    let Some(config) = load(&file) else {
        return ExitCode::FAILURE;
    };
    let (ConfigFile::Named(file) | ConfigFile::Usual(file)) = &file;
    let topology = detect();
    let topology = topology.as_ref().map_err(String::as_str);
    print(&validate::report(
        &file.display().to_string(),
        &config,
        topology,
    ))
}

/// Places programs as a configuration file says until Ctrl+C. What happens
/// goes to standard output as it happens. The exit code says whether it
/// went on until it was asked to stop and then put everything back.
///
/// What a corelane that did not get to stop left changed is put back even
/// when there is nothing to serve with: see [`recover`].
fn run(file: Option<PathBuf>) -> ExitCode {
    let ready = config_file(file)
        .and_then(|file| load(&file))
        .and_then(|config| match detect() {
            Ok(topology) => Some((config, topology)),
            Err(message) => {
                complain!("error: {message}");
                None
            }
        });
    let Some((config, topology)) = ready else {
        recover();
        return ExitCode::FAILURE;
    };
    if serve(config, &topology) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(windows)]
use run::{recover, serve};

/// Puts back what a corelane that did not get to stop left changed.
#[cfg(not(windows))]
fn recover() {}

/// Places programs as `config` says until Ctrl+C, and returns whether all
/// went well.
#[cfg(not(windows))]
fn serve(_config: Config, _topology: &Topology) -> bool {
    complain!("error: run is only supported on Windows");
    false
}

/// Puts back everything corelane changed. The result goes to standard
/// output, and the exit code says whether anything is left to retry.
#[cfg(windows)]
fn reset() -> ExitCode {
    match reset::run() {
        Ok(outcome) => {
            let printed = print(&outcome.text);
            if outcome.complete {
                printed
            } else {
                ExitCode::FAILURE
            }
        }
        Err(message) => {
            complain!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Puts back everything corelane changed.
#[cfg(not(windows))]
fn reset() -> ExitCode {
    complain!("error: reset is only supported on Windows");
    ExitCode::FAILURE
}

/// Says how corelane is doing on this machine.
#[cfg(windows)]
fn status() -> ExitCode {
    print(&status::report(&status::look()))
}

#[cfg(not(windows))]
fn status() -> ExitCode {
    complain!("error: status is only supported on Windows");
    ExitCode::FAILURE
}

/// Looks for what keeps corelane from doing its work.
#[cfg(windows)]
fn doctor() -> ExitCode {
    let report = doctor::report(&doctor::look());
    match print(&report.text) {
        ExitCode::SUCCESS if report.problems > 0 => ExitCode::FAILURE,
        code => code,
    }
}

#[cfg(not(windows))]
fn doctor() -> ExitCode {
    complain!("error: doctor is only supported on Windows");
    ExitCode::FAILURE
}

/// Installs corelane and has Windows start it at sign-in.
#[cfg(windows)]
fn install() -> ExitCode {
    match corelane_core::install::install() {
        Ok(installed) => {
            // Whether the account has a configuration is worth a word, if
            // it can be told; that it cannot is not.
            let configured = corelane_core::paths::config_file().ok().map(|file| {
                !matches!(
                    corelane_core::config::read_own(&file),
                    Err(ReadError::NotFound)
                )
            });
            // `init` creates one, and is not for every terminal.
            let init_refused_here = init::refusal("init", elevated_from_limited()).is_some();
            print(&install::installed(
                &installed,
                configured,
                init_refused_here,
            ))
        }
        Err(error) => {
            complain!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Removes what `install` put in place.
#[cfg(windows)]
fn uninstall() -> ExitCode {
    match corelane_core::install::uninstall() {
        Ok(removed) => {
            let printed = print(&install::removed(&removed));
            if removed.is_complete() {
                printed
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            complain!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn install() -> ExitCode {
    complain!("error: install is only supported on Windows");
    ExitCode::FAILURE
}

#[cfg(not(windows))]
fn uninstall() -> ExitCode {
    complain!("error: uninstall is only supported on Windows");
    ExitCode::FAILURE
}

/// Checks the files in a folder against the release whose signed manifest
/// is among them, and says what else the folder holds. The exit code
/// answers for the files the manifest names, whatever else there is.
#[cfg(windows)]
fn verify(folder: Option<PathBuf>) -> ExitCode {
    use corelane_core::release;

    let folder = folder.unwrap_or_else(|| PathBuf::from("."));
    let name = folder.display().to_string();
    match release::look(&folder, release::KEYS) {
        Ok(looked) => {
            let report = verify::report(&name, &looked);
            match print(&report.text) {
                ExitCode::SUCCESS if !report.good => ExitCode::FAILURE,
                code => code,
            }
        }
        Err(error) => {
            complain!("error: {}", verify::refusal(&name, &error));
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn verify(_folder: Option<PathBuf>) -> ExitCode {
    complain!("error: verify is only supported on Windows");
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
                complain!("error: {message}");
                ExitCode::FAILURE
            }
        },
        Ok(Command::InitHelp) => print(INIT_USAGE),
        Ok(Command::Init) => init(),
        Ok(Command::ValidateHelp) => print(VALIDATE_USAGE),
        Ok(Command::Validate { file }) => validate(file),
        Ok(Command::RunHelp) => print(RUN_USAGE),
        Ok(Command::Run { file }) => run(file),
        Ok(Command::StatusHelp) => print(STATUS_USAGE),
        Ok(Command::Status) => status(),
        Ok(Command::DoctorHelp) => print(DOCTOR_USAGE),
        Ok(Command::Doctor) => doctor(),
        Ok(Command::ResetHelp) => print(RESET_USAGE),
        Ok(Command::Reset) => reset(),
        Ok(Command::InstallHelp) => print(INSTALL_USAGE),
        Ok(Command::Install) => install(),
        Ok(Command::UninstallHelp) => print(UNINSTALL_USAGE),
        Ok(Command::Uninstall) => uninstall(),
        Ok(Command::VerifyHelp) => print(VERIFY_USAGE),
        Ok(Command::Verify { folder }) => verify(folder),
        Ok(Command::SkinHelp) => print(SKIN_USAGE),
        Ok(Command::Skin(command)) => skin(command),
        Err(UsageError::UnknownArgument(arg)) => {
            complain!("error: unknown argument '{arg}'\n\n{USAGE}");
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
                file: Some(PathBuf::from("my config.toml"))
            })
        );
        assert_eq!(
            parse_strs(&["validate", "a.toml", "--help"]),
            Ok(Command::ValidateHelp)
        );
        // Without one, the usual place is looked in.
        assert_eq!(
            parse_strs(&["validate"]),
            Ok(Command::Validate { file: None })
        );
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
    fn run_takes_one_file() {
        assert_eq!(
            parse_strs(&["run", "my config.toml"]),
            Ok(Command::Run {
                file: Some(PathBuf::from("my config.toml"))
            })
        );
        assert_eq!(parse_strs(&["run", "--help"]), Ok(Command::RunHelp));
        assert_eq!(parse_strs(&["run"]), Ok(Command::Run { file: None }));
        assert_eq!(
            parse_strs(&["run", "a.toml", "b.toml"]),
            unknown_argument("b.toml")
        );
        assert_eq!(
            parse_strs(&["run", "--once", "a.toml"]),
            unknown_argument("--once")
        );
    }

    #[test]
    fn init_takes_nothing_but_a_request_for_help() {
        assert_eq!(parse_strs(&["init"]), Ok(Command::Init));
        assert_eq!(parse_strs(&["init", "--help"]), Ok(Command::InitHelp));
        assert_eq!(
            parse_strs(&["init", "here.toml"]),
            unknown_argument("here.toml")
        );
    }

    #[test]
    fn skin_has_commands_of_its_own() {
        assert_eq!(parse_strs(&["skin"]), Ok(Command::SkinHelp));
        assert_eq!(
            parse_strs(&["skin", "folder"]),
            Ok(Command::Skin(skin::Skin::Folder))
        );
        assert_eq!(parse_strs(&["skin", "paint"]), unknown_argument("paint"));
    }

    #[test]
    fn verify_takes_at_most_one_folder() {
        assert_eq!(
            parse_strs(&["verify"]),
            Ok(Command::Verify { folder: None })
        );
        assert_eq!(
            parse_strs(&["verify", "downloads"]),
            Ok(Command::Verify {
                folder: Some(PathBuf::from("downloads"))
            })
        );
        assert_eq!(parse_strs(&["verify", "--help"]), Ok(Command::VerifyHelp));
        assert_eq!(parse_strs(&["verify", "a", "-h"]), Ok(Command::VerifyHelp));
        assert_eq!(parse_strs(&["verify", "a", "b"]), unknown_argument("b"));
        assert_eq!(parse_strs(&["verify", "--all"]), unknown_argument("--all"));
    }

    #[test]
    fn a_file_that_is_named_is_the_one_that_is_used() {
        let named = PathBuf::from("no such file.toml");
        assert_eq!(
            config_file(Some(named.clone())),
            Some(ConfigFile::Named(named))
        );
    }

    #[test]
    fn reset_takes_nothing_but_a_request_for_help() {
        assert_eq!(parse_strs(&["reset"]), Ok(Command::Reset));
        assert_eq!(parse_strs(&["reset", "--help"]), Ok(Command::ResetHelp));
        assert_eq!(parse_strs(&["reset", "-h"]), Ok(Command::ResetHelp));
        assert_eq!(parse_strs(&["reset", "--all"]), unknown_argument("--all"));
        assert_eq!(parse_strs(&["reset", "4242"]), unknown_argument("4242"));
        assert_eq!(parse_strs(&["status"]), Ok(Command::Status));
        assert_eq!(parse_strs(&["status", "--help"]), Ok(Command::StatusHelp));
        assert_eq!(parse_strs(&["status", "now"]), unknown_argument("now"));
        assert_eq!(parse_strs(&["doctor"]), Ok(Command::Doctor));
        assert_eq!(parse_strs(&["doctor", "--help"]), Ok(Command::DoctorHelp));
        assert_eq!(parse_strs(&["doctor", "all"]), unknown_argument("all"));
        assert_eq!(parse_strs(&["install"]), Ok(Command::Install));
        assert_eq!(parse_strs(&["install", "-h"]), Ok(Command::InstallHelp));
        assert_eq!(parse_strs(&["install", "now"]), unknown_argument("now"));
        assert_eq!(parse_strs(&["uninstall"]), Ok(Command::Uninstall));
        assert_eq!(
            parse_strs(&["uninstall", "--help"]),
            Ok(Command::UninstallHelp)
        );
        assert_eq!(
            parse_strs(&["uninstall", "--purge"]),
            unknown_argument("--purge")
        );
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

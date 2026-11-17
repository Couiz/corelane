//! Putting corelane where Windows starts it from when its owner signs in.
//!
//! Installing copies the programs to a folder of their own among the
//! machine's programs and registers a task that starts the one for the
//! notification area, with administrator rights, whenever the person who
//! installed it signs in. That task is why the folder matters: whoever
//! could change a program in it would have administrator rights at the
//! next sign-in, with nobody asked. So the folder is made with a
//! protection of corelane's choosing, and neither it nor anything in it is
//! used unless only administrators can change it.
//!
//! What the task says is decided here, where no operating system is
//! needed; copying files and talking to Windows is in `windows`.

use std::fmt::{self, Write as _};
use std::io;
use std::path::{Path, PathBuf};

use crate::datadir::{DataDirError, Unprotected};

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{Installation, Installed, Programs, Removed, install, installation, uninstall};

/// Name of the task Windows starts corelane by.
pub const TASK: &str = "corelane";

/// The program for the notification area, which the task starts.
pub const TRAY: &str = "corelane-tray.exe";

/// The programs that are installed.
pub const PROGRAMS: [&str; 2] = ["corelane.exe", TRAY];

/// Class of the window by which the program in the notification area is
/// found and asked to leave.
pub const TRAY_WINDOW_CLASS: &str = "corelane-tray";

/// Title of that window.
pub const TRAY_WINDOW_TITLE: &str = "corelane";

/// How the folder for the programs is protected, in the language Windows
/// has for it: owned by Administrators; full access for SYSTEM and for
/// Administrators, reading and running for the users of the machine, all
/// of it passed on to everything inside; nothing passed down from the
/// folder above.
#[cfg(windows)]
pub(crate) const FOLDER_PROTECTION: &str =
    "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";

/// Why the data directory was kept when corelane was removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// Its journal lists changes that are still to be put back on running
    /// programs.
    Pending,
    /// Its journal cannot be read, or one that could not be read was set
    /// aside there: what corelane changed is not known, and the record is
    /// all there is to go by.
    Damaged,
}

/// Why a task could not be described.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskError {
    /// The account is not a security identifier, written `S-1-…`.
    Account,
    /// The program's path is not absolute, or not text.
    Program,
}

/// Writes `text` so that it stands for itself in XML.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// The task that starts `program` with administrator rights whenever
/// `account` signs in, in the form Task Scheduler reads.
///
/// `account` is a security identifier, such as `S-1-5-21-1-2-3-1001`. The
/// task runs as that account, in its own session, and only while it is
/// signed in: corelane places the programs of the person at the desk, and
/// shows them an icon.
///
/// # Errors
///
/// Returns a [`TaskError`] for an account that is not a security
/// identifier or a program whose path is not absolute text. Neither is
/// taken from a configuration; the checks keep a mistake in corelane from
/// turning into a task that says something else.
pub fn task(program: &Path, account: &str) -> Result<String, TaskError> {
    let numbers = account.strip_prefix("S-1-").ok_or(TaskError::Account)?;
    let well_formed = !numbers.is_empty()
        && numbers
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
    if !well_formed {
        return Err(TaskError::Account);
    }
    let program = match program.to_str() {
        Some(text) if program.is_absolute() && !text.chars().any(char::is_control) => text,
        _ => return Err(TaskError::Program),
    };
    let program = escaped(program);

    let mut xml = String::new();
    // Written to the file as UTF-16, which is what this line says.
    let _ = writeln!(xml, r#"<?xml version="1.0" encoding="UTF-16"?>"#);
    let _ = write!(
        xml,
        r#"<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Starts corelane, which keeps games and background work on separate CPU cores, when its owner signs in.</Description>
    <URI>\{TASK}</URI>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{account}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{account}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{program}"</Command>
    </Exec>
  </Actions>
</Task>
"#
    );
    Ok(xml)
}

/// Why corelane could not be installed or removed.
#[derive(Debug)]
pub enum InstallError {
    /// It takes administrator rights.
    NeedsAdministrator,
    /// A program that is to be installed is not next to the one that was
    /// asked to install it.
    Missing(PathBuf),
    /// The folder for the programs, or something in it, could be changed
    /// by someone who is not an administrator.
    Unprotected {
        /// The folder, or what in it is at fault.
        path: PathBuf,
        /// What is wrong with it.
        why: Unprotected,
    },
    /// corelane is running and did not stop when asked.
    StillRunning,
    /// The data directory cannot be used.
    DataDir(DataDirError),
    /// Windows refused a step, with its error code.
    Os {
        /// What was being done.
        doing: &'static str,
        /// The Windows error code.
        code: u32,
    },
    /// A file operation failed.
    Io {
        /// What was being done.
        doing: &'static str,
        /// What it was done to.
        path: PathBuf,
        /// What went wrong.
        error: io::Error,
    },
    /// Task Scheduler refused; the text is what it said.
    Scheduler {
        /// What was being done.
        doing: &'static str,
        /// What `schtasks` printed.
        said: String,
    },
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NeedsAdministrator => {
                f.write_str("this takes administrator rights; start it from an elevated terminal")
            }
            Self::Missing(path) => write!(
                f,
                "{} is not there; the programs of corelane must be next to each other to be \
                 installed",
                path.display()
            ),
            Self::Unprotected { path, why } => write!(
                f,
                "{} cannot be trusted: {why}. Windows will start what is installed with \
                 administrator rights, so corelane does not install where others could change \
                 it, and does not repair such a place. Delete it from an elevated prompt and \
                 try again",
                path.display()
            ),
            Self::StillRunning => f.write_str(
                "corelane is running and did not stop when asked; exit it from its icon, or \
                 stop `corelane run`, and try again",
            ),
            Self::DataDir(error) => error.fmt(f),
            Self::Os { doing, code } => write!(f, "{doing} failed (error {code})"),
            Self::Io { doing, path, error } => {
                write!(f, "{doing} {} failed: {error}", path.display())
            }
            Self::Scheduler { doing, said } => {
                write!(f, "{doing} failed; Task Scheduler said: {said}")
            }
        }
    }
}

impl std::error::Error for InstallError {}

impl From<DataDirError> for InstallError {
    fn from(error: DataDirError) -> Self {
        match error {
            DataDirError::NeedsAdministrator => Self::NeedsAdministrator,
            other => Self::DataDir(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCOUNT: &str = "S-1-5-21-1111111111-2222222222-3333333333-1001";

    fn program() -> PathBuf {
        PathBuf::from(r"C:\Program Files\corelane\corelane-tray.exe")
    }

    /// What stands between the opening and the closing of an element.
    fn element<'x>(xml: &'x str, name: &str) -> &'x str {
        let open = format!("<{name}>");
        let start = xml.find(&open).unwrap_or_else(|| panic!("no {open}")) + open.len();
        let end = xml[start..].find(&format!("</{name}>")).unwrap() + start;
        &xml[start..end]
    }

    #[test]
    fn the_task_starts_the_program_for_the_one_who_installed_it() {
        let xml = task(&program(), ACCOUNT).unwrap();
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n<Task "));
        assert!(xml.ends_with("</Task>\n"));
        assert_eq!(
            element(&xml, "Command"),
            r#""C:\Program Files\corelane\corelane-tray.exe""#
        );
        // When that account signs in, as that account, at its desk.
        assert_eq!(element(&xml, "LogonTrigger").matches(ACCOUNT).count(), 1);
        assert_eq!(element(&xml, "Principals").matches(ACCOUNT).count(), 1);
        assert_eq!(xml.matches(ACCOUNT).count(), 2);
        assert_eq!(element(&xml, "LogonType"), "InteractiveToken");
        assert_eq!(element(&xml, "URI"), r"\corelane");
        assert!(!xml.contains("<Arguments>"));
    }

    #[test]
    fn the_task_runs_with_the_rights_and_the_priority_corelane_needs() {
        let xml = task(&program(), ACCOUNT).unwrap();
        // With administrator rights, and no question asked at sign-in.
        assert_eq!(element(&xml, "RunLevel"), "HighestAvailable");
        // What Task Scheduler starts otherwise runs below normal priority,
        // and so would everything corelane starts.
        assert_eq!(element(&xml, "Priority"), "4");
        // Never ended for running long, on battery, or for the machine
        // being in use.
        assert_eq!(element(&xml, "ExecutionTimeLimit"), "PT0S");
        assert_eq!(element(&xml, "DisallowStartIfOnBatteries"), "false");
        assert_eq!(element(&xml, "StopIfGoingOnBatteries"), "false");
        assert_eq!(element(&xml, "StopOnIdleEnd"), "false");
        assert_eq!(element(&xml, "RunOnlyIfIdle"), "false");
        // One corelane at a time.
        assert_eq!(element(&xml, "MultipleInstancesPolicy"), "IgnoreNew");
    }

    #[test]
    fn a_path_is_written_so_that_it_stands_for_itself() {
        let odd = PathBuf::from(r"C:\Tom & Jerry's <programs>\corelane-tray.exe");
        let xml = task(&odd, ACCOUNT).unwrap();
        assert_eq!(
            element(&xml, "Command"),
            r#""C:\Tom &amp; Jerry&apos;s &lt;programs&gt;\corelane-tray.exe""#
        );
        assert_eq!(escaped(r#"a "b""#), "a &quot;b&quot;");
    }

    #[test]
    fn only_an_absolute_path_and_a_security_identifier_make_a_task() {
        assert_eq!(
            task(Path::new("corelane-tray.exe"), ACCOUNT),
            Err(TaskError::Program)
        );
        assert_eq!(
            task(Path::new("C:\\a\nb\\corelane-tray.exe"), ACCOUNT),
            Err(TaskError::Program)
        );
        for account in [
            "",
            "S-1-",
            "S-1-5-",
            "S-1-5--32",
            "S-2-5-32",
            "s-1-5-32",
            "S-1-5-32</UserId><UserId>S-1-5-18",
            "Administrators",
            "S-1-5-21-1 ",
        ] {
            assert_eq!(
                task(&program(), account),
                Err(TaskError::Account),
                "{account:?}"
            );
        }
        assert!(task(&program(), "S-1-5-18").is_ok());
    }

    #[test]
    fn errors_say_what_to_do() {
        assert_eq!(
            InstallError::NeedsAdministrator.to_string(),
            "this takes administrator rights; start it from an elevated terminal"
        );
        let missing = InstallError::Missing(PathBuf::from(r"C:\build\corelane-tray.exe"));
        assert!(
            missing
                .to_string()
                .starts_with(r"C:\build\corelane-tray.exe is not there")
        );
        let unprotected = InstallError::Unprotected {
            path: PathBuf::from(r"C:\Program Files\corelane"),
            why: Unprotected::Owner,
        };
        assert!(
            unprotected
                .to_string()
                .contains("Delete it from an elevated prompt")
        );
        assert!(
            InstallError::StillRunning
                .to_string()
                .contains("exit it from its icon")
        );
        assert_eq!(
            InstallError::from(DataDirError::NeedsAdministrator).to_string(),
            InstallError::NeedsAdministrator.to_string()
        );
    }
}

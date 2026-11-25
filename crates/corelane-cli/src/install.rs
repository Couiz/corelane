//! The `corelane install` and `corelane uninstall` commands.
//!
//! The library does the work. What is here says what came of it.

use std::fmt::Write as _;
use std::path::Path;

use corelane_core::install::{Kept, ProgramsKept, Removed};

/// What is said after installing. `configured` is whether the account has
/// a configuration, if that could be told.
pub(crate) fn installed(folder: &Path, started: bool, configured: Option<bool>) -> String {
    let mut out = format!(
        "corelane is installed in {} and starts whenever you sign in.\n",
        folder.display()
    );
    out.push_str(if started {
        "It is running now: look for its icon in the notification area.\n"
    } else {
        "It was not seen to start just now. It starts when you next sign in, or when you start \
         corelane-tray.exe in that folder.\n"
    });
    if configured == Some(false) {
        let _ = writeln!(
            out,
            "There is no configuration yet, so it places nothing. Create one from a terminal \
             that is not elevated:\n\n    \"{}\" init",
            folder.join("corelane.exe").display()
        );
    }
    out
}

/// What is said after removing. That the task is gone, or that there
/// was none, comes first: it is what decides whether anything starts
/// with administrator rights at the next sign-in.
pub(crate) fn removed(removed: &Removed) -> String {
    let Removed {
        task,
        programs_kept,
        after_restart,
        left,
        data_kept,
    } = removed;
    let mut out = String::new();
    out.push_str(match (task, programs_kept.is_none() && left.is_empty()) {
        (true, true) => {
            "corelane no longer starts when you sign in, and its programs are removed.\n"
        }
        (true, false) => {
            "corelane no longer starts when you sign in. Not all of it could be removed.\n"
        }
        (false, true) => {
            "corelane was not set to start when you sign in. What was left of it is removed.\n"
        }
        (false, false) => {
            "corelane was not set to start when you sign in. Not all of what was left of it \
             could be removed.\n"
        }
    });
    match programs_kept {
        Some(ProgramsKept::Untrusted { path, why }) => {
            let _ = writeln!(
                out,
                "{} is left exactly as it is, because it cannot be trusted: {why}. What is in \
                 a folder that others can change is not corelane's to remove. Delete the \
                 folder from an elevated terminal.",
                path.display()
            );
        }
        None => {}
    }
    for path in after_restart {
        let _ = writeln!(
            out,
            "This program was in use. It is now {} and goes when Windows is next started.",
            path.display()
        );
    }
    for path in left {
        let _ = writeln!(
            out,
            "{} could not be removed and stays; it may hold something that is not corelane's.",
            path.display()
        );
    }
    match data_kept {
        Some((path, Kept::Pending)) => {
            let _ = writeln!(
                out,
                "{} is kept: it says what is still to be put back on running programs. Run \
                 `corelane reset`, then uninstall again.",
                path.display()
            );
        }
        Some((path, Kept::Damaged)) => {
            let _ = writeln!(
                out,
                "{} is kept: the record of what corelane changed on running programs cannot \
                 be read, so whether anything is left to put back is not known. Those \
                 programs get their cores back when they are restarted. The record is there \
                 to look at; delete the folder when you no longer want it.",
                path.display()
            );
        }
        None => {}
    }
    out.push_str("Your configuration is yours and stays where it is.\n");
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use corelane_core::datadir::Unprotected;

    use super::*;

    fn folder() -> &'static Path {
        Path::new(r"C:\Program Files\corelane")
    }

    #[test]
    fn installing_says_where_it_is_and_that_it_runs() {
        assert_eq!(
            installed(folder(), true, Some(true)),
            "corelane is installed in C:\\Program Files\\corelane and starts whenever you \
             sign in.\n\
             It is running now: look for its icon in the notification area.\n"
        );
        // Whether there is a configuration could not be told: nothing is
        // said about it.
        assert_eq!(
            installed(folder(), true, None),
            installed(folder(), true, Some(true))
        );
    }

    #[test]
    fn installing_says_what_is_still_to_do() {
        let text = installed(folder(), false, Some(false));
        assert!(text.contains("It was not seen to start just now."));
        assert!(text.ends_with(
            "Create one from a terminal that is not elevated:\n\n    \
             \"C:\\Program Files\\corelane\\corelane.exe\" init\n"
        ));
    }

    #[test]
    fn removing_says_what_is_gone_and_what_stays() {
        let gone = Removed {
            task: true,
            ..Removed::default()
        };
        assert_eq!(
            removed(&gone),
            "corelane no longer starts when you sign in, and its programs are removed.\n\
             Your configuration is yours and stays where it is.\n"
        );
        assert!(removed(&Removed::default()).starts_with("corelane was not set to start"));

        let own = PathBuf::from(r"C:\Windows\Temp\corelane-removed-1-corelane.exe");
        let data = PathBuf::from(r"C:\ProgramData\corelane");
        let text = removed(&Removed {
            task: true,
            after_restart: vec![own],
            left: vec![data.clone()],
            data_kept: Some((data.clone(), Kept::Pending)),
            ..Removed::default()
        });
        assert!(text.contains(
            "This program was in use. It is now C:\\Windows\\Temp\\corelane-removed-1-corelane.exe \
             and goes when Windows is next started.\n"
        ));
        assert!(text.contains("C:\\ProgramData\\corelane could not be removed and stays"));
        assert!(text.contains("Run `corelane reset`, then uninstall again."));

        assert!(text.starts_with(
            "corelane no longer starts when you sign in. Not all of it could be removed.\n"
        ));
        let left = removed(&Removed {
            left: vec![data.clone()],
            ..Removed::default()
        });
        assert!(left.starts_with(
            "corelane was not set to start when you sign in. Not all of what was left"
        ));

        let damaged = removed(&Removed {
            task: true,
            data_kept: Some((data, Kept::Damaged)),
            ..Removed::default()
        });
        assert!(damaged.contains(r"C:\ProgramData\corelane is kept: the record of what"));
        assert!(damaged.contains("delete the folder when you no longer want it."));
        assert!(!damaged.contains("corelane reset"));
    }

    #[test]
    fn a_folder_that_cannot_be_trusted_is_said_to_stay_with_the_task_gone() {
        let text = removed(&Removed {
            task: true,
            programs_kept: Some(ProgramsKept::Untrusted {
                path: folder().to_owned(),
                why: Unprotected::AccessList,
            }),
            ..Removed::default()
        });
        assert_eq!(
            text,
            "corelane no longer starts when you sign in. Not all of it could be removed.\n\
             C:\\Program Files\\corelane is left exactly as it is, because it cannot be \
             trusted: its access list is not limited to plain grants for Administrators and \
             SYSTEM. What is in a folder that others can change is not corelane's to remove. \
             Delete the folder from an elevated terminal.\n\
             Your configuration is yours and stays where it is.\n"
        );
    }
}

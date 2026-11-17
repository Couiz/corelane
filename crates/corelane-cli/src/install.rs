//! The `corelane install` and `corelane uninstall` commands.
//!
//! The library does the work. What is here says what came of it.

use std::fmt::Write as _;
use std::path::Path;

use corelane_core::install::Kept;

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

/// What is said after removing.
pub(crate) fn removed(
    task: bool,
    after_restart: &[&Path],
    left: &[&Path],
    data_kept: Option<(&Path, Kept)>,
) -> String {
    let mut out = String::new();
    out.push_str(match (task, left.is_empty()) {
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
        assert_eq!(
            removed(true, &[], &[], None),
            "corelane no longer starts when you sign in, and its programs are removed.\n\
             Your configuration is yours and stays where it is.\n"
        );
        assert!(removed(false, &[], &[], None).starts_with("corelane was not set to start"));

        let own = Path::new(r"C:\Windows\Temp\corelane-removed-1-corelane.exe");
        let data = Path::new(r"C:\ProgramData\corelane");
        let text = removed(true, &[own], &[data], Some((data, Kept::Pending)));
        assert!(text.contains(
            "This program was in use. It is now C:\\Windows\\Temp\\corelane-removed-1-corelane.exe \
             and goes when Windows is next started.\n"
        ));
        assert!(text.contains("C:\\ProgramData\\corelane could not be removed and stays"));
        assert!(text.contains("Run `corelane reset`, then uninstall again."));

        assert!(text.starts_with(
            "corelane no longer starts when you sign in. Not all of it could be removed.\n"
        ));
        assert!(removed(false, &[], &[data], None).starts_with(
            "corelane was not set to start when you sign in. Not all of what was left"
        ));

        let damaged = removed(true, &[], &[], Some((data, Kept::Damaged)));
        assert!(damaged.contains(r"C:\ProgramData\corelane is kept: the record of what"));
        assert!(damaged.contains("delete the folder when you no longer want it."));
        assert!(!damaged.contains("corelane reset"));
    }
}

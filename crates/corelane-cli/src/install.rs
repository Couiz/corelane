//! The `corelane install` and `corelane uninstall` commands.
//!
//! The library does the work. What is here says what came of it.

use std::fmt::Write as _;
use std::path::Path;

use corelane_core::install::{Installed, Kept, Left, Listening, ProgramsKept, Removed, WhyLeft};
use corelane_core::journal;
use corelane_core::text::SETTLING_A_RECORD_SET_ASIDE;

/// What is said after installing. `configured` is whether the account has
/// a configuration, if that could be told. `init_refused_here` is
/// whether `corelane init`, which creates one, refuses to run from the
/// terminal this is said in.
pub(crate) fn installed(
    installed: &Installed,
    configured: Option<bool>,
    init_refused_here: bool,
) -> String {
    let Installed {
        folder,
        started,
        displaced,
    } = installed;
    let mut out = format!(
        "corelane is installed in {} and starts whenever you sign in.\n",
        folder.display()
    );
    for displaced in displaced {
        let _ = writeln!(out, "{displaced}");
    }
    out.push_str(if *started {
        "It is running now: look for its icon in the notification area.\n"
    } else {
        "It was not seen to start just now. It starts when you next sign in, or when you start \
         corelane-tray.exe in that folder.\n"
    });
    if configured == Some(false) {
        out.push_str("There is no configuration yet, so it places nothing. Create one");
        // Only where this terminal is no place for it. Where every
        // terminal has administrator rights, there is no other kind to
        // send anyone to, and `init` runs in this one.
        if init_refused_here {
            out.push_str(" from a terminal that is not elevated");
        }
        out.push_str(&how_to_run(&folder.join("corelane.exe"), "init"));
    }
    out
}

/// How `program` is started with `argument` from a terminal, as the rest
/// of a sentence: a line to type, or one for each of the terminals that
/// come with Windows where they do not take the same.
///
/// A path with a space in it must be quoted. Command Prompt then runs
/// what is quoted; PowerShell takes it for a text and stumbles over what
/// follows, unless `&` says that it is to be run.
fn how_to_run(program: &Path, argument: &str) -> String {
    let plain = program.to_str().filter(|path| {
        path.chars()
            .all(|character| character.is_ascii_alphanumeric() || r"\:._-".contains(character))
    });
    if let Some(path) = plain {
        // Nothing either of them reads as anything but a name.
        return format!(":\n\n    {path} {argument}\n");
    }
    let path = program.display().to_string();
    // Between single quotes PowerShell takes every character for itself,
    // except the quote, which is written twice.
    let quoted = path.replace('\'', "''");
    format!(
        ". In PowerShell:\n\n    & '{quoted}' {argument}\n\nIn Command Prompt:\n\n    \
         \"{path}\" {argument}\n"
    )
}

/// What is said after removing. That the task is gone, or that there
/// was none, comes first: it is what decides whether anything starts
/// with administrator rights at the next sign-in.
pub(crate) fn removed(removed: &Removed) -> String {
    let Removed {
        task,
        listening,
        put_back,
        programs_kept,
        after_restart,
        left,
        data_kept,
    } = removed;
    let mut out = String::new();
    // With the task gone, what is said first is the programs; without
    // one, it is the whole of what was left.
    let gone = if *task {
        programs_kept.is_none() && left.is_empty()
    } else {
        removed.is_complete()
    };
    out.push_str(match (task, gone) {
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
    if !put_back.is_empty() {
        // A corelane that left when asked has put everything back. This
        // is what one that was ended left behind.
        out.push_str(
            "Changes to running programs were still on record, with no corelane left to put \
             them back:\n",
        );
        out.push_str(&crate::reset::report(put_back).text);
    }
    match listening {
        Listening::NotLeft => {}
        // The words `corelane reset` has for it.
        Listening::Stopped => out.push_str(crate::reset::LEFTOVER_SESSION),
        Listening::NotStopped(why) => {
            let _ = writeln!(
                out,
                "Could not stop listening for process starts, in case an earlier run left \
                 that going: {why}. If it did, Windows goes on with it until it is restarted."
            );
        }
    }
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
        Some(ProgramsKept::ForReset) => out.push_str(
            "The programs stay installed, so that `corelane reset` is there to try again. Run \
             it, then `corelane uninstall` again.\n",
        ),
        None => {}
    }
    for path in after_restart {
        let _ = writeln!(
            out,
            "A program could not be removed yet, as one that is still running cannot. It is \
             now {} and goes when Windows is next started.",
            path.display()
        );
    }
    for stays in left {
        out.push_str(&left_behind(stays));
    }
    if let Some((folder, kept)) = data_kept {
        out.push_str(&data_left(folder, *kept, programs_kept.as_ref()));
    }
    out.push_str("Your configuration is yours and stays where it is.\n");
    out
}

/// What is said about a data directory that was kept: a sentence for each
/// thing about its record that keeps it.
fn data_left(folder: &Path, kept: Kept, programs_kept: Option<&ProgramsKept>) -> String {
    let mut out = String::new();
    let shown = folder.display();
    if kept.pending {
        let _ = write!(
            out,
            "{shown} is kept: it says what is still to be put back on running programs."
        );
        // Said already where the programs were kept for it.
        out.push_str(if programs_kept == Some(&ProgramsKept::ForReset) {
            "\n"
        } else {
            " Run `corelane reset`, then uninstall again.\n"
        });
    }
    // A record nobody can read. Which file that is, is said first: what
    // there is to do about it is the same for both, and speaks of "that
    // record" and "that file".
    if kept.unreadable {
        let _ = writeln!(
            out,
            "{shown} is kept: the record of corelane's changes in it, {}, cannot be read, so \
             there is no telling what is left to put back. {SETTLING_A_RECORD_SET_ASIDE}",
            folder.join(journal::JOURNAL).display()
        );
    }
    if kept.set_aside {
        let _ = writeln!(
            out,
            "{shown} is kept: an earlier record of corelane's changes could not be read, and \
             was set aside as {}, so there is no telling what {} left to put back. \
             {SETTLING_A_RECORD_SET_ASIDE}",
            folder.join(journal::DAMAGED).display(),
            if kept.pending { "else is" } else { "is" }
        );
    }
    if (kept.unreadable || kept.set_aside) && programs_kept != Some(&ProgramsKept::ForReset) {
        // Nothing of corelane is left that would use the rest of it.
        out.push_str("The folder can go with that file.\n");
    }
    out
}

/// What is said about something that could not be removed: the reason
/// it stays for, and not a guess at one.
fn left_behind(Left { path, why }: &Left) -> String {
    let path = path.display();
    match why {
        WhyLeft::NotEmpty => format!(
            "{path} could not be removed and stays: something is still in it, which is not \
             corelane's or could not be removed either.\n"
        ),
        WhyLeft::InUse => format!(
            "{path} could not be removed and stays: it is empty, but in use. A terminal that \
             has it as its current folder keeps it so; leave the folder there, then delete \
             it.\n"
        ),
        WhyLeft::SetAside => format!(
            "A program could not be removed yet, as one that is still running cannot. It is \
             now {path}, and Windows did not take the order to remove it when it is next \
             started: delete it yourself later.\n"
        ),
        WhyLeft::Refused(said) => format!("{path} could not be removed and stays: {said}\n"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use corelane_core::apply::{Release, Released};
    use corelane_core::datadir::Unprotected;
    use corelane_core::install::Displaced;
    use corelane_core::process::{ProcessError, ProcessKey, Property};

    use super::*;

    fn folder() -> &'static Path {
        Path::new(r"C:\Program Files\corelane")
    }

    fn in_place(started: bool) -> Installed {
        Installed {
            folder: folder().to_owned(),
            started,
            displaced: Vec::new(),
        }
    }

    #[test]
    fn installing_says_where_it_is_and_that_it_runs() {
        assert_eq!(
            installed(&in_place(true), Some(true), true),
            "corelane is installed in C:\\Program Files\\corelane and starts whenever you \
             sign in.\n\
             It is running now: look for its icon in the notification area.\n"
        );
        // Whether there is a configuration could not be told: nothing is
        // said about it.
        assert_eq!(
            installed(&in_place(true), None, true),
            installed(&in_place(true), Some(true), true)
        );
        // Nor about where to create one, when there is one.
        assert_eq!(
            installed(&in_place(true), Some(true), false),
            installed(&in_place(true), Some(true), true)
        );
    }

    #[test]
    fn installing_says_where_a_program_that_was_in_use_is_now() {
        let text = installed(
            &Installed {
                displaced: vec![Displaced {
                    path: PathBuf::from(r"C:\Program Files\corelane.old\1-0-corelane.exe"),
                    goes_at_restart: true,
                }],
                ..in_place(true)
            },
            Some(true),
            true,
        );
        assert_eq!(
            text,
            "corelane is installed in C:\\Program Files\\corelane and starts whenever you \
             sign in.\n\
             A program that was installed before could not be removed yet, as one that is \
             still running cannot. It is now C:\\Program \
             Files\\corelane.old\\1-0-corelane.exe and goes when Windows is next started.\n\
             It is running now: look for its icon in the notification area.\n"
        );
    }

    #[test]
    fn installing_says_what_is_still_to_do() {
        let text = installed(&in_place(false), Some(false), true);
        assert!(text.contains("It was not seen to start just now."));
        // A line for each terminal: PowerShell, which Windows opens
        // unless told otherwise, does not run a quoted path without `&`.
        assert!(text.ends_with(
            "Create one from a terminal that is not elevated. In PowerShell:\n\n    \
             & 'C:\\Program Files\\corelane\\corelane.exe' init\n\n\
             In Command Prompt:\n\n    \
             \"C:\\Program Files\\corelane\\corelane.exe\" init\n"
        ));
    }

    #[test]
    fn nobody_is_sent_to_a_terminal_that_is_not_elevated_where_there_is_none() {
        // With User Account Control switched off, or under the built-in
        // Administrator account, every terminal has administrator rights
        // and `corelane init` runs in any of them: in this one too.
        let text = installed(&in_place(true), Some(false), false);
        assert!(!text.contains("not elevated"), "{text}");
        assert!(text.ends_with(
            "There is no configuration yet, so it places nothing. Create one. In \
             PowerShell:\n\n    \
             & 'C:\\Program Files\\corelane\\corelane.exe' init\n\n\
             In Command Prompt:\n\n    \
             \"C:\\Program Files\\corelane\\corelane.exe\" init\n"
        ));
    }

    #[test]
    fn a_path_that_needs_no_quotes_is_typed_the_same_everywhere() {
        assert_eq!(
            how_to_run(Path::new(r"D:\Tools\corelane-1.2\corelane.exe"), "init"),
            ":\n\n    D:\\Tools\\corelane-1.2\\corelane.exe init\n"
        );
    }

    /// The lines of `said` that are to be typed.
    fn typed(said: &str) -> Vec<&str> {
        said.lines()
            .filter_map(|line| line.strip_prefix("    "))
            .collect()
    }

    #[test]
    fn what_a_terminal_would_read_as_something_else_is_quoted() {
        // Written out, as each terminal takes them, and not worked out
        // the way the lines themselves are.
        for (program, in_powershell, in_command_prompt) in [
            (
                r"C:\Program Files\corelane\corelane.exe",
                r"& 'C:\Program Files\corelane\corelane.exe' init",
                r#""C:\Program Files\corelane\corelane.exe" init"#,
            ),
            // PowerShell ends a text at a single quote, unless there are
            // two of them.
            (
                r"C:\Tom's programs\corelane.exe",
                r"& 'C:\Tom''s programs\corelane.exe' init",
                r#""C:\Tom's programs\corelane.exe" init"#,
            ),
            (
                r"C:\it''s\corelane.exe",
                r"& 'C:\it''''s\corelane.exe' init",
                r#""C:\it''s\corelane.exe" init"#,
            ),
            // What would begin a variable, a command or another line is
            // a character like any other between the quotes.
            (
                r"C:\R&D ($new; `x`)\corelane.exe",
                r"& 'C:\R&D ($new; `x`)\corelane.exe' init",
                r#""C:\R&D ($new; `x`)\corelane.exe" init"#,
            ),
        ] {
            let said = how_to_run(Path::new(program), "init");
            assert_eq!(typed(&said), [in_powershell, in_command_prompt]);
        }

        // Each of these means something to one of the terminals, so none
        // of them is left for a terminal to read: there is a line for
        // each terminal, and the path is between quotes in both.
        for odd in [' ', '&', '(', '\'', '$', ';', '%', '^', ',', '`'] {
            let program = format!(r"C:\Programs{odd}\corelane\corelane.exe");
            let said = how_to_run(Path::new(&program), "init");
            let [in_powershell, in_command_prompt] = typed(&said)[..] else {
                panic!("{odd:?}: {said}");
            };
            assert!(in_powershell.starts_with("& 'C:") && in_powershell.ends_with("' init"));
            assert!(
                in_command_prompt.starts_with("\"C:") && in_command_prompt.ends_with("\" init")
            );
        }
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

        let own = PathBuf::from(r"C:\Program Files\corelane.old\1-0-corelane.exe");
        let data = PathBuf::from(r"C:\ProgramData\corelane");
        let text = removed(&Removed {
            task: true,
            after_restart: vec![own],
            left: vec![left(&data, WhyLeft::NotEmpty)],
            data_kept: Some((data.clone(), PENDING)),
            ..Removed::default()
        });
        assert!(text.contains(
            "A program could not be removed yet, as one that is still running cannot. It is now \
             C:\\Program Files\\corelane.old\\1-0-corelane.exe and goes when Windows is next \
             started.\n"
        ));
        assert!(text.contains("C:\\ProgramData\\corelane could not be removed and stays"));
        assert!(text.contains("Run `corelane reset`, then uninstall again."));

        assert!(text.starts_with(
            "corelane no longer starts when you sign in. Not all of it could be removed.\n"
        ));
        let some_left = removed(&Removed {
            left: vec![left(&data, WhyLeft::NotEmpty)],
            ..Removed::default()
        });
        assert!(some_left.starts_with(
            "corelane was not set to start when you sign in. Not all of what was left"
        ));
    }

    const PENDING: Kept = Kept {
        pending: true,
        unreadable: false,
        set_aside: false,
    };

    fn data() -> PathBuf {
        PathBuf::from(r"C:\ProgramData\corelane")
    }

    #[test]
    fn a_record_that_cannot_be_read_is_said_to_be_kept_with_what_to_do_about_it() {
        let unreadable = removed(&Removed {
            task: true,
            data_kept: Some((
                data(),
                Kept {
                    unreadable: true,
                    ..Kept::default()
                },
            )),
            ..Removed::default()
        });
        assert_eq!(
            unreadable,
            format!(
                "corelane no longer starts when you sign in, and its programs are removed.\n\
                 C:\\ProgramData\\corelane is kept: the record of corelane's changes in it, \
                 C:\\ProgramData\\corelane\\journal, cannot be read, so there is no telling \
                 what is left to put back. {SETTLING_A_RECORD_SET_ASIDE}\n\
                 The folder can go with that file.\n\
                 Your configuration is yours and stays where it is.\n"
            )
        );
        // Nothing is left to run `corelane reset` with, and it would have
        // nothing to go by.
        assert!(!unreadable.contains("corelane reset"));

        let set_aside = removed(&Removed {
            task: true,
            data_kept: Some((
                data(),
                Kept {
                    set_aside: true,
                    ..Kept::default()
                },
            )),
            ..Removed::default()
        });
        assert_eq!(
            set_aside,
            format!(
                "corelane no longer starts when you sign in, and its programs are removed.\n\
                 C:\\ProgramData\\corelane is kept: an earlier record of corelane's changes \
                 could not be read, and was set aside as \
                 C:\\ProgramData\\corelane\\journal.damaged, so there is no telling what is \
                 left to put back. {SETTLING_A_RECORD_SET_ASIDE}\n\
                 The folder can go with that file.\n\
                 Your configuration is yours and stays where it is.\n"
            )
        );
    }

    #[test]
    fn what_was_left_is_not_said_to_be_removed_when_some_of_it_stays() {
        let kept = removed(&Removed {
            task: false,
            data_kept: Some((
                data(),
                Kept {
                    set_aside: true,
                    ..Kept::default()
                },
            )),
            ..Removed::default()
        });
        assert!(
            kept.starts_with(
                "corelane was not set to start when you sign in. Not all of what was left of it \
                 could be removed.\n"
            ),
            "{kept}"
        );
        let listening = removed(&Removed {
            task: false,
            listening: Listening::NotStopped("denied".to_owned()),
            ..Removed::default()
        });
        assert!(
            listening.starts_with(
                "corelane was not set to start when you sign in. Not all of what was left of it \
                 could be removed.\n"
            ),
            "{listening}"
        );
        let nothing = removed(&Removed::default());
        assert!(
            nothing.starts_with(
                "corelane was not set to start when you sign in. What was left of it is removed.\n"
            ),
            "{nothing}"
        );
    }

    #[test]
    fn listening_that_a_corelane_left_going_is_said_to_be_stopped_or_not() {
        let stopped = removed(&Removed {
            task: true,
            listening: Listening::Stopped,
            ..Removed::default()
        });
        assert_eq!(
            stopped,
            "corelane no longer starts when you sign in, and its programs are removed.\n\
             Stopped listening for process starts, which an earlier run had left going.\n\
             Your configuration is yours and stays where it is.\n"
        );

        let not_stopped = removed(&Removed {
            task: true,
            listening: Listening::NotStopped("Windows error 5".to_owned()),
            ..Removed::default()
        });
        assert!(not_stopped.contains(
            "Could not stop listening for process starts, in case an earlier run left that \
             going: Windows error 5. If it did, Windows goes on with it until it is \
             restarted.\n"
        ));
    }

    #[test]
    fn what_was_put_back_and_what_was_set_aside_are_said_apart() {
        // Everything the journal listed was put back, and an earlier one
        // is still set aside.
        let text = removed(&Removed {
            task: true,
            put_back: vec![release(10, Ok(Released::Restored))],
            data_kept: Some((
                data(),
                Kept {
                    set_aside: true,
                    ..Kept::default()
                },
            )),
            ..Removed::default()
        });
        assert!(text.contains("Put back 1 setting of 1 program.\n"));
        assert!(text.contains("was set aside as C:\\ProgramData\\corelane\\journal.damaged"));
        assert!(text.contains("there is no telling what is left to put back."));
        assert!(!text.contains("it says what is still to be put back"));

        // One could not be put back as well: the programs stay for that,
        // and the folder is not said to be free to go.
        let text = removed(&Removed {
            task: true,
            put_back: vec![release(13, Err(ProcessError::Denied))],
            programs_kept: Some(ProgramsKept::ForReset),
            data_kept: Some((
                data(),
                Kept {
                    pending: true,
                    set_aside: true,
                    ..Kept::default()
                },
            )),
            ..Removed::default()
        });
        assert!(text.contains(
            "C:\\ProgramData\\corelane is kept: it says what is still to be put back on \
             running programs.\n"
        ));
        assert!(text.contains("there is no telling what else is left to put back."));
        assert!(!text.contains("The folder can go with that file."));
    }

    fn left(path: &Path, why: WhyLeft) -> Left {
        Left {
            path: path.to_owned(),
            why,
        }
    }

    #[test]
    fn what_stays_is_said_with_the_reason_it_stays_for() {
        let programs = folder();
        let text = removed(&Removed {
            task: true,
            left: vec![
                left(
                    &programs.join("corelane.exe"),
                    WhyLeft::Refused("Access is denied. (os error 5)".to_owned()),
                ),
                left(programs, WhyLeft::NotEmpty),
                left(Path::new(r"C:\ProgramData\corelane"), WhyLeft::InUse),
                left(
                    Path::new(r"C:\Program Files\corelane.old\1-0-corelane-tray.exe"),
                    WhyLeft::SetAside,
                ),
            ],
            ..Removed::default()
        });
        assert_eq!(
            text,
            "corelane no longer starts when you sign in. Not all of it could be removed.\n\
             C:\\Program Files\\corelane\\corelane.exe could not be removed and stays: \
             Access is denied. (os error 5)\n\
             C:\\Program Files\\corelane could not be removed and stays: something is still \
             in it, which is not corelane's or could not be removed either.\n\
             C:\\ProgramData\\corelane could not be removed and stays: it is empty, but in \
             use. A terminal that has it as its current folder keeps it so; leave the folder \
             there, then delete it.\n\
             A program could not be removed yet, as one that is still running cannot. It is \
             now C:\\Program Files\\corelane.old\\1-0-corelane-tray.exe, and Windows did not \
             take the order to remove it when it is next started: delete it yourself \
             later.\n\
             Your configuration is yours and stays where it is.\n"
        );
    }

    fn release(pid: u32, outcome: Result<Released, ProcessError>) -> Release {
        Release {
            process: ProcessKey { pid, created: 1 },
            property: Property::CpuSets,
            outcome,
        }
    }

    #[test]
    fn what_was_put_back_while_removing_is_said() {
        let text = removed(&Removed {
            task: true,
            put_back: vec![
                release(10, Ok(Released::Restored)),
                release(11, Ok(Released::Gone)),
            ],
            ..Removed::default()
        });
        assert_eq!(
            text,
            "corelane no longer starts when you sign in, and its programs are removed.\n\
             Changes to running programs were still on record, with no corelane left to put \
             them back:\n\
             Put back 1 setting of 1 program.\n\
             1 setting belonged to programs that have exited.\n\
             Your configuration is yours and stays where it is.\n"
        );
    }

    #[test]
    fn what_could_not_be_put_back_is_said_with_what_tries_it_again() {
        let data = PathBuf::from(r"C:\ProgramData\corelane");
        let text = removed(&Removed {
            task: true,
            put_back: vec![
                release(10, Ok(Released::Restored)),
                release(13, Err(ProcessError::Denied)),
            ],
            programs_kept: Some(ProgramsKept::ForReset),
            data_kept: Some((data, PENDING)),
            ..Removed::default()
        });
        assert_eq!(
            text,
            "corelane no longer starts when you sign in. Not all of it could be removed.\n\
             Changes to running programs were still on record, with no corelane left to put \
             them back:\n\
             Put back 1 setting of 1 program.\n\
             Could not put back 1 setting; run reset again to retry:\n\
             \x20 process 13, CPU Sets: Windows denied access to the process\n\
             The programs stay installed, so that `corelane reset` is there to try again. Run \
             it, then `corelane uninstall` again.\n\
             C:\\ProgramData\\corelane is kept: it says what is still to be put back on \
             running programs.\n\
             Your configuration is yours and stays where it is.\n"
        );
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

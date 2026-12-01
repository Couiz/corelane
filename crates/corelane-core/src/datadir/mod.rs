//! The one directory corelane keeps its own files in.
//!
//! The journal says which values to put back on which processes, and
//! corelane acts on it with administrator rights. Whoever can write that
//! file can therefore make corelane change processes on their behalf, so it
//! must live where only administrators can write.
//!
//! The usual place for such data, `%ProgramData%`, lets any user create a
//! folder in it. A folder with corelane's name may thus have been put there
//! by someone else, with rights of their choosing. So the directory is not
//! trusted for being where it should be. It is used only if
//!
//! - it belongs to Administrators or SYSTEM and grants access to nobody
//!   else, which is how corelane creates it and how nobody without
//!   administrator rights can make it;
//! - it passes that protection on to the files created in it, and corelane
//!   itself creates files that belong to Administrators or SYSTEM, so that
//!   what it writes there is protected without further ado;
//! - everything already in it is protected the same way, because a file
//!   keeps its own protection wherever it is, and one that others can write
//!   to stays writable in the best protected directory.
//!
//! A directory that fails any of this is refused, never repaired. Whoever
//! could write to it may have left anything in it, and may still hold a
//! file in it open: a handle goes on working after the rights that allowed
//! it are taken away, and nothing shows that it exists. That is also the
//! limit of these checks. They tell that nobody but an administrator can
//! write to the directory now; they cannot tell that an administrator who
//! found it open made it look right instead of deleting it.
//!
//! One fault is told from the rest: others being let in to read and for
//! nothing else, which is what Explorer leaves when someone opens the
//! directory in it and chooses "Continue". Nobody was able to put anything
//! in, so there is nothing to delete; but the log names the programs its
//! owner runs, so the directory is refused all the same, until the entry
//! is taken away. See [`Unprotected::ReadByOthers`].
//!
//! What makes a directory acceptable is decided here, where no operating
//! system is needed; reading that from a real directory is in `windows`.

use std::fmt;
use std::path::PathBuf;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{DataDir, Located, is_administrator};

/// Why a file of the data directory was not given to someone who asked to
/// read it: it was looked at, and is not out of the reach of others. This
/// is what is inside the [`std::io::Error`] then, to tell it from a file
/// that could not be looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exposed {
    /// The name of the file in the directory.
    pub name: String,
    /// What is wrong with it.
    pub why: Unprotected,
}

impl fmt::Display for Exposed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { name, why } = self;
        write!(f, "{name} is not out of the reach of others: {why}")
    }
}

impl std::error::Error for Exposed {}
#[cfg(windows)]
pub(crate) use windows::{Reached, Unreached, inspect, make, name_in_folder};

/// Who the ownership of a file or directory, or an entry of its access
/// list, is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trustee {
    /// The operating system itself.
    System,
    /// The local Administrators group.
    Administrators,
    /// Anyone and anything else.
    Other,
}

impl Trustee {
    fn is_trusted(self) -> bool {
        matches!(self, Self::System | Self::Administrators)
    }
}

/// One entry of an access list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) trustee: Trustee,
    /// Whether this is a plain grant of access. Anything else, a denial for
    /// example, is a sign that someone arranged the list by hand.
    pub(crate) grants: bool,
    /// Whether a file created in the directory gets this entry too. Says
    /// nothing on the entry of a file.
    pub(crate) passed_on: bool,
    /// Whether all it grants is reading and running: nothing that changes
    /// what is there, who it belongs to or who may get at it.
    pub(crate) reads_only: bool,
}

/// What stands between a file or directory and the users of the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Protection {
    pub(crate) owner: Trustee,
    /// The access list; `None` when there is none at all, which Windows
    /// takes to mean that everyone may do everything.
    pub(crate) entries: Option<Vec<Entry>>,
}

/// Why a directory, or something in it, cannot be trusted with corelane's
/// files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unprotected {
    /// It is a link to somewhere else.
    Link,
    /// It is a file where the directory belongs.
    NotADirectory,
    /// It belongs to someone other than Administrators or SYSTEM, who could
    /// change who has access whenever they like.
    Owner,
    /// It has no access list, so everyone may do everything with it.
    NoAccessList,
    /// Its access list lets someone other than Administrators and SYSTEM
    /// do more than read it, or holds something other than plain grants.
    AccessList,
    /// Its access list lets someone other than Administrators and SYSTEM
    /// read it and do nothing else, and there is nothing else wrong with
    /// it. They may see what is in it, and cannot have changed it.
    ReadByOthers,
    /// It is a directory whose access list stays with it: a file created in
    /// it would be protected by whatever its creator happens to default to.
    NotPassedOn,
}

impl fmt::Display for Unprotected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Link => "it is a link to somewhere else",
            Self::NotADirectory => "it is not a directory",
            Self::Owner => "it belongs to someone other than Administrators or SYSTEM",
            Self::NoAccessList => "it has no access list, so everyone may write to it",
            Self::AccessList => {
                "its access list is not limited to plain grants for Administrators and SYSTEM"
            }
            Self::ReadByOthers => {
                "its access list lets someone other than Administrators and SYSTEM read it, \
                 though not change it"
            }
            Self::NotPassedOn => "its access list is not passed on to the files created in it",
        })
    }
}

/// Decides whether something protected like this is out of the reach of
/// everyone but administrators: owned by Administrators or SYSTEM, and
/// granting access to no one else.
///
/// What only lets others read is refused like the rest, and told from it:
/// [`Unprotected::ReadByOthers`] is the answer when that is all that is
/// wrong, so that whoever is told can be told what it takes to put right.
pub(crate) fn judge(protection: &Protection) -> Result<(), Unprotected> {
    if !protection.owner.is_trusted() {
        return Err(Unprotected::Owner);
    }
    let Some(entries) = &protection.entries else {
        return Err(Unprotected::NoAccessList);
    };
    // The whole list is gone through before the lesser fault is named: an
    // entry further down may be the graver one.
    let mut read_by_others = false;
    for entry in entries {
        if !entry.grants {
            return Err(Unprotected::AccessList);
        }
        if !entry.trustee.is_trusted() {
            if !entry.reads_only {
                return Err(Unprotected::AccessList);
            }
            read_by_others = true;
        }
    }
    if read_by_others {
        Err(Unprotected::ReadByOthers)
    } else {
        Ok(())
    }
}

/// Decides whether something protected like this can be changed by
/// administrators only, while others may read and run it: owned by
/// Administrators or SYSTEM, and granting anyone else no more than that.
///
/// This is for the programs corelane installs, which Windows starts with
/// administrator rights when their owner signs in. Whoever could change
/// one of them would have those rights the next time.
pub(crate) fn judge_readable(protection: &Protection) -> Result<(), Unprotected> {
    if !protection.owner.is_trusted() {
        return Err(Unprotected::Owner);
    }
    let Some(entries) = &protection.entries else {
        return Err(Unprotected::NoAccessList);
    };
    if entries
        .iter()
        .all(|entry| entry.grants && (entry.trustee.is_trusted() || entry.reads_only))
    {
        Ok(())
    } else {
        Err(Unprotected::AccessList)
    }
}

/// [`judge_readable`] for a directory, which must also hand its protection
/// on to the files created in it.
pub(crate) fn judge_readable_directory(protection: &Protection) -> Result<(), Unprotected> {
    judge_readable(protection)?;
    let passed_on = protection
        .entries
        .iter()
        .flatten()
        .any(|entry| entry.passed_on && entry.trustee.is_trusted());
    if passed_on {
        Ok(())
    } else {
        Err(Unprotected::NotPassedOn)
    }
}

/// Decides whether a directory protected like this may hold corelane's
/// files: out of the reach of everyone but administrators, as [`judge`]
/// has it, and handing that on to the files created in it.
///
/// A file gets the entries that are passed on and nothing else, so one
/// grant to Administrators or SYSTEM that is passed on is enough. With
/// none, Windows falls back on the defaults of whoever creates the file,
/// which are not corelane's to vouch for.
///
/// That is looked at before a directory is refused for being read by
/// others. Files made in a directory that passes nothing on may be anyone's
/// to change, which is the graver fault and not put right the same way.
pub(crate) fn judge_directory(protection: &Protection) -> Result<(), Unprotected> {
    let judged = judge(protection);
    if !matches!(judged, Ok(()) | Err(Unprotected::ReadByOthers)) {
        return judged;
    }
    let passed_on = protection
        .entries
        .iter()
        .flatten()
        .any(|entry| entry.passed_on && entry.trustee.is_trusted());
    if passed_on {
        judged
    } else {
        Err(Unprotected::NotPassedOn)
    }
}

/// Decides whether a process may use the data directory: only one with
/// administrator rights, whose files belong to Administrators or SYSTEM.
///
/// A directory hands its access list on to a new file, but not its owner.
/// That is whoever the creating process names as the owner of what it
/// makes, and the owner of a file may give anyone access to it. A process
/// that makes files in someone else's name would leave files that corelane
/// refuses the next time it looks.
pub(crate) fn admit(administrator: bool, creates_as: Trustee) -> Result<(), DataDirError> {
    if !administrator {
        Err(DataDirError::NeedsAdministrator)
    } else if !creates_as.is_trusted() {
        Err(DataDirError::CreatesAsOther)
    } else {
        Ok(())
    }
}

/// How the record Windows keeps of where its folders are names the drive
/// Windows is installed on.
const SYSTEM_DRIVE: &str = "%SystemDrive%";

/// The drive of a folder that is named in full, as `C:` is the drive of
/// `C:\Windows`; `None` when the folder is named any other way.
pub(crate) fn drive_of(folder: &str) -> Option<&str> {
    let (drive, rest) = folder.split_at_checked(2)?;
    let named_in_full = matches!(drive.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic())
        && rest.starts_with('\\');
    named_in_full.then_some(drive)
}

/// Works out where the machine keeps program data: from `recorded`, which
/// is what Windows has on record about that, as it is kept, and from
/// `drive`, the drive Windows is installed on.
///
/// The record is `%SystemDrive%\ProgramData` as a rule. Windows fills in
/// the variable from the environment of whichever process asks, and that
/// is handed down by whoever started the process. Here the drive is filled
/// in with one that was not learnt from the environment, and nothing else
/// is filled in at all.
///
/// # Errors
///
/// Returns [`DataDirError::Unlocated`] when the record leaves anything
/// else to be filled in, and when what it comes to is not a folder named
/// in full: a drive, and then names with one `\` before each. Anything
/// else leads somewhere that depends on where this process was started, or
/// off this machine.
pub(crate) fn program_data(recorded: &str, drive: &str) -> Result<String, DataDirError> {
    let unlocated = || DataDirError::Unlocated {
        recorded: recorded.to_owned(),
    };
    // The names of variables are the same in capitals and in small letters.
    let mut filled = String::with_capacity(recorded.len());
    let mut rest = recorded;
    while let Some(at) = rest
        .as_bytes()
        .windows(SYSTEM_DRIVE.len())
        .position(|window| window.eq_ignore_ascii_case(SYSTEM_DRIVE.as_bytes()))
    {
        // What was found is plain letters, so text is not cut in the middle
        // of a character on either side of it.
        filled.push_str(&rest[..at]);
        filled.push_str(drive);
        rest = &rest[at + SYSTEM_DRIVE.len()..];
    }
    filled.push_str(rest);
    // What is left between two of these would be the environment's to fill
    // in.
    if filled.contains('%') {
        return Err(unlocated());
    }
    // A `\` at the end names the same folder.
    let folder = filled.strip_suffix('\\').unwrap_or(&filled);
    let Some(names) = drive_of(folder).and_then(|drive| folder[drive.len()..].strip_prefix('\\'))
    else {
        return Err(unlocated());
    };
    // Not empty, not `.` or `..`, and not a way to a stream.
    let is_a_name =
        |name: &str| !name.bytes().all(|byte| byte == b'.') && !name.contains(['/', ':']);
    if !names.split('\\').all(is_a_name) {
        return Err(unlocated());
    }
    Ok(folder.to_owned())
}

/// Why the data directory cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataDirError {
    /// The directory, or something in it, is not protected the way corelane
    /// leaves it, so the directory is not used.
    Unprotected {
        /// The directory, or the file or folder in it that is at fault.
        path: PathBuf,
        /// What is wrong with it.
        why: Unprotected,
    },
    /// Creating or opening the directory takes administrator rights, which
    /// this process does not have.
    NeedsAdministrator,
    /// This process has administrator rights, but the files it creates
    /// belong to someone other than Administrators or SYSTEM, so what it
    /// wrote to the directory could not be trusted afterwards.
    CreatesAsOther,
    /// Where the machine keeps program data cannot be told from what
    /// Windows has on record about it without leaving something to the
    /// environment this process was started with.
    Unlocated {
        /// The record, as it is kept.
        recorded: String,
    },
    /// Windows refused a step, with its error code.
    Os {
        /// What was being done.
        doing: &'static str,
        /// The Windows error code.
        code: u32,
    },
}

impl fmt::Display for DataDirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // Nobody was able to put anything in it, so it is not for
            // deleting: that would cost the log, and a record of changes
            // not yet put back, for nothing.
            Self::Unprotected {
                path,
                why: why @ Unprotected::ReadByOthers,
            } => write!(
                f,
                "{path} cannot be used as it is: {why}. Explorer leaves such an entry for \
                 whoever opens the folder in it and chooses \"Continue\". Nothing needs \
                 deleting: from an elevated prompt, `icacls \"{path}\"` shows who the entry is \
                 for, and `icacls \"{path}\" /remove:g <who> /T` takes it away. Then try again",
                path = path.display()
            ),
            Self::Unprotected { path, why } => write!(
                f,
                "{} cannot be trusted: {why}. corelane does not leave things like this, and \
                 does not repair them. Delete it from an elevated prompt and try again",
                path.display()
            ),
            Self::NeedsAdministrator => {
                f.write_str("corelane's data directory takes administrator rights to use")
            }
            Self::CreatesAsOther => f.write_str(
                "this process creates files that belong to someone other than Administrators \
                 or SYSTEM, so corelane could not trust what it writes to its data directory",
            ),
            Self::Unlocated { recorded } => write!(
                f,
                "Windows has \"{recorded}\" on record as its folder for program data. corelane \
                 only goes by a folder that is named in full on a drive of this machine, with \
                 {SYSTEM_DRIVE} for the drive at most: anything else would be for the \
                 environment it was started with to fill in"
            ),
            Self::Os { doing, code } => write!(f, "{doing} failed with Windows error {code}"),
        }
    }
}

impl std::error::Error for DataDirError {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grant that files created in a directory get too.
    fn grant(trustee: Trustee) -> Entry {
        Entry {
            trustee,
            grants: true,
            passed_on: true,
            reads_only: false,
        }
    }

    /// A grant of reading and running, and nothing else.
    fn reading(trustee: Trustee) -> Entry {
        Entry {
            reads_only: true,
            ..grant(trustee)
        }
    }

    /// A grant that stays with the directory it is on.
    fn kept(trustee: Trustee) -> Entry {
        Entry {
            passed_on: false,
            ..grant(trustee)
        }
    }

    fn protection(owner: Trustee, entries: &[Entry]) -> Protection {
        Protection {
            owner,
            entries: Some(entries.to_vec()),
        }
    }

    #[test]
    fn programs_may_be_read_by_everyone_and_changed_by_administrators_only() {
        let installed = protection(
            Trustee::Administrators,
            &[
                grant(Trustee::System),
                grant(Trustee::Administrators),
                reading(Trustee::Other),
            ],
        );
        assert_eq!(judge_readable(&installed), Ok(()));
        assert_eq!(judge_readable_directory(&installed), Ok(()));
        // The data directory is stricter: nobody else gets in at all.
        assert_eq!(judge(&installed), Err(Unprotected::ReadByOthers));

        // Anyone else who may do more than read and run could replace the
        // program.
        let writable = protection(
            Trustee::Administrators,
            &[grant(Trustee::Administrators), grant(Trustee::Other)],
        );
        assert_eq!(judge_readable(&writable), Err(Unprotected::AccessList));

        // So could an owner who is not an administrator, whatever the list
        // says now.
        let owned = protection(Trustee::Other, &[grant(Trustee::Administrators)]);
        assert_eq!(judge_readable(&owned), Err(Unprotected::Owner));

        let open = Protection {
            owner: Trustee::Administrators,
            entries: None,
        };
        assert_eq!(judge_readable(&open), Err(Unprotected::NoAccessList));

        let denial = Entry {
            grants: false,
            ..reading(Trustee::Other)
        };
        let arranged = protection(
            Trustee::Administrators,
            &[grant(Trustee::Administrators), denial],
        );
        assert_eq!(judge_readable(&arranged), Err(Unprotected::AccessList));
    }

    #[test]
    fn a_folder_for_programs_hands_administrators_rights_on_to_its_files() {
        // Only the readers' entry is passed on: a file made there would be
        // nobody's to manage but its creator's.
        let readers_only = protection(
            Trustee::Administrators,
            &[kept(Trustee::Administrators), reading(Trustee::Other)],
        );
        assert_eq!(judge_readable(&readers_only), Ok(()));
        assert_eq!(
            judge_readable_directory(&readers_only),
            Err(Unprotected::NotPassedOn)
        );
    }

    /// What both a file and a directory are refused for.
    fn refused(protection: &Protection, why: Unprotected) {
        assert_eq!(judge(protection), Err(why));
        assert_eq!(judge_directory(protection), Err(why));
    }

    #[test]
    fn what_corelane_creates_is_accepted() {
        let created = protection(
            Trustee::Administrators,
            &[grant(Trustee::System), grant(Trustee::Administrators)],
        );
        assert_eq!(judge_directory(&created), Ok(()));
        // SYSTEM as the owner is as good, and the order does not matter.
        let by_system = protection(
            Trustee::System,
            &[grant(Trustee::Administrators), grant(Trustee::System)],
        );
        assert_eq!(judge_directory(&by_system), Ok(()));
    }

    #[test]
    fn something_someone_else_owns_is_refused_whatever_its_list_says() {
        // What a user leaves who creates the folder first and then copies
        // the access list corelane would have set.
        let squatted = protection(
            Trustee::Other,
            &[grant(Trustee::System), grant(Trustee::Administrators)],
        );
        refused(&squatted, Unprotected::Owner);
    }

    #[test]
    fn a_grant_to_anyone_else_is_refused() {
        // What a folder made in Explorer inherits from `%ProgramData%`.
        let inherited = protection(
            Trustee::Administrators,
            &[
                grant(Trustee::System),
                grant(Trustee::Administrators),
                grant(Trustee::Other),
            ],
        );
        refused(&inherited, Unprotected::AccessList);
        // It need not reach the files to be one too many.
        let on_the_directory = protection(
            Trustee::Administrators,
            &[grant(Trustee::Administrators), kept(Trustee::Other)],
        );
        refused(&on_the_directory, Unprotected::AccessList);
    }

    #[test]
    fn what_others_may_only_read_is_refused_for_that_and_nothing_graver() {
        // What Explorer leaves when someone opens the directory in it and
        // chooses "Continue": an entry of their own to read by, which the
        // files get too.
        let opened_in_explorer = protection(
            Trustee::Administrators,
            &[
                grant(Trustee::System),
                grant(Trustee::Administrators),
                reading(Trustee::Other),
            ],
        );
        refused(&opened_in_explorer, Unprotected::ReadByOthers);
        // Wherever the entry is in the list, however many there are, and
        // whether or not the files get it.
        let several = protection(
            Trustee::System,
            &[
                reading(Trustee::Other),
                grant(Trustee::Administrators),
                Entry {
                    passed_on: false,
                    ..reading(Trustee::Other)
                },
            ],
        );
        refused(&several, Unprotected::ReadByOthers);

        // One entry that lets anyone else do more, or is not a plain grant,
        // and it is the list that is refused, wherever that entry is.
        let denial = Entry {
            grants: false,
            ..reading(Trustee::Other)
        };
        for graver in [grant(Trustee::Other), denial] {
            for entries in [
                [reading(Trustee::Other), graver, grant(Trustee::System)],
                [graver, grant(Trustee::System), reading(Trustee::Other)],
                [grant(Trustee::System), reading(Trustee::Other), graver],
            ] {
                refused(
                    &protection(Trustee::Administrators, &entries),
                    Unprotected::AccessList,
                );
            }
        }
        // Whose it is comes first here too.
        refused(
            &protection(Trustee::Other, &[reading(Trustee::Other)]),
            Unprotected::Owner,
        );

        // A directory that hands no grant for administrators on is refused
        // for that: the reader's entry being handed on protects no file.
        let nothing_passed_on = protection(
            Trustee::Administrators,
            &[kept(Trustee::Administrators), reading(Trustee::Other)],
        );
        assert_eq!(judge(&nothing_passed_on), Err(Unprotected::ReadByOthers));
        assert_eq!(
            judge_directory(&nothing_passed_on),
            Err(Unprotected::NotPassedOn)
        );
    }

    #[test]
    fn anything_but_a_plain_grant_is_refused() {
        let denial = Entry {
            grants: false,
            ..grant(Trustee::Administrators)
        };
        let arranged = protection(Trustee::Administrators, &[grant(Trustee::System), denial]);
        refused(&arranged, Unprotected::AccessList);
    }

    #[test]
    fn no_access_list_leaves_it_open_to_everyone() {
        let open = Protection {
            owner: Trustee::Administrators,
            entries: None,
        };
        refused(&open, Unprotected::NoAccessList);
    }

    #[test]
    fn the_owner_is_looked_at_first() {
        let open = Protection {
            owner: Trustee::Other,
            entries: None,
        };
        refused(&open, Unprotected::Owner);
    }

    #[test]
    fn a_directory_must_pass_its_protection_on() {
        // Enough for a file, which has nothing to pass on.
        let kept_to_itself = protection(
            Trustee::Administrators,
            &[kept(Trustee::System), kept(Trustee::Administrators)],
        );
        assert_eq!(judge(&kept_to_itself), Ok(()));
        assert_eq!(
            judge_directory(&kept_to_itself),
            Err(Unprotected::NotPassedOn)
        );

        // One entry that is passed on protects the files, and every entry
        // is a grant to someone trusted.
        let one_passed_on = protection(
            Trustee::Administrators,
            &[kept(Trustee::System), grant(Trustee::Administrators)],
        );
        assert_eq!(judge_directory(&one_passed_on), Ok(()));
    }

    #[test]
    fn an_empty_list_lets_nobody_in_but_protects_no_new_file() {
        let empty = protection(Trustee::Administrators, &[]);
        assert_eq!(judge(&empty), Ok(()));
        assert_eq!(judge_directory(&empty), Err(Unprotected::NotPassedOn));
    }

    #[test]
    fn only_an_administrator_whose_files_are_administrators_is_admitted() {
        assert_eq!(admit(true, Trustee::Administrators), Ok(()));
        assert_eq!(admit(true, Trustee::System), Ok(()));
        // Elevated, but making files in the name of the account itself.
        assert_eq!(
            admit(true, Trustee::Other),
            Err(DataDirError::CreatesAsOther)
        );
        // Without the rights, whose the files would be does not come up.
        for creates_as in [Trustee::Other, Trustee::Administrators, Trustee::System] {
            assert_eq!(
                admit(false, creates_as),
                Err(DataDirError::NeedsAdministrator)
            );
        }
    }

    #[test]
    fn the_folder_for_program_data_is_on_the_drive_windows_is_on() {
        let on = |recorded, drive| program_data(recorded, drive);
        assert_eq!(
            on(r"%SystemDrive%\ProgramData", "C:").as_deref(),
            Ok(r"C:\ProgramData")
        );
        // The drive is taken as it is given, and the name of the variable
        // however it is written.
        assert_eq!(
            on(r"%SYSTEMDRIVE%\ProgramData", "d:").as_deref(),
            Ok(r"d:\ProgramData")
        );
        assert_eq!(
            on(r"%systemdrive%\Program Data\Machine\", "C:").as_deref(),
            Ok(r"C:\Program Data\Machine")
        );
        // A record that names the folder outright needs nothing filled in.
        assert_eq!(
            on(r"E:\Café\ProgramData", "C:").as_deref(),
            Ok(r"E:\Café\ProgramData")
        );
    }

    #[test]
    fn a_record_that_leaves_more_to_the_environment_is_not_gone_by() {
        for recorded in [
            // Other variables, whatever Windows itself would make of them.
            r"%ProgramData%",
            r"%ALLUSERSPROFILE%",
            r"%SystemRoot%\..\ProgramData",
            r"%SystemDrive%\%USERNAME%",
            r"%HOMEDRIVE%\ProgramData",
            r"%SystemDrive\ProgramData",
            r"C:\100%\ProgramData",
            // Relative to wherever the process was started.
            "",
            "ProgramData",
            r"\ProgramData",
            r"C:ProgramData",
            r"%SystemDrive%ProgramData",
            r"C:",
            r"%SystemDrive%",
            r"%SystemDrive%\",
            r"C:\ProgramData\..\Users\Public",
            r"C:\.\ProgramData",
            r"C:\ProgramData\.",
            r"C:\\ProgramData",
            r"C:\ProgramData\\",
            // Not a folder on a drive of this machine.
            r"\\server\share\ProgramData",
            r"\\?\C:\ProgramData",
            r"\??\C:\ProgramData",
            r"C:/ProgramData",
            r"C:\ProgramData:stream",
            r"1:\ProgramData",
            r"é:\ProgramData",
        ] {
            assert_eq!(
                program_data(recorded, "C:"),
                Err(DataDirError::Unlocated {
                    recorded: recorded.to_owned()
                }),
                "{recorded:?}"
            );
        }
    }

    #[test]
    fn a_folder_named_in_full_has_a_drive() {
        assert_eq!(drive_of(r"C:\Windows"), Some("C:"));
        assert_eq!(drive_of(r"d:\"), Some("d:"));
        for other in [
            "",
            "C",
            "C:",
            "C:Windows",
            r"\Windows",
            r"\\server\share\Windows",
            r"\\?\C:\Windows",
            r"1:\Windows",
            r"é:\Windows",
            "C:/Windows",
        ] {
            assert_eq!(drive_of(other), None, "{other:?}");
        }
    }

    #[test]
    fn errors_say_what_to_do() {
        let error = DataDirError::Unprotected {
            path: PathBuf::from(r"C:\ProgramData\corelane"),
            why: Unprotected::Owner,
        };
        assert_eq!(
            error.to_string(),
            "C:\\ProgramData\\corelane cannot be trusted: it belongs to someone other than \
             Administrators or SYSTEM. corelane does not leave things like this, and does not \
             repair them. Delete it from an elevated prompt and try again"
        );
        // What others can only read is not for deleting, and is not said
        // to be.
        let read = DataDirError::Unprotected {
            path: PathBuf::from(r"C:\ProgramData\corelane"),
            why: Unprotected::ReadByOthers,
        };
        assert_eq!(
            read.to_string(),
            "C:\\ProgramData\\corelane cannot be used as it is: its access list lets someone \
             other than Administrators and SYSTEM read it, though not change it. Explorer \
             leaves such an entry for whoever opens the folder in it and chooses \"Continue\". \
             Nothing needs deleting: from an elevated prompt, `icacls \
             \"C:\\ProgramData\\corelane\"` shows who the entry is for, and `icacls \
             \"C:\\ProgramData\\corelane\" /remove:g <who> /T` takes it away. Then try again"
        );
        assert_eq!(
            DataDirError::Os {
                doing: "opening the data directory",
                code: 32
            }
            .to_string(),
            "opening the data directory failed with Windows error 32"
        );
        assert_eq!(
            DataDirError::Unlocated {
                recorded: r"%ProgramData%".to_owned()
            }
            .to_string(),
            "Windows has \"%ProgramData%\" on record as its folder for program data. corelane \
             only goes by a folder that is named in full on a drive of this machine, with \
             %SystemDrive% for the drive at most: anything else would be for the environment \
             it was started with to fill in"
        );
    }
}

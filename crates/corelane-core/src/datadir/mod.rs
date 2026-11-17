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
//! trusted for being where it should be: it is used only if it belongs to
//! Administrators or SYSTEM and grants access to nobody else, which is how
//! corelane creates it and how nobody without administrator rights can make
//! it.
//!
//! What makes a directory acceptable is decided here, where no operating
//! system is needed; reading that from a real directory is in `windows`.

use std::fmt;
use std::path::PathBuf;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::DataDir;

/// Who the ownership of a directory, or an entry of its access list, is
/// about.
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

/// One entry of a directory's access list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) trustee: Trustee,
    /// Whether this is a plain grant of access. Anything else, a denial for
    /// example, is a sign that someone arranged the list by hand.
    pub(crate) grants: bool,
}

/// What stands between a directory and the users of the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Protection {
    pub(crate) owner: Trustee,
    /// The access list; `None` when the directory has none at all, which
    /// Windows takes to mean that everyone may do everything.
    pub(crate) entries: Option<Vec<Entry>>,
}

/// Why a directory cannot be trusted with corelane's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unprotected {
    /// It is not a directory, or it is a link to somewhere else.
    NotADirectory,
    /// It belongs to someone other than Administrators or SYSTEM, who could
    /// change who has access whenever they like.
    Owner,
    /// It has no access list, so everyone may do everything in it.
    NoAccessList,
    /// Its access list names someone other than Administrators and SYSTEM,
    /// or holds something other than plain grants.
    AccessList,
}

impl fmt::Display for Unprotected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotADirectory => "it is not a plain directory",
            Self::Owner => "it belongs to someone other than Administrators or SYSTEM",
            Self::NoAccessList => "it has no access list, so everyone may write to it",
            Self::AccessList => {
                "its access list is not limited to plain grants for Administrators and SYSTEM"
            }
        })
    }
}

/// Decides whether a directory protected like this may hold corelane's
/// files: owned by Administrators or SYSTEM, and granting access to no one
/// else.
pub(crate) fn judge(protection: &Protection) -> Result<(), Unprotected> {
    if !protection.owner.is_trusted() {
        return Err(Unprotected::Owner);
    }
    let Some(entries) = &protection.entries else {
        return Err(Unprotected::NoAccessList);
    };
    if entries
        .iter()
        .all(|entry| entry.grants && entry.trustee.is_trusted())
    {
        Ok(())
    } else {
        Err(Unprotected::AccessList)
    }
}

/// Why the data directory cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataDirError {
    /// The directory exists but is not protected the way corelane leaves
    /// it, so nothing in it can be trusted.
    Unprotected {
        /// The directory.
        path: PathBuf,
        /// What is wrong with it.
        why: Unprotected,
    },
    /// Creating or opening the directory takes administrator rights, which
    /// this process does not have.
    NeedsAdministrator,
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
            Self::Unprotected { path, why } => write!(
                f,
                "{} cannot be trusted: {why}. corelane did not leave it like this; if you \
                 did not either, delete it from an elevated prompt and try again",
                path.display()
            ),
            Self::NeedsAdministrator => {
                f.write_str("corelane's data directory takes administrator rights to use")
            }
            Self::Os { doing, code } => write!(f, "{doing} failed with Windows error {code}"),
        }
    }
}

impl std::error::Error for DataDirError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(trustee: Trustee) -> Entry {
        Entry {
            trustee,
            grants: true,
        }
    }

    fn protection(owner: Trustee, entries: &[Entry]) -> Protection {
        Protection {
            owner,
            entries: Some(entries.to_vec()),
        }
    }

    #[test]
    fn what_corelane_creates_is_accepted() {
        let created = protection(
            Trustee::Administrators,
            &[grant(Trustee::System), grant(Trustee::Administrators)],
        );
        assert_eq!(judge(&created), Ok(()));
        // SYSTEM as the owner is as good, and the order does not matter.
        let by_system = protection(
            Trustee::System,
            &[grant(Trustee::Administrators), grant(Trustee::System)],
        );
        assert_eq!(judge(&by_system), Ok(()));
    }

    #[test]
    fn a_directory_someone_else_owns_is_refused_whatever_its_list_says() {
        // What a user leaves who creates the folder first and then copies
        // the access list corelane would have set.
        let squatted = protection(
            Trustee::Other,
            &[grant(Trustee::System), grant(Trustee::Administrators)],
        );
        assert_eq!(judge(&squatted), Err(Unprotected::Owner));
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
        assert_eq!(judge(&inherited), Err(Unprotected::AccessList));
    }

    #[test]
    fn anything_but_a_plain_grant_is_refused() {
        let denial = Entry {
            trustee: Trustee::Administrators,
            grants: false,
        };
        let arranged = protection(Trustee::Administrators, &[grant(Trustee::System), denial]);
        assert_eq!(judge(&arranged), Err(Unprotected::AccessList));
    }

    #[test]
    fn a_directory_without_an_access_list_is_open_to_everyone() {
        let open = Protection {
            owner: Trustee::Administrators,
            entries: None,
        };
        assert_eq!(judge(&open), Err(Unprotected::NoAccessList));
    }

    #[test]
    fn an_empty_list_lets_nobody_in_and_is_no_danger() {
        assert_eq!(judge(&protection(Trustee::Administrators, &[])), Ok(()));
    }

    #[test]
    fn the_owner_is_looked_at_first() {
        let open = Protection {
            owner: Trustee::Other,
            entries: None,
        };
        assert_eq!(judge(&open), Err(Unprotected::Owner));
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
             Administrators or SYSTEM. corelane did not leave it like this; if you did not \
             either, delete it from an elevated prompt and try again"
        );
        assert_eq!(
            DataDirError::Os {
                doing: "opening the data directory",
                code: 32
            }
            .to_string(),
            "opening the data directory failed with Windows error 32"
        );
    }
}

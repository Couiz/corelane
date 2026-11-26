//! The `corelane verify` command.

use std::fmt::Write as _;

use corelane_core::release::{LookError, Looked, MANIFEST_NAME, Standing, Version};

/// What is said of the files in a folder, and whether they can be used.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Report {
    /// The words.
    pub(crate) text: String,
    /// Whether every file of the release that is in the folder is the one
    /// the release names, and at least one is there.
    pub(crate) good: bool,
}

/// Says why nothing can be told of the files in `folder`.
pub(crate) fn refusal(folder: &str, error: &LookError) -> String {
    match error {
        LookError::Folder(why) => format!("{folder} cannot be looked into: {why}"),
        LookError::Absent(name) => {
            format!(
                "no {name} was found in {folder} when it was looked for; it comes with every \
                 release of corelane"
            )
        }
        LookError::Unread(name, why) => format!("{name} in {folder} could not be read: {why}"),
        LookError::Refused(refused) => {
            format!("nothing in {folder} can be taken for a release of corelane: {refused}")
        }
    }
}

/// Says how the files of a release stand in `folder`, for a person.
///
/// What is said is said of the files the manifest names. Whatever else is
/// in the folder was not looked at, and the summary does not speak for it.
///
/// A release that is older than the corelane that checks it is said to be.
/// It passes all the same: which release someone wants is theirs to say.
pub(crate) fn report(folder: &str, looked: &Looked) -> Report {
    report_by(Version::THIS, folder, looked)
}

/// As [`report`], by a corelane of version `this`.
fn report_by(this: Version, folder: &str, looked: &Looked) -> Report {
    /// What was not looked at, said where the rest is found in order.
    const OTHERS: &str = "Whatever else is in the folder was not looked at.\n";

    let files = &looked.manifest.files;
    let names = files.iter().map(|file| file.name.len()).max().unwrap_or(0);
    let sizes: Vec<String> = files.iter().map(|file| file.size.to_string()).collect();
    let digits = sizes.iter().map(String::len).max().unwrap_or(0);

    let mut text = format!(
        "{MANIFEST_NAME} in {folder} is signed by the makers of corelane. It is that of \
         corelane {}:\n\n",
        looked.manifest.version
    );
    for ((file, size), standing) in files.iter().zip(&sizes).zip(&looked.files) {
        let standing = match standing {
            Standing::Same => "as signed".to_owned(),
            Standing::Differs(differs) => format!("NOT as signed: {differs}"),
            Standing::Absent => "not here when looked for".to_owned(),
            Standing::Unread(why) => format!("not checked: {why}"),
        };
        let _ = writeln!(
            text,
            "  {:names$}  {size:>digits$} bytes  {standing}",
            file.name
        );
    }

    let all = looked.files.len();
    let count = |wanted: fn(&Standing) -> bool| looked.files.iter().filter(|s| wanted(s)).count();
    let same = count(|standing| matches!(standing, Standing::Same));
    let absent = count(|standing| matches!(standing, Standing::Absent));
    let differ = count(|standing| matches!(standing, Standing::Differs(_)));
    let good = same > 0 && same + absent == all;
    text.push('\n');
    if differ > 0 {
        text.push_str(
            "Not every file of the release that was found is the one the release names. Do \
             not use those that are not.\n",
        );
    } else if same + absent != all {
        // A file is here that could not be read. What was checked is only
        // vouched for if anything was.
        text.push_str(if same == 0 {
            "None of the files of the release could be checked, so nothing here is known to \
             be as signed.\n"
        } else {
            "At least one file of the release could not be checked. What was checked is as \
             signed.\n"
        });
    } else if same == 0 {
        text.push_str("None of the files of the release was here when it was looked for.\n");
    } else if absent == 0 {
        text.push_str("Every file of the release is here, and is the one the release names.\n");
        text.push_str(OTHERS);
    } else {
        let _ = writeln!(
            text,
            "{same} of the {all} files of the release {} found, and {} the release names. {}",
            if same == 1 { "was" } else { "were" },
            if same == 1 {
                "is the one"
            } else {
                "are the ones"
            },
            if absent == 1 {
                "The other one was not here when it was looked for.".to_owned()
            } else {
                format!("The other {absent} were not here when they were looked for.")
            }
        );
        text.push_str(OTHERS);
    }
    // The signature says who made the release and nothing about how new it
    // is. An old release with a fault that was put right since passes like
    // any other, so whoever was handed one in place of the latest is told
    // what can be told from here.
    let version = looked.manifest.version;
    if good && version < this {
        let _ = writeln!(
            text,
            "corelane {version} is an older release than the corelane that checked it, which \
             is {this}."
        );
    }
    Report { text, good }
}

#[cfg(test)]
mod tests {
    use corelane_core::release::{Differs, FormatError, Manifest, Refused};

    use super::*;

    const MANIFEST: &str = "\
corelane-release 1
version 1.4.0
file corelane.exe 783872 a7937b64b8caa58f03721bb6bacf5c78cb235febe0e70b1b84cd99541461a08e
file corelane-tray.exe 633856 16367aacb67a4a017c8da8ab95682ccb390863780f7114dda0a0e0c55644c7c4
file corelane-1.4.0-windows-x64.zip 1200300 16367aacb67a4a017c8da8ab95682ccb390863780f7114dda0a0e0c55644c7c4
";

    fn looked(files: [Standing; 3]) -> Looked {
        Looked::new(Manifest::parse(MANIFEST).unwrap(), files.into())
    }

    #[test]
    fn a_whole_release_is_said_to_be_one() {
        let said = report(
            r"C:\Downloads",
            &looked([Standing::Same, Standing::Same, Standing::Same]),
        );
        let expected = "\
corelane.manifest in C:\\Downloads is signed by the makers of corelane. It is that of corelane 1.4.0:

  corelane.exe                     783872 bytes  as signed
  corelane-tray.exe                633856 bytes  as signed
  corelane-1.4.0-windows-x64.zip  1200300 bytes  as signed

Every file of the release is here, and is the one the release names.
Whatever else is in the folder was not looked at.
";
        assert_eq!(said.text, expected);
        assert!(said.good);
    }

    #[test]
    fn a_release_older_than_the_corelane_that_checks_it_is_said_to_be() {
        let version = |text| Version::parse(text).unwrap();
        let whole = looked([Standing::Same, Standing::Same, Standing::Same]);
        let older = "\ncorelane 1.4.0 is an older release than the corelane that checked it, \
                     which is 1.10.0.\n";

        // It passes: which release someone wants is theirs to say.
        let said = report_by(version("1.10.0"), ".", &whole);
        assert!(said.text.ends_with(older), "{}", said.text);
        assert!(said.good);
        // Nothing is said of the same release, of a newer one, or by this
        // corelane of one that is far ahead of it.
        for this in [version("1.4.0"), version("1.3.9"), Version::THIS] {
            let said = report_by(this, ".", &whole);
            assert!(
                !said.text.contains("an older release"),
                "{this}: {}",
                said.text
            );
            assert!(said.good);
        }
        assert_eq!(report(".", &whole), report_by(Version::THIS, ".", &whole));

        // What is not to be used is not also said to be old.
        let spoiled = looked([
            Standing::Same,
            Standing::Differs(Differs::Contents),
            Standing::Same,
        ]);
        let said = report_by(version("1.10.0"), ".", &spoiled);
        assert!(!said.text.contains("an older release"), "{}", said.text);
        assert!(!said.good);
    }

    #[test]
    fn files_that_are_not_here_are_no_fault_unless_none_is() {
        let said = report(
            ".",
            &looked([Standing::Absent, Standing::Absent, Standing::Same]),
        );
        assert!(said.text.contains(
            "  corelane.exe                     783872 bytes  not here when looked for\n"
        ));
        // Only the files the release names are spoken for.
        assert!(said.text.ends_with(
            "\n1 of the 3 files of the release was found, and is the one the release names. The \
             other 2 were not here when they were looked for.\nWhatever else is in the folder \
             was not looked at.\n"
        ));
        assert!(said.good);

        let said = report(
            ".",
            &looked([Standing::Same, Standing::Same, Standing::Absent]),
        );
        assert!(said.text.ends_with(
            "\n2 of the 3 files of the release were found, and are the ones the release names. \
             The other one was not here when it was looked for.\nWhatever else is in the \
             folder was not looked at.\n"
        ));
        assert!(said.good);

        let said = report(
            ".",
            &looked([Standing::Absent, Standing::Absent, Standing::Absent]),
        );
        assert!(
            said.text
                .ends_with("\nNone of the files of the release was here when it was looked for.\n")
        );
        assert!(!said.good);
    }

    #[test]
    fn a_file_that_is_another_one_spoils_the_folder() {
        for (standing, line) in [
            (
                Differs::Size,
                "  corelane-tray.exe                633856 bytes  NOT as signed: it is not the \
                 size the release names\n",
            ),
            (
                Differs::Contents,
                "  corelane-tray.exe                633856 bytes  NOT as signed: its contents are \
                 not what the release names\n",
            ),
        ] {
            let said = report(
                ".",
                &looked([
                    Standing::Same,
                    Standing::Differs(standing),
                    Standing::Absent,
                ]),
            );
            assert!(said.text.contains(line), "{}", said.text);
            assert!(said.text.ends_with(
                "\nNot every file of the release that was found is the one the release names. \
                 Do not use those that are not.\n"
            ));
            assert!(!said.good);
        }
    }

    #[test]
    fn a_file_that_could_not_be_read_was_not_checked() {
        let unread = || Standing::Unread("Access is denied.".to_owned());
        let said = report(".", &looked([Standing::Same, unread(), Standing::Absent]));
        assert!(said.text.contains(
            "  corelane-tray.exe                633856 bytes  not checked: Access is denied.\n"
        ));
        assert!(said.text.ends_with(
            "\nAt least one file of the release could not be checked. What was checked is as \
             signed.\n"
        ));
        assert!(!said.good);

        // One that is another file is the worse news of the two.
        let said = report(
            ".",
            &looked([unread(), Standing::Differs(Differs::Size), Standing::Same]),
        );
        assert!(said.text.ends_with("Do not use those that are not.\n"));
        assert!(!said.good);
    }

    #[test]
    fn what_was_not_checked_is_not_vouched_for() {
        let unread = || Standing::Unread("Access is denied.".to_owned());
        // Whether every file that is here could not be read, or the rest
        // were not here: nothing was checked.
        for files in [
            [unread(), unread(), unread()],
            [unread(), Standing::Absent, Standing::Absent],
            [Standing::Absent, unread(), unread()],
        ] {
            let said = report(".", &looked(files));
            assert!(
                said.text.ends_with(
                    "\nNone of the files of the release could be checked, so nothing here is \
                     known to be as signed.\n"
                ),
                "{}",
                said.text
            );
            assert!(!said.text.contains("What was checked is as signed"));
            assert!(!said.text.contains("bytes  as signed"));
            assert!(!said.good);
        }
    }

    #[test]
    fn what_is_no_release_is_said_to_be_none() {
        assert_eq!(
            refusal(
                "dl",
                &LookError::Folder("`dl` on the way there is a link".to_owned())
            ),
            "dl cannot be looked into: `dl` on the way there is a link"
        );
        assert_eq!(
            refusal("dl", &LookError::Absent("corelane.manifest.sig")),
            "no corelane.manifest.sig was found in dl when it was looked for; it comes with every \
             release of corelane"
        );
        assert_eq!(
            refusal(
                "dl",
                &LookError::Unread("corelane.manifest", "it is not a file".to_owned())
            ),
            "corelane.manifest in dl could not be read: it is not a file"
        );
        assert_eq!(
            refusal("dl", &LookError::Refused(Refused::NotSigned)),
            "nothing in dl can be taken for a release of corelane: the manifest is not signed \
             with a key this corelane takes a release from"
        );
        assert_eq!(
            refusal(
                "dl",
                &LookError::Refused(Refused::Unreadable(FormatError::OtherForm))
            ),
            "nothing in dl can be taken for a release of corelane: the manifest is signed, but \
             it is written in a form this corelane does not know; a later corelane may read it"
        );
    }
}

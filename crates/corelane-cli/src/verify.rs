//! The `corelane verify` command.

use std::fmt::Write as _;

use corelane_core::release::{LookError, Looked, MANIFEST_NAME, Standing};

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
        LookError::Absent(name) => {
            format!("there is no {name} in {folder}; it comes with every release of corelane")
        }
        LookError::Unread(name, why) => format!("{name} in {folder} could not be read: {why}"),
        LookError::Refused(refused) => {
            format!("nothing in {folder} can be taken for a release of corelane: {refused}")
        }
    }
}

/// Says how the files of a release stand in `folder`, for a person.
pub(crate) fn report(folder: &str, looked: &Looked) -> Report {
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
            Standing::Absent => "not here".to_owned(),
            Standing::Unread(why) => format!("could not be read: {why}"),
        };
        let _ = writeln!(
            text,
            "  {:names$}  {size:>digits$} bytes  {standing}",
            file.name
        );
    }

    let count = |wanted: fn(&Standing) -> bool| looked.files.iter().filter(|s| wanted(s)).count();
    let same = count(|standing| matches!(standing, Standing::Same));
    let absent = count(|standing| matches!(standing, Standing::Absent));
    let good = same > 0 && same + absent == looked.files.len();
    text.push('\n');
    if same + absent != looked.files.len() {
        text.push_str(
            "Not every file here is the one the release names. Do not use those that are not.\n",
        );
    } else if same == 0 {
        text.push_str("None of the files of the release is here.\n");
    } else if absent == 0 {
        text.push_str("Every file of the release is here, and is the one the release names.\n");
    } else {
        let _ = writeln!(
            text,
            "Every file that is here is the one the release names. {absent} of the release {} \
             not here.",
            if absent == 1 { "is" } else { "are" }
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
        Looked {
            manifest: Manifest::parse(MANIFEST).unwrap(),
            files: files.into(),
        }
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
";
        assert_eq!(said.text, expected);
        assert!(said.good);
    }

    #[test]
    fn files_that_are_not_here_are_no_fault_unless_none_is() {
        let said = report(
            ".",
            &looked([Standing::Absent, Standing::Absent, Standing::Same]),
        );
        assert!(
            said.text
                .contains("  corelane.exe                     783872 bytes  not here\n")
        );
        assert!(said.text.ends_with(
            "\nEvery file that is here is the one the release names. 2 of the release are not \
             here.\n"
        ));
        assert!(said.good);

        let said = report(
            ".",
            &looked([Standing::Same, Standing::Same, Standing::Absent]),
        );
        assert!(said.text.ends_with("1 of the release is not here.\n"));
        assert!(said.good);

        let said = report(
            ".",
            &looked([Standing::Absent, Standing::Absent, Standing::Absent]),
        );
        assert!(
            said.text
                .ends_with("\nNone of the files of the release is here.\n")
        );
        assert!(!said.good);
    }

    #[test]
    fn a_file_that_is_another_one_spoils_the_folder() {
        for (standing, line) in [
            (
                Standing::Differs(Differs::Size),
                "  corelane-tray.exe                633856 bytes  NOT as signed: it is not the \
                 size the release names\n",
            ),
            (
                Standing::Differs(Differs::Contents),
                "  corelane-tray.exe                633856 bytes  NOT as signed: its contents are \
                 not what the release names\n",
            ),
            (
                Standing::Unread("Access is denied.".to_owned()),
                "  corelane-tray.exe                633856 bytes  could not be read: Access is \
                 denied.\n",
            ),
        ] {
            let said = report(".", &looked([Standing::Same, standing, Standing::Absent]));
            assert!(said.text.contains(line), "{}", said.text);
            assert!(said.text.ends_with(
                "\nNot every file here is the one the release names. Do not use those that are \
                 not.\n"
            ));
            assert!(!said.good);
        }
    }

    #[test]
    fn what_is_no_release_is_said_to_be_none() {
        assert_eq!(
            refusal("dl", &LookError::Absent("corelane.manifest.sig")),
            "there is no corelane.manifest.sig in dl; it comes with every release of corelane"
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

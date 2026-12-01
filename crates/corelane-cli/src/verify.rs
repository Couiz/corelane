//! The `corelane verify` command.
//!
//! What it says is said of two things, and they are kept apart. The files
//! a release names are checked, and whether they are the release's is
//! what the summary and the exit code answer. What else the folder holds
//! is listed by name and warned about, because Windows can make a program
//! load what lies beside it; it does not change that answer.
//!
//! The names of what else is there are chosen by whoever filled the
//! folder. They are written only as [`corelane_core::foreign`] shows them,
//! each on a line of its own between quotation marks, and no more of them
//! than [`MAX_OTHERS_NAMED`], so that they cannot act on a terminal or
//! pass for what corelane says.
//!
//! The name of the folder is someone else's too, whoever typed it: a
//! download is unpacked into a folder its maker named. It stands in a
//! sentence, where it should read as it is written, so it goes through
//! [`text::plain`], which takes from it only what would act on a terminal.

use std::fmt::Write as _;
use std::os::windows::ffi::OsStrExt as _;

use corelane_core::release::{
    LookError, Looked, MANIFEST_NAME, MAX_NAME_CHARS, MAX_OTHERS_NAMED, Others, Standing, Version,
};
use corelane_core::{foreign, text};

/// The most characters that are written of a name of something a release
/// does not name: as many as a name of one of its files can have.
const MAX_SHOWN_CHARS: usize = MAX_NAME_CHARS;

/// What is said of the files in a folder, and whether they can be used.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Report {
    /// The words.
    pub(crate) text: String,
    /// Whether every file of the release that is in the folder is the one
    /// the release names, and at least one is there. This is the exit
    /// code. It answers for the files the manifest names and for nothing
    /// else: what else the folder holds is in the words, and does not
    /// change it.
    pub(crate) good: bool,
}

/// Says why nothing can be told of the files in `folder`.
pub(crate) fn refusal(folder: &str, error: &LookError) -> String {
    let folder = text::plain(folder);
    match error {
        // Why names what is on the way to the folder.
        LookError::Folder(why) => {
            format!("{folder} cannot be looked into: {}", text::plain(why))
        }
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

/// Says how the files of a release stand in `folder`, and what else the
/// folder holds, for a person.
///
/// The summary and [`Report::good`] speak for the files the manifest
/// names. What else is in the folder is said after them, however those
/// files stand.
///
/// A release that is older than the corelane that checks it is said to be.
/// It passes all the same: which release someone wants is theirs to say.
pub(crate) fn report(folder: &str, looked: &Looked) -> Report {
    report_by(Version::THIS, folder, looked)
}

/// As [`report`], by a corelane of version `this`.
fn report_by(this: Version, folder: &str, looked: &Looked) -> Report {
    let folder = text::plain(folder);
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
    besides(&mut text, &looked.others);
    Report { text, good }
}

/// Says what a folder holds that the release does not name, or that this
/// could not be found out, with why it matters and what to do.
fn besides(text: &mut String, others: &Result<Others, String>) {
    /// Why it matters, and what to do.
    const ADVICE: &str = "Windows can make a program load what lies beside it, so a program \
                          that is started from this folder may run something that was not \
                          checked. Keep the files of the release in a folder that holds nothing \
                          else, and check again.\n";

    let others = match others {
        Ok(others) if others.count == 0 && others.names.is_empty() && !others.more => {
            text.push_str("The folder holds nothing else.\n");
            return;
        }
        Ok(others) => others,
        Err(why) => {
            let _ = writeln!(
                text,
                "\nWhat else the folder holds could not be found out: {why}"
            );
            text.push_str(ADVICE);
            return;
        }
    };

    // No more names than are shown, whatever was handed over, and none
    // as it is.
    let shown: Vec<String> = others
        .names
        .iter()
        .take(MAX_OTHERS_NAMED)
        .map(|name| {
            let units: Vec<u16> = name.encode_wide().collect();
            foreign::shown_wide(&units, MAX_SHOWN_CHARS)
        })
        .collect();
    let count = others.count.max(shown.len());
    let things = if count == 1 { "thing" } else { "things" };
    let _ = write!(
        text,
        "\nThe folder also holds {}{count} {things} that the release does not name",
        if others.more { "more than " } else { "" }
    );
    if others.more {
        text.push_str(": the counting stopped there");
    }
    let all_shown = !others.more && shown.len() == count;
    if shown.is_empty() {
        text.push_str(".\n\n");
    } else {
        if all_shown {
            text.push_str(":\n\n");
        } else {
            let _ = write!(text, ". The first {} of them:\n\n", shown.len());
        }
        for name in &shown {
            let _ = writeln!(text, "  \"{name}\"");
        }
        text.push('\n');
    }
    // Only what was put there in showing a name has a `<`.
    if shown.iter().any(|name| name.contains('<')) {
        let _ = writeln!(
            text,
            "A name is not shown as it is where it has < and >: <U+202E> stands for the \
             character with that number, and {} for the rest of a name that is too long.",
            foreign::CUT
        );
    }
    text.push_str(ADVICE);
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt as _;

    use corelane_core::release::{Differs, FormatError, MAX_OTHERS_COUNTED, Manifest, Refused};

    use super::*;

    const MANIFEST: &str = "\
corelane-release 1
version 1.4.0
file corelane.exe 783872 a7937b64b8caa58f03721bb6bacf5c78cb235febe0e70b1b84cd99541461a08e
file corelane-tray.exe 633856 16367aacb67a4a017c8da8ab95682ccb390863780f7114dda0a0e0c55644c7c4
file corelane-1.4.0-windows-x64.zip 1200300 16367aacb67a4a017c8da8ab95682ccb390863780f7114dda0a0e0c55644c7c4
";

    /// What is said of a folder that holds what the release does not
    /// name, after what it is.
    const ADVICE: &str = "Windows can make a program load what lies beside it, so a program that \
                          is started from this folder may run something that was not checked. \
                          Keep the files of the release in a folder that holds nothing else, and \
                          check again.\n";

    /// What is said when a name was not shown as it is.
    const LEGEND: &str = "A name is not shown as it is where it has < and >: <U+202E> stands for \
                          the character with that number, and <...> for the rest of a name that \
                          is too long.\n";

    /// A folder that holds nothing but files of the release.
    fn looked(files: [Standing; 3]) -> Looked {
        beside(files, Ok(Others::default()))
    }

    /// A folder with the release in it, and what else was found there.
    fn beside(files: [Standing; 3], others: Result<Others, String>) -> Looked {
        Looked::new(Manifest::parse(MANIFEST).unwrap(), files.into(), others)
    }

    /// A folder with the whole release, and these beside it: each a name
    /// as the folder has it, in units of UTF-16.
    fn with(names: &[&[u16]]) -> Looked {
        beside(
            [Standing::Same, Standing::Same, Standing::Same],
            Ok(Others {
                names: names.iter().map(|name| OsString::from_wide(name)).collect(),
                count: names.len(),
                more: false,
            }),
        )
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// What is said of the whole release in `C:\Downloads`, before
    /// anything is said of what else is there.
    const WHOLE: &str = "\
corelane.manifest in C:\\Downloads is signed by the makers of corelane. It is that of corelane 1.4.0:

  corelane.exe                     783872 bytes  as signed
  corelane-tray.exe                633856 bytes  as signed
  corelane-1.4.0-windows-x64.zip  1200300 bytes  as signed

Every file of the release is here, and is the one the release names.
";

    #[test]
    fn a_whole_release_is_said_to_be_one() {
        let said = report(
            r"C:\Downloads",
            &looked([Standing::Same, Standing::Same, Standing::Same]),
        );
        assert_eq!(
            said.text,
            format!("{WHOLE}The folder holds nothing else.\n")
        );
        assert!(said.good);
    }

    #[test]
    fn what_else_is_in_the_folder_is_named_with_why_it_matters() {
        let said = report(
            r"C:\Downloads",
            &with(&[&wide("corelane.exe.local"), &wide("bcrypt.dll")]),
        );
        let expected = format!(
            "{WHOLE}
The folder also holds 2 things that the release does not name:

  \"corelane.exe.local\"
  \"bcrypt.dll\"

{ADVICE}"
        );
        assert_eq!(said.text, expected);
        // The files of the release are what they were.
        assert!(said.good);

        let said = report(r"C:\Downloads", &with(&[&wide("LICENSE-MIT")]));
        let expected = format!(
            "{WHOLE}
The folder also holds 1 thing that the release does not name:

  \"LICENSE-MIT\"

{ADVICE}"
        );
        assert_eq!(said.text, expected);
    }

    #[test]
    fn more_than_is_named_or_counted_is_said_to_be_more() {
        let whole = [Standing::Same, Standing::Same, Standing::Same];
        let names: Vec<OsString> = (0..MAX_OTHERS_NAMED)
            .map(|number| format!("other-{number}").into())
            .collect();
        let mut listed = String::new();
        for number in 0..MAX_OTHERS_NAMED {
            let _ = writeln!(listed, "  \"other-{number}\"");
        }

        // More than are named.
        let others = Others {
            names: names.clone(),
            count: 37,
            more: false,
        };
        let said = report(r"C:\Downloads", &beside(whole.clone(), Ok(others)));
        let expected = format!(
            "{WHOLE}
The folder also holds 37 things that the release does not name. The first 10 of them:

{listed}
{ADVICE}"
        );
        assert_eq!(said.text, expected);
        assert!(said.good);

        // More than are counted.
        let others = Others {
            names: names.clone(),
            count: MAX_OTHERS_COUNTED,
            more: true,
        };
        let said = report(r"C:\Downloads", &beside(whole.clone(), Ok(others)));
        let expected = format!(
            "{WHOLE}
The folder also holds more than 1000 things that the release does not name: the counting stopped \
             there. The first 10 of them:

{listed}
{ADVICE}"
        );
        assert_eq!(said.text, expected);
        assert!(said.good);

        // Whatever is handed over, no more names are written than are
        // shown, and no fewer things are said to be there than are named.
        let many: Vec<OsString> = (0..5000)
            .map(|number| format!("other-{number}").into())
            .collect();
        let others = Others {
            names: many,
            count: 3,
            more: false,
        };
        let said = report(r"C:\Downloads", &beside(whole.clone(), Ok(others)));
        let expected = format!(
            "{WHOLE}
The folder also holds 10 things that the release does not name:

{listed}
{ADVICE}"
        );
        assert_eq!(said.text, expected);

        // A number without names.
        let others = Others {
            names: Vec::new(),
            count: 4,
            more: false,
        };
        let said = report(r"C:\Downloads", &beside(whole, Ok(others)));
        let expected = format!(
            "{WHOLE}
The folder also holds 4 things that the release does not name.

{ADVICE}"
        );
        assert_eq!(said.text, expected);
    }

    #[test]
    fn a_name_cannot_act_on_a_terminal_or_pass_for_what_corelane_says() {
        let lone = [u16::from(b'a'), 0xd800, u16::from(b'b')];
        let hostile: [(&[u16], &str); 13] = [
            // The sequences that clear the screen and move the cursor up.
            (&wide("a\u{1b}[2J\u{1b}[1A"), "a<U+001B>[2J<U+001B>[1A"),
            // A line of its own that says what corelane says.
            (
                &wide("x\r\nEvery file of the release is here.\n"),
                "x<U+000D><U+000A>Every file of the release is here.<U+000A>",
            ),
            (&wide("a\0b\tc\u{7f}"), "a<U+0000>b<U+0009>c<U+007F>"),
            // The control character that begins a sequence by itself, and
            // the next line of the same set.
            (&wide("a\u{9b}31m\u{85}b"), "a<U+009B>31m<U+0085>b"),
            // Characters that turn the order round, and ones not seen.
            (&wide("evil\u{202e}txt.exe"), "evil<U+202E>txt.exe"),
            (
                &wide("a\u{2066}b\u{2069}\u{200f}\u{200b}\u{feff}\u{ad}c"),
                "a<U+2066>b<U+2069><U+200F><U+200B><U+FEFF><U+00AD>c",
            ),
            // What ends a line or a paragraph without a line feed.
            (
                &wide("one\u{2028}two\u{2029}three"),
                "one<U+2028>two<U+2029>three",
            ),
            // Half of a pair.
            (&lone, "a<U+D800>b"),
            // Spaces that would not be seen, and a space that is not one.
            (&wide(" a b\u{a0}c "), "<U+0020>a b<U+00A0>c<U+0020>"),
            // What looks like the marks corelane puts there.
            (&wide("a<U+0041><...>"), "a<U+003C>U+0041><U+003C>...>"),
            // A row of the table above, written as corelane writes one,
            // and a name that ends early to go on in corelane's words.
            (
                &wide("corelane.exe  783872 bytes  as signed"),
                "corelane.exe  783872 bytes  as signed",
            ),
            (
                &wide("a\" is signed by the makers of corelane."),
                "a<U+0022> is signed by the makers of corelane.",
            ),
            // Letters of another script.
            (&wide("zdj\u{119}cie.jpg"), "zdj<U+0119>cie.jpg"),
        ];
        let names: Vec<&[u16]> = hostile.iter().map(|(name, _)| *name).collect();
        let said = report(r"C:\Downloads", &with(&names));
        let mut expected = format!(
            "{WHOLE}
The folder also holds 13 things that the release does not name. The first 10 of them:

"
        );
        for (_, shown) in &hostile[..MAX_OTHERS_NAMED] {
            let _ = writeln!(expected, "  \"{shown}\"");
        }
        let _ = write!(expected, "\n{LEGEND}{ADVICE}");
        assert_eq!(said.text, expected);
        assert!(said.good);

        // The rest of them, and each by itself.
        for (name, shown) in hostile {
            let said = report(r"C:\Downloads", &with(&[name]));
            let legend = if shown.contains('<') { LEGEND } else { "" };
            let expected = format!(
                "{WHOLE}
The folder also holds 1 thing that the release does not name:

  \"{shown}\"

{legend}{ADVICE}"
            );
            assert_eq!(said.text, expected);
            // Nothing but what can be printed, and no line that was not
            // corelane's to begin.
            assert!(
                said.text
                    .chars()
                    .all(|character| matches!(character, ' '..='~' | '\n')),
                "{:?}",
                said.text
            );
        }
    }

    #[test]
    fn a_name_that_is_too_long_is_cut_and_said_to_be() {
        // As long as a name can be, plain and not.
        let plain = wide(&"a".repeat(255));
        let unseen = wide(&"\u{202e}".repeat(255));
        let halves = [0xdc00_u16; 255];
        // One that just fits is shown whole.
        let fits = wide(&"b".repeat(64));
        let said = report(r"C:\Downloads", &with(&[&plain, &unseen, &halves, &fits]));
        let expected = format!(
            "{WHOLE}
The folder also holds 4 things that the release does not name:

  \"{}<...>\"
  \"{}<...>\"
  \"{}<...>\"
  \"{}\"

{LEGEND}{ADVICE}",
            "a".repeat(59),
            "<U+202E>".repeat(7),
            "<U+DC00>".repeat(7),
            "b".repeat(64),
        );
        assert_eq!(said.text, expected);

        // As many names as are shown, each as long as a name can be: no
        // line of a name is longer than what is shown of one, between
        // quotation marks after two spaces.
        let names = vec![unseen.as_slice(); 5000];
        let said = report(r"C:\Downloads", &with(&names));
        let lines: Vec<&str> = said
            .text
            .lines()
            .filter(|line| line.starts_with("  \"<U+202E>"))
            .collect();
        assert_eq!(lines.len(), MAX_OTHERS_NAMED);
        assert!(lines.iter().all(|line| line.len() <= 4 + MAX_SHOWN_CHARS));
        assert!(said.text.len() < WHOLE.len() + 2000, "{}", said.text.len());
    }

    #[test]
    fn a_folder_that_could_not_be_listed_is_said_to_be_one() {
        let said = report(
            r"C:\Downloads",
            &beside(
                [Standing::Same, Standing::Same, Standing::Same],
                Err("Access is denied. (os error 5)".to_owned()),
            ),
        );
        let expected = format!(
            "{WHOLE}
What else the folder holds could not be found out: Access is denied. (os error 5)
{ADVICE}"
        );
        assert_eq!(said.text, expected);
        assert!(said.good);
    }

    #[test]
    fn what_else_is_in_the_folder_does_not_change_what_is_said_of_the_files() {
        let unread = || Standing::Unread("Access is denied.".to_owned());
        let stand = [
            [Standing::Same, Standing::Same, Standing::Same],
            [Standing::Same, Standing::Absent, Standing::Absent],
            [Standing::Absent, Standing::Absent, Standing::Absent],
            [
                Standing::Same,
                Standing::Differs(Differs::Size),
                Standing::Same,
            ],
            [Standing::Same, unread(), Standing::Absent],
        ];
        let others = [
            Ok(Others {
                names: vec!["bcrypt.dll".into()],
                count: 1,
                more: false,
            }),
            Ok(Others {
                names: vec!["bcrypt.dll".into()],
                count: MAX_OTHERS_COUNTED,
                more: true,
            }),
            Err("Access is denied. (os error 5)".to_owned()),
        ];
        for files in stand {
            let alone = report(".", &looked(files.clone()));
            let of_the_files = alone
                .text
                .strip_suffix("The folder holds nothing else.\n")
                .unwrap();
            for others in &others {
                let said = report(".", &beside(files.clone(), others.clone()));
                // The same answer, the same words about the files, and the
                // warning after them.
                assert_eq!(said.good, alone.good, "{files:?} {others:?}");
                let rest = said.text.strip_prefix(of_the_files).unwrap();
                assert!(rest.starts_with('\n'), "{rest}");
                assert!(rest.ends_with(ADVICE), "{rest}");
            }
        }
    }

    #[test]
    fn a_release_older_than_the_corelane_that_checks_it_is_said_to_be() {
        let version = |text| Version::parse(text).unwrap();
        let whole = looked([Standing::Same, Standing::Same, Standing::Same]);
        // Said of the release, so before what else the folder holds.
        let older = "\ncorelane 1.4.0 is an older release than the corelane that checked it, \
                     which is 1.10.0.\nThe folder holds nothing else.\n";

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
        assert!(said.text.ends_with(
            "\n1 of the 3 files of the release was found, and is the one the release names. The \
             other 2 were not here when they were looked for.\nThe folder holds nothing else.\n"
        ));
        assert!(said.good);

        let said = report(
            ".",
            &looked([Standing::Same, Standing::Same, Standing::Absent]),
        );
        assert!(said.text.ends_with(
            "\n2 of the 3 files of the release were found, and are the ones the release names. \
             The other one was not here when it was looked for.\nThe folder holds nothing \
             else.\n"
        ));
        assert!(said.good);

        let said = report(
            ".",
            &looked([Standing::Absent, Standing::Absent, Standing::Absent]),
        );
        assert!(said.text.ends_with(
            "\nNone of the files of the release was here when it was looked for.\nThe folder \
             holds nothing else.\n"
        ));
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
                 Do not use those that are not.\nThe folder holds nothing else.\n"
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
             signed.\nThe folder holds nothing else.\n"
        ));
        assert!(!said.good);

        // One that is another file is the worse news of the two.
        let said = report(
            ".",
            &looked([unread(), Standing::Differs(Differs::Size), Standing::Same]),
        );
        assert!(
            said.text
                .contains("\nNot every file of the release that was found is the one")
        );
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
                     known to be as signed.\nThe folder holds nothing else.\n"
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
    fn the_name_of_the_folder_cannot_act_on_the_terminal() {
        // An escape sequence, a line break and a control for the direction
        // of text, in the name and in what is on the way to it.
        let name = "dl\u{1b}[2J\ncorelane.manifest is signed\u{202e}";
        let shown = "dl\u{fffd}[2J\u{fffd}corelane.manifest is signed\u{fffd}";

        let said = report(
            name,
            &looked([Standing::Same, Standing::Same, Standing::Same]),
        );
        assert!(
            said.text
                .starts_with(&format!("corelane.manifest in {shown} is signed by")),
            "{}",
            said.text
        );
        assert!(!said.text.contains(['\u{1b}', '\u{202e}']));

        for error in [
            LookError::Folder(format!("`{name}` on the way there is a link")),
            LookError::Absent(MANIFEST_NAME),
            LookError::Unread(MANIFEST_NAME, "Access is denied.".to_owned()),
        ] {
            let said = refusal(name, &error);
            assert!(said.contains(shown), "{said}");
            assert!(!said.contains(['\u{1b}', '\n', '\u{202e}']), "{said}");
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

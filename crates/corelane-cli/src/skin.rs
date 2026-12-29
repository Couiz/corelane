//! The `corelane skin` commands.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use corelane_core::config;
use corelane_core::skin::files::{self, Choice};
use corelane_core::skin::{Look, MAX_BYTES, MAX_NAME_CHARS};
use corelane_core::text;

use crate::init;

/// What is to be done about skins.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Skin {
    /// Make a skin.
    New {
        name: Option<String>,
        from: Option<String>,
    },
    /// Say what is wrong with one skin, or with all of the person's own.
    Check { skin: Option<OsString> },
    /// Say where the skins are.
    Folder,
}

/// Parses the arguments that follow `skin`: `None` is a request for help,
/// and an error the argument that was not understood.
pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Option<Skin>, OsString> {
    let mut args = args.into_iter();
    let Some(command) = args.next() else {
        return Ok(None);
    };
    let rest: Vec<OsString> = args.collect();
    let help = |arg: &OsString| arg == "-h" || arg == "--help";
    if help(&command) || rest.iter().any(help) {
        return Ok(None);
    }
    let mut rest = rest.into_iter();
    let skin = match command.to_str() {
        Some("new") => {
            let (mut name, mut from) = (None, None);
            while let Some(arg) = rest.next() {
                let text = arg.to_str().ok_or_else(|| arg.clone())?;
                if text == "--from" && from.is_none() {
                    let skin = rest.next().ok_or(arg)?;
                    from = Some(skin.into_string()?);
                } else if name.is_none() && !text.starts_with('-') {
                    name = Some(text.to_owned());
                } else {
                    return Err(arg);
                }
            }
            Skin::New { name, from }
        }
        Some("check") => Skin::Check {
            skin: match rest.next() {
                Some(arg) if arg.to_string_lossy().starts_with('-') => return Err(arg),
                skin => skin,
            },
        },
        Some("folder") => Skin::Folder,
        _ => return Err(command),
    };
    match rest.next() {
        None => Ok(Some(skin)),
        Some(arg) => Err(arg),
    }
}

/// Says why a skin cannot have this name.
fn misnamed(name: &str) -> String {
    format!(
        "a skin cannot be called \"{name}\": its name is that of a file, has at most \
         {MAX_NAME_CHARS} characters, and is not one of a skin that comes with corelane nor one \
         that Windows keeps for itself, such as NUL"
    )
}

/// Makes a skin in the folder and returns its file.
pub(crate) fn create(
    folder: &Path,
    name: Option<String>,
    from: Option<&str>,
) -> Result<PathBuf, String> {
    let from = match from {
        Some(id) => Choice::from_id(id).ok_or_else(|| format!("there is no skin called {id}"))?,
        None => Choice::default(),
    };
    let name = match name {
        Some(name) if files::is_name(&name) => name,
        Some(name) => {
            return Err(misnamed(&name));
        }
        None => files::free_name(folder),
    };
    let text = files::copy_of(folder, &from)?;
    let path = files::path(folder, &name);
    init::create(&path, &text)?;
    Ok(path)
}

/// Makes the folder if it is not there.
pub(crate) fn make_folder(folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder)
        .map_err(|error| format!("cannot create {}: {error}", folder.display()))
}

/// What came of looking at skins.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Checked {
    /// What is said of those that can be used.
    pub(crate) good: String,
    /// What is wrong with the others.
    pub(crate) bad: String,
}

/// Looks at one skin, or at all in the folder. A skin that is named by a
/// path or with the ending of a file is that file, wherever it is.
pub(crate) fn check(folder: &Path, skin: Option<OsString>) -> Result<Checked, String> {
    let mut checked = Checked::default();
    let Some(skin) = skin else {
        let failed = |error| format!("cannot list {}: {error}", folder.display());
        let names = files::list(folder).map_err(failed)?;
        for file in files::misnamed(folder).map_err(failed)? {
            let name = files::stem(&file).unwrap_or(&file);
            let _ = writeln!(checked.bad, "{file} is not in the menu: {}", misnamed(name));
        }
        if names.is_empty() && checked.bad.is_empty() {
            checked.good = format!("There are no skins in {}\n", folder.display());
        }
        for name in names {
            checked.add(&name, files::read(folder, &name));
        }
        return Ok(checked);
    };
    let name = skin.to_string_lossy().into_owned();
    let look = match Choice::from_id(&name) {
        Some(Choice::BuiltIn(skin)) => Ok(*skin.look()),
        Some(Choice::Own(name)) if files::stem(&name).is_none() => files::read(folder, &name),
        _ => read(Path::new(&skin)),
    };
    checked.add(&name, look);
    Ok(checked)
}

/// Reads a file that was named by whoever runs this.
fn read(file: &Path) -> Result<Look, Vec<String>> {
    let text = config::read_up_to(file, MAX_BYTES)
        .map_err(|error| vec![text::unreadable(file, &error)])?;
    files::parse(&file.display().to_string(), &text)
}

impl Checked {
    fn add(&mut self, name: &str, look: Result<Look, Vec<String>>) {
        match look {
            Ok(look) => {
                let _ = writeln!(self.good, "{name} can be used.");
                for warning in look.hard_to_read() {
                    let _ = writeln!(self.good, "  {warning}");
                }
            }
            Err(why) => {
                for line in why {
                    let _ = writeln!(self.bad, "{line}");
                }
            }
        }
    }
}

/// What is said once a new skin is there.
pub(crate) fn created(path: &Path) -> String {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let listed = path.parent().map(files::list_for_menu);
    let mut said = format!(
        "Created {}\n\
         Change it in an editor. To see it, right-click corelane's icon and choose Skin, {name}.\n",
        path.display()
    );
    if let Some(Ok(listed)) = listed
        && !listed.iter().any(|other| *other == name)
    {
        let _ = writeln!(
            said,
            "The menu has room for {} skins, by name, and this one is not among them. Rename or \
             move some to see it there.",
            files::MENU_FILES
        );
    }
    said
}

#[cfg(test)]
mod tests {
    use corelane_core::skin::BuiltIn;
    use corelane_test_support::TempDir;

    use super::*;

    fn parsed(args: &[&str]) -> Result<Option<Skin>, OsString> {
        parse(args.iter().map(OsString::from))
    }

    fn new(name: Option<&str>, from: Option<&str>) -> Skin {
        Skin::New {
            name: name.map(Into::into),
            from: from.map(Into::into),
        }
    }

    #[test]
    fn arguments_are_understood_or_named() {
        assert_eq!(parsed(&[]), Ok(None));
        assert_eq!(parsed(&["--help"]), Ok(None));
        assert_eq!(parsed(&["new", "a", "-h"]), Ok(None));
        assert_eq!(parsed(&["new"]), Ok(Some(new(None, None))));
        assert_eq!(
            parsed(&["new", "my own"]),
            Ok(Some(new(Some("my own"), None)))
        );
        let both = Ok(Some(new(Some("a"), Some("classic"))));
        assert_eq!(parsed(&["new", "a", "--from", "classic"]), both);
        assert_eq!(parsed(&["new", "--from", "classic", "a"]), both);
        assert_eq!(parsed(&["folder"]), Ok(Some(Skin::Folder)));
        assert_eq!(parsed(&["check"]), Ok(Some(Skin::Check { skin: None })));
        assert_eq!(
            parsed(&["check", "a.toml"]),
            Ok(Some(Skin::Check {
                skin: Some("a.toml".into())
            }))
        );
        for (args, wrong) in [
            (&["paint"][..], "paint"),
            (&["new", "a", "b"], "b"),
            (&["new", "--from"], "--from"),
            (&["new", "--from", "a", "--from", "b"], "--from"),
            (&["new", "--big"], "--big"),
            (&["check", "--all"], "--all"),
            (&["check", "a", "b"], "b"),
            (&["folder", "a"], "a"),
        ] {
            assert_eq!(parsed(args), Err(wrong.into()), "{args:?}");
        }
    }

    #[test]
    fn a_new_skin_is_a_copy_under_a_name_of_its_own() {
        let folder = TempDir::new("skins");
        let skins = folder.path().join("corelane").join("skins");
        let first = create(&skins, None, None).unwrap();
        assert_eq!(first, skins.join("My skin.toml"));
        let second = create(&skins, None, Some("Classic")).unwrap();
        assert_eq!(second, skins.join("My skin 2.toml"));
        let look = |name| files::read(&skins, name);
        assert_eq!(look("My skin"), Ok(*BuiltIn::Corelane.look()));
        assert_eq!(look("My skin 2"), Ok(*BuiltIn::Classic.look()));
        let third = create(&skins, Some("Mine".into()), Some("My skin 2")).unwrap();
        assert_eq!(fs::read(third).unwrap(), fs::read(second).unwrap());

        let why = |name: &str, from| create(&skins, Some(name.into()), from).unwrap_err();
        assert!(why("Mine", None).contains("is there already"));
        assert!(why("..\\x", None).contains("cannot be called"));
        assert!(why("Classic", None).contains("cannot be called"));
        assert!(why("nul", None).contains("cannot be called"));
        assert!(why("x", Some("nothing")).contains("no skin called nothing"));
        assert!(why("x", Some("../x")).contains("no skin called ../x"));
        assert!(created(&first).ends_with("choose Skin, My skin.\n"));
        for i in 0..files::MENU_FILES {
            fs::write(skins.join(format!("a{i}.toml")), "").unwrap();
        }
        assert!(created(&first).contains("is not among them"));
    }

    #[test]
    fn a_check_says_what_is_wrong_and_what_is_hard_to_read() {
        let folder = TempDir::new("skins-check");
        let nothing = check(folder.path(), None).unwrap();
        assert!(nothing.good.starts_with("There are no skins in "));

        let text = "[colors]\ntext = \"#111\"";
        fs::write(folder.path().join("dark.toml"), text).unwrap();
        fs::write(folder.path().join("wrong.toml"), "[colors]\ntxt = 1").unwrap();
        let all = check(folder.path(), None).unwrap();
        assert!(
            all.good
                .starts_with("dark can be used.\n  text on screen is hard to read")
        );
        assert!(
            all.bad
                .starts_with("wrong, line 2: there is no `txt` in [colors]")
        );

        // Nor is one that the menu passes over.
        let file = folder.path().join("classic.toml");
        fs::write(&file, "").unwrap();
        let bad = check(folder.path(), None).unwrap().bad;
        assert!(bad.starts_with("classic.toml is not in the menu: a skin cannot be called"));
        fs::remove_file(file).unwrap();

        // However many there are, none is passed over.
        for i in 0..60 {
            fs::write(folder.path().join(format!("a{i}.toml")), "").unwrap();
        }
        let many = check(folder.path(), None).unwrap();
        assert_eq!(many.good.matches("can be used").count(), 61);
        assert_eq!(many.bad, all.bad);

        let one = |skin: OsString| check(folder.path(), Some(skin)).unwrap();
        assert_eq!(one("dark".into()).good, all.good);
        assert_eq!(one("wrong".into()).bad, all.bad);
        assert_eq!(one("corelane".into()).good, "corelane can be used.\n");
        assert_eq!(one("other".into()).bad, "there is no skin called other\n");
        // No larger than one the tray would read, whichever way it is named.
        let large = folder.path().join("large.toml");
        fs::write(&large, vec![b'#'; MAX_BYTES + 1]).unwrap();
        for bad in [one("large".into()).bad, one(large.into()).bad] {
            assert!(bad.contains("is larger than 64 KiB"), "{bad}");
        }
        // By its path, from anywhere.
        let file = folder.path().join("wrong.toml");
        let bad = one(file.clone().into()).bad;
        assert!(
            bad.starts_with(&format!("{}, line 2: ", file.display())),
            "{bad}"
        );
        assert!(
            one("no-such-file.toml".into())
                .bad
                .contains("there is no such file")
        );
    }
}

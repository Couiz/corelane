//! Skins of a person's own: one file each, in a folder of theirs.
//!
//! What the file is called is what the skin is called. Nothing in it has
//! to agree with that, so a file can be renamed, copied and passed on.
//!
//! The folder is its owner's, and so is whatever they or their programs put
//! there. The tray reads it with administrator rights, so a file is read
//! the way the configuration is: see [`crate::config::read_own`]. It never
//! writes there. `corelane skin` does, without those rights.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{BuiltIn, Look, MAX_NAME_CHARS};
use crate::config::{ReadError, read_own};
use crate::text;

/// Most skins of a person's own that are listed.
const MAX_FILES: usize = 40;

/// Most entries of the folder that are looked at.
const MAX_ENTRIES: usize = 1000;

const EXTENSION: &str = "toml";

/// Which skin is in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// One that comes with corelane.
    BuiltIn(BuiltIn),
    /// One of the person's own, by its name.
    Own(String),
}

impl Default for Choice {
    fn default() -> Self {
        Self::BuiltIn(BuiltIn::default())
    }
}

impl Choice {
    /// The skin of that name, or nothing if no skin can have it. Whether
    /// there is a file for it shows when it is read.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        if let Some(skin) = BuiltIn::from_id(id) {
            return Some(Self::BuiltIn(skin));
        }
        is_name(id).then(|| Self::Own(id.to_owned()))
    }

    /// The name in files and on the command line.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::BuiltIn(skin) => skin.id(),
            Self::Own(name) => name,
        }
    }

    /// The name in the menu.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::BuiltIn(skin) => skin.name(),
            Self::Own(name) => name,
        }
    }
}

/// Whether a skin of somebody's own can be called this: it is the name of a
/// file in the folder and nowhere else, can be shown in a menu and passed
/// to a program, and is not the name of a skin that comes with corelane.
#[must_use]
pub fn is_name(name: &str) -> bool {
    (1..=MAX_NAME_CHARS).contains(&name.chars().count())
        && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && !name.starts_with([' ', '.', '-'])
        && !name.ends_with([' ', '.'])
        && text::plain(name) == name
        && BuiltIn::from_id(name).is_none()
}

/// The file of a skin, whose name [`is_name`] has agreed to.
#[must_use]
pub fn path(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.{EXTENSION}"))
}

/// The name of the skin in a file that is called this, if it ends like one.
#[must_use]
pub fn stem(file: &str) -> Option<&str> {
    let (name, ending) = file.rsplit_once('.')?;
    ending.eq_ignore_ascii_case(EXTENSION).then_some(name)
}

/// The names of the skins in the folder, in the order of the menu. There
/// are none if there is no folder.
///
/// Only names are looked at, and not whether they are skins.
///
/// # Errors
///
/// Returns the error of a folder that is there and cannot be listed.
pub fn list(folder: &Path) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut names: Vec<String> = entries
        .take(MAX_ENTRIES)
        .filter_map(|entry| {
            let file = entry.ok()?.file_name().into_string().ok()?;
            let name = stem(&file).filter(|name| is_name(name))?;
            Some(name.to_owned())
        })
        .collect();
    names.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
    names.truncate(MAX_FILES);
    Ok(names)
}

/// Reads a skin from the folder, or says in a few lines what is wrong with
/// it.
///
/// # Errors
///
/// Returns the lines. There is always at least one.
pub fn read(folder: &Path, name: &str) -> Result<Look, Vec<String>> {
    parse(name, &read_text(folder, name).map_err(|why| vec![why])?)
}

/// Reads the text of a skin that goes by this name, or says in a few lines
/// what is wrong with it.
///
/// # Errors
///
/// Returns the lines. There is always at least one.
pub fn parse(name: &str, text: &str) -> Result<Look, Vec<String>> {
    Look::parse(text).map_err(|found| {
        let line = |error: &super::SkinError| format!("{name}, {error}");
        found.iter().map(line).collect()
    })
}

fn read_text(folder: &Path, name: &str) -> Result<String, String> {
    read_own(&path(folder, name)).map_err(|error| match error {
        ReadError::NotFound => format!("there is no skin called {name}"),
        // Without the folder, which says nothing and takes up the room.
        other => text::unreadable(Path::new(name), &other),
    })
}

/// A name for a new skin that none of these has.
#[must_use]
pub fn free_name(taken: &[String]) -> String {
    const FIRST: &str = "My skin";
    let taken: Vec<_> = taken.iter().map(|name| name.to_lowercase()).collect();
    let names = (2..).map(|number| format!("{FIRST} {number}"));
    std::iter::once(FIRST.to_owned())
        .chain(names)
        .find(|name| !taken.contains(&name.to_lowercase()))
        .unwrap_or_default()
}

/// The text of a new skin that looks like another one.
///
/// # Errors
///
/// Says what is wrong with a skin of the person's own that cannot be used.
pub fn copy_of(folder: &Path, from: &Choice) -> Result<String, String> {
    match from {
        Choice::BuiltIn(skin) => Ok(starter(*skin)),
        Choice::Own(name) => {
            let text = read_text(folder, name)?;
            parse(name, &text).map_err(|why| why.join("\n"))?;
            Ok(text)
        }
    }
}

/// The file of a skin that comes with corelane, as one to change.
fn starter(skin: BuiltIn) -> String {
    let text = skin.text().replace("\r\n", "\n");
    // Its first lines say what it is, which the copy will not be for long.
    let rest = text.split_once("\n\n").map_or("", |(_, rest)| rest);
    format!(
        "\
# A skin for corelane. Change a colour and save the file: an open core map
# shows it within a second.
#
# You can delete whatever you do not want to change. It comes from the skin
# that is named here, \"corelane\" or \"classic\".
#
# See what is wrong with it, or hard to read:  corelane skin check
# Every setting is described in docs/skins.md of the project.

base = \"{}\"

{rest}",
        skin.id()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn a_name_is_a_file_in_the_folder_and_nowhere_else() {
        let longest = "x".repeat(MAX_NAME_CHARS);
        for good in [
            "Ember",
            "my skin 2",
            "Zażółć (v2.0)",
            "Tom's & co",
            &longest,
        ] {
            assert!(is_name(good), "{good}");
            assert_eq!(Choice::from_id(good), Some(Choice::Own(good.into())));
        }
        let long = "x".repeat(MAX_NAME_CHARS + 1);
        for bad in [
            "",
            " ",
            "..",
            ".hidden",
            "a.",
            "a ",
            " a",
            "--from",
            "a/b",
            r"a\b",
            r"..\a",
            "c:a",
            "a*",
            "a?",
            "a\"b",
            "a\nb",
            "a\u{202e}b",
            "<a>",
            "a|b",
            &long,
        ] {
            assert!(!is_name(bad), "{bad}");
            assert_eq!(Choice::from_id(bad), None);
        }
        for skin in BuiltIn::ALL {
            let id = skin.id().to_uppercase();
            assert!(!is_name(&id));
            assert_eq!(Choice::from_id(&id), Some(Choice::BuiltIn(skin)));
            assert_eq!(Choice::BuiltIn(skin).id(), skin.id());
        }
    }

    #[test]
    fn the_folder_is_listed_by_name() {
        let folder = TempDir::new("skins-list");
        let folder = folder.path();
        assert_eq!(list(&folder.join("missing")).unwrap(), Vec::<String>::new());
        for file in [
            "b.toml",
            "A.toml",
            "c.TOML",
            "classic.toml",
            "d.txt",
            "toml",
            ".toml",
            "x.toml.bak",
        ] {
            fs::write(folder.join(file), "").unwrap();
        }
        assert_eq!(list(folder).unwrap(), ["A", "b", "c"]);
        for i in 0..MAX_FILES + 5 {
            fs::write(path(folder, &format!("many {i:03}")), "").unwrap();
        }
        assert_eq!(list(folder).unwrap().len(), MAX_FILES);
    }

    #[test]
    fn a_skin_is_read_or_it_is_said_what_is_wrong() {
        let folder = TempDir::new("skins-read");
        let folder = folder.path();
        let put = |text: &[u8]| fs::write(path(folder, "Ember"), text).unwrap();
        assert_eq!(
            read(folder, "Ember"),
            Err(vec!["there is no skin called Ember".into()])
        );
        put(b"base = \"classic\"");
        assert_eq!(read(folder, "Ember"), Ok(*BuiltIn::Classic.look()));
        put(b"glow = 1\n[colors]\ntext = 5");
        assert_eq!(
            read(folder, "Ember"),
            Err(vec![
                "Ember, line 1: there is no `glow` at the top of the file".into(),
                "Ember, line 3: text: a colour is written like \"#22b3d4\"".into(),
            ])
        );
        put(b"\xff\xfe");
        assert_eq!(
            read(folder, "Ember"),
            Err(vec!["Ember is not UTF-8 text; save it as UTF-8".into()])
        );
    }

    #[test]
    fn a_new_name_is_one_that_nobody_has() {
        let free =
            |taken: &[&str]| free_name(&taken.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!(free(&[]), "My skin");
        assert_eq!(free(&["my SKIN", "Other"]), "My skin 2");
        assert_eq!(free(&["My skin", "My skin 2", "My skin 4"]), "My skin 3");
        assert!(is_name(&free(&[])));
    }

    #[test]
    fn a_copy_looks_like_what_it_was_made_from() {
        let folder = TempDir::new("skins-copy");
        let folder = folder.path();
        for skin in BuiltIn::ALL {
            let text = copy_of(folder, &Choice::BuiltIn(skin)).unwrap();
            assert_eq!(Look::parse(&text), Ok(*skin.look()));
            // The two lines on top of the original are gone.
            assert!(text.starts_with("# A skin for corelane."));
            assert!(text.contains(&format!("\nbase = \"{}\"\n", skin.id())));
            assert_eq!(text.matches("docs/skins.md").count(), 1);
        }
        let own = Choice::Own("Ember".into());
        assert!(
            copy_of(folder, &own)
                .unwrap_err()
                .starts_with("there is no skin")
        );
        let text = "# mine\nbase = \"classic\"\n";
        fs::write(path(folder, "Ember"), text).unwrap();
        assert_eq!(copy_of(folder, &own).unwrap(), text);
        fs::write(path(folder, "Ember"), "base = 1\nx = 2").unwrap();
        assert_eq!(copy_of(folder, &own).unwrap_err().lines().count(), 2);
    }
}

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

use super::{BuiltIn, Look, MAX_BYTES, MAX_NAME_CHARS};
use crate::config::{ReadError, read_own_up_to};
use crate::text;

/// Most skins of a person's own in the menu, besides the one in use.
pub const MENU_FILES: usize = 40;

/// Most entries of the folder that are looked at for the menu.
const MENU_ENTRIES: usize = 1000;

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
        && !name.starts_with(['.', '-'])
        && !name.ends_with('.')
        && name.trim() == name
        && text::plain(name) == name
        && !is_device(name)
        && BuiltIn::from_id(name).is_none()
}

/// Whether Windows has a device of this name, and so no file, whatever
/// ending it is given.
fn is_device(name: &str) -> bool {
    let first = name.split('.').next().unwrap_or_default();
    let first = first.trim_end().to_ascii_uppercase();
    if let Some(port) = first
        .strip_prefix("COM")
        .or_else(|| first.strip_prefix("LPT"))
    {
        let mut number = port.chars();
        // Windows takes the raised figures for figures.
        let is_number = |c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³');
        return number.next().is_some_and(is_number) && number.next().is_none();
    }
    matches!(
        &*first,
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    )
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

/// The names of all skins in the folder, in the order of the menu. There
/// are none if there is no folder.
///
/// Only names are looked at, and not whether they are skins.
///
/// # Errors
///
/// Returns the error of a folder that is there and cannot be listed.
pub fn list(folder: &Path) -> io::Result<Vec<String>> {
    names(folder, usize::MAX)
}

/// The names of the skins in the folder that the menu has room for: the first
/// ones of those that were looked at, which in a very full folder is not all.
///
/// # Errors
///
/// As for [`list`].
pub fn list_for_menu(folder: &Path) -> io::Result<Vec<String>> {
    let mut names = names(folder, MENU_ENTRIES)?;
    names.truncate(MENU_FILES);
    Ok(names)
}

/// Puts a skin among the names of a list, if it is not there.
pub fn add(names: &mut Vec<String>, name: String) {
    if !names.contains(&name) {
        names.push(name);
        sort(names);
    }
}

fn sort(names: &mut [String]) {
    names.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
}

fn names(folder: &Path, most: usize) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut names: Vec<String> = entries
        .take(most)
        .filter_map(|entry| {
            let file = entry.ok()?.file_name().into_string().ok()?;
            let name = stem(&file).filter(|name| is_name(name))?;
            Some(name.to_owned())
        })
        .collect();
    sort(&mut names);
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
    read_own_up_to(&path(folder, name), MAX_BYTES).map_err(|error| match error {
        ReadError::NotFound => format!("there is no skin called {name}"),
        // Without the folder, which says nothing and takes up the room.
        other => text::unreadable(Path::new(name), &other),
    })
}

/// A name for a new skin that none in the folder has.
#[must_use]
pub fn free_name(folder: &Path) -> String {
    const FIRST: &str = "My skin";
    let names = (2..).map(|number| format!("{FIRST} {number}"));
    std::iter::once(FIRST.to_owned())
        .chain(names)
        // Whatever is there, be it a link to nowhere, has the name.
        .find(|name| fs::symlink_metadata(path(folder, name)).is_err())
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
            "Nulls",
            "com10",
            "Aux-2",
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
            "\u{a0}Classic",
            "NUL",
            "aux.mini",
            "lpt1",
            "COM¹",
            "con .x",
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
        for i in 0..MENU_FILES {
            fs::write(path(folder, &format!("many {i:03}")), "").unwrap();
        }
        assert_eq!(list(folder).unwrap().len(), MENU_FILES + 3);
        let mut menu = list_for_menu(folder).unwrap();
        assert_eq!(menu, list(folder).unwrap()[..MENU_FILES]);
        add(&mut menu, "b".into());
        assert_eq!(menu.len(), MENU_FILES);
        let last = format!("many {:03}", MENU_FILES - 1);
        add(&mut menu, last.clone());
        add(&mut menu, "Aa".into());
        assert_eq!(menu.len(), MENU_FILES + 2);
        assert_eq!((menu[1].as_str(), menu.last()), ("Aa", Some(&last)));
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
        // No more of it is read than a skin can be.
        put(&vec![0xff; 2 * MAX_BYTES]);
        assert_eq!(
            read(folder, "Ember"),
            Err(vec!["Ember is larger than 64 KiB".into()])
        );
    }

    #[test]
    fn a_new_name_is_one_that_nobody_has() {
        let folder = TempDir::new("skins-free");
        let folder = folder.path();
        assert_eq!(free_name(&folder.join("missing")), "My skin");
        for next in ["My skin", "My skin 2", "My skin 3"] {
            assert_eq!(free_name(folder), next);
            assert!(is_name(next));
            fs::write(path(folder, next), "").unwrap();
        }
        fs::remove_file(path(folder, "My skin 2")).unwrap();
        assert_eq!(free_name(folder), "My skin 2");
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

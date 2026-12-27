//! Which skin is in use.
//!
//! The choice is one word in the data directory, where nobody without
//! administrator rights can write. The configuration would be the wrong
//! place: it is in a folder where a program of the person could put a link
//! in the way of what the tray writes with those rights.

use std::cell::Cell;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;

use corelane_core::skin::{BuiltIn, Look};

use super::App;
use crate::model::SkinMenu;

/// Name of the file in the data directory.
const CHOICE: &str = "skin";

/// The skin in use.
pub(super) struct Skins {
    chosen: Cell<BuiltIn>,
}

impl Skins {
    /// The skin that was chosen last, or corelane's own.
    pub(super) fn remembered(data: &Path) -> Self {
        let mut text = String::new();
        let read = File::open(data.join(CHOICE)).and_then(|file| {
            // It is a word. Whatever is longer is something else.
            file.take(256).read_to_string(&mut text)
        });
        let chosen = read.ok().and_then(|_| BuiltIn::from_id(text.trim()));
        Self {
            chosen: Cell::new(chosen.unwrap_or_default()),
        }
    }

    fn remember(&self, data: &Path) -> io::Result<()> {
        fs::write(data.join(CHOICE), self.chosen.get().id())
    }

    /// What the icon and the core map look like.
    pub(super) fn look(&self) -> Look {
        *self.chosen.get().look()
    }

    /// What there is to choose from.
    pub(super) fn menu(&self) -> SkinMenu {
        SkinMenu {
            names: BuiltIn::ALL.map(|skin| skin.name().into()).into(),
            chosen: BuiltIn::ALL.iter().position(|s| *s == self.chosen.get()),
        }
    }
}

impl App {
    /// Puts on the skin at a place in the menu, and remembers it.
    pub(super) fn wear(&self, at: usize) {
        let Some(skin) = BuiltIn::ALL.get(at) else {
            return;
        };
        self.skins.chosen.set(*skin);
        if let Err(error) = self.skins.remember(self.shared.data.path()) {
            self.shared
                .say(&format!("the choice of a skin could not be kept: {error}"));
        }
        self.show();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_kept_and_anything_else_is_the_default() {
        let folder = std::env::temp_dir().join(format!("corelane-skin-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let skins = Skins::remembered(&folder);
        assert_eq!(skins.chosen.get(), BuiltIn::Corelane);
        skins.chosen.set(BuiltIn::Classic);
        skins.remember(&folder).unwrap();
        let again = Skins::remembered(&folder);
        assert_eq!(again.look(), *BuiltIn::Classic.look());
        assert_eq!(again.menu().chosen, Some(1));
        assert_eq!(again.menu().names, ["corelane", "Classic"]);
        for other in ["", "other", &"x".repeat(1000)] {
            fs::write(folder.join(CHOICE), other).unwrap();
            assert_eq!(Skins::remembered(&folder).chosen.get(), BuiltIn::Corelane);
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}

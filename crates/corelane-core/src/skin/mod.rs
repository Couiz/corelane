//! Skins: what the core map and the icon look like.
//!
//! A skin is a table of colours and a few switches, read from a small TOML
//! file. It has no pictures and no code, so there is nothing in it that
//! would have to be decoded with the administrator rights the tray has, and
//! nothing that costs anything once it is read.
//!
//! The skins that come with corelane are files of the same format. Anything
//! they can do, a file of somebody's own can do as well.

mod colour;
pub mod files;
mod parse;

use std::fmt;
use std::sync::OnceLock;

pub use colour::{Colour, contrast};

/// Longest name of a skin, which is that of its file, in characters.
pub const MAX_NAME_CHARS: usize = 40;

/// Most problems one reading of a file lists, besides a line that says how
/// many more there are.
pub const MAX_PROBLEMS: usize = 20;

/// Largest file of a skin that is read, in bytes.
pub const MAX_BYTES: usize = 64 * 1024;

/// Rows of a bar.
pub const ROWS: usize = 16;

/// Everything a skin decides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// `[colors]`.
    pub colours: Colours,
    /// `[bars]`.
    pub bars: Bars,
    /// `[light-taskbar]`.
    pub light: LightTaskbar,
    /// `[style]`.
    pub style: Style,
}

/// The colours of the core map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colours {
    /// A window at its edges and in the middle.
    pub window: [Colour; 2],
    /// Its edge in the light and in the shade.
    pub edge: [Colour; 2],
    /// Words on a window.
    pub title: Colour,
    /// Words that are switched off.
    pub muted: Colour,
    /// The stripes of a title bar, from the top.
    pub stripes: [Colour; 5],
    /// The cross that closes the map and the pin beside it, and the plates under them.
    pub close: [Colour; 2],
    /// A display.
    pub screen: Colour,
    /// The dots on it.
    pub dots: Option<Colour>,
    /// Words and digits on it.
    pub text: Colour,
    /// Chosen words on it.
    pub selected: Colour,
    /// Marks of the main program.
    pub main: Colour,
    /// Marks of managed apps.
    pub apps: Colour,
    /// Alerts.
    pub alert: Colour,
    /// The stop sign.
    pub stopped: Colour,
    /// The figures beside the bars.
    pub scale: Colour,
    /// The dotted lines beside and under the bars.
    pub axis: [Colour; 2],
    /// The number of a core that is not assigned.
    pub number: Colour,
    /// A key, and a key under the pointer.
    pub key: [Colour; 2],
    /// The edges of a key, from the light to the shade.
    pub key_edge: [Colour; 4],
    /// The words on a key.
    pub key_text: Colour,
    /// A lamp that is on, and one that is off.
    pub lamp: [Colour; 2],
}

/// The bars of the core map and of the icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bars {
    /// The colour of each row, lowest first.
    pub rows: [Colour; ROWS],
    /// What a falling bar leaves behind.
    pub cap: Option<Colour>,
    /// Whether there is a gap between the rows.
    pub split: bool,
    /// The lines behind the bars at half and at full load.
    pub lines: Option<Colour>,
}

/// The colours of the icon on a light taskbar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightTaskbar {
    /// The colour of each row, lowest first.
    pub rows: [Colour; ROWS],
    /// What a falling bar leaves behind.
    pub cap: Colour,
    /// The bars of a live alert.
    pub alert: Colour,
    /// The stop sign.
    pub stopped: Colour,
}

/// The switches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    /// Whether edges are raised, or else flat.
    pub raised: bool,
    /// Whether title bars have stripes.
    pub stripes: bool,
    /// Whether lit words glow.
    pub glow: bool,
    /// Which letters are used.
    pub letters: Letters,
}

/// The sets of letters that are built in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Letters {
    /// Mostly four pixels wide and six high, with small letters.
    #[default]
    Classic,
    /// Five by five pixels, capitals only: Visitor by Brian Kent.
    Visitor,
}

/// The skins that come with corelane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BuiltIn {
    /// corelane's own.
    #[default]
    Corelane,
    /// In the manner of a classic player.
    Classic,
}

impl BuiltIn {
    /// All of them, in the order of the menu.
    pub const ALL: [Self; 2] = [Self::Corelane, Self::Classic];

    /// The name in files and on the command line.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Corelane => "corelane",
            Self::Classic => "classic",
        }
    }

    /// The name in the menu.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Corelane => "corelane",
            Self::Classic => "Classic",
        }
    }

    /// The skin of that name. Case does not matter, because it does not in
    /// the names of files.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|skin| skin.id().eq_ignore_ascii_case(id))
    }

    /// The file.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Corelane => include_str!("corelane.toml"),
            Self::Classic => include_str!("classic.toml"),
        }
    }

    /// What it looks like. The file is read once.
    #[must_use]
    pub fn look(self) -> &'static Look {
        static CORELANE: OnceLock<Look> = OnceLock::new();
        static CLASSIC: OnceLock<Look> = OnceLock::new();
        let kept = match self {
            Self::Corelane => &CORELANE,
            Self::Classic => &CLASSIC,
        };
        kept.get_or_init(|| {
            // Tests see to it that these files have no problems.
            parse::parse(self.text(), &Look::default()).unwrap_or_default()
        })
    }
}

/// A problem in the file of a skin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkinError {
    /// Line of the problem, counted from 1.
    pub line: usize,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for SkinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for SkinError {}

impl Look {
    /// Reads a skin from the text of a file. What the file leaves out comes
    /// from the skin it is based on.
    ///
    /// # Errors
    ///
    /// Returns the problems found, ordered by position. There is always at
    /// least one. Of more than [`MAX_PROBLEMS`] the rest are only counted.
    pub fn parse(text: &str) -> Result<Self, Vec<SkinError>> {
        parse::parse(text, BuiltIn::default().look())
    }

    /// What is hard to read in these colours, in words for whoever makes
    /// the skin. Such a skin can be used all the same.
    #[must_use]
    pub fn hard_to_read(&self) -> Vec<String> {
        let c = &self.colours;
        let [edge, middle] = c.window;
        let [face, over] = c.key;
        let [cross, plate] = c.close;
        let [lowest, ..] = self.bars.rows;
        let mut found = Vec::new();
        for (name, ink, under, on, least) in [
            ("title", c.title, "window", edge, 4.5),
            ("title", c.title, "window", middle, 4.5),
            ("muted", c.muted, "window", edge, 2.),
            ("text", c.text, "screen", c.screen, 4.5),
            ("close", cross, "its plate", plate, 3.),
            ("selected", c.selected, "close", plate, 3.),
            ("main", c.main, "screen", c.screen, 4.5),
            ("apps", c.apps, "screen", c.screen, 4.5),
            ("alert", c.alert, "screen", c.screen, 4.5),
            ("scale", c.scale, "screen", c.screen, 3.),
            ("number", c.number, "screen", c.screen, 3.),
            ("key-text", c.key_text, "key", face, 4.5),
            ("key-text", c.key_text, "key", over, 4.5),
            ("the lowest row of the bars", lowest, "screen", c.screen, 2.),
        ] {
            let ratio = contrast(ink, on);
            if ratio < least {
                // Rounded down: it is less than what is good.
                let ratio = (ratio * 100.).floor() / 100.;
                found.push(format!(
                    "{name} on {under} is hard to read: the contrast is {ratio:.2}, and {least} \
                     or more is good"
                ));
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_skins_are_whole_and_easy_to_read() {
        for skin in BuiltIn::ALL {
            // Two bases that share nothing: whatever the file leaves out
            // would show.
            let one = parse::parse(skin.text(), &Look::default());
            let mut other = Look::default();
            other.colours.title = 1;
            other.colours.muted = 1;
            other.colours.screen = 1;
            other.colours.key_text = 1;
            other.bars.rows = [1; ROWS];
            other.bars.lines = Some(1);
            other.light.rows = [1; ROWS];
            other.style.raised = true;
            other.style.stripes = true;
            other.style.glow = true;
            assert_eq!(one, parse::parse(skin.text(), &other), "{skin:?}");
            assert_eq!(one.as_ref(), Ok(skin.look()));
            assert_eq!(skin.look().hard_to_read(), Vec::<String>::new());
            assert_eq!(BuiltIn::from_id(&skin.id().to_uppercase()), Some(skin));
        }
        assert_eq!(BuiltIn::from_id("other"), None);
    }

    #[test]
    fn the_guide_shows_a_skin_that_works_and_names_every_key() {
        let guide = include_str!("../../../../docs/skins.md").replace("\r\n", "\n");
        let example = guide.split("```toml\n").nth(1).unwrap();
        let example = example.split("```").next().unwrap();
        let look = Look::parse(example).unwrap();
        assert_ne!(look, *BuiltIn::default().look());
        assert_eq!(look.hard_to_read(), Vec::<String>::new());
        for skin in BuiltIn::ALL {
            let lines = skin.text().lines();
            for key in lines
                .filter_map(|line| line.split_once(" = "))
                .map(|(key, _)| key)
            {
                assert!(guide.contains(&format!("`{key}`")), "{key}");
            }
        }
    }

    #[test]
    fn what_is_hard_to_read_is_named() {
        let text = "[colors]\nclose = [\"#111111\", \"#ffffff\"]\nselected = \"#ffffff\"";
        let found = Look::parse(text).unwrap().hard_to_read();
        assert!(
            found
                .iter()
                .any(|f| f.starts_with("selected on close is hard"))
        );
        let text = "[colors]\nclose = [\"#151b23\", \"#151b23\"]";
        let found = Look::parse(text).unwrap().hard_to_read();
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with("close on its plate is hard to read: the contrast is 1.00"));
        let text = "[colors]\nscreen = \"#ffffff\"\ntext = \"#eeeeee\"";
        let found = Look::parse(text).unwrap().hard_to_read();
        assert!(
            found
                .iter()
                .any(|f| f.starts_with("text on screen is hard"))
        );
        assert!(!found.iter().any(|f| f.starts_with("title")));
    }
}

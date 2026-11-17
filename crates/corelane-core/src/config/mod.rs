//! The configuration file: which programs run on which cores.
//!
//! A configuration is a TOML document:
//!
//! ```toml
//! [[rule]]
//! name = "game.exe"
//! cores = "cache"
//! game = true
//!
//! [background]
//! cores = "freq"
//! ```
//!
//! Rules are tried from top to bottom and the first one that matches a
//! program decides where it runs. `[background]` is for every program that
//! no rule matched. `[hotkeys]` names key combinations that pause corelane
//! or have the file read again. Cores are named by role rather than by number (see
//! [`GroupExpr`]), so one file works on different processors; a rule whose
//! groups do not exist on a processor does nothing there.
//!
//! The file is untrusted input: it may have been downloaded, and the process
//! reading it may be elevated. Its size is capped, a key that is not
//! understood is an error rather than something to skip, and nothing in it
//! is expanded or executed.

mod case;
mod error;
mod file;
mod hotkey;
mod parse;
mod pattern;
mod plan;

pub use error::{ConfigError, ConfigErrorKind, Section};
pub use file::{ReadError, read, read_own};
pub use hotkey::{Hotkey, HotkeyError, Hotkeys, Key, Modifiers, Named};
pub use pattern::{Matcher, Pattern, PatternError};
pub use plan::{Placement, Plan};

use crate::topology::GroupExpr;

/// A configuration to start from: every kind of rule, explained and
/// switched off, so that it is valid and does nothing until it is edited.
pub const STARTER: &str = include_str!("starter.toml");

/// The schema version this build reads. A file may state it as `schema = 1`.
pub const SCHEMA: i64 = 1;

/// Largest configuration file that is read, in bytes.
pub const MAX_CONFIG_BYTES: usize = 1024 * 1024;

/// Most rules a configuration may hold.
pub const MAX_RULES: usize = 1024;

/// Most core groups one `cores` list may hold.
pub const MAX_FALLBACKS: usize = 8;

/// Longest `name` or `path` pattern, in characters.
pub const MAX_PATTERN_CHARS: usize = 1024;

/// Most problems one reading of a file lists. A file with more gets a count
/// of the rest instead of a message for each.
pub const MAX_PROBLEMS: usize = 100;

/// A configuration that passed validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    rules: Vec<Rule>,
    background: Option<Background>,
    hotkeys: Hotkeys,
}

impl Config {
    /// Reads a configuration from the text of a file.
    ///
    /// # Errors
    ///
    /// Returns the problems found, ordered by position: up to
    /// [`MAX_PROBLEMS`] of them, then a count of the rest. A file that is not
    /// valid TOML yields the one problem the TOML parser reports.
    pub fn parse(text: &str) -> Result<Self, Vec<ConfigError>> {
        parse::parse(text)
    }

    /// The rules, in the order they are tried.
    #[must_use]
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// What happens to programs that no rule matches, if anything.
    #[must_use]
    pub fn background(&self) -> Option<&Background> {
        self.background.as_ref()
    }

    /// The key combinations the file asks for. They are for whoever runs
    /// corelane with a window to receive them; nothing about placing
    /// programs depends on them.
    #[must_use]
    pub fn hotkeys(&self) -> &Hotkeys {
        &self.hotkeys
    }

    /// The rule that decides where the program at `image_path` runs: the
    /// first one that matches it.
    #[must_use]
    pub fn rule_for(&self, image_path: &str) -> Option<&Rule> {
        self.rule_index_for(image_path)
            .map(|index| &self.rules[index])
    }

    /// The position in [`Config::rules`] of the rule [`Config::rule_for`]
    /// gives.
    #[must_use]
    pub fn rule_index_for(&self, image_path: &str) -> Option<usize> {
        let folded = pattern::fold(image_path);
        self.rules
            .iter()
            .position(|rule| rule.matcher.matches_folded(&folded))
    }
}

/// One `[[rule]]` table.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Rule {
    /// Which programs the rule is for.
    pub matcher: Matcher,
    /// Where they run: the first of these groups that exists on the
    /// processor. Never empty.
    pub cores: Vec<GroupExpr>,
    /// How the cores are imposed.
    pub mode: Mode,
    /// The priority class to give the programs; `None` leaves it alone.
    pub priority: Option<Priority>,
    /// Whether the programs are games: what `[background]` waits for, and
    /// what the processes a program starts are placed with.
    pub game: bool,
    /// Line the rule starts on, counted from 1.
    pub line: usize,
}

/// The `[background]` table: what happens to programs no rule matches.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Background {
    /// Where they run: the first of these groups that exists on the
    /// processor. Never empty.
    pub cores: Vec<GroupExpr>,
    /// When they are moved there.
    pub when: When,
    /// Line the table starts on, counted from 1.
    pub line: usize,
}

/// How a rule imposes its cores (`mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// `cpu-sets`: CPU Sets, a preference the scheduler follows unless the
    /// cores are needed elsewhere. The default.
    #[default]
    CpuSets,
    /// `affinity`: a hard affinity mask. The program cannot run anywhere
    /// else, and the processes it starts inherit the mask.
    ///
    /// Accepted in a configuration but not acted on: nothing in this crate
    /// sets a hard affinity mask, because unlike a CPU Set it cannot be
    /// undone in full. Setting it also resets the affinity of each thread
    /// of the program.
    Affinity,
}

impl Mode {
    /// The words `mode` takes.
    pub const WORDS: &[&str] = &["cpu-sets", "affinity"];

    /// The word for this mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CpuSets => "cpu-sets",
            Self::Affinity => "affinity",
        }
    }
}

/// A priority class a rule may ask for (`priority`).
///
/// Higher classes are left out on purpose: a program that never yields can
/// starve the rest of the system from them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// `below-normal`
    BelowNormal,
    /// `normal`
    Normal,
    /// `above-normal`
    AboveNormal,
}

impl Priority {
    /// The words `priority` takes.
    pub const WORDS: &[&str] = &["below-normal", "normal", "above-normal"];

    /// The word for this priority.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BelowNormal => "below-normal",
            Self::Normal => "normal",
            Self::AboveNormal => "above-normal",
        }
    }
}

/// When `[background]` applies (`when`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum When {
    /// `game-running`: only while a program matched by a rule with
    /// `game = true` is running. The default.
    #[default]
    GameRunning,
    /// `always`
    Always,
}

impl When {
    /// The words `when` takes.
    pub const WORDS: &[&str] = &["game-running", "always"];

    /// The word for this condition.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GameRunning => "game-running",
            Self::Always => "always",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::testing;

    const EXAMPLE: &str = include_str!("../../../../examples/corelane.toml");

    /// The starter as a person has it who removes the "# " in front of
    /// every line that belongs to a rule.
    fn starter_switched_on() -> String {
        let mut text = String::new();
        for line in STARTER.lines() {
            let rule = line
                .strip_prefix("# ")
                .filter(|rest| rest.starts_with('[') || rest.contains(" = "));
            text.push_str(rule.unwrap_or(line));
            text.push('\n');
        }
        text
    }

    #[test]
    fn the_starter_is_valid_and_does_nothing() {
        let config = Config::parse(STARTER).unwrap();
        assert_eq!(config.rules(), []);
        assert_eq!(config.background(), None);
    }

    #[test]
    fn the_rules_of_the_starter_do_what_it_says_of_them() {
        let config = Config::parse(&starter_switched_on()).unwrap();
        assert_eq!(config.rules().len(), 4);
        assert!(config.background().is_some());
        assert!(config.rules()[0].game && config.rules()[1].game);

        // "Kept off the first core", on a processor with cache cores and
        // on one with performance and efficiency cores alike.
        for topology in [testing::ryzen_9950x3d(), testing::intel_8p_16e()] {
            let first = &topology.processors()[0];
            let plan = config.resolve(&topology);
            let Placement::Cores { selection, .. } = &plan.rules[1] else {
                panic!("the rule does nothing on {}", topology.name());
            };
            assert!(
                selection
                    .processors()
                    .iter()
                    .all(|processor| (processor.group, processor.core) != (first.group, first.core)),
                "{}",
                topology.name()
            );
            // The other rules and the background do something there too.
            assert!(
                plan.rules
                    .iter()
                    .chain(&plan.background)
                    .all(|placement| matches!(placement, Placement::Cores { .. })),
                "{}",
                topology.name()
            );
        }
    }

    #[test]
    fn the_first_matching_rule_wins() {
        let config = Config::parse(
            "[[rule]]\nname = 'game.exe'\ncores = 'cache'\n\n\
             [[rule]]\npath = 'C:/Games/**'\ncores = 'freq'\n\n\
             [[rule]]\nname = '*.exe'\ncores = 'all'\n",
        )
        .unwrap();
        let line = |path: &str| config.rule_for(path).map(|rule| rule.line);
        assert_eq!(line(r"C:\Games\game.exe"), Some(1));
        assert_eq!(line(r"D:\Elsewhere\GAME.EXE"), Some(1));
        assert_eq!(line(r"C:\Games\other.exe"), Some(5));
        assert_eq!(line(r"D:\tool.exe"), Some(9));
        assert_eq!(line(r"D:\tool.dll"), None);
    }

    #[test]
    fn the_example_file_does_what_its_comments_say() {
        let config = Config::parse(EXAMPLE).unwrap();
        let cores = |path: &str| {
            let rule = config.rule_for(path).unwrap();
            let groups: Vec<String> = rule.cores.iter().map(ToString::to_string).collect();
            (groups.join(" "), rule.game)
        };
        assert_eq!(cores(r"C:\Games\game.exe"), ("cache".to_owned(), true));
        assert_eq!(
            cores(r"E:\SteamLibrary\steamapps\common\Some Game\bin\x64.exe"),
            ("cache:no-core0 p-cores".to_owned(), true)
        );
        assert_eq!(
            cores(r"C:\Tools\encoder.exe"),
            ("freq e-cores".to_owned(), false)
        );
        assert_eq!(cores(r"C:\Apps\VoiceChat.exe"), ("all".to_owned(), false));
        assert_eq!(config.rule_for(r"C:\Apps\browser.exe"), None);
        assert_eq!(config.background().unwrap().when, When::GameRunning);

        // Every rule finds cores on the processor the project is built around.
        let topology = testing::ryzen_9950x3d();
        let plan = config.resolve(&topology);
        let active = |placement: &Placement<'_>| matches!(placement, Placement::Cores { .. });
        assert!(plan.rules.iter().chain(&plan.background).all(active));

        // On a hybrid processor the fallbacks apply; only the rule that
        // names nothing but `cache` has nowhere to go.
        let topology = testing::intel_8p_16e();
        let plan = config.resolve(&topology);
        let active: Vec<bool> = plan
            .rules
            .iter()
            .chain(&plan.background)
            .map(active)
            .collect();
        assert_eq!(active, [false, true, true, true, true]);
    }
}

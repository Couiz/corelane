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
//! or have the file read again. Cores are named by role (see
//! [`GroupExpr`]), so that one file works on different processors, or by
//! number; a rule whose groups do not exist on a processor does nothing
//! there.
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

pub use error::{ConfigError, ConfigErrorKind, Section, SyntaxHint};
#[cfg(windows)]
pub use file::elevated_from_limited;
pub use file::{
    Beside, ReadError, Stamp, read, read_own, read_own_stamped, read_own_up_to, read_up_to, stamp,
};
pub use hotkey::{Hotkey, HotkeyError, Hotkeys, Key, Modifiers, Named};
pub use pattern::{Matcher, Pattern, PatternError};
pub use plan::{Placement, Plan};

use crate::process::Image;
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

    /// The rule that decides where the program `image` runs: the first one
    /// that matches it.
    ///
    /// A process that has no executable file is matched by its name alone,
    /// so the first `name` rule that matches decides: the `path` rules
    /// above it are passed over, since no `path` rule is for such a
    /// process.
    #[must_use]
    pub fn rule_for(&self, image: &Image) -> Option<&Rule> {
        self.rule_index_for(image).map(|index| &self.rules[index])
    }

    /// The position in [`Config::rules`] of the rule [`Config::rule_for`]
    /// gives.
    #[must_use]
    pub fn rule_index_for(&self, image: &Image) -> Option<usize> {
        // A path and a name are different questions to a rule. Which one
        // is asked is decided here and nowhere else, by what the image is.
        match image {
            Image::Path(path) => {
                let folded = pattern::fold(path);
                self.rules
                    .iter()
                    .position(|rule| rule.matcher.matches_folded(&folded))
            }
            // What is not the name of a process without a file is put to no
            // rule, however it came to be called one.
            Image::Name(name) if !Image::is_bare_name(name) => None,
            Image::Name(name) => {
                let folded = pattern::fold(name);
                self.rules
                    .iter()
                    .position(|rule| rule.matcher.matches_name_folded(&folded))
            }
        }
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
    /// The priority class to give the programs; `None` leaves it alone.
    pub priority: Option<Priority>,
    /// Whether these are main programs, such as games: what `[background]`
    /// waits for and makes room for, and what the processes a program starts
    /// are placed with. `main = true` in the file, or `game = true`.
    pub main: bool,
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
    /// `main-running`, or `game-running`: only while a program matched by a
    /// rule with `main = true` is running. The default.
    #[default]
    MainRunning,
    /// `always`
    Always,
}

impl When {
    /// The words `when` takes.
    pub const WORDS: &[&str] = &["main-running", "always"];

    /// The word for this condition.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MainRunning => "main-running",
            Self::Always => "always",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::testing;

    const EXAMPLE: &str = include_str!("../../../../examples/corelane.toml");
    const CREATIVE: &str = include_str!("../../../../examples/creative.toml");

    /// The program whose executable is at `path`.
    fn at(path: &str) -> Image {
        Image::Path(path.into())
    }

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
        assert_eq!(config.rules().len(), 5);
        assert!(config.background().is_some());
        assert!(config.rules()[0].main && config.rules()[1].main);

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
        let line = |path: &str| config.rule_for(&at(path)).map(|rule| rule.line);
        assert_eq!(line(r"C:\Games\game.exe"), Some(1));
        assert_eq!(line(r"D:\Elsewhere\GAME.EXE"), Some(1));
        assert_eq!(line(r"C:\Games\other.exe"), Some(5));
        assert_eq!(line(r"D:\tool.exe"), Some(9));
        assert_eq!(line(r"D:\tool.dll"), None);
    }

    #[test]
    fn a_process_without_an_executable_file_gets_the_first_name_rule_that_matches() {
        let config = Config::parse(
            "[[rule]]\npath = '**'\ncores = 'cache'\n\n\
             [[rule]]\npath = '**/vmmemWSL'\ncores = 'cache'\n\n\
             [[rule]]\nname = 'vmmemWSL.exe'\ncores = 'cache'\n\n\
             [[rule]]\nname = 'VMMEM*'\ncores = 'freq'\n\n\
             [[rule]]\nname = 'vmmemWSL'\ncores = 'all'\n\n\
             [[rule]]\npath = '**/*'\ncores = 'cache'\n",
        )
        .unwrap();
        let line = |image: &Image| config.rule_for(image).map(|rule| rule.line);

        // Known by a name alone: the paths above the name are passed over,
        // and the first name that matches decides, not the closest one.
        assert_eq!(line(&Image::Name("vmmemWSL".into())), Some(13));
        assert_eq!(line(&Image::Name("vmmem".into())), Some(13));
        // No name matches this one, and the paths around them do not
        // either, although they match every path there is.
        assert_eq!(line(&Image::Name("Registry".into())), None);
        // Nor is anything put to a rule that is called a name and is not
        // one, though `VMMEM*` would match it letter for letter.
        assert_eq!(line(&Image::Name(r"vmmem\WSL".into())), None);
        assert_eq!(line(&Image::Name("vmmem/WSL".into())), None);

        // A file of the same name in a folder is a program like any other.
        assert_eq!(line(&at(r"C:\Tools\vmmemWSL")), Some(1));
        assert_eq!(
            config.rule_index_for(&Image::Name("VmmemWSL".into())),
            Some(3)
        );
    }

    #[test]
    fn the_example_file_does_what_its_comments_say() {
        let config = Config::parse(EXAMPLE).unwrap();
        let cores = |path: &str| {
            let rule = config.rule_for(&at(path)).unwrap();
            let groups: Vec<String> = rule.cores.iter().map(ToString::to_string).collect();
            (groups.join(" "), rule.main)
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
        assert_eq!(config.rule_for(&at(r"C:\Apps\browser.exe")), None);
        assert_eq!(config.background().unwrap().when, When::MainRunning);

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

    #[test]
    fn the_creative_example_does_what_its_comments_say() {
        let config = Config::parse(CREATIVE).unwrap();
        assert!(config.rules().iter().all(|rule| rule.main));
        assert_eq!(config.background().unwrap().when, When::MainRunning);

        // The CPUs of a program, and where the others go while it runs.
        // None is for a rule that does nothing.
        let cpus = |placement: &Placement<'_>| match placement {
            Placement::Cores { selection, .. } => {
                let processors = selection.processors();
                Some((processors[0].index, processors[processors.len() - 1].index))
            }
            Placement::Inactive { .. } => None,
        };
        let places = |topology: &crate::topology::Topology, name: &str| {
            let path = format!(r"C:\Programs\{name}");
            let rule = config.rule_index_for(&at(&path)).unwrap();
            let plan = config.resolve(topology);
            let (_, others) = plan.beside.iter().find(|(at, _)| *at == rule).unwrap();
            (cpus(&plan.rules[rule]), cpus(others))
        };

        let music = ["Ableton Live 12 Suite.exe", "reaper.exe"];
        let video = [
            "Resolve.exe",
            "Adobe Premiere Pro.exe",
            "Adobe Premiere Pro (Beta).exe",
        ];
        let rendering = [
            "blender.exe",
            "AfterFX.exe",
            "aerender.exe",
            "Adobe Media Encoder.exe",
            "Adobe Media Encoder (Beta).exe",
            "PProHeadless.exe",
        ];
        let (all, lower, upper) = (Some((0, 31)), Some((0, 15)), Some((16, 31)));

        let v_cache = testing::ryzen_9950x3d();
        let hybrid = testing::intel_8p_16e();
        for name in music {
            assert_eq!(places(&v_cache, name), (lower, upper), "{name}");
            assert_eq!(places(&hybrid, name), (lower, upper), "{name}");
        }
        for name in video {
            assert_eq!(places(&v_cache, name), (upper, lower), "{name}");
            assert_eq!(places(&hybrid, name), (lower, upper), "{name}");
        }
        for name in rendering {
            assert_eq!(places(&v_cache, name), (all, upper), "{name}");
            assert_eq!(places(&hybrid, name), (all, upper), "{name}");
        }

        // Where the efficiency cores have less cache, or none, `freq` is
        // those cores: a program for the performance cores must not get it.
        let topology = testing::hybrid_ecores_without_l3();
        let plan = config.resolve(&topology);
        for (rule, placement) in config.rules().iter().zip(&plan.rules) {
            let Placement::Cores { group, .. } = placement else {
                panic!("line {} does nothing", rule.line);
            };
            assert!(["p-cores", "all"].contains(&group.to_string().as_str()));
        }

        // Cores that are all alike: only `all` exists, and nobody moves.
        let uniform = testing::ryzen_9800x3d();
        assert_eq!(places(&uniform, "reaper.exe"), (None, None));
        assert_eq!(places(&uniform, "blender.exe"), (Some((0, 15)), None));
    }
}

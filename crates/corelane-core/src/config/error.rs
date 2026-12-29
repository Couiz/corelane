//! What can be wrong with a configuration file, and where.

use std::fmt::{self, Write as _};

use super::hotkey::HotkeyError;
use super::pattern::PatternError;
use super::{MAX_CONFIG_BYTES, MAX_FALLBACKS, MAX_RULES, SCHEMA};
use crate::topology::ParseGroupError;

/// A problem in a configuration file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    /// Line of the problem, counted from 1.
    pub line: usize,
    /// Character within the line, counted from 1.
    pub column: usize,
    /// What is wrong.
    pub kind: ConfigErrorKind,
}

/// A part of the file that holds keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// The top of the file, outside any table.
    Top,
    /// A `[[rule]]` table.
    Rule,
    /// The `[background]` table.
    Background,
    /// The `[hotkeys]` table.
    Hotkeys,
}

impl Section {
    /// The keys this section understands.
    #[must_use]
    pub fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Top => &["schema", "rule", "background", "hotkeys"],
            Self::Rule => &["name", "path", "cores", "priority", "main", "game"],
            Self::Background => &["cores", "when"],
            Self::Hotkeys => &["pause", "reload"],
        }
    }
}

impl fmt::Display for Section {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Top => "the top of the file",
            Self::Rule => "[[rule]]",
            Self::Background => "[background]",
            Self::Hotkeys => "[hotkeys]",
        })
    }
}

/// What somebody meant who wrote something that is not TOML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxHint {
    /// A Windows path in double quotes. TOML reads a backslash there as the
    /// start of an escape.
    Path,
    /// CPU numbers without quotes, which TOML takes for a number or a date.
    Numbers,
}

/// What is wrong with a configuration file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigErrorKind {
    /// The file is larger than [`MAX_CONFIG_BYTES`].
    TooLarge,
    /// The file is not valid TOML.
    Syntax {
        /// The parser's explanation.
        message: String,
        /// What to write instead, where that can be told.
        hint: Option<SyntaxHint>,
    },
    /// `schema` names a version this build does not read.
    UnsupportedSchema(String),
    /// A key the section does not understand.
    UnknownKey {
        /// The key as written.
        key: String,
        /// Where it was found.
        section: Section,
    },
    /// A value of the wrong TOML type.
    WrongType {
        /// The key the value belongs to.
        key: &'static str,
        /// What the key takes.
        expected: &'static str,
        /// The TOML type that was found.
        found: &'static str,
    },
    /// A section lacks a key it cannot do without.
    MissingKey {
        /// The incomplete section.
        section: Section,
        /// The key it needs.
        key: &'static str,
    },
    /// A rule has neither `name` nor `path`.
    NoMatcher,
    /// A rule has both `name` and `path`.
    TwoMatchers,
    /// `name` or `path` is not a usable pattern.
    Pattern {
        /// `name` or `path`.
        key: &'static str,
        /// Why the pattern was refused.
        error: PatternError,
    },
    /// An entry of `cores` is not a core group.
    Group(ParseGroupError),
    /// `cores` is an empty list.
    NoCores,
    /// `cores` lists more than [`MAX_FALLBACKS`] groups.
    TooManyFallbacks,
    /// `cores` lists the same group twice.
    RepeatedGroup(String),
    /// A value that is not one of the words the key takes.
    UnknownValue {
        /// The key the value belongs to.
        key: &'static str,
        /// The value as written.
        value: String,
        /// The words the key takes.
        expected: &'static [&'static str],
    },
    /// The file has more than [`MAX_RULES`] rules.
    TooManyRules,
    /// `[background]` waits for a main program, but no rule is for one.
    BackgroundWithoutMain,
    /// A rule has both `main` and its other name, `game`.
    MainAndGame,
    /// A rule asks for the cores no main program has.
    FreeInRule,
    /// A value in `[hotkeys]` is not a key combination.
    Hotkey {
        /// The key the value belongs to.
        key: &'static str,
        /// Why it was refused.
        error: HotkeyError,
    },
    /// Two keys in `[hotkeys]` ask for the same combination, written here
    /// the way corelane writes it.
    RepeatedHotkey(String),
    /// The file has this many problems beyond the
    /// [`MAX_PROBLEMS`](super::MAX_PROBLEMS) that are listed. Always the last
    /// entry, at the position of the first problem that was left out.
    More(usize),
}

/// Writes `a, b or c`.
fn one_of(f: &mut fmt::Formatter<'_>, words: &[&str]) -> fmt::Result {
    for (at, word) in words.iter().enumerate() {
        f.write_str(match at {
            0 => "",
            _ if at + 1 == words.len() => " or ",
            _ => ", ",
        })?;
        f.write_str(word)?;
    }
    Ok(())
}

impl fmt::Display for ConfigErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "the file is larger than {} KiB", MAX_CONFIG_BYTES / 1024),
            Self::Syntax { message, hint } => {
                f.write_str(message)?;
                f.write_str(match hint {
                    Some(SyntaxHint::Path) => {
                        "; write Windows paths in single quotes, like 'C:\\Games\\**', \
                         or with forward slashes"
                    }
                    Some(SyntaxHint::Numbers) => {
                        "; write CPU numbers in quotes, like cores = \"0-15\""
                    }
                    None => "",
                })
            }
            Self::UnsupportedSchema(found) => write!(
                f,
                "schema {found} is not supported; this version of corelane reads schema {SCHEMA}"
            ),
            Self::UnknownKey { key, section } => {
                write!(f, "unknown key '{key}' in {section}; expected ")?;
                one_of(f, section.keys())
            }
            Self::WrongType {
                key,
                expected,
                found,
            } => write!(f, "'{key}' must be {expected}, not {found}"),
            Self::MissingKey { section, key } => write!(f, "{section} needs '{key}'"),
            Self::NoMatcher => {
                f.write_str("a rule needs 'name' or 'path' to say which program it is for")
            }
            Self::TwoMatchers => f.write_str("a rule takes 'name' or 'path', not both"),
            Self::Pattern { key, error } => write!(f, "'{key}': {error}"),
            Self::Group(error) => write!(f, "{error}"),
            Self::NoCores => f.write_str("'cores' lists no core group"),
            Self::TooManyFallbacks => {
                write!(f, "'cores' lists more than {MAX_FALLBACKS} core groups")
            }
            Self::RepeatedGroup(group) => write!(f, "'cores' lists {group} twice"),
            Self::UnknownValue {
                key,
                value,
                expected,
            } => {
                write!(f, "'{key}' cannot be '{value}'; expected ")?;
                one_of(f, expected)
            }
            Self::TooManyRules => write!(f, "the file has more than {MAX_RULES} rules"),
            Self::BackgroundWithoutMain => f.write_str(
                "[background] applies while a main program is running, but no rule has \
                 'main = true'; mark the main programs, such as games, or set \
                 'when = \"always\"'",
            ),
            Self::MainAndGame => {
                f.write_str("'game' is another name for 'main'; a rule takes one of them")
            }
            Self::FreeInRule => f.write_str(
                "'free' is what main programs leave to the others; only [background] takes it",
            ),
            Self::Hotkey { key, error } => write!(f, "'{key}': {error}"),
            Self::RepeatedHotkey(hotkey) => write!(
                f,
                "{hotkey} is asked for twice; one key combination can do one thing"
            ),
            Self::More(1) => f.write_str("1 more problem is not listed"),
            Self::More(count) => write!(f, "{count} more problems are not listed"),
        }
    }
}

/// Longest message an error prints, in characters.
const MAX_MESSAGE_CHARS: usize = 400;

impl fmt::Display for ConfigError {
    /// Writes `line L, column C: what is wrong`.
    ///
    /// The file is untrusted and its text ends up in messages, so whatever
    /// acts on a terminal in place of being shown is replaced, as
    /// [`crate::text::plain`] replaces it, and the length is capped before
    /// anything reaches one.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}, column {}: ", self.line, self.column)?;
        let message = crate::text::plain(&self.kind.to_string());
        let mut characters = message.chars();
        for character in characters.by_ref().take(MAX_MESSAGE_CHARS) {
            f.write_char(character)?;
        }
        if characters.next().is_some() {
            f.write_str("...")?;
        }
        Ok(())
    }
}

impl std::error::Error for ConfigError {}

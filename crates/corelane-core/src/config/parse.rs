//! Turns the text of a configuration file into a [`Config`].
//!
//! The TOML parser produces a tree with the position of every key and value.
//! Walking that tree by hand, instead of deserialising into the model, keeps
//! positions for every message and lets one pass report what is wrong with
//! every key and value, not only with the first. What it holds back is a
//! problem that another one may be the cause of: see [`Walker::root`].

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::error::{ConfigError, ConfigErrorKind as Kind, Section, SyntaxHint};
use super::hotkey::{Hotkey, Hotkeys};
use super::pattern::{Matcher, PatternError};
use super::{
    Background, Config, MAX_CONFIG_BYTES, MAX_FALLBACKS, MAX_PROBLEMS, MAX_RULES, Priority, Rule,
    SCHEMA, When,
};
use crate::topology::{Group, GroupExpr};

type Value<'i> = Spanned<DeValue<'i>>;

/// A setting that is one of a few words.
trait Word: Copy + 'static {
    const ALL: &'static [Self];
    const WORDS: &'static [&'static str];
    /// Words from earlier versions, which go on meaning the same.
    const EARLIER: &'static [(&'static str, Self)] = &[];
}

impl Word for Priority {
    const ALL: &'static [Self] = &[Self::BelowNormal, Self::Normal, Self::AboveNormal];
    const WORDS: &'static [&'static str] = Self::WORDS;
}

impl Word for When {
    const ALL: &'static [Self] = &[Self::MainRunning, Self::Always];
    const WORDS: &'static [&'static str] = Self::WORDS;
    const EARLIER: &'static [(&'static str, Self)] = &[("game-running", Self::MainRunning)];
}

const TEXT: &str = "text in quotes";
const CORES: &str = "a core group or CPU numbers in quotes, or a list of them";

pub(super) fn parse(text: &str) -> Result<Config, Vec<ConfigError>> {
    // The limit is on the file as it is stored, byte order mark included.
    let too_large = text.len() > MAX_CONFIG_BYTES;
    // Editors on Windows may put a byte order mark in front of the text.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut walker = Walker {
        lines: Locator::new(text),
        errors: Vec::new(),
    };
    if too_large {
        walker.error(0, Kind::TooLarge);
    } else {
        match DeTable::parse(text) {
            Ok(root) => {
                let config = walker.root(root.get_ref());
                if walker.errors.is_empty() {
                    return Ok(config);
                }
            }
            Err(error) => {
                let at = error.span().map_or(0, |span| span.start);
                let hint = if follows_backslash_in_quotes(text, at) {
                    Some(SyntaxHint::Path)
                } else {
                    follows_bare_numbers(text, at).then_some(SyntaxHint::Numbers)
                };
                let kind = Kind::Syntax {
                    message: error.message().to_owned(),
                    hint,
                };
                walker.error(at, kind);
            }
        }
    }
    Err(located(text, walker.errors))
}

/// Gives every problem its line and column, in the order of the file, and
/// keeps the list to [`MAX_PROBLEMS`] entries plus a count of the rest.
fn located(text: &str, mut problems: Vec<(usize, Kind)>) -> Vec<ConfigError> {
    // A stable sort: problems at one position stay in the order they were
    // found.
    problems.sort_by_key(|(offset, _)| *offset);
    let left_out = problems.len().saturating_sub(MAX_PROBLEMS);
    if left_out > 0 {
        // The first problem that is left out lends its position to the count.
        problems.truncate(MAX_PROBLEMS + 1);
        if let Some((_, kind)) = problems.last_mut() {
            *kind = Kind::More(left_out);
        }
    }
    let mut locator = Locator::new(text);
    problems
        .into_iter()
        .map(|(offset, kind)| {
            let (line, column) = locator.locate(offset);
            ConfigError { line, column, kind }
        })
        .collect()
}

/// Turns byte offsets into lines and columns, both counted from 1.
///
/// It reads on from the last offset it was asked about, so offsets that
/// never go backwards cost one pass over the text in total, however many
/// there are. A hostile file can hold a great many problems; looking each
/// one up from the start of the text would make rejecting it slow.
struct Locator<'t> {
    text: &'t str,
    offset: usize,
    line: usize,
    column: usize,
}

impl<'t> Locator<'t> {
    fn new(text: &'t str) -> Self {
        Self {
            text,
            offset: 0,
            line: 1,
            column: 1,
        }
    }

    fn locate(&mut self, offset: usize) -> (usize, usize) {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        if offset < self.offset {
            *self = Self::new(self.text);
        }
        for c in self.text[self.offset..offset].chars() {
            if c == '\n' {
                self.line += 1;
                self.column = 1;
            } else {
                self.column += 1;
            }
        }
        self.offset = offset;
        (self.line, self.column)
    }
}

/// Whether the text breaks off in the value of `cores`, at or after a number
/// that is not in quotes.
fn follows_bare_numbers(text: &str, offset: usize) -> bool {
    let bare = |value: &str| {
        value
            // Every other piece is outside of quotes.
            .split(['"', '\''])
            .step_by(2)
            .flat_map(|piece| piece.split(['[', ',']))
            .any(|item| item.trim_start().starts_with(|c: char| c.is_ascii_digit()))
    };
    let (Some(before), Some(after)) = (text.get(..offset), text.get(offset..)) else {
        return false;
    };
    let end = offset + after.find('\n').unwrap_or(after.len());
    let lines = text.get(..end).unwrap_or(before).lines().rev();
    let mut found = false;
    // A list may go over several lines, with the key in the first.
    for line in lines.map(|line| line.split('#').next().unwrap_or_default()) {
        if let Some((key, value)) = line.split_once('=') {
            return key.trim() == "cores" && (found || bare(value));
        }
        found |= bare(line);
    }
    false
}

/// Whether `offset` lies in a double-quoted string of a TOML text, after a
/// backslash of that string.
///
/// TOML reads a backslash in double quotes as the start of an escape, so a
/// Windows path written there stops being valid at the first backslash that
/// starts none, or at the end of the line when its last one swallows the
/// closing quotation mark. Which of those the TOML parser complains about,
/// and in which words, is its own affair and may change with its version, so
/// this goes by the text. It divides the text into the pieces TOML is made
/// of, as the language defines them, until it comes to the one `offset` is
/// in: a quotation mark in a comment or between apostrophes opens nothing.
fn follows_backslash_in_quotes(text: &str, offset: usize) -> bool {
    /// What ends a word that is not in quotes. Quotation marks do not.
    const BREAKS: &[u8] = b".=,[]{} \t#\r\n";

    let bytes = text.as_bytes();
    let mut start = 0;
    while let Some(first) = bytes.get(start)
        && start <= offset
    {
        let rest = &bytes[start..];
        let length = match first {
            b'"' => {
                let (length, closed) = double_quoted(rest);
                let end = start + length;
                // A string that is not closed is found wanting where it
                // breaks off, one past its last byte.
                if offset < end || (offset == end && !closed) {
                    return bytes[start..offset].contains(&b'\\');
                }
                length
            }
            b'\'' => single_quoted(rest),
            b'#' => rest
                .iter()
                .position(|byte| matches!(byte, b'\r' | b'\n'))
                .unwrap_or(rest.len()),
            _ if BREAKS.contains(first) => 1,
            _ => rest
                .iter()
                .position(|byte| BREAKS.contains(byte))
                .unwrap_or(rest.len()),
        };
        start += length;
    }
    false
}

/// The length of the string that `text` begins with, which opens with one
/// quotation mark or with three, and whether the string is closed.
///
/// One that opens with a single mark ends with the line at the latest. A
/// backslash keeps a quotation mark or a backslash after it from meaning
/// anything.
fn double_quoted(text: &[u8]) -> (usize, bool) {
    const THREE: &[u8] = b"\"\"\"";

    let lines = text.starts_with(THREE);
    let mut at = if lines { THREE.len() } else { 1 };
    while let Some(byte) = text.get(at) {
        match byte {
            b'\\' if matches!(text.get(at + 1), Some(b'\\' | b'"')) => at += 2,
            b'"' if !lines => return (at + 1, true),
            b'"' if text[at..].starts_with(THREE) => {
                return (
                    at + THREE.len() + marks_before_the_end(&text[at..], b'"'),
                    true,
                );
            }
            b'\n' if !lines => return (at, false),
            _ => at += 1,
        }
    }
    (text.len(), false)
}

/// The length of the string that `text` begins with, which opens with one
/// apostrophe or with three. Nothing between apostrophes means anything
/// but the apostrophes that close the string.
fn single_quoted(text: &[u8]) -> usize {
    const THREE: &[u8] = b"'''";

    if text.starts_with(THREE) {
        let body = &text[THREE.len()..];
        return match body.windows(THREE.len()).position(|bytes| bytes == THREE) {
            Some(at) => {
                let closing = THREE.len() + at;
                closing + THREE.len() + marks_before_the_end(&text[closing..], b'\'')
            }
            None => text.len(),
        };
    }
    match text
        .iter()
        .skip(1)
        .position(|byte| matches!(byte, b'\'' | b'\n'))
    {
        Some(at) if text[at + 1] == b'\'' => at + 2,
        Some(at) => at + 1,
        None => text.len(),
    }
}

/// A string of several lines may end with one or two of its quotes right
/// before the three that close it. `text` begins with the first three in a
/// row; this is how many more belong to the string.
fn marks_before_the_end(text: &[u8], mark: u8) -> usize {
    text.iter()
        .skip(3)
        .take(2)
        .take_while(|byte| **byte == mark)
        .count()
}

/// The TOML type of a value, as a phrase.
fn found(value: &DeValue<'_>) -> &'static str {
    match value {
        DeValue::String(_) => "text",
        DeValue::Integer(_) => "a whole number",
        DeValue::Float(_) => "a decimal number",
        DeValue::Boolean(_) => "true or false",
        DeValue::Datetime(_) => "a date",
        DeValue::Array(_) => "a list",
        DeValue::Table(_) => "a table",
    }
}

struct Walker<'t> {
    /// Finds the lines rules start on. Rules are visited in file order.
    lines: Locator<'t>,
    /// Problems with the byte offset they were found at.
    errors: Vec<(usize, Kind)>,
}

impl Walker<'_> {
    fn error(&mut self, offset: usize, kind: Kind) {
        self.errors.push((offset, kind));
    }

    fn wrong_type(&mut self, value: &Value<'_>, key: &'static str, expected: &'static str) {
        let kind = Kind::WrongType {
            key,
            expected,
            found: found(value.get_ref()),
        };
        self.error(value.span().start, kind);
    }

    /// The values of the keys a section understands, in the order of
    /// [`Section::keys`]. Any other key is reported.
    ///
    /// `N` is how many keys the caller takes apart. A key the section lists
    /// beyond that is reported as unknown rather than dropped, so the two
    /// cannot drift apart unnoticed.
    fn fields<'v, 'i, const N: usize>(
        &mut self,
        table: &'v DeTable<'i>,
        section: Section,
    ) -> [Option<&'v Value<'i>>; N] {
        let keys = section.keys();
        let mut values = [None; N];
        for (key, value) in table {
            let name: &str = key.get_ref();
            let slot = keys
                .iter()
                .position(|known| *known == name)
                .and_then(|at| values.get_mut(at));
            if let Some(slot) = slot {
                *slot = Some(value);
            } else {
                let kind = Kind::UnknownKey {
                    key: name.to_owned(),
                    section,
                };
                self.error(key.span().start, kind);
            }
        }
        values
    }

    fn string<'v>(
        &mut self,
        value: &'v Value<'_>,
        key: &'static str,
        expected: &'static str,
    ) -> Option<&'v str> {
        if let DeValue::String(text) = value.get_ref() {
            Some(text)
        } else {
            self.wrong_type(value, key, expected);
            None
        }
    }

    fn boolean(&mut self, value: &Value<'_>, key: &'static str) -> Option<bool> {
        if let DeValue::Boolean(flag) = value.get_ref() {
            Some(*flag)
        } else {
            self.wrong_type(value, key, "true or false");
            None
        }
    }

    fn word<T: Word>(&mut self, value: &Value<'_>, key: &'static str) -> Option<T> {
        let text = self.string(value, key, TEXT)?;
        let known = T::WORDS.iter().position(|word| *word == text);
        if let Some(at) = known {
            return T::ALL.get(at).copied();
        }
        if let Some((_, word)) = T::EARLIER.iter().find(|(word, _)| *word == text) {
            return Some(*word);
        }
        let kind = Kind::UnknownValue {
            key,
            value: text.to_owned(),
            expected: T::WORDS,
        };
        self.error(value.span().start, kind);
        None
    }

    fn pattern(
        &mut self,
        value: &Value<'_>,
        key: &'static str,
        build: fn(&str) -> Result<Matcher, PatternError>,
    ) -> Option<Matcher> {
        let text = self.string(value, key, TEXT)?;
        match build(text) {
            Ok(matcher) => Some(matcher),
            Err(error) => {
                self.error(value.span().start, Kind::Pattern { key, error });
                None
            }
        }
    }

    fn cores(&mut self, value: &Value<'_>, section: Section) -> Option<Vec<GroupExpr>> {
        let errors_before = self.errors.len();
        let items: Vec<&Value<'_>> = match value.get_ref() {
            DeValue::String(_) => vec![value],
            DeValue::Array(items) => items.iter().collect(),
            _ => {
                self.wrong_type(value, "cores", CORES);
                return None;
            }
        };
        if items.is_empty() {
            self.error(value.span().start, Kind::NoCores);
            return None;
        }
        // As with the rules of a file, what is within the limit is checked
        // all the same, so that it is not found wanting one run later.
        if let Some(extra) = items.get(MAX_FALLBACKS) {
            self.error(extra.span().start, Kind::TooManyFallbacks);
        }
        let mut groups = Vec::with_capacity(items.len().min(MAX_FALLBACKS));
        for item in items.into_iter().take(MAX_FALLBACKS) {
            let Some(text) = self.string(item, "cores", CORES) else {
                continue;
            };
            match text.parse::<GroupExpr>() {
                Ok(group) if group.group == Group::Free && section == Section::Rule => {
                    self.error(item.span().start, Kind::FreeInRule);
                }
                Ok(group) if groups.contains(&group) => {
                    self.error(item.span().start, Kind::RepeatedGroup(group.to_string()));
                }
                Ok(group) => groups.push(group),
                Err(error) => self.error(item.span().start, Kind::Group(error)),
            }
        }
        (self.errors.len() == errors_before).then_some(groups)
    }

    fn schema(&mut self, value: &Value<'_>) {
        let DeValue::Integer(number) = value.get_ref() else {
            self.wrong_type(value, "schema", "a whole number");
            return;
        };
        if i64::from_str_radix(number.as_str(), number.radix()) != Ok(SCHEMA) {
            let kind = Kind::UnsupportedSchema(number.as_str().to_owned());
            self.error(value.span().start, kind);
        }
    }

    fn rules(&mut self, value: &Value<'_>) -> Vec<Rule> {
        const EXPECTED: &str = "a list of tables, each starting with [[rule]]";
        let DeValue::Array(items) = value.get_ref() else {
            self.wrong_type(value, "rule", EXPECTED);
            return Vec::new();
        };
        if let Some(extra) = items.get(MAX_RULES) {
            self.error(extra.span().start, Kind::TooManyRules);
        }
        let mut rules = Vec::with_capacity(items.len().min(MAX_RULES));
        for item in items.iter().take(MAX_RULES) {
            if let DeValue::Table(table) = item.get_ref() {
                rules.extend(self.rule(table, item.span().start));
            } else {
                self.wrong_type(item, "rule", EXPECTED);
            }
        }
        rules
    }

    fn rule(&mut self, table: &DeTable<'_>, at: usize) -> Option<Rule> {
        let errors_before = self.errors.len();
        let [name, path, cores, priority, main, game] = self.fields(table, Section::Rule);
        let matcher = match (name, path) {
            (Some(name), None) => self.pattern(name, "name", Matcher::name),
            (None, Some(path)) => self.pattern(path, "path", Matcher::path),
            (Some(name), Some(path)) => {
                self.error(at, Kind::TwoMatchers);
                // Which of the two stays is not for corelane to say, so
                // what is wrong with either is said now, not once the
                // other is gone.
                self.pattern(name, "name", Matcher::name);
                self.pattern(path, "path", Matcher::path);
                None
            }
            (None, None) => {
                self.error(at, Kind::NoMatcher);
                None
            }
        };
        let cores = if let Some(cores) = cores {
            self.cores(cores, Section::Rule)
        } else {
            let kind = Kind::MissingKey {
                section: Section::Rule,
                key: "cores",
            };
            self.error(at, kind);
            None
        };
        let priority = priority.and_then(|priority| self.word(priority, "priority"));
        if let (Some(_), Some(game)) = (main, game) {
            self.error(game.span().start, Kind::MainAndGame);
        }
        let main = main.and_then(|main| self.boolean(main, "main"));
        let game = game.and_then(|game| self.boolean(game, "game"));
        if self.errors.len() != errors_before {
            return None;
        }
        Some(Rule {
            matcher: matcher?,
            cores: cores?,
            priority,
            main: main.or(game).unwrap_or(false),
            line: self.lines.locate(at).0,
        })
    }

    /// Reads `[background]`. `no_main` says that every rule of the file was
    /// read and none of them is for a main program.
    fn background(&mut self, value: &Value<'_>, no_main: bool) -> Option<Background> {
        let at = value.span().start;
        let errors_before = self.errors.len();
        let DeValue::Table(table) = value.get_ref() else {
            self.wrong_type(value, "background", "one table, written [background]");
            return None;
        };
        let [cores, when] = self.fields(table, Section::Background);
        let keys_known = self.errors.len() == errors_before;
        let cores = if let Some(cores) = cores {
            self.cores(cores, Section::Background)
        } else {
            let kind = Kind::MissingKey {
                section: Section::Background,
                key: "cores",
            };
            self.error(at, kind);
            None
        };
        let when = match when {
            Some(when) => self.word(when, "when"),
            None => Some(When::default()),
        };
        // A table that waits for a program no rule marks would never do
        // anything. That is only said where it is known what the table
        // waits for: a key that is not known may be `when`, misspelt. What
        // else is wrong with the table, or with the file, has no bearing.
        if no_main && keys_known && when == Some(When::MainRunning) {
            self.error(at, Kind::BackgroundWithoutMain);
        }
        if self.errors.len() != errors_before {
            return None;
        }
        Some(Background {
            cores: cores?,
            when: when?,
            line: self.lines.locate(at).0,
        })
    }

    fn hotkey(&mut self, value: &Value<'_>, key: &'static str) -> Option<Hotkey> {
        let text = self.string(
            value,
            key,
            "a key combination in quotes, like \"Ctrl+Alt+F9\"",
        )?;
        match text.parse() {
            Ok(hotkey) => Some(hotkey),
            Err(error) => {
                self.error(value.span().start, Kind::Hotkey { key, error });
                None
            }
        }
    }

    fn hotkeys(&mut self, value: &Value<'_>) -> Hotkeys {
        let mut hotkeys = Hotkeys::default();
        let DeValue::Table(table) = value.get_ref() else {
            self.wrong_type(value, "hotkeys", "one table, written [hotkeys]");
            return hotkeys;
        };
        let [pause, reload] = self.fields(table, Section::Hotkeys);
        hotkeys.pause = pause.and_then(|pause| self.hotkey(pause, "pause"));
        hotkeys.reload = reload.and_then(|reload| self.hotkey(reload, "reload"));
        if let (Some(first), Some(second), Some(value)) = (hotkeys.pause, hotkeys.reload, reload)
            && first == second
        {
            self.error(value.span().start, Kind::RepeatedHotkey(second.to_string()));
        }
        hotkeys
    }

    /// Reads the file as a whole.
    ///
    /// Every problem found is reported, with one exception: that
    /// `[background]` waits for a main program which no rule marks is held back
    /// unless every rule was read. A rule that was dropped for a problem of
    /// its own may be for one, and so may a rule under a key that is not
    /// known here, such as `rule` misspelt. Saying "mark them" of a file
    /// that does would send its writer looking for a second mistake
    /// where there is one.
    fn root(&mut self, table: &DeTable<'_>) -> Config {
        let errors_before = self.errors.len();
        let [schema, rule, background, hotkeys] = self.fields(table, Section::Top);
        let mut rules_read = self.errors.len() == errors_before;
        let mut config = Config {
            rules: Vec::new(),
            background: None,
            hotkeys: Hotkeys::default(),
        };
        if let Some(hotkeys) = hotkeys {
            config.hotkeys = self.hotkeys(hotkeys);
        }
        if let Some(schema) = schema {
            self.schema(schema);
        }
        if let Some(rule) = rule {
            let errors_before = self.errors.len();
            config.rules = self.rules(rule);
            rules_read &= self.errors.len() == errors_before;
        }
        if let Some(background) = background {
            let no_main = rules_read && !config.rules.iter().any(|rule| rule.main);
            config.background = self.background(background, no_main);
        }
        config
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;
    use crate::config::{HotkeyError, Named};
    use crate::topology::ParseGroupError;

    fn group(text: &str) -> GroupExpr {
        text.parse().unwrap()
    }

    /// The problems in `text` as `(line, column, kind)`.
    fn problems(text: &str) -> Vec<(usize, usize, Kind)> {
        Config::parse(text)
            .unwrap_err()
            .into_iter()
            .map(|error| (error.line, error.column, error.kind))
            .collect()
    }

    /// A file of `count` lines, each setting a key the format does not have.
    fn unknown_keys(count: usize) -> String {
        let mut text = String::new();
        for n in 0..count {
            let _ = writeln!(text, "x{n}=0");
        }
        text
    }

    /// The only problem in `text`.
    fn problem(text: &str) -> (usize, usize, Kind) {
        let mut all = problems(text);
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0)
    }

    #[test]
    fn reads_every_key() {
        let config = Config::parse(
            r#"
schema = 1

[[rule]]
name = "game.exe"
cores = "cache"
game = true

[[rule]]
path = '**\steamapps\common\**'
cores = ["cache:no-core0", "p-cores"]
priority = "above-normal"

[background]
cores = "freq"
when = "always"
"#,
        )
        .unwrap();

        assert_eq!(
            config.rules(),
            [
                Rule {
                    matcher: Matcher::name("game.exe").unwrap(),
                    cores: vec![group("cache")],
                    priority: None,
                    main: true,
                    line: 4,
                },
                Rule {
                    matcher: Matcher::path(r"**\steamapps\common\**").unwrap(),
                    cores: vec![group("cache:no-core0"), group("p-cores")],
                    priority: Some(Priority::AboveNormal),
                    main: false,
                    line: 9,
                },
            ]
        );
        assert_eq!(
            config.background(),
            Some(&Background {
                cores: vec![group("freq")],
                when: When::Always,
                line: 14,
            })
        );
    }

    #[test]
    fn every_listed_key_is_one_the_parser_takes_apart() {
        // `fields` reports a listed key it has no slot for as unknown, which
        // would make a documented key unusable; these counts are the slots.
        assert_eq!(Section::Top.keys().len(), 4);
        assert_eq!(Section::Rule.keys().len(), 6);
        assert_eq!(Section::Background.keys().len(), 2);
        assert_eq!(Section::Hotkeys.keys().len(), 2);
    }

    #[test]
    fn an_empty_file_is_a_configuration_that_does_nothing() {
        for text in ["", "\n# nothing yet\n", "schema = 1\n"] {
            let config = Config::parse(text).unwrap();
            assert_eq!(config.rules(), []);
            assert_eq!(config.background(), None);
        }
    }

    #[test]
    fn background_waits_for_a_game_unless_told_otherwise() {
        let config = Config::parse(
            "[[rule]]\nname = 'g.exe'\ncores = 'cache'\ngame = true\n[background]\ncores = 'freq'\n",
        )
        .unwrap();
        assert_eq!(config.background().unwrap().when, When::MainRunning);
    }

    #[test]
    fn a_byte_order_mark_is_ignored() {
        let config = Config::parse("\u{feff}[[rule]]\nname = 'a.exe'\ncores = 'all'\n").unwrap();
        assert_eq!(config.rules().len(), 1);
        assert_eq!(config.rules()[0].line, 1);
        // Columns do not count the mark either.
        assert_eq!(
            problem("\u{feff}nope = 1\n"),
            (
                1,
                1,
                Kind::UnknownKey {
                    key: "nope".to_owned(),
                    section: Section::Top
                }
            )
        );
    }

    #[test]
    fn inline_tables_are_tables_too() {
        let config = Config::parse(
            "rule = [{ name = 'a.exe', cores = 'all' }]\nbackground = { cores = 'all', when = 'always' }\n",
        )
        .unwrap();
        assert_eq!(config.rules().len(), 1);
        assert!(config.background().is_some());
    }

    #[test]
    fn words_round_trip() {
        fn check<T: Word + PartialEq + std::fmt::Debug>(as_str: fn(T) -> &'static str) {
            assert_eq!(T::ALL.len(), T::WORDS.len());
            for (value, word) in T::ALL.iter().zip(T::WORDS) {
                assert_eq!(as_str(*value), *word);
            }
        }
        check(Priority::as_str);
        check(When::as_str);
    }

    #[test]
    fn main_programs_have_an_earlier_name() {
        let rule = |more: &str| format!("[[rule]]\nname = 'a.exe'\ncores = 'all'\n{more}\n");
        let background = |more: &str| format!("[background]\ncores = 'freq'\n{more}\n");
        for (key, when) in [("main", "main-running"), ("game", "game-running")] {
            let when = background(&format!("when = '{when}'"));
            let config = Config::parse(&(rule(&format!("{key} = true")) + &when)).unwrap();
            assert!(config.rules()[0].main);
            assert_eq!(config.background().unwrap().when, When::MainRunning);
            let config = Config::parse(&rule(&format!("{key} = false"))).unwrap();
            assert!(!config.rules()[0].main);
        }
        for both in ["main = true\ngame = true", "main = true\ngame = false"] {
            assert_eq!(problem(&rule(both)), (5, 8, Kind::MainAndGame));
        }
    }

    #[test]
    fn only_the_background_takes_what_is_free() {
        let text = "[[rule]]\nname = 'a.exe'\ncores = 'all'\nmain = true\n\
                    [background]\ncores = ['free:no-core0', '24-31']\n";
        let config = Config::parse(text).unwrap();
        let cores = &config.background().unwrap().cores;
        assert_eq!(cores, &[group("free:no-core0"), group("24-31")]);
        let text = "[[rule]]\nname = 'a.exe'\ncores = ['cache', 'free']\n";
        assert_eq!(problem(text), (3, 19, Kind::FreeInRule));
        // Whatever else is wrong with the list.
        let text = "[[rule]]\nname = 'a.exe'\ncores = [\n'free',\n'oops']\n";
        let unknown = ParseGroupError::UnknownGroup("oops".to_owned());
        assert_eq!(
            problems(text),
            [(4, 1, Kind::FreeInRule), (5, 1, Kind::Group(unknown))]
        );
    }

    #[test]
    fn invalid_toml_is_reported_where_the_parser_found_it() {
        let (line, column, kind) = problem("[[rule]]\nname = game.exe\n");
        assert_eq!((line, column), (2, 8));
        assert!(matches!(kind, Kind::Syntax { .. }), "{kind:?}");

        let (line, _, kind) = problem("[[rule]]\nname = 'a'\nname = 'b'\n");
        assert_eq!(line, 3);
        assert_eq!(
            kind,
            Kind::Syntax {
                message: "duplicate key".to_owned(),
                hint: None
            }
        );

        // Nothing else is said of such a file: what the rest of it means is
        // not known until it is TOML.
        let (line, _, kind) = problem("schema = 2\n[[rule]]\nname = game.exe\ncores = 'nope'\n");
        assert_eq!(line, 3);
        assert!(matches!(kind, Kind::Syntax { .. }), "{kind:?}");
    }

    #[test]
    fn cpu_numbers_without_quotes_get_a_hint() {
        for line in [
            "cores = 0-15",
            "cores = 2-15",
            "cores=2-15,20",
            "  cores = [0-7, 16-23]",
            "cores = [\"cache\", 0-15]",
        ] {
            let message = syntax_message(line);
            assert!(
                message.ends_with("; write CPU numbers in quotes, like cores = \"0-15\""),
                "{line}: {message}"
            );
        }
        for line in [
            "cores = \"0-7, 16-23\"",
            "name = 7zip.exe",
            "cores = cache",
            "cores = 'all'",
            "a = 0-15",
        ] {
            let message = syntax_message(&format!("{line} x"));
            assert!(!message.contains("CPU numbers"), "{line}: {message}");
        }
    }

    #[test]
    fn the_hint_about_quotes_covers_a_list_over_several_lines() {
        let hint = |lines: &str| {
            let errors = Config::parse(&format!("[[rule]]\n{lines}\n")).unwrap_err();
            matches!(
                errors[0].kind,
                Kind::Syntax {
                    hint: Some(SyntaxHint::Numbers),
                    ..
                }
            )
        };
        assert!(hint("cores = [ # both\n  \"cache\",\n  0-15,\n]"));
        assert!(!hint("cores = [\n  \"0-15\",\n  cache,\n]"));
        assert!(!hint("name = [\n  0-15,\n]"));
    }

    /// The message for the only problem of a rule whose second line is
    /// `line`, which must be a problem with the TOML itself on that line.
    fn syntax_message(line: &str) -> String {
        let errors = Config::parse(&format!("[[rule]]\n{line}\ncores = 'all'\n")).unwrap_err();
        assert_eq!(errors.len(), 1, "{line}: {errors:?}");
        assert_eq!(errors[0].line, 2, "{line}");
        assert!(matches!(errors[0].kind, Kind::Syntax { .. }), "{line}");
        errors[0].to_string()
    }

    #[test]
    fn a_windows_path_in_double_quotes_gets_a_hint() {
        for line in [
            // No escape begins with `G`.
            r#"path = "C:\Games\game.exe""#,
            // `U`, `u` and `x` begin one, and want digits after them.
            r#"path = "C:\Users\me\Games\**""#,
            r#"path = "C:\utils\tool.exe""#,
            r#"path = "C:\xampp\php\php.exe""#,
            // The last backslash takes the closing quotation mark with it.
            r#"path = "C:\Games\""#,
            r#"path = "D:\""#,
            r#"path = """C:\Games\**""""#,
        ] {
            let message = syntax_message(line);
            assert!(
                message.ends_with(
                    "; write Windows paths in single quotes, like 'C:\\Games\\**', or with \
                     forward slashes"
                ),
                "{line}: {message}"
            );
        }

        // Escapes that happen to be valid turn into control characters.
        assert_eq!(
            problem("[[rule]]\npath = \"C:\\bin\\tool.exe\"\ncores = 'all'\n"),
            (
                2,
                8,
                Kind::Pattern {
                    key: "path",
                    error: PatternError::ControlCharacter
                }
            )
        );
    }

    #[test]
    fn the_hint_about_windows_paths_is_only_given_where_a_backslash_is_at_fault() {
        for line in [
            // Nothing in quotes at all.
            "name = game.exe",
            // Double quotes without a backslash.
            r#"name = "game.exe"#,
            r#"name = "game.exe" cores"#,
            // A backslash where it is only a backslash.
            r"path = 'C:\Games\**' cores",
            r"path = 'C:\Games\**",
            // A path written as TOML wants it, and a mistake after it.
            r#"path = "C:\\Games\\**" cores"#,
            r#"path = "C:/Games/**" cores # not "C:\Games\**""#,
        ] {
            let message = syntax_message(line);
            assert!(!message.contains("single quotes"), "{line}: {message}");
        }
    }

    #[test]
    fn what_follows_a_backslash_in_double_quotes_is_told_from_the_text() {
        // Whether the first `^` of `marked` is at such a place, in the text
        // without the mark.
        let follows = |marked: &str| {
            let offset = marked.find('^').unwrap();
            follows_backslash_in_quotes(&marked.replacen('^', "", 1), offset)
        };

        // In double quotes, from the backslash on, the closing mark included.
        assert!(follows(r#"path = "C:\^Games""#));
        assert!(follows(r#"path = "C:\Games^""#));
        assert!(!follows(r#"path = "C:^\Games""#));
        assert!(!follows(r#"path = ^"C:\Games""#));
        assert!(!follows(r#"path = "C:\Games"^"#));
        assert!(!follows(r#"path = "C:\Games" ^oops"#));
        assert!(!follows(r#"name = "game^.exe""#));
        // A string that is not closed breaks off at the end of its line, or
        // of the text.
        assert!(follows("path = \"C:\\Games\\\"^\ncores = 'all'\n"));
        assert!(follows(r#"path = "C:\Games^"#));
        assert!(!follows("path = \"C:\\Games\\\"\n^cores = 'all'\n"));
        assert!(!follows("path = \"C:\\Games\\\"\ncores = \"^all\"\n"));
        // An escaped quotation mark or backslash closes nothing.
        assert!(follows(r#"x = "a\"b^c""#));
        assert!(!follows(r#"x = "a\\"^"#));
        assert!(!follows(r#"x = "a\\" "b^c""#));

        // Between apostrophes a backslash is a backslash and a quotation
        // mark opens nothing.
        assert!(!follows(r"path = 'C:\^Games'"));
        assert!(!follows(r#"x = 'a"b\' y = ^1"#));
        assert!(follows(r#"x = 'a"b' y = "c\^d""#));
        assert!(!follows("x = '''a\n\"b\\''''' y = ^1"));
        assert!(follows("x = '''a\n\"b\\''''' y = \"c\\^d\""));
        // Neither does one in a comment, or inside a word.
        assert!(!follows("# \"C:\\Games\nname = ^game.exe"));
        assert!(follows("# it's \"here\npath = \"C:\\^Games\""));
        assert!(!follows(r#"name = game"\^exe"#));

        // Strings of several lines: three marks open and close them, and one
        // or two more may come right before the end.
        assert!(follows("x = \"\"\"\nC:\\^Games\n\"\"\""));
        assert!(follows("x = \"\"\"a\\b \"quoted\" ^c\"\"\""));
        assert!(!follows("x = \"\"\"a\\b\"\"\"\"\" ^c"));
        assert!(!follows("x = \"\"\"a\\b\"\"\"\"\" y = \"^c\""));
        assert!(follows("x = \"\"\"a\\\"\"\"^b"));

        // Offsets the text does not have are nowhere.
        assert!(!follows_backslash_in_quotes("", 0));
        assert!(!follows_backslash_in_quotes(r#"x = "a\b""#, 99));
    }

    #[test]
    fn unknown_keys_are_errors_everywhere() {
        assert_eq!(
            problems(
                "rules = 1\n[[rule]]\nname = 'a.exe'\ncores = 'all'\ncore = 'x'\n[background]\ncores = 'all'\nwhen = 'always'\npriority = 'normal'\n"
            ),
            [
                (
                    1,
                    1,
                    Kind::UnknownKey {
                        key: "rules".to_owned(),
                        section: Section::Top
                    }
                ),
                (
                    5,
                    1,
                    Kind::UnknownKey {
                        key: "core".to_owned(),
                        section: Section::Rule
                    }
                ),
                (
                    9,
                    1,
                    Kind::UnknownKey {
                        key: "priority".to_owned(),
                        section: Section::Background
                    }
                ),
            ]
        );
    }

    #[test]
    fn schema_must_be_the_one_this_build_reads() {
        assert_eq!(
            problem("schema = 2\n"),
            (1, 10, Kind::UnsupportedSchema("2".to_owned()))
        );
        assert_eq!(
            problem("schema = 99999999999999999999\n").2,
            Kind::UnsupportedSchema("99999999999999999999".to_owned())
        );
        assert_eq!(
            problem("schema = '1'\n"),
            (
                1,
                10,
                Kind::WrongType {
                    key: "schema",
                    expected: "a whole number",
                    found: "text"
                }
            )
        );
    }

    #[test]
    fn a_rule_needs_exactly_one_matcher() {
        assert_eq!(
            problem("\n[[rule]]\ncores = 'all'\n"),
            (2, 1, Kind::NoMatcher)
        );
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\npath = 'C:/a.exe'\ncores = 'all'\n"),
            (1, 1, Kind::TwoMatchers)
        );
    }

    #[test]
    fn a_rule_with_two_matchers_has_both_of_them_checked() {
        // Whichever is kept, it is known to be wrong before the next run.
        assert_eq!(
            problems("[[rule]]\nname = 'Games/a.exe'\npath = 'steamapps/**'\ncores = 'all'\n"),
            [
                (1, 1, Kind::TwoMatchers),
                (
                    2,
                    8,
                    Kind::Pattern {
                        key: "name",
                        error: PatternError::NameIsPath
                    }
                ),
                (
                    3,
                    8,
                    Kind::Pattern {
                        key: "path",
                        error: PatternError::PathNotAnchored
                    }
                ),
            ]
        );
        assert_eq!(
            problems("[[rule]]\nname = 'a.exe'\npath = 7\ncores = 'all'\n"),
            [
                (1, 1, Kind::TwoMatchers),
                (
                    3,
                    8,
                    Kind::WrongType {
                        key: "path",
                        expected: TEXT,
                        found: "a whole number"
                    }
                ),
            ]
        );
    }

    #[test]
    fn a_rule_needs_cores() {
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\n"),
            (
                1,
                1,
                Kind::MissingKey {
                    section: Section::Rule,
                    key: "cores"
                }
            )
        );
        assert_eq!(
            problem("[background]\nwhen = 'always'\n"),
            (
                1,
                1,
                Kind::MissingKey {
                    section: Section::Background,
                    key: "cores"
                }
            )
        );
    }

    #[test]
    fn patterns_are_validated() {
        assert_eq!(
            problem("[[rule]]\nname = 'Games/a.exe'\ncores = 'all'\n"),
            (
                2,
                8,
                Kind::Pattern {
                    key: "name",
                    error: PatternError::NameIsPath
                }
            )
        );
        assert_eq!(
            problem("[[rule]]\npath = 'steamapps/**'\ncores = 'all'\n"),
            (
                2,
                8,
                Kind::Pattern {
                    key: "path",
                    error: PatternError::PathNotAnchored
                }
            )
        );
    }

    #[test]
    fn cores_must_name_known_groups() {
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\ncores = 'vcache'\n"),
            (
                3,
                9,
                Kind::Group(ParseGroupError::UnknownGroup("vcache".to_owned()))
            )
        );
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\ncores = ['cache', 'cache:smt']\n"),
            (
                3,
                19,
                Kind::Group(ParseGroupError::UnknownModifier("smt".to_owned()))
            )
        );
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\ncores = []\n"),
            (3, 9, Kind::NoCores)
        );
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\ncores = ['cache', 'freq', 'cache']\n"),
            (3, 27, Kind::RepeatedGroup("cache".to_owned()))
        );
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\ncores = 3\n"),
            (
                3,
                9,
                Kind::WrongType {
                    key: "cores",
                    expected: CORES,
                    found: "a whole number"
                }
            )
        );
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\ncores = ['cache', true]\n"),
            (
                3,
                19,
                Kind::WrongType {
                    key: "cores",
                    expected: CORES,
                    found: "true or false"
                }
            )
        );
    }

    #[test]
    fn a_cores_list_has_a_length_limit() {
        let groups: Vec<String> = (0..=MAX_FALLBACKS).map(|n| format!("'ccd{n}'")).collect();
        let ok = format!(
            "[[rule]]\nname = 'a.exe'\ncores = [{}]\n",
            groups[..MAX_FALLBACKS].join(", ")
        );
        assert_eq!(
            Config::parse(&ok).unwrap().rules()[0].cores.len(),
            MAX_FALLBACKS
        );
        assert_eq!(
            Config::parse(&ok).unwrap().rules()[0].cores[1],
            Group::Ccd(1).into()
        );
        let too_many = format!(
            "[[rule]]\nname = 'a.exe'\ncores = [{}]\n",
            groups.join(", ")
        );
        assert_eq!(problem(&too_many).2, Kind::TooManyFallbacks);
    }

    #[test]
    fn the_groups_within_the_limit_are_checked_in_a_list_that_is_too_long() {
        let mut groups: Vec<String> = (0..=MAX_FALLBACKS).map(|n| format!("'ccd{n}'")).collect();
        groups[1] = "'vcache'".to_owned();
        groups[3] = "'ccd0'".to_owned();
        // What is past the limit is not looked at.
        groups[MAX_FALLBACKS] = "'nope'".to_owned();
        let kinds: Vec<Kind> = problems(&format!(
            "[[rule]]\nname = 'a.exe'\ncores = [{}]\n",
            groups.join(", ")
        ))
        .into_iter()
        .map(|(_, _, kind)| kind)
        .collect();
        assert_eq!(
            kinds,
            [
                Kind::Group(ParseGroupError::UnknownGroup("vcache".to_owned())),
                Kind::RepeatedGroup("ccd0".to_owned()),
                Kind::TooManyFallbacks,
            ]
        );
    }

    #[test]
    fn words_must_be_known() {
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\ncores = 'all'\npriority = 'high'\n"),
            (
                4,
                12,
                Kind::UnknownValue {
                    key: "priority",
                    value: "high".to_owned(),
                    expected: Priority::WORDS
                }
            )
        );
        assert_eq!(
            problem("[background]\ncores = 'all'\nwhen = 'gaming'\n").2,
            Kind::UnknownValue {
                key: "when",
                value: "gaming".to_owned(),
                expected: When::WORDS
            }
        );
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\ncores = 'all'\ngame = 'yes'\n"),
            (
                4,
                8,
                Kind::WrongType {
                    key: "game",
                    expected: "true or false",
                    found: "text"
                }
            )
        );
    }

    #[test]
    fn sections_must_have_the_right_shape() {
        assert_eq!(
            problem("[rule]\nname = 'a.exe'\ncores = 'all'\n").2,
            Kind::WrongType {
                key: "rule",
                expected: "a list of tables, each starting with [[rule]]",
                found: "a table"
            }
        );
        assert_eq!(
            problem("rule = ['a.exe']\n").2,
            Kind::WrongType {
                key: "rule",
                expected: "a list of tables, each starting with [[rule]]",
                found: "text"
            }
        );
        assert_eq!(
            problem("[[background]]\ncores = 'all'\n").2,
            Kind::WrongType {
                key: "background",
                expected: "one table, written [background]",
                found: "a list"
            }
        );
    }

    #[test]
    fn background_that_waits_for_a_game_needs_a_game() {
        assert_eq!(
            problem("[[rule]]\nname = 'a.exe'\ncores = 'all'\n\n[background]\ncores = 'freq'\n"),
            (5, 1, Kind::BackgroundWithoutMain)
        );
        assert!(Config::parse("[background]\ncores = 'freq'\nwhen = 'always'\n").is_ok());
    }

    /// The lines of the problems in `text`, and whether one of them is that
    /// `[background]` has no game to wait for.
    fn lines_and_no_game(text: &str) -> (Vec<usize>, bool) {
        let found = problems(text);
        let no_game = found
            .iter()
            .any(|(_, _, kind)| *kind == Kind::BackgroundWithoutMain);
        (found.iter().map(|(line, _, _)| *line).collect(), no_game)
    }

    #[test]
    fn a_background_without_a_game_is_reported_with_problems_it_has_nothing_to_do_with() {
        // A hotkey and the schema say nothing about which rules are games.
        assert_eq!(
            problems(
                "schema = 2\n[[rule]]\nname = 'a.exe'\ncores = 'all'\n\n\
                 [background]\ncores = 'freq'\n\n[hotkeys]\npause = 'P'\n"
            ),
            [
                (1, 10, Kind::UnsupportedSchema("2".to_owned())),
                (6, 1, Kind::BackgroundWithoutMain),
                (
                    10,
                    9,
                    Kind::Hotkey {
                        key: "pause",
                        error: HotkeyError::NeedsModifier
                    }
                ),
            ]
        );
        // Neither does what else is wrong with the table itself.
        assert_eq!(
            lines_and_no_game("[background]\ncores = 'nope'\nwhen = 'game-running'\n"),
            (vec![1, 2], true)
        );
        assert_eq!(lines_and_no_game("[background]\n"), (vec![1, 1], true));
    }

    #[test]
    fn a_background_without_a_game_is_held_back_while_a_problem_may_be_the_cause() {
        let background = "[background]\ncores = 'freq'\n";
        for (others, lines) in [
            // A rule with a problem may be the game, whether or not it says so.
            (
                "[[rule]]\nname = 'a.exe'\ncores = 'nope'\ngame = true\n",
                [3],
            ),
            (
                "[[rule]]\nname = 'a.exe'\ncores = 'all'\ngmae = true\n",
                [4],
            ),
            ("rule = 'a.exe'\n", [1]),
            // So may a rule under a key that is `rule` misspelt.
            (
                "[[rules]]\nname = 'a.exe'\ncores = 'all'\ngame = true\n",
                [1],
            ),
        ] {
            let found = lines_and_no_game(&format!("{others}{background}"));
            assert_eq!(found, (lines.to_vec(), false), "{others}");
        }
        // A key of the table that is not known may be `when`, and a `when`
        // that is not a word it takes says nothing either.
        assert_eq!(
            lines_and_no_game("[background]\ncores = 'freq'\nwhne = 'always'\n"),
            (vec![3], false)
        );
        assert_eq!(
            lines_and_no_game("[background]\ncores = 'freq'\nwhen = 'allways'\n"),
            (vec![3], false)
        );
        assert_eq!(
            lines_and_no_game("[background]\ncores = 'freq'\nwhen = 1\n"),
            (vec![3], false)
        );
    }

    #[test]
    fn every_problem_is_reported_in_file_order() {
        let found = problems(
            "schema = 3\n[[rule]]\nname = ''\ncores = 'nope'\npriority = 1\n[[rule]]\n[background]\ncores = []\nwhen = 'never'\n",
        );
        let lines: Vec<usize> = found.iter().map(|(line, _, _)| *line).collect();
        assert_eq!(lines, [1, 3, 4, 5, 6, 6, 8, 9]);
    }

    #[test]
    fn a_rule_with_a_problem_is_dropped_whole() {
        // Both problems of the first rule are reported, none for the second.
        let found = problems(
            "[[rule]]\nname = 'a.exe'\ncores = 'nope'\nextra = 1\n[[rule]]\nname = 'b.exe'\ncores = 'all'\n",
        );
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn the_number_of_rules_is_limited() {
        let rule = "[[rule]]\nname = 'a.exe'\ncores = 'all'\n";
        let config = Config::parse(&rule.repeat(MAX_RULES)).unwrap();
        assert_eq!(config.rules().len(), MAX_RULES);
        assert_eq!(
            problem(&rule.repeat(MAX_RULES + 1)),
            (MAX_RULES * 3 + 1, 1, Kind::TooManyRules)
        );
    }

    #[test]
    fn the_size_of_the_file_is_limited() {
        let padding = "#".repeat(MAX_CONFIG_BYTES + 1);
        assert_eq!(problem(&padding), (1, 1, Kind::TooLarge));
        assert!(Config::parse(&padding[1..]).is_ok());

        // A byte order mark is part of the file, so it counts.
        let marked = format!("\u{feff}{}", &padding[1..]);
        assert_eq!(problem(&marked), (1, 1, Kind::TooLarge));
        let marked = format!("\u{feff}{}", &padding[4..]);
        assert_eq!(marked.len(), MAX_CONFIG_BYTES);
        assert!(Config::parse(&marked).is_ok());
    }

    #[test]
    fn deeply_nested_values_are_refused_not_followed() {
        let text = format!("x = {}{}\n", "[".repeat(5000), "]".repeat(5000));
        assert!(matches!(problem(&text).2, Kind::Syntax { .. }));
    }

    #[test]
    fn positions_count_characters_not_bytes() {
        let position = |text, offset| Locator::new(text).locate(offset);
        assert_eq!(position("żółw = 1", 8), (1, 6));
        assert_eq!(position("a\r\nb = 1", 5), (2, 3));
        assert_eq!(position("ż", 1), (1, 1));
        assert_eq!(position("ab", 99), (1, 3));
    }

    #[test]
    fn a_locator_reads_on_and_starts_over_when_asked_to_go_back() {
        let mut locator = Locator::new("ab\ncd\nef");
        assert_eq!(locator.locate(4), (2, 2));
        assert_eq!(locator.locate(4), (2, 2));
        assert_eq!(locator.locate(7), (3, 2));
        assert_eq!(locator.locate(0), (1, 1));
        assert_eq!(locator.locate(3), (2, 1));
    }

    #[test]
    fn a_flood_of_problems_is_located_in_one_pass_and_cut_short() {
        // Looking every problem up from the start of the file would take
        // minutes here; this is the cheapest hostile file there is.
        const KEYS: usize = 100_000;
        let text = unknown_keys(KEYS);
        assert!(text.len() < MAX_CONFIG_BYTES);

        let found = problems(&text);
        assert_eq!(found.len(), MAX_PROBLEMS + 1);
        for (at, (line, column, kind)) in found[..MAX_PROBLEMS].iter().enumerate() {
            assert_eq!((*line, *column), (at + 1, 1));
            assert_eq!(
                *kind,
                Kind::UnknownKey {
                    key: format!("x{at}"),
                    section: Section::Top
                }
            );
        }
        assert_eq!(
            found[MAX_PROBLEMS],
            (MAX_PROBLEMS + 1, 1, Kind::More(KEYS - MAX_PROBLEMS))
        );
    }

    #[test]
    fn many_problems_on_one_line_keep_their_columns() {
        const KEYS: usize = 20_000;
        let mut text = String::from("rule = [{ ");
        let mut columns = Vec::new();
        for n in 0..KEYS {
            columns.push(text.len() + 1);
            let _ = write!(text, "k{n} = 0, ");
        }
        text.push_str("cores = 'all' }]\n");

        let found = problems(&text);
        assert_eq!(found.len(), MAX_PROBLEMS + 1);
        // The rule itself has no matcher; that is found at its opening brace.
        assert_eq!(found[0], (1, 9, Kind::NoMatcher));
        for (at, (line, column, kind)) in found[1..MAX_PROBLEMS].iter().enumerate() {
            assert_eq!((*line, *column), (1, columns[at]));
            assert_eq!(
                *kind,
                Kind::UnknownKey {
                    key: format!("k{at}"),
                    section: Section::Rule
                }
            );
        }
        assert_eq!(
            found[MAX_PROBLEMS],
            (
                1,
                columns[MAX_PROBLEMS - 1],
                Kind::More(KEYS + 1 - MAX_PROBLEMS)
            )
        );
    }

    #[test]
    fn exactly_the_most_problems_are_all_listed() {
        let text = unknown_keys(MAX_PROBLEMS);
        let found = problems(&text);
        assert_eq!(found.len(), MAX_PROBLEMS);
        assert!(
            found
                .iter()
                .all(|(_, _, kind)| !matches!(kind, Kind::More(_)))
        );
    }

    #[test]
    fn messages_are_safe_to_print() {
        let errors = Config::parse("\"bad\\u0007key\\u001b[31m\" = 1\n").unwrap_err();
        let message = errors[0].to_string();
        assert!(!message.chars().any(char::is_control), "{message:?}");
        assert!(message.starts_with("line 1, column 1: unknown key"));

        // Nor does what turns the text around, or hides in it.
        let errors = Config::parse("\"a\\u202Eb\\u200Bc\" = 1\n").unwrap_err();
        let message = errors[0].to_string();
        assert!(!message.contains(['\u{202e}', '\u{200b}']), "{message:?}");
        assert!(message.contains("a\u{fffd}b\u{fffd}c"), "{message:?}");

        let long = format!("{} = 1\n", "k".repeat(5000));
        let message = Config::parse(&long).unwrap_err()[0].to_string();
        assert!(message.chars().count() < 500, "{}", message.len());
    }

    #[test]
    fn hotkeys_are_read() {
        let config =
            Config::parse("[hotkeys]\npause = 'Ctrl+Alt+F9'\nreload = 'alt + ctrl + f10'\n")
                .unwrap();
        let written = |hotkey: Option<Hotkey>| hotkey.map(|hotkey| hotkey.to_string());
        assert_eq!(
            written(config.hotkeys().pause).as_deref(),
            Some("Ctrl+Alt+F9")
        );
        assert_eq!(
            written(config.hotkeys().reload).as_deref(),
            Some("Ctrl+Alt+F10")
        );

        let one = Config::parse("[hotkeys]\nreload = 'F13'\n").unwrap();
        assert_eq!(one.hotkeys().pause, None);
        assert_eq!(written(one.hotkeys().reload).as_deref(), Some("F13"));

        assert!(Config::parse("").unwrap().hotkeys().is_empty());
        assert!(Config::parse("[hotkeys]\n").unwrap().hotkeys().is_empty());
    }

    #[test]
    fn hotkeys_must_be_key_combinations() {
        assert_eq!(
            problem("[hotkeys]\npause = 'P'\n"),
            (
                2,
                9,
                Kind::Hotkey {
                    key: "pause",
                    error: HotkeyError::NeedsModifier
                }
            )
        );
        assert_eq!(
            problem("[hotkeys]\nreload = 'Ctrl+Escape'\n").2,
            Kind::Hotkey {
                key: "reload",
                error: HotkeyError::Unknown("Escape".to_owned())
            }
        );
        assert_eq!(
            problem("[hotkeys]\npause = 1\n").2,
            Kind::WrongType {
                key: "pause",
                expected: "a key combination in quotes, like \"Ctrl+Alt+F9\"",
                found: "a whole number",
            }
        );
        assert_eq!(
            problem("[hotkeys]\nexit = 'Ctrl+Alt+X'\n"),
            (
                2,
                1,
                Kind::UnknownKey {
                    key: "exit".to_owned(),
                    section: Section::Hotkeys
                }
            )
        );
        assert_eq!(
            problem("hotkeys = 'Ctrl+Alt+F9'\n").2,
            Kind::WrongType {
                key: "hotkeys",
                expected: "one table, written [hotkeys]",
                found: "text",
            }
        );
    }

    #[test]
    fn hotkeys_that_would_never_fire_are_problems_like_any_other() {
        assert_eq!(
            problems(
                "[hotkeys]\npause = 'Ctrl+Pause'\nreload = \"Ctrl+Alt+Delete\"\n\n\
                 [[rule]]\nname = 'a.exe'\ncores = 'nope'\n"
            ),
            [
                (
                    2,
                    9,
                    Kind::Hotkey {
                        key: "pause",
                        error: HotkeyError::Break(Named::Pause)
                    }
                ),
                (
                    3,
                    10,
                    Kind::Hotkey {
                        key: "reload",
                        error: HotkeyError::Reserved
                    }
                ),
                (
                    7,
                    9,
                    Kind::Group(ParseGroupError::UnknownGroup("nope".to_owned()))
                ),
            ]
        );
        assert_eq!(
            problem("[hotkeys]\nreload = 'ctrl + scrolllock'\n"),
            (
                2,
                10,
                Kind::Hotkey {
                    key: "reload",
                    error: HotkeyError::Break(Named::ScrollLock)
                }
            )
        );
    }

    #[test]
    fn one_key_combination_does_one_thing() {
        assert_eq!(
            problem("[hotkeys]\npause = 'Ctrl+Alt+F9'\nreload = 'alt+ctrl+f9'\n"),
            (3, 10, Kind::RepeatedHotkey("Ctrl+Alt+F9".to_owned()))
        );
        // A hotkey that is wrong in itself is not also a repeat.
        assert_eq!(
            problems("[hotkeys]\npause = 'Ctrl+Alt+F9'\nreload = 'P'\n").len(),
            1
        );
    }

    #[test]
    fn hotkeys_do_not_make_a_file_place_anything() {
        let config = Config::parse("[hotkeys]\npause = 'Ctrl+Alt+F9'\n").unwrap();
        assert_eq!(config.rules(), []);
        assert_eq!(config.background(), None);
    }

    #[test]
    fn messages_read_well() {
        let hotkeys =
            |source: &str| -> String { Config::parse(source).unwrap_err()[0].to_string() };
        assert_eq!(
            hotkeys("[hotkeys]\npause = 'Shift+P'\n"),
            "line 2, column 9: 'pause': a hotkey needs Ctrl, Alt or Win; only F13 to F24 may \
             stand alone"
        );
        assert_eq!(
            hotkeys("[hotkeys]\npause = 'Ctrl+Alt+F9'\nreload = 'Ctrl+Alt+F9'\n"),
            "line 3, column 10: Ctrl+Alt+F9 is asked for twice; one key combination can do one \
             thing"
        );
        assert_eq!(
            hotkeys("[hotkeys]\nstop = 'Ctrl+Alt+F9'\n"),
            "line 2, column 1: unknown key 'stop' in [hotkeys]; expected pause or reload"
        );
        assert_eq!(
            hotkeys("[hotkeys]\nreload = 'Ctrl+ScrollLock'\n"),
            "line 2, column 10: 'reload': with Ctrl held, Windows takes ScrollLock for Break and \
             the hotkey would never fire; use ScrollLock without Ctrl, like Alt+ScrollLock, or \
             another key, like Ctrl+Alt+F9"
        );
        let text = |source: &str| -> Vec<String> {
            Config::parse(source)
                .unwrap_err()
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        assert_eq!(
            text("[[rule]]\nname = 'a.exe'\ncores = 'all'\ncore = 1\n"),
            [
                "line 4, column 1: unknown key 'core' in [[rule]]; expected name, path, cores, \
              priority, main or game"
            ]
        );
        // There is no way to ask for a hard affinity mask: it could not be
        // taken back in full.
        assert_eq!(
            text("[[rule]]\nname = 'a.exe'\ncores = 'all'\nmode = 'affinity'\n"),
            [
                "line 4, column 1: unknown key 'mode' in [[rule]]; expected name, path, cores, \
              priority, main or game"
            ]
        );
        assert_eq!(
            text("[[rule]]\nname = 'a.exe'\ncores = 'all'\npriority = 'high'\n"),
            [
                "line 4, column 12: 'priority' cannot be 'high'; expected below-normal, normal \
              or above-normal"
            ]
        );
        assert_eq!(
            text("[[rule]]\nname = 'a.exe'\ncores = 7\n"),
            [
                "line 3, column 9: 'cores' must be a core group or CPU numbers in quotes, or a list of them, \
              not a whole number"
            ]
        );
        assert_eq!(
            text("schema = 2\n"),
            [
                "line 1, column 10: schema 2 is not supported; this version of corelane reads \
              schema 1"
            ]
        );
    }
}

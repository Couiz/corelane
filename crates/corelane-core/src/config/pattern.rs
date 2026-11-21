//! Matching programs by executable name or by path.
//!
//! Matching treats `/` and `\` alike and ignores case the way Windows does
//! for file names: character by character, never turning one character into
//! two. `?` stands for one character and `*` for any run of characters
//! inside a path component; a component that is exactly `**` stands for any
//! number of components, including none. Windows forbids `*` and `?` in file
//! names, so a pattern never needs to escape them.
//!
//! A few processes have no executable file, and Windows knows each by a
//! name alone (see [`Image`](crate::process::Image)). A name pattern is
//! compared with that name the way it is compared with a file name. A path
//! pattern matches no such process, whatever it says: there is no path to
//! compare it with, and `**`, which may stand for no folder at all, must
//! not come to stand for no path at all. That is why such a name has a
//! question of its own, [`Matcher::matches_name`], and is never put to
//! [`Matcher::matches`] as if it were a path one component long.

use std::fmt;

use super::{MAX_PATTERN_CHARS, case};

/// Which programs a rule is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Matcher {
    /// The file name of the executable, such as `game.exe`, or the name of
    /// a process that has no executable file, such as `vmmemWSL`.
    Name(Pattern),
    /// The full path of the executable, such as `**/steamapps/common/**`.
    /// A process that has no executable file has no path, and is never
    /// matched.
    Path(Pattern),
}

/// A name or path pattern that passed validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    written: String,
    parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    /// `**`: any number of path components, including none.
    AnyDirs,
    /// One path component, case-folded, where `*` and `?` are wildcards.
    Text(Vec<char>),
}

/// Why a piece of text cannot be used as a name or path pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternError {
    /// The pattern is empty.
    Empty,
    /// The pattern is longer than [`MAX_PATTERN_CHARS`].
    TooLong,
    /// The pattern holds a control character, usually because a Windows path
    /// was written in double quotes and `\t` or `\b` became an escape.
    ControlCharacter,
    /// A name holds `/`, `\` or `:`, so it is a path.
    NameIsPath,
    /// A path neither starts at a drive or network share nor begins with
    /// `**`, so it could never equal a full path.
    PathNotAnchored,
    /// A path has an empty component: a doubled or trailing separator.
    EmptyComponent,
    /// `**` is glued to other text; it only crosses folders when it is a
    /// whole component.
    GluedDoubleStar,
    /// A character Windows does not allow in file and folder names: `<`,
    /// `>`, `"`, `|`, or a `:` anywhere but after a drive letter.
    Forbidden(char),
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "the pattern is empty",
            Self::TooLong => "the pattern is too long",
            Self::ControlCharacter => {
                "the pattern holds a control character; write Windows paths in single \
                 quotes, like 'C:\\Games\\**', or with forward slashes"
            }
            Self::NameIsPath => {
                "a name is only the file name, like game.exe; use `path` to match folders"
            }
            Self::PathNotAnchored => {
                "a path must be complete, like C:/Games/**, or begin with **/ to match \
                 in any folder"
            }
            Self::EmptyComponent => {
                "the path has a doubled or trailing separator; end it with ** to cover \
                 everything in a folder"
            }
            Self::GluedDoubleStar => {
                "** must stand alone between separators, as in **/steamapps/**"
            }
            Self::Forbidden(c) => {
                return write!(f, "'{c}' cannot be part of a file or folder name");
            }
        })
    }
}

impl std::error::Error for PatternError {}

impl Matcher {
    /// Builds a matcher for an executable file name.
    ///
    /// # Errors
    ///
    /// Returns a [`PatternError`] when `text` is not a usable file name
    /// pattern.
    pub fn name(text: &str) -> Result<Self, PatternError> {
        check_text(text)?;
        if text.contains(['/', '\\', ':']) {
            return Err(PatternError::NameIsPath);
        }
        if let Some(c) = text.chars().find(|c| FORBIDDEN.contains(c)) {
            return Err(PatternError::Forbidden(c));
        }
        Ok(Self::Name(Pattern {
            written: text.to_owned(),
            parts: vec![Part::Text(fold(text))],
        }))
    }

    /// Builds a matcher for an executable path.
    ///
    /// # Errors
    ///
    /// Returns a [`PatternError`] when `text` is not a usable path pattern.
    pub fn path(text: &str) -> Result<Self, PatternError> {
        check_text(text)?;
        let folded = fold(text);
        let components: Vec<&[char]> = folded.split(|&c| c == '\\').collect();

        // A network path starts with two separators, which split into two
        // empty components, and goes on with a server and a share. Anything
        // else must start at a drive or at `**`.
        let (network, rest) = match components.as_slice() {
            [[], [], rest @ ..] => (true, rest),
            rest => (false, rest),
        };
        let anchored = match rest {
            [_server, _share, ..] if network => true,
            _ if network => false,
            [[drive, ':'], _, ..] => drive.is_ascii_alphabetic() || *drive == '?',
            [['*', '*'], ..] => true,
            _ => false,
        };
        if !anchored {
            return Err(PatternError::PathNotAnchored);
        }

        let mut parts = Vec::with_capacity(components.len());
        if network {
            parts.extend([Part::Text(Vec::new()), Part::Text(Vec::new())]);
        }
        // The one place a colon belongs is after the drive letter.
        let drive = !network && matches!(rest, [[_, ':'], ..]);
        for (at, component) in rest.iter().enumerate() {
            let forbidden = match component.iter().find(|c| FORBIDDEN.contains(c)) {
                Some(_) if drive && at == 0 => None,
                found => found,
            };
            if let Some(&c) = forbidden {
                return Err(PatternError::Forbidden(c));
            }
            parts.push(match component {
                [] => return Err(PatternError::EmptyComponent),
                ['*', '*'] => Part::AnyDirs,
                _ if component.windows(2).any(|pair| pair == ['*', '*']) => {
                    return Err(PatternError::GluedDoubleStar);
                }
                _ => Part::Text(component.to_vec()),
            });
        }
        Ok(Self::Path(Pattern {
            written: text.to_owned(),
            parts,
        }))
    }

    /// The pattern as it was written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Name(pattern) | Self::Path(pattern) => &pattern.written,
        }
    }

    /// Whether the program at `image_path` is one this matcher is for.
    ///
    /// `image_path` is the full path of the executable in its ordinary form,
    /// such as `C:\Games\game.exe`. The name of a process that has no
    /// executable file is not a path, and belongs to
    /// [`Matcher::matches_name`].
    #[must_use]
    pub fn matches(&self, image_path: &str) -> bool {
        self.matches_folded(&fold(image_path))
    }

    /// [`Matcher::matches`] for a path that went through [`fold`] already,
    /// so that trying many matchers on one path folds it once.
    pub(super) fn matches_folded(&self, folded: &[char]) -> bool {
        let components: Vec<&[char]> = folded.split(|&c| c == '\\').collect();
        match self {
            Self::Name(pattern) => match (pattern.parts.as_slice(), components.last()) {
                ([Part::Text(name)], Some(file)) => wild(name, file),
                _ => false,
            },
            Self::Path(pattern) => parts_match(&pattern.parts, &components),
        }
    }

    /// Whether a process that has no executable file, and that Windows
    /// knows by `name` alone, is one this matcher is for.
    ///
    /// A name matcher compares `name` the way it compares a file name:
    /// ignoring case, with `*` and `?`. A path matcher is for no such
    /// process, whatever its pattern is. Nor is any matcher for a `name`
    /// that is empty or has a separator in it: that is not the name of
    /// such a process.
    #[must_use]
    pub fn matches_name(&self, name: &str) -> bool {
        self.matches_name_folded(&fold(name))
    }

    /// [`Matcher::matches_name`] for a name that went through [`fold`]
    /// already.
    pub(super) fn matches_name_folded(&self, folded: &[char]) -> bool {
        match self {
            Self::Name(pattern) => match pattern.parts.as_slice() {
                // Folding has turned every separator into this one.
                [Part::Text(name)] => {
                    !folded.is_empty() && !folded.contains(&'\\') && wild(name, folded)
                }
                _ => false,
            },
            // The pattern is not looked at. Compared as paths are, `**`
            // would match a name: it may stand for no folder at all.
            Self::Path(_) => false,
        }
    }
}

fn check_text(text: &str) -> Result<(), PatternError> {
    if text.is_empty() {
        return Err(PatternError::Empty);
    }
    if text.chars().count() > MAX_PATTERN_CHARS {
        return Err(PatternError::TooLong);
    }
    if text.chars().any(char::is_control) {
        return Err(PatternError::ControlCharacter);
    }
    Ok(())
}

/// Characters Windows does not allow in the name of a file or folder, apart
/// from the separators and the wildcards. A pattern holding one could never
/// match. The colon is allowed in one place, after a drive letter.
const FORBIDDEN: [char; 5] = ['<', '>', '"', '|', ':'];

/// Turns `/` into `\` and every character into the one that stands for it
/// when case is ignored. A pattern and a path that compare equal afterwards
/// are equal to Windows when it ignores case; a few names that Windows
/// considers equal are not equal here (see the `case` module). One character
/// in, one character out: a `?` must not see two where the name has one.
pub(super) fn fold(text: &str) -> Vec<char> {
    text.chars()
        .map(|c| if c == '/' { '\\' } else { case::upper(c) })
        .collect()
}

/// Matches one path component against a pattern with `*` and `?`.
///
/// Remembers only the most recent `*`, so the work is bounded by the product
/// of the two lengths however many wildcards the pattern has.
fn wild(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut retry: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                retry = Some((p + 1, t));
                p += 1;
            }
            Some(&c) if c == '?' || c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => {
                let Some((after, from)) = retry else {
                    return false;
                };
                p = after;
                t = from + 1;
                retry = Some((after, from + 1));
            }
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// Matches whole paths, with `**` playing the part `*` plays in [`wild`].
fn parts_match(pattern: &[Part], path: &[&[char]]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut retry: Option<(usize, usize)> = None;
    while t < path.len() {
        match pattern.get(p) {
            Some(Part::AnyDirs) => {
                retry = Some((p + 1, t));
                p += 1;
            }
            Some(Part::Text(text)) if wild(text, path[t]) => {
                p += 1;
                t += 1;
            }
            _ => {
                let Some((after, from)) = retry else {
                    return false;
                };
                p = after;
                t = from + 1;
                retry = Some((after, from + 1));
            }
        }
    }
    pattern[p..].iter().all(|part| *part == Part::AnyDirs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> Matcher {
        Matcher::name(text).unwrap()
    }

    fn path(text: &str) -> Matcher {
        Matcher::path(text).unwrap()
    }

    const GAME: &str = r"C:\Program Files (x86)\Steam\steamapps\common\Some Game\game.exe";

    #[test]
    fn a_name_matches_the_file_name_whatever_the_folder_or_case() {
        let matcher = name("game.exe");
        assert!(matcher.matches(GAME));
        assert!(matcher.matches(r"D:\GAME.EXE"));
        assert!(matcher.matches("d:/games/Game.exe"));
        assert!(matcher.matches("game.exe"));
        assert!(!matcher.matches(r"C:\game.exe\launcher.exe"));
        assert!(!matcher.matches(r"C:\Games\game.exe.bak"));
        assert!(!matcher.matches(r"C:\Games\xgame.exe"));
        assert!(!matcher.matches(""));
    }

    #[test]
    fn a_name_can_use_wildcards() {
        let matcher = name("Shooter*.exe");
        assert!(matcher.matches(r"C:\Games\ShooterSteam.exe"));
        assert!(matcher.matches(r"C:\Games\shooter.exe"));
        assert!(!matcher.matches(r"C:\Games\Shooter.dll"));

        let matcher = name("game?.exe");
        assert!(matcher.matches(r"C:\game1.exe"));
        assert!(!matcher.matches(r"C:\game.exe"));
        assert!(!matcher.matches(r"C:\game12.exe"));

        // A wildcard in a name never reaches into the folder.
        assert!(!name("*.exe").matches(r"C:\tool.exe\readme.txt"));
        assert!(name("*").matches(r"C:\anything"));
    }

    #[test]
    fn a_name_matches_the_name_of_a_process_without_an_executable_file() {
        let matcher = name("vmmemWSL");
        assert!(matcher.matches_name("vmmemWSL"));
        assert!(matcher.matches_name("VMMEMWSL"));
        assert!(matcher.matches_name("vmmemwsl"));
        // The whole name, as with a file name.
        assert!(!matcher.matches_name("vmmem"));
        assert!(!matcher.matches_name("vmmemWSL2"));
        assert!(!matcher.matches_name("xvmmemWSL"));
        // Such a name has no `.exe` at its end, and none is assumed.
        assert!(!name("vmmemWSL.exe").matches_name("vmmemWSL"));
        assert!(!matcher.matches_name("vmmemWSL.exe"));

        // Wildcards work as they do on file names.
        assert!(name("vmmem*").matches_name("vmmemWSL"));
        assert!(name("vmmem*").matches_name("vmmem"));
        assert!(name("*WSL").matches_name("vmmemWSL"));
        assert!(name("vmmem???").matches_name("vmmemWSL"));
        assert!(!name("vmmem??").matches_name("vmmemWSL"));
        assert!(name("*").matches_name("Registry"));
        assert!(!name("*.exe").matches_name("Registry"));

        // And so does case, beyond ASCII and one character at a time.
        assert!(name("ŻÓŁW").matches_name("żółw"));
        assert!(name("?").matches_name("İ"));
        assert!(!name("??").matches_name("İ"));
        assert!(!name("STRASSE").matches_name("straße"));
    }

    #[test]
    fn a_path_never_matches_a_process_without_an_executable_file() {
        // Each of these matches a file of that name in some folder, and
        // those that begin with `**` would match the bare name too if it
        // were put to them as a path.
        for text in [
            "**",
            "**/*",
            "**/vmmemWSL",
            "**/**",
            "**/vmmem*",
            "?:/**",
            "C:/**",
            "C:/vmmemWSL",
            "//server/share/**",
        ] {
            let matcher = path(text);
            assert!(!matcher.matches_name("vmmemWSL"), "{text}");
            assert!(!matcher.matches_name("Registry"), "{text}");
        }
        assert!(path("**").matches("vmmemWSL"));
        assert!(path("**/*").matches("vmmemWSL"));
        assert!(path("**/vmmemWSL").matches("vmmemWSL"));
    }

    #[test]
    fn what_is_not_a_bare_name_matches_nothing_as_one() {
        // A path, in either form Windows has, is not the name of a process
        // without an executable file, and no wildcard makes it one.
        for text in [
            "",
            r"C:\Games\game.exe",
            r"\Device\HarddiskVolume3\Games\game.exe",
            "Games/game.exe",
            r"\game.exe",
            r"game.exe\",
        ] {
            for matcher in [name("*"), name("game.exe"), name("*game.exe*"), path("**")] {
                assert!(
                    !matcher.matches_name(text),
                    "{} on {text:?}",
                    matcher.as_str()
                );
            }
        }
    }

    #[test]
    fn case_folding_is_not_limited_to_ascii() {
        assert!(name("ŻÓŁW.exe").matches(r"C:\Gry\żółw.EXE"));
        assert!(path("C:/GRY/**").matches(r"c:\gry\Żółw.exe"));
    }

    #[test]
    fn case_is_ignored_the_way_windows_ignores_it() {
        // One character of a name is one character under `?`, even where
        // Unicode would lower-case it to two.
        assert!(name("?.exe").matches("İ.exe"));
        assert!(!name("??.exe").matches("İ.exe"));
        // Names that are different files to Windows do not match each other.
        assert!(!name("K.exe").matches("\u{212A}.exe"));
        assert!(!name("k.exe").matches("\u{212A}.exe"));
        assert!(name("\u{212A}.exe").matches("\u{212A}.exe"));
        assert!(!name("STRASSE.exe").matches("straße.exe"));
        assert!(name("STRAßE.exe").matches("straße.exe"));
        assert!(!name("I.exe").matches("ı.exe"));
    }

    #[test]
    fn a_name_must_not_be_a_path() {
        for text in [r"Games\game.exe", "Games/game.exe", "C:game.exe"] {
            assert_eq!(Matcher::name(text), Err(PatternError::NameIsPath), "{text}");
        }
    }

    #[test]
    fn patterns_are_checked_before_use() {
        assert_eq!(Matcher::name(""), Err(PatternError::Empty));
        assert_eq!(Matcher::path(""), Err(PatternError::Empty));
        // "C:\bin\tool.exe" in double quotes: \b and \t became escapes.
        assert_eq!(
            Matcher::path("C:\u{8}in\tool.exe"),
            Err(PatternError::ControlCharacter)
        );
        assert_eq!(
            Matcher::name("a\u{0}.exe"),
            Err(PatternError::ControlCharacter)
        );
        let long = "a".repeat(MAX_PATTERN_CHARS + 1);
        assert_eq!(Matcher::name(&long), Err(PatternError::TooLong));
        assert!(Matcher::name(&long[1..]).is_ok());
    }

    #[test]
    fn a_complete_path_matches_only_itself() {
        let matcher = path(r"C:\Games\Foo\game.exe");
        assert!(matcher.matches(r"C:\Games\Foo\game.exe"));
        assert!(matcher.matches("c:/games/foo/GAME.EXE"));
        assert!(!matcher.matches(r"D:\Games\Foo\game.exe"));
        assert!(!matcher.matches(r"C:\Games\Foo\Bar\game.exe"));
        assert!(!matcher.matches(r"C:\Games\Foo\game.exe\x"));
        assert_eq!(matcher.as_str(), r"C:\Games\Foo\game.exe");
    }

    #[test]
    fn a_single_star_stays_inside_one_folder() {
        let matcher = path("C:/Games/*/game.exe");
        assert!(matcher.matches(r"C:\Games\Foo\game.exe"));
        assert!(!matcher.matches(r"C:\Games\game.exe"));
        assert!(!matcher.matches(r"C:\Games\Foo\Bar\game.exe"));

        let matcher = path("C:/Games/*");
        assert!(matcher.matches(r"C:\Games\game.exe"));
        assert!(!matcher.matches(r"C:\Games\Foo\game.exe"));
    }

    #[test]
    fn a_double_star_crosses_any_number_of_folders() {
        let matcher = path("**/steamapps/common/**");
        assert!(matcher.matches(GAME));
        assert!(matcher.matches(r"E:\SteamLibrary\steamapps\common\Game\bin\x64\game.exe"));
        assert!(!matcher.matches(r"C:\Program Files (x86)\Steam\steam.exe"));
        assert!(!matcher.matches(r"C:\steamapps\commonplace\game.exe"));

        let matcher = path("C:/Games/**");
        assert!(matcher.matches(r"C:\Games\game.exe"));
        assert!(matcher.matches(r"C:\Games\a\b\c\game.exe"));
        assert!(!matcher.matches(r"C:\GamesOld\game.exe"));

        // `**` may stand for no folder at all.
        let matcher = path("C:/Games/**/game.exe");
        assert!(matcher.matches(r"C:\Games\game.exe"));
        assert!(matcher.matches(r"C:\Games\a\b\game.exe"));

        let matcher = path("**/a/**/b/**/*.exe");
        assert!(matcher.matches(r"C:\a\b\x.exe"));
        assert!(matcher.matches(r"C:\x\a\y\a\b\z\b\x.exe"));
        assert!(!matcher.matches(r"C:\b\a\x.exe"));
    }

    #[test]
    fn any_drive_can_be_written_with_a_question_mark() {
        let matcher = path("?:/Games/**");
        assert!(matcher.matches(r"D:\Games\game.exe"));
        assert!(matcher.matches(r"e:\games\game.exe"));
        assert!(!matcher.matches(r"\\server\Games\game.exe"));
    }

    #[test]
    fn a_network_path_is_complete_too() {
        let matcher = path(r"\\server\share\**");
        assert!(matcher.matches(r"\\SERVER\share\games\game.exe"));
        assert!(matcher.matches("//server/share/game.exe"));
        assert!(!matcher.matches(r"\\other\share\game.exe"));
        assert!(!matcher.matches(r"C:\server\share\game.exe"));
        assert!(path("**/share/**").matches(r"\\server\share\game.exe"));
    }

    #[test]
    fn a_path_must_be_complete_or_begin_with_a_double_star() {
        for text in [
            "steamapps/common/**",
            "game.exe",
            "*/game.exe",
            r"\Games\game.exe",
            "C:",
            "CC:/Games/**",
            "1:/Games/**",
            "é:/Games/**",
            "C:Games/game.exe",
            // A network path needs a server and a share.
            r"\\",
            "//server",
            "//",
        ] {
            assert_eq!(
                Matcher::path(text),
                Err(PatternError::PathNotAnchored),
                "{text}"
            );
        }
    }

    #[test]
    fn a_path_must_not_have_empty_components() {
        for text in [
            "C:/Games/",
            "C:/Games//x.exe",
            "**/",
            r"\\\server\x",
            "//server/",
            "//server/share/",
            "//server//game.exe",
            "C:/",
        ] {
            assert_eq!(
                Matcher::path(text),
                Err(PatternError::EmptyComponent),
                "{text}"
            );
        }
    }

    #[test]
    fn a_double_star_must_be_a_whole_component() {
        for text in ["C:/Games/**.exe", "**/steam**/x.exe", "C:/a/***/b"] {
            assert_eq!(
                Matcher::path(text),
                Err(PatternError::GluedDoubleStar),
                "{text}"
            );
        }
    }

    #[test]
    fn characters_windows_forbids_in_names_are_refused() {
        for (text, c) in [
            ("C:/Games/<bad>.exe", '<'),
            ("**/a|b/**", '|'),
            ("C:/Games/\"game\".exe", '"'),
            ("C:/Games/game.exe:stream", ':'),
            ("//server/sh:are/game.exe", ':'),
            ("**/C:/game.exe", ':'),
        ] {
            assert_eq!(
                Matcher::path(text),
                Err(PatternError::Forbidden(c)),
                "{text}"
            );
        }
        for (text, c) in [
            ("<game>.exe", '<'),
            ("game>.exe", '>'),
            ("a|b.exe", '|'),
            ("\"game\".exe", '"'),
        ] {
            assert_eq!(
                Matcher::name(text),
                Err(PatternError::Forbidden(c)),
                "{text}"
            );
        }
        // The colon after a drive letter and the wildcards are not names.
        assert!(Matcher::path("C:/Games/*/ga?e.exe").is_ok());
        assert!(Matcher::path("?:/Games/**").is_ok());
        assert_eq!(
            PatternError::Forbidden('<').to_string(),
            "'<' cannot be part of a file or folder name"
        );
    }

    #[test]
    fn many_wildcards_do_not_make_matching_slow() {
        // Naive backtracking would take longer than the age of the universe.
        let stars = "*a".repeat(200);
        let text = format!(r"C:\{}", "a".repeat(4000));
        assert!(!name(&format!("{stars}b")).matches(&text));
        assert!(name(&stars).matches(&text));

        let dirs = "**/a/".repeat(100);
        let deep = format!(r"C:\{}", r"a\".repeat(2000));
        assert!(!path(&format!("{dirs}**/b")).matches(&format!("{deep}c")));
        assert!(path(&format!("{dirs}**")).matches(&format!("{deep}c")));
    }
}

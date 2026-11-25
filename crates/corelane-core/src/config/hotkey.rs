//! Key combinations a configuration asks for, such as `Ctrl+Alt+F9`.

use std::fmt;
use std::str::FromStr;

/// A key that, with its modifiers, makes a hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A letter, kept in upper case: `A` to `Z`.
    Letter(char),
    /// A digit of the row above the letters: `0` to `9`.
    Digit(u8),
    /// A function key: `F1` to `F24`.
    Function(u8),
    /// A key with a name of its own.
    Named(Named),
}

/// The keys that are written by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    /// `Pause`.
    Pause,
    /// `ScrollLock`.
    ScrollLock,
    /// `Insert`.
    Insert,
    /// `Delete`.
    Delete,
    /// `Home`.
    Home,
    /// `End`.
    End,
    /// `PageUp`.
    PageUp,
    /// `PageDown`.
    PageDown,
}

impl Named {
    const ALL: [Self; 8] = [
        Self::Pause,
        Self::ScrollLock,
        Self::Insert,
        Self::Delete,
        Self::Home,
        Self::End,
        Self::PageUp,
        Self::PageDown,
    ];

    /// The name as it is written.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pause => "Pause",
            Self::ScrollLock => "ScrollLock",
            Self::Insert => "Insert",
            Self::Delete => "Delete",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PageUp",
            Self::PageDown => "PageDown",
        }
    }
}

impl Key {
    /// The number Windows has for the key, its virtual-key code.
    #[must_use]
    pub fn code(self) -> u16 {
        match self {
            // Letters and digits have the codes of their characters.
            Self::Letter(letter) => u16::try_from(u32::from(letter)).unwrap_or(0),
            Self::Digit(digit) => 0x30 + u16::from(digit),
            Self::Function(number) => 0x6f + u16::from(number),
            Self::Named(named) => match named {
                Named::Pause => 0x13,
                Named::ScrollLock => 0x91,
                Named::Insert => 0x2d,
                Named::Delete => 0x2e,
                Named::Home => 0x24,
                Named::End => 0x23,
                Named::PageUp => 0x21,
                Named::PageDown => 0x22,
            },
        }
    }

    /// Whether the key may be a hotkey by itself. Only the function keys
    /// an ordinary keyboard does not have, which keyboards with spare
    /// keys can send.
    fn stands_alone(self) -> bool {
        matches!(self, Self::Function(13..=24))
    }

    /// Whether the key types a character.
    fn types(self) -> bool {
        matches!(self, Self::Letter(_) | Self::Digit(_))
    }

    fn parse(text: &str) -> Option<Self> {
        let mut characters = text.chars();
        match (characters.next(), characters.as_str()) {
            (Some(letter), "") if letter.is_ascii_alphabetic() => {
                Some(Self::Letter(letter.to_ascii_uppercase()))
            }
            (Some(digit), "") if digit.is_ascii_digit() => {
                Some(Self::Digit(u8::try_from(digit.to_digit(10)?).ok()?))
            }
            (Some('f' | 'F'), number)
                if !number.starts_with('0') && number.bytes().all(|b| b.is_ascii_digit()) =>
            {
                match number.parse() {
                    Ok(number @ 1..=24) => Some(Self::Function(number)),
                    _ => None,
                }
            }
            _ => Named::ALL
                .into_iter()
                .find(|named| named.as_str().eq_ignore_ascii_case(text))
                .map(Self::Named),
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Letter(letter) => write!(f, "{letter}"),
            Self::Digit(digit) => write!(f, "{digit}"),
            Self::Function(number) => write!(f, "F{number}"),
            Self::Named(named) => f.write_str(named.as_str()),
        }
    }
}

/// The keys that are held while another is pressed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers(u8);

impl Modifiers {
    /// Ctrl.
    pub const CTRL: Self = Self(1);
    /// Alt.
    pub const ALT: Self = Self(2);
    /// Shift.
    pub const SHIFT: Self = Self(4);
    /// The Windows key.
    pub const WIN: Self = Self(8);

    /// Each of them with its name, in the order they are written in.
    const NAMED: [(Self, &'static str); 4] = [
        (Self::CTRL, "Ctrl"),
        (Self::ALT, "Alt"),
        (Self::SHIFT, "Shift"),
        (Self::WIN, "Win"),
    ];

    /// None of them.
    #[must_use]
    pub const fn none() -> Self {
        Self(0)
    }

    /// These, and `other` too.
    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether all of `other` are among these.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// A key combination that does something wherever it is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    /// The keys that are held.
    pub modifiers: Modifiers,
    /// The key that is pressed.
    pub key: Key,
}

/// Why text is not a hotkey.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyError {
    /// There is nothing between two `+`, or nothing at all.
    Empty,
    /// A part that is neither a modifier nor a key.
    Unknown(String),
    /// A modifier is named twice.
    Repeated(&'static str),
    /// There are modifiers and no key.
    NoKey,
    /// There is more than one key, or a modifier after the key.
    AfterKey(String),
    /// Nothing but Shift is held, with a key that types something or is
    /// used by itself.
    NeedsModifier,
    /// Ctrl and Alt are held with a letter or a digit, and Win is not:
    /// that is how many keyboards type characters, with the key called
    /// `AltGr`.
    TypesCharacter,
    /// Ctrl is held with Pause or `ScrollLock`, the key named here. Windows
    /// is told of Break then and not of the key, so it would never report
    /// the hotkey, although it lets a program register it.
    Break(Named),
    /// Ctrl+Alt+Delete, which Windows keeps for itself: no program is told
    /// that it was pressed.
    Reserved,
}

impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("a hotkey is written like Ctrl+Alt+F9"),
            Self::Unknown(part) => write!(
                f,
                "'{part}' is not a key corelane knows; it knows Ctrl, Alt, Shift and Win, the \
                 letters, the digits, F1 to F24, Pause, ScrollLock, Insert, Delete, Home, End, \
                 PageUp and PageDown"
            ),
            Self::Repeated(modifier) => write!(f, "{modifier} is named twice"),
            Self::NoKey => f.write_str("the hotkey names no key besides Ctrl, Alt, Shift and Win"),
            Self::AfterKey(part) => write!(
                f,
                "'{part}' comes after the key; a hotkey is Ctrl, Alt, Shift or Win and then one \
                 key"
            ),
            Self::NeedsModifier => {
                f.write_str("a hotkey needs Ctrl, Alt or Win; only F13 to F24 may stand alone")
            }
            Self::TypesCharacter => f.write_str(
                "Ctrl and Alt with a letter or a digit is how many keyboards type characters, \
                 with the AltGr key; add Win, leave out Ctrl or Alt, or use another key, like \
                 Ctrl+Alt+F9",
            ),
            Self::Break(key) => write!(
                f,
                "with Ctrl held, Windows takes {key} for Break and the hotkey would never fire; \
                 use {key} without Ctrl, like Alt+{key}, or another key, like Ctrl+Alt+F9",
                key = key.as_str()
            ),
            Self::Reserved => f.write_str(
                "Windows keeps Ctrl+Alt+Delete for itself and tells no program of it; use \
                 another key, like Ctrl+Alt+F9",
            ),
        }
    }
}

impl FromStr for Hotkey {
    type Err = HotkeyError;

    fn from_str(text: &str) -> Result<Self, HotkeyError> {
        let mut modifiers = Modifiers::none();
        let mut key = None;
        for part in text.split('+') {
            let part = part.trim();
            if part.is_empty() {
                return Err(HotkeyError::Empty);
            }
            if key.is_some() {
                return Err(HotkeyError::AfterKey(part.to_owned()));
            }
            let modifier = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => Some(Modifiers::NAMED[0]),
                "alt" => Some(Modifiers::NAMED[1]),
                "shift" => Some(Modifiers::NAMED[2]),
                "win" | "windows" => Some(Modifiers::NAMED[3]),
                _ => None,
            };
            match modifier {
                Some((held, name)) if modifiers.contains(held) => {
                    return Err(HotkeyError::Repeated(name));
                }
                Some((held, _)) => modifiers = modifiers.with(held),
                None => {
                    key = Some(
                        Key::parse(part).ok_or_else(|| HotkeyError::Unknown(part.to_owned()))?,
                    );
                }
            }
        }
        let key = key.ok_or(HotkeyError::NoKey)?;
        // Shift alone still types something.
        let more_than_shift = [Modifiers::CTRL, Modifiers::ALT, Modifiers::WIN]
            .into_iter()
            .any(|modifier| modifiers.contains(modifier));
        if !(more_than_shift || key.stands_alone()) {
            return Err(HotkeyError::NeedsModifier);
        }
        // AltGr is Ctrl and Alt to Windows. With Win held it is not
        // typing any more.
        let alt_gr = modifiers.contains(Modifiers::CTRL.with(Modifiers::ALT))
            && !modifiers.contains(Modifiers::WIN);
        if alt_gr && key.types() {
            return Err(HotkeyError::TypesCharacter);
        }
        // What follows can be registered and is never reported: Windows
        // would call the hotkey corelane's, and pressing it would do nothing.
        //
        // A keyboard sends Break in place of Pause while Ctrl is held, and
        // Windows reads ScrollLock as Break then: either way the key arrives
        // as VK_CANCEL, which is not the key that was registered. Shift or
        // Alt held as well may spare ScrollLock that; it was not tried on a
        // keyboard, so Ctrl is refused with either key whatever else is held.
        if modifiers.contains(Modifiers::CTRL)
            && let Key::Named(named @ (Named::Pause | Named::ScrollLock)) = key
        {
            return Err(HotkeyError::Break(named));
        }
        // The secure attention sequence goes to Windows and to nothing else.
        if modifiers == Modifiers::CTRL.with(Modifiers::ALT) && key == Key::Named(Named::Delete) {
            return Err(HotkeyError::Reserved);
        }
        Ok(Self { modifiers, key })
    }
}

impl fmt::Display for Hotkey {
    /// Writes the hotkey the one way corelane writes it: `Ctrl+Alt+F9`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (modifier, name) in Modifiers::NAMED {
            if self.modifiers.contains(modifier) {
                write!(f, "{name}+")?;
            }
        }
        write!(f, "{}", self.key)
    }
}

/// The `[hotkeys]` table: key combinations that do something while
/// corelane is in the notification area.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Hotkeys {
    /// Pauses corelane, and has it go on when it is paused.
    pub pause: Option<Hotkey>,
    /// Has the configuration read again.
    pub reload: Option<Hotkey>,
}

impl Hotkeys {
    /// Whether no hotkey is asked for.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pause.is_none() && self.reload.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hotkey(text: &str) -> Hotkey {
        text.parse().unwrap()
    }

    fn error(text: &str) -> HotkeyError {
        text.parse::<Hotkey>().unwrap_err()
    }

    #[test]
    fn modifiers_and_a_key_make_a_hotkey() {
        assert_eq!(
            hotkey("Ctrl+Alt+F9"),
            Hotkey {
                modifiers: Modifiers::CTRL.with(Modifiers::ALT),
                key: Key::Function(9),
            }
        );
        assert_eq!(
            hotkey("Win+Shift+P"),
            Hotkey {
                modifiers: Modifiers::WIN.with(Modifiers::SHIFT),
                key: Key::Letter('P'),
            }
        );
        assert_eq!(hotkey("Alt+7").key, Key::Digit(7));
        assert_eq!(hotkey("Ctrl+PageDown").key, Key::Named(Named::PageDown));
        assert_eq!(hotkey("F13").modifiers, Modifiers::none());
    }

    #[test]
    fn modifiers_are_held_together_or_not_at_all() {
        let both = Modifiers::CTRL.with(Modifiers::SHIFT);
        assert!(both.contains(Modifiers::CTRL));
        assert!(both.contains(Modifiers::SHIFT));
        assert!(both.contains(both));
        assert!(!both.contains(Modifiers::ALT));
        assert!(!both.contains(Modifiers::CTRL.with(Modifiers::ALT)));
        assert!(!Modifiers::none().contains(Modifiers::WIN));
        assert!(both.contains(Modifiers::none()));
    }

    #[test]
    fn case_spaces_and_the_order_of_modifiers_do_not_matter() {
        let plain = hotkey("Ctrl+Alt+F9");
        for text in [
            "ctrl+alt+f9",
            "ALT+CTRL+F9",
            " Ctrl + Alt + F9 ",
            "Control+Alt+f9",
        ] {
            assert_eq!(hotkey(text), plain, "{text}");
        }
        assert_eq!(hotkey("windows+scrolllock"), hotkey("Win+ScrollLock"));
    }

    #[test]
    fn a_hotkey_is_written_one_way() {
        for (text, written) in [
            ("alt+ctrl+f9", "Ctrl+Alt+F9"),
            ("win+shift+alt+ctrl+f12", "Ctrl+Alt+Shift+Win+F12"),
            ("ctrl+pagedown", "Ctrl+PageDown"),
            ("Alt+0", "Alt+0"),
            ("f13", "F13"),
        ] {
            assert_eq!(hotkey(text).to_string(), written);
            // What is written reads back as the same hotkey.
            assert_eq!(hotkey(written), hotkey(text));
        }
    }

    #[test]
    fn every_key_has_the_code_windows_gives_it() {
        assert_eq!(Key::Letter('A').code(), 0x41);
        assert_eq!(Key::Letter('Z').code(), 0x5a);
        assert_eq!(Key::Digit(0).code(), 0x30);
        assert_eq!(Key::Digit(9).code(), 0x39);
        assert_eq!(Key::Function(1).code(), 0x70);
        assert_eq!(Key::Function(12).code(), 0x7b);
        assert_eq!(Key::Function(24).code(), 0x87);
        assert_eq!(Key::Named(Named::Pause).code(), 0x13);
        assert_eq!(Key::Named(Named::ScrollLock).code(), 0x91);
        assert_eq!(Key::Named(Named::PageUp).code(), 0x21);
        assert_eq!(Key::Named(Named::PageDown).code(), 0x22);
        assert_eq!(Key::Named(Named::End).code(), 0x23);
        assert_eq!(Key::Named(Named::Home).code(), 0x24);
        assert_eq!(Key::Named(Named::Insert).code(), 0x2d);
        assert_eq!(Key::Named(Named::Delete).code(), 0x2e);
        // No two keys share a code.
        let mut codes: Vec<u16> = ('A'..='Z')
            .map(Key::Letter)
            .chain((0..=9).map(Key::Digit))
            .chain((1..=24).map(Key::Function))
            .chain(Named::ALL.map(Key::Named))
            .map(Key::code)
            .collect();
        let count = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), count);
    }

    #[test]
    fn a_key_you_type_with_needs_more_than_shift() {
        assert_eq!(error("P"), HotkeyError::NeedsModifier);
        assert_eq!(error("Shift+P"), HotkeyError::NeedsModifier);
        assert_eq!(error("F5"), HotkeyError::NeedsModifier);
        assert_eq!(error("Shift+F12"), HotkeyError::NeedsModifier);
        assert_eq!(error("Delete"), HotkeyError::NeedsModifier);
        // The function keys no ordinary keyboard has may stand alone.
        assert_eq!(hotkey("F13").key, Key::Function(13));
        assert_eq!(hotkey("Shift+F24").key, Key::Function(24));
    }

    #[test]
    fn what_some_keyboards_type_with_is_not_a_hotkey() {
        // AltGr and a letter: a character of its own on a Polish or a
        // German keyboard, with or without Shift.
        for text in ["Ctrl+Alt+A", "Ctrl+Alt+Q", "Ctrl+Alt+Shift+A", "Alt+Ctrl+2"] {
            assert_eq!(error(text), HotkeyError::TypesCharacter, "{text}");
        }
        // With Win it is not typing, and neither is it without one of the
        // two, or with a key that types nothing.
        for text in [
            "Ctrl+Alt+Win+A",
            "Ctrl+Shift+A",
            "Alt+Shift+A",
            "Ctrl+Alt+F9",
            "Ctrl+Alt+Home",
            "Ctrl+Alt+Shift+Delete",
        ] {
            assert!(text.parse::<Hotkey>().is_ok(), "{text}");
        }
    }

    #[test]
    fn a_key_that_ctrl_turns_into_break_is_not_a_hotkey_with_ctrl() {
        // Whatever else is held: it is Ctrl that changes what the key is.
        for modifiers in [
            "Ctrl",
            "Ctrl+Alt",
            "Ctrl+Shift",
            "Ctrl+Win",
            "Control+Alt+Shift+Win",
        ] {
            for (key, named) in [("Pause", Named::Pause), ("scrolllock", Named::ScrollLock)] {
                let text = format!("{modifiers}+{key}");
                assert_eq!(error(&text), HotkeyError::Break(named), "{text}");
            }
        }
        // Without Ctrl the two are keys like any other.
        for text in [
            "Alt+Pause",
            "Alt+Shift+Pause",
            "Alt+Win+Pause",
            "Alt+ScrollLock",
            "Win+Shift+ScrollLock",
        ] {
            assert!(text.parse::<Hotkey>().is_ok(), "{text}");
        }
        // And Ctrl does nothing of the kind to the other named keys.
        for named in Named::ALL {
            let text = format!("Ctrl+Shift+{}", named.as_str());
            assert_eq!(
                text.parse::<Hotkey>().is_ok(),
                !matches!(named, Named::Pause | Named::ScrollLock),
                "{text}"
            );
        }
    }

    #[test]
    fn what_windows_keeps_for_itself_is_not_a_hotkey() {
        for text in ["Ctrl+Alt+Delete", "alt+control+delete"] {
            assert_eq!(error(text), HotkeyError::Reserved, "{text}");
        }
        // It is that one combination, not its key or its modifiers.
        for text in [
            "Ctrl+Delete",
            "Alt+Delete",
            "Ctrl+Shift+Delete",
            "Ctrl+Alt+Insert",
        ] {
            assert!(text.parse::<Hotkey>().is_ok(), "{text}");
        }
    }

    #[test]
    fn what_is_not_a_hotkey_is_refused_with_the_reason() {
        assert_eq!(error(""), HotkeyError::Empty);
        assert_eq!(error("Ctrl+"), HotkeyError::Empty);
        assert_eq!(error("Ctrl++P"), HotkeyError::Empty);
        assert_eq!(error("Ctrl+Alt"), HotkeyError::NoKey);
        assert_eq!(error("Ctrl+Ctrl+P"), HotkeyError::Repeated("Ctrl"));
        assert_eq!(error("Ctrl+Control+P"), HotkeyError::Repeated("Ctrl"));
        assert_eq!(error("Ctrl+P+Q"), HotkeyError::AfterKey("Q".to_owned()));
        assert_eq!(error("Ctrl+P+Alt"), HotkeyError::AfterKey("Alt".to_owned()));
        // Of two things wrong, the first one read is the one reported.
        assert_eq!(error("Ctrl+Ctrl+Escape"), HotkeyError::Repeated("Ctrl"));
        for unknown in ["Escape", "F0", "F25", "F01", "PP", "10", "Ä", "Ctrl-P"] {
            assert_eq!(
                error(&format!("Ctrl+{unknown}")),
                HotkeyError::Unknown(unknown.to_owned()),
                "{unknown}"
            );
        }
    }

    #[test]
    fn errors_say_what_to_write() {
        assert_eq!(
            HotkeyError::Empty.to_string(),
            "a hotkey is written like Ctrl+Alt+F9"
        );
        assert!(
            HotkeyError::Unknown("Escape".to_owned())
                .to_string()
                .starts_with("'Escape' is not a key corelane knows")
        );
        assert_eq!(
            HotkeyError::Repeated("Alt").to_string(),
            "Alt is named twice"
        );
        assert_eq!(
            HotkeyError::NeedsModifier.to_string(),
            "a hotkey needs Ctrl, Alt or Win; only F13 to F24 may stand alone"
        );
        assert!(
            HotkeyError::TypesCharacter
                .to_string()
                .ends_with("like Ctrl+Alt+F9")
        );
        assert_eq!(
            HotkeyError::Break(Named::Pause).to_string(),
            "with Ctrl held, Windows takes Pause for Break and the hotkey would never fire; use \
             Pause without Ctrl, like Alt+Pause, or another key, like Ctrl+Alt+F9"
        );
        assert_eq!(
            HotkeyError::Reserved.to_string(),
            "Windows keeps Ctrl+Alt+Delete for itself and tells no program of it; use another \
             key, like Ctrl+Alt+F9"
        );
    }

    #[test]
    fn what_an_error_says_to_write_instead_is_a_hotkey() {
        let messages = [
            HotkeyError::Empty.to_string(),
            HotkeyError::TypesCharacter.to_string(),
            HotkeyError::Break(Named::Pause).to_string(),
            HotkeyError::Break(Named::ScrollLock).to_string(),
            HotkeyError::Reserved.to_string(),
        ];
        for message in messages {
            // Every "like X" names a combination, up to the next comma or
            // the end of the message.
            let suggestions: Vec<&str> = message
                .split("like ")
                .skip(1)
                .map(|rest| rest.split(',').next().unwrap_or(rest))
                .collect();
            assert!(!suggestions.is_empty(), "{message}");
            for suggestion in suggestions {
                assert!(
                    suggestion.parse::<Hotkey>().is_ok(),
                    "{suggestion}: {message}"
                );
            }
        }
    }

    #[test]
    fn a_table_without_hotkeys_is_empty() {
        assert!(Hotkeys::default().is_empty());
        let one = Hotkeys {
            pause: Some(hotkey("Ctrl+Alt+F9")),
            reload: None,
        };
        assert!(!one.is_empty());
    }
}

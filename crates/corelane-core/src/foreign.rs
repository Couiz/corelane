//! Text that is not corelane's own, made safe to show.
//!
//! The name of a file or of a program is chosen by whoever made it. Written
//! out as it is, it can do more than be read: a control character moves the
//! cursor, clears the screen or starts a sequence a terminal acts on, a
//! line break lets what follows pass for a line of corelane's, and a
//! character that reorders or hides its neighbours makes a name read as
//! another.
//!
//! Which characters do such things is not a list anyone has whole: it
//! grows with every version of Unicode and differs between terminals. So
//! this goes by what is known to do none of it. The printable characters of
//! ASCII, from the space to `~`, are written as they are. Everything else
//! is written as its number, `<U+202E>` for example: every control
//! character, every character outside ASCII, whether a letter or not, and
//! half of a pair of UTF-16 units that has lost its other half. A name in
//! another script is therefore shown as numbers, which is the price of
//! letting through only what is known.
//!
//! Of the printable characters of ASCII, these are written as numbers
//! too. `<` is, so that every `<` in what comes out is one that was put
//! there here, and what is shown can be read back in one way only. `"` is,
//! so that what is shown can stand between two of them and ends where the
//! second one is: a name with words in it then cannot pass for words
//! around it. A space at either end is, because it could not be seen
//! there.
//!
//! A text that is longer than the room it is given ends in [`CUT`] where
//! it was cut.
//!
//! [`crate::text::plain`] is the other way to show such text, for a name
//! that stands in a sentence and should read as it is written: it takes
//! out the characters known to act on what shows them and leaves every
//! letter. What is shown here is for a name that is itself the news, a
//! file nobody expected, where the reader must be able to tell exactly
//! which characters it has and where it ends.

use std::fmt::Write as _;

/// What a text ends in when not all of it is shown.
pub const CUT: &str = "<...>";

/// `text` as it can be shown: see [the module](self). The result has at
/// most `most` characters. Where `most` is less than [`CUT`] takes, a text
/// that does not fit comes out as [`CUT`] alone.
#[must_use]
pub fn shown(text: &str, most: usize) -> String {
    written(text.chars().map(Ok), most)
}

/// A text in UTF-16, as Windows has names, as it can be shown: see
/// [the module](self). The units need not be well formed. The result has
/// at most `most` characters. Where `most` is less than [`CUT`] takes, a
/// text that does not fit comes out as [`CUT`] alone.
#[must_use]
pub fn shown_wide(units: &[u16], most: usize) -> String {
    let pieces = char::decode_utf16(units.iter().copied())
        .map(|piece| piece.map_err(|half| half.unpaired_surrogate()));
    written(pieces, most)
}

/// Writes out the characters of a text, and the halves of pairs that are
/// not characters, in at most `most` characters. No more of the text is
/// taken than it needs to tell that the room is used up.
fn written(pieces: impl Iterator<Item = Result<char, u16>>, most: usize) -> String {
    let mut pieces = pieces.peekable();
    let mut out = String::new();
    // How much of `out` can stay if the text turns out not to fit: what
    // was whole when there was still room for the mark after it.
    let mut kept = 0;
    let mut first = true;
    while let Some(piece) = pieces.next() {
        let at_an_end = first || pieces.peek().is_none();
        first = false;
        match piece {
            Ok(character) if is_plain(character) && !(character == ' ' && at_an_end) => {
                out.push(character);
            }
            Ok(character) => numbered(&mut out, u32::from(character)),
            Err(half) => numbered(&mut out, u32::from(half)),
        }
        // Everything in `out` is ASCII, so its bytes are its characters.
        if out.len() > most {
            out.truncate(kept);
            out.push_str(CUT);
            return out;
        }
        if out.len() + CUT.len() <= most {
            kept = out.len();
        }
    }
    out
}

/// Whether a character is written as it is.
fn is_plain(character: char) -> bool {
    matches!(character, ' '..='~') && !matches!(character, '<' | '"')
}

/// Writes a character, or half of one, as its number.
fn numbered(out: &mut String, code: u32) {
    let _ = write!(out, "<U+{code:04X}>");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// More room than any text here needs.
    const ROOM: usize = 4096;

    /// What a text that was shown stands for, unit by unit: the reading
    /// back that the form allows. `None` for what this module never
    /// writes: a character that is not plain, or a `<` that does not begin
    /// a number.
    fn read_back(shown: &str) -> Option<Vec<u16>> {
        let mut units = Vec::new();
        let mut rest = shown;
        while let Some(character) = rest.chars().next() {
            if character == '<' {
                let (digits, after) = rest.strip_prefix("<U+")?.split_once('>')?;
                let well_formed = (4..=6).contains(&digits.len())
                    && digits
                        .bytes()
                        .all(|digit| matches!(digit, b'0'..=b'9' | b'A'..=b'F'));
                if !well_formed {
                    return None;
                }
                let code = u32::from_str_radix(digits, 16).ok()?;
                match char::from_u32(code) {
                    Some(character) => {
                        units.extend_from_slice(character.encode_utf16(&mut [0; 2]));
                    }
                    // Half of a pair.
                    None => units.push(u16::try_from(code).ok()?),
                }
                rest = after;
            } else {
                if !is_plain(character) {
                    return None;
                }
                units.push(u16::try_from(u32::from(character)).ok()?);
                rest = &rest[1..];
            }
        }
        Some(units)
    }

    #[test]
    fn what_is_plain_is_written_as_it_is() {
        let name = "corelane-0.1.0_windows (x64) [1] {a}~!#$%&'+,;=@^`.exe";
        assert_eq!(shown(name, ROOM), name);
        let wide: Vec<u16> = name.encode_utf16().collect();
        assert_eq!(shown_wide(&wide, ROOM), name);
        assert_eq!(shown("", ROOM), "");
        assert_eq!(shown_wide(&[], ROOM), "");
        // Every printable character of ASCII but two.
        let plain: String = (' '..='~')
            .filter(|character| !matches!(character, '<' | '"'))
            .collect();
        assert_eq!(plain.len(), 93);
        assert_eq!(shown(&format!("a{plain}a"), ROOM), format!("a{plain}a"));
    }

    #[test]
    fn control_characters_cannot_act_on_a_terminal() {
        // A sequence that clears the screen, and one that sets the title.
        assert_eq!(
            shown("a\u{1b}[2J\u{1b}]0;title\u{7}b", ROOM),
            "a<U+001B>[2J<U+001B>]0;title<U+0007>b"
        );
        // Nothing begins a line or goes back to the start of one.
        assert_eq!(
            shown("a\r\nb\nc\rd\u{b}e\u{c}f", ROOM),
            "a<U+000D><U+000A>b<U+000A>c<U+000D>d<U+000B>e<U+000C>f"
        );
        assert_eq!(
            shown("a\0b\tc\u{8}d\u{7f}e", ROOM),
            "a<U+0000>b<U+0009>c<U+0008>d<U+007F>e"
        );
        // The second set of control characters, among them the one that
        // begins a sequence by itself.
        assert_eq!(
            shown("a\u{9b}31mb\u{80}c\u{85}d\u{9f}e\u{90}f", ROOM),
            "a<U+009B>31mb<U+0080>c<U+0085>d<U+009F>e<U+0090>f"
        );
        for code in (0..0x20).chain(0x7f..0xa0) {
            let character = char::from_u32(code).unwrap();
            assert_eq!(
                shown(&format!("a{character}b"), ROOM),
                format!("a<U+{code:04X}>b")
            );
        }
    }

    #[test]
    fn characters_that_reorder_or_hide_cannot_do_so() {
        // The name that reads `evilexe.txt` backwards from its middle.
        assert_eq!(shown("evil\u{202e}txt.exe", ROOM), "evil<U+202E>txt.exe");
        // Every character that sets a direction, and other characters
        // that format and are not seen: joiners, marks, tags, shorthand
        // and annotation controls, and the soft hyphen.
        let format = [
            0x00ad, 0x061c, 0x070f, 0x180e, 0x200b, 0x200c, 0x200d, 0x200e, 0x200f, 0x202a, 0x202b,
            0x202c, 0x202d, 0x202e, 0x2060, 0x2061, 0x2062, 0x2063, 0x2064, 0x2066, 0x2067, 0x2068,
            0x2069, 0x206a, 0x206f, 0xfeff, 0xfff9, 0xfffa, 0xfffb, 0x1_bca0, 0x1_d173, 0xe_0001,
            0xe_0020, 0xe_007f,
        ];
        // What ends a line or a paragraph without being a control
        // character, and spaces that are not the space.
        let separators = [
            0x2028, 0x2029, 0x00a0, 0x1680, 0x2000, 0x200a, 0x202f, 0x205f, 0x3000,
        ];
        // Marks that sit on the character before, letters that show as
        // nothing, and what is nobody's or nothing at all.
        let others = [
            0x0301, 0x0338, 0xfe0f, 0xe_0100, 0x115f, 0x3164, 0xe000, 0xf_fffd, 0x10_ffff, 0xfffd,
            0xffff, 0x0378,
        ];
        for code in format.into_iter().chain(separators).chain(others) {
            let character = char::from_u32(code).unwrap();
            assert_eq!(
                shown(&format!("a{character}b"), ROOM),
                format!("a<U+{code:04X}>b")
            );
        }
    }

    #[test]
    fn letters_of_other_scripts_are_written_as_numbers() {
        assert_eq!(shown("zdj\u{119}cie.jpg", ROOM), "zdj<U+0119>cie.jpg");
        assert_eq!(shown("\u{5d0}\u{5d1}.exe", ROOM), "<U+05D0><U+05D1>.exe");
        // One that looks like a letter of ASCII, and one outside the first
        // 65536, which is two units in UTF-16.
        assert_eq!(shown("p\u{430}y", ROOM), "p<U+0430>y");
        assert_eq!(shown("a\u{1f600}b", ROOM), "a<U+1F600>b");
        let wide: Vec<u16> = "a\u{1f600}b".encode_utf16().collect();
        assert_eq!(shown_wide(&wide, ROOM), "a<U+1F600>b");
    }

    #[test]
    fn half_a_pair_is_written_as_its_number() {
        let a = u16::from(b'a');
        // The first half alone, the second alone, and the two the wrong
        // way round: in the middle and at either end.
        assert_eq!(shown_wide(&[a, 0xd800, a], ROOM), "a<U+D800>a");
        assert_eq!(shown_wide(&[a, 0xdfff, a], ROOM), "a<U+DFFF>a");
        assert_eq!(
            shown_wide(&[a, 0xdc00, 0xd800, a], ROOM),
            "a<U+DC00><U+D800>a"
        );
        assert_eq!(shown_wide(&[0xdbff], ROOM), "<U+DBFF>");
        assert_eq!(shown_wide(&[0xd83d, a], ROOM), "<U+D83D>a");
        assert_eq!(shown_wide(&[a, 0xd83d], ROOM), "a<U+D83D>");
        // A first half before a pair that is whole.
        assert_eq!(
            shown_wide(&[0xd83d, 0xd83d, 0xde00], ROOM),
            "<U+D83D><U+1F600>"
        );
    }

    #[test]
    fn a_space_at_an_end_a_quotation_mark_and_the_mark_itself_are_written_out() {
        // Between two quotation marks, it ends where the second one is.
        assert_eq!(
            shown("a\" is signed by \"b", ROOM),
            "a<U+0022> is signed by <U+0022>b"
        );
        assert_eq!(shown(" a b ", ROOM), "<U+0020>a b<U+0020>");
        assert_eq!(shown(" ", ROOM), "<U+0020>");
        assert_eq!(shown("  ", ROOM), "<U+0020><U+0020>");
        assert_eq!(shown("   ", ROOM), "<U+0020> <U+0020>");
        // Nothing that comes in can pass for what is written here.
        assert_eq!(shown("a<U+202E>b", ROOM), "a<U+003C>U+202E>b");
        assert_eq!(shown(CUT, ROOM), "<U+003C>...>");
    }

    #[test]
    fn a_text_that_is_too_long_is_cut_and_says_so() {
        let long = "a".repeat(255);
        let cut = shown(&long, 64);
        assert_eq!(cut, format!("{}{CUT}", "a".repeat(59)));
        assert_eq!(cut.len(), 64);
        // One that just fits is not cut, and one more character is.
        assert_eq!(shown(&long[..64], 64), long[..64]);
        assert_eq!(shown(&long[..65], 64), cut);

        // A number is whole or not there: 255 characters that each take
        // eight to write.
        let hostile = "\u{202e}".repeat(255);
        assert_eq!(
            shown(&hostile, 64),
            format!("{}{CUT}", "<U+202E>".repeat(7))
        );
        let wide = [0xd800_u16; 255];
        assert_eq!(
            shown_wide(&wide, 64),
            format!("{}{CUT}", "<U+D800>".repeat(7))
        );
        // The last piece does not fit, with or without the mark after it.
        assert_eq!(shown("abcdefgh\u{1b}", 12), format!("abcdefg{CUT}"));
        assert_eq!(shown("abcdefghijkl\u{1b}", 12), format!("abcdefg{CUT}"));

        // Whatever the room: never more than it, unless it is less than
        // the mark, and always something that can be read back.
        let mixed = "ab\u{1b}c \u{202e}<d\u{1f600}e".repeat(4);
        for most in 0..=mixed.len() * 8 {
            let cut = shown(&mixed, most);
            assert!(cut.len() <= most.max(CUT.len()), "{most}: {cut}");
            match cut.strip_suffix(CUT) {
                Some(kept) => {
                    let kept = read_back(kept).unwrap();
                    let whole: Vec<u16> = mixed.encode_utf16().collect();
                    assert!(whole.starts_with(&kept), "{most}: {cut}");
                    assert!(kept.len() < whole.len(), "{most}: {cut}");
                }
                None => assert_eq!(cut, shown(&mixed, ROOM), "{most}"),
            }
        }
        assert_eq!(shown("abcdef", 0), CUT);
        assert_eq!(shown("abcdef", 5), CUT);
        assert_eq!(shown("abcde", 5), "abcde");
        assert_eq!(shown("", 0), "");
    }

    #[test]
    fn no_more_of_a_text_is_taken_than_the_room_needs() {
        let mut taken = 0_usize;
        let endless = std::iter::repeat(Ok('a')).inspect(|_| taken += 1);
        assert_eq!(written(endless, 64), format!("{}{CUT}", "a".repeat(59)));
        // One past the room tells that it is used up, and one more was
        // looked at to tell whether that one was the last.
        assert_eq!(taken, 66);
    }

    #[test]
    fn nothing_but_plain_characters_comes_out_whatever_goes_in() {
        // Every unit by itself, which covers every character of the first
        // 65536 and every half of a pair, and every character beyond.
        let alone = (0..=u16::MAX).map(|unit| vec![unit]);
        let pairs = (0x1_0000..=0x10_ffff_u32).map(|code| {
            let character = char::from_u32(code).unwrap();
            character.encode_utf16(&mut [0; 2]).to_vec()
        });
        let a = u16::from(b'a');
        for units in alone.chain(pairs) {
            // In the middle, where a space is a space, and by itself.
            let mut inside = vec![a];
            inside.extend_from_slice(&units);
            inside.push(a);
            for text in [&units, &inside] {
                let out = shown_wide(text, ROOM);
                assert!(
                    out.chars().all(|character| matches!(character, ' '..='~')),
                    "{text:x?}: {out:?}"
                );
                assert_eq!(read_back(&out).as_ref(), Some(text), "{out:?}");
            }
        }
    }
}

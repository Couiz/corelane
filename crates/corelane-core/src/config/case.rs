//! Ignoring case the way Windows does for file names.
//!
//! Windows compares file names by upper-casing them with a fixed table that
//! maps one UTF-16 unit to one unit. That is narrower than Unicode case
//! folding: `ß` is not `SS`, the Kelvin sign is not `K`, and dotless `ı` is
//! not `I`. Following Unicode instead would let a pattern match a file that
//! Windows considers a different one, and would turn one character into two
//! under a `?`.
//!
//! [`upper`] is that table as far as this crate needs it. It never changes a
//! character that Windows leaves alone, so two names that compare equal here
//! are also equal to Windows when it ignores case. (It does not always: a
//! folder can be made case-sensitive, and there Windows tells apart names
//! that match each other here.) The reverse does not always hold either:
//! Windows also upper-cases a few Greek letters with an iota subscript,
//! which are left alone here and so only match in the case they were
//! written in.

use std::cmp::Ordering;

/// Characters that Unicode gives a single upper-case character but Windows
/// leaves alone, as inclusive ranges in ascending order.
///
/// Read from the table of Windows 11 (`RtlUpcaseUnicodeChar`); most of these
/// got their upper-case form in a Unicode version newer than that table. A
/// test compares [`upper`] with the running system, so a toolchain whose
/// Unicode data adds another such pair is noticed.
const KEPT_BY_WINDOWS: &[(u16, u16)] = &[
    (0x00B5, 0x00B5),
    (0x0131, 0x0131),
    (0x017F, 0x017F),
    (0x019B, 0x019B),
    (0x01C5, 0x01C5),
    (0x01C8, 0x01C8),
    (0x01CB, 0x01CB),
    (0x01F2, 0x01F2),
    (0x023F, 0x0240),
    (0x0252, 0x0252),
    (0x025C, 0x025C),
    (0x0261, 0x0261),
    (0x0264, 0x0266),
    (0x026A, 0x026A),
    (0x026C, 0x026C),
    (0x0282, 0x0282),
    (0x0287, 0x0287),
    (0x029D, 0x029E),
    (0x0345, 0x0345),
    (0x03C2, 0x03C2),
    (0x03D0, 0x03D1),
    (0x03D5, 0x03D6),
    (0x03F0, 0x03F1),
    (0x03F3, 0x03F3),
    (0x03F5, 0x03F5),
    (0x0525, 0x0525),
    (0x0527, 0x0527),
    (0x0529, 0x0529),
    (0x052B, 0x052B),
    (0x052D, 0x052D),
    (0x052F, 0x052F),
    (0x10D0, 0x10FA),
    (0x10FD, 0x10FF),
    (0x13F8, 0x13FD),
    (0x1C80, 0x1C88),
    (0x1C8A, 0x1C8A),
    (0x1D8E, 0x1D8E),
    (0x1E9B, 0x1E9B),
    (0x1FBE, 0x1FBE),
    (0x2C5F, 0x2C5F),
    (0x2CEC, 0x2CEC),
    (0x2CEE, 0x2CEE),
    (0x2CF3, 0x2CF3),
    (0x2D27, 0x2D27),
    (0x2D2D, 0x2D2D),
    (0xA661, 0xA661),
    (0xA699, 0xA699),
    (0xA69B, 0xA69B),
    (0xA791, 0xA791),
    (0xA793, 0xA794),
    (0xA797, 0xA797),
    (0xA799, 0xA799),
    (0xA79B, 0xA79B),
    (0xA79D, 0xA79D),
    (0xA79F, 0xA79F),
    (0xA7A1, 0xA7A1),
    (0xA7A3, 0xA7A3),
    (0xA7A5, 0xA7A5),
    (0xA7A7, 0xA7A7),
    (0xA7A9, 0xA7A9),
    (0xA7B5, 0xA7B5),
    (0xA7B7, 0xA7B7),
    (0xA7B9, 0xA7B9),
    (0xA7BB, 0xA7BB),
    (0xA7BD, 0xA7BD),
    (0xA7BF, 0xA7BF),
    (0xA7C1, 0xA7C1),
    (0xA7C3, 0xA7C3),
    (0xA7C8, 0xA7C8),
    (0xA7CA, 0xA7CA),
    (0xA7CD, 0xA7CD),
    (0xA7CF, 0xA7CF),
    (0xA7D1, 0xA7D1),
    (0xA7D3, 0xA7D3),
    (0xA7D5, 0xA7D5),
    (0xA7D7, 0xA7D7),
    (0xA7D9, 0xA7D9),
    (0xA7DB, 0xA7DB),
    (0xA7F6, 0xA7F6),
    (0xAB53, 0xAB53),
    (0xAB70, 0xABBF),
];

/// The character that stands for `c` when case is ignored. Always exactly
/// one character.
pub(super) fn upper(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    // Outside the Basic Multilingual Plane a character is two UTF-16 units,
    // and Windows compares those as they are.
    let Ok(unit) = u16::try_from(u32::from(c)) else {
        return c;
    };
    let kept = KEPT_BY_WINDOWS
        .binary_search_by(|&(first, last)| {
            if last < unit {
                Ordering::Less
            } else if first > unit {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        })
        .is_ok();
    if kept {
        return c;
    }
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(one), None) if u32::from(one) <= 0xFFFF => one,
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_upper_cased_one_for_one() {
        for (lower, expected) in [
            ('a', 'A'),
            ('z', 'Z'),
            ('A', 'A'),
            ('7', '7'),
            ('\\', '\\'),
            ('ż', 'Ż'),
            ('ó', 'Ó'),
            ('ł', 'Ł'),
            ('é', 'É'),
            ('я', 'Я'),
            ('ω', 'Ω'),
            ('Ω', 'Ω'),
        ] {
            assert_eq!(upper(lower), expected, "{lower}");
        }
    }

    #[test]
    fn characters_windows_keeps_apart_stay_apart() {
        // The sharp s upper-cases to two letters, the others to a letter
        // that Windows treats as a different one.
        for c in ['ß', 'ı', 'ſ', 'µ', 'ς', 'ა', 'ŉ'] {
            assert_eq!(upper(c), c, "{c}");
        }
        // The Kelvin sign and the letter K lower-case alike, which is why
        // lower-casing is the wrong way to ignore case here.
        assert_eq!(upper('\u{212A}'), '\u{212A}');
        assert_ne!(upper('\u{212A}'), upper('k'));
        // The dotted capital I must not become two characters.
        assert_eq!(upper('İ'), 'İ');
    }

    #[test]
    fn characters_beyond_the_basic_plane_are_left_alone() {
        // Deseret small long I has an upper-case form in Unicode.
        assert_eq!(upper('\u{10428}'), '\u{10428}');
        assert_eq!(upper('🎮'), '🎮');
    }

    #[test]
    fn the_table_is_sorted_so_that_it_can_be_searched() {
        for pair in KEPT_BY_WINDOWS.windows(2) {
            assert!(pair[0].0 <= pair[0].1 && pair[0].1 < pair[1].0, "{pair:?}");
        }
    }

    /// Everything [`upper`] changes, Windows changes the same way.
    #[cfg(windows)]
    #[test]
    fn nothing_is_folded_that_this_windows_keeps_apart() {
        #[link(name = "ntdll")]
        unsafe extern "system" {
            safe fn RtlUpcaseUnicodeChar(source: u16) -> u16;
        }

        let mut changed = 0;
        for unit in 0..=u16::MAX {
            // The units left out are surrogates, which are not characters.
            let Some(c) = char::from_u32(u32::from(unit)) else {
                continue;
            };
            let ours = upper(c);
            if ours != c {
                changed += 1;
                let windows = RtlUpcaseUnicodeChar(unit);
                assert_eq!(
                    u32::from(ours),
                    u32::from(windows),
                    "U+{unit:04X} becomes U+{:04X} here but U+{windows:04X} on Windows",
                    u32::from(ours)
                );
            }
        }
        // Guards against a table so cautious that it folds nothing.
        assert!(changed > 900, "{changed}");
    }
}

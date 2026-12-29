//! Text the way Windows takes it: sixteen bits to a unit, with a zero at
//! the end.

use std::ffi::OsStr;

/// `text` with a zero at the end.
#[must_use]
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// `text` with a zero at the end, in a field of `N` units. What does not
/// fit is left out, without cutting a character in two.
#[must_use]
pub fn field<const N: usize>(text: &str) -> [u16; N] {
    let mut field = [0; N];
    let mut used = 0;
    for character in text.chars() {
        let mut units = [0; 2];
        let units = character.encode_utf16(&mut units);
        // One unit is kept for the zero at the end.
        if used + units.len() >= N {
            break;
        }
        field[used..used + units.len()].copy_from_slice(units);
        used += units.len();
    }
    field
}

/// Why an argument cannot be put on a command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unquotable;

/// A command line that starts `program` with these arguments, as Windows
/// and the programs it starts take it apart again.
///
/// # Errors
///
/// Returns [`Unquotable`] for a part with a quotation mark in it, which no
/// path has, or one that is not text.
pub fn command_line(program: &OsStr, arguments: &[&OsStr]) -> Result<Vec<u16>, Unquotable> {
    let mut line = String::new();
    for part in std::iter::once(program).chain(arguments.iter().copied()) {
        let part = part.to_str().ok_or(Unquotable)?;
        if part.contains('"') {
            return Err(Unquotable);
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push('"');
        line.push_str(part);
        // Backslashes in front of a quotation mark count double, so those
        // at the end are doubled to leave the closing mark what it is.
        let trailing = part.len() - part.trim_end_matches('\\').len();
        line.extend(std::iter::repeat_n('\\', trailing));
        line.push('"');
    }
    Ok(wide(&line))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(units: &[u16]) -> String {
        let end = units.iter().position(|unit| *unit == 0).unwrap();
        String::from_utf16(&units[..end]).unwrap()
    }

    #[test]
    fn text_ends_with_a_zero() {
        assert_eq!(wide("ab"), [u16::from(b'a'), u16::from(b'b'), 0]);
        assert_eq!(wide(""), [0]);
    }

    #[test]
    fn a_field_holds_what_fits_and_always_ends() {
        assert_eq!(text(&field::<8>("corelane")), "corelan");
        assert_eq!(text(&field::<9>("corelane")), "corelane");
        assert_eq!(text(&field::<64>("corelane")), "corelane");
        assert_eq!(field::<1>("corelane"), [0]);
    }

    #[test]
    fn a_field_never_ends_in_half_a_character() {
        // The last character takes two units and only one is left.
        let clipped = field::<4>("ab\u{1F3AE}");
        assert_eq!(text(&clipped), "ab");
        let whole = field::<5>("ab\u{1F3AE}");
        assert_eq!(text(&whole), "ab\u{1F3AE}");
    }

    #[test]
    fn a_command_line_quotes_every_part() {
        let line = command_line(
            OsStr::new(r"C:\Windows\explorer.exe"),
            &[OsStr::new(
                r"C:\Users\Some One\AppData\Roaming\corelane\config.toml",
            )],
        )
        .unwrap();
        assert_eq!(
            text(&line),
            r#""C:\Windows\explorer.exe" "C:\Users\Some One\AppData\Roaming\corelane\config.toml""#
        );
    }

    #[test]
    fn backslashes_at_the_end_do_not_swallow_the_quotation_mark() {
        let line = command_line(OsStr::new("a.exe"), &[OsStr::new(r"C:\folder\")]).unwrap();
        assert_eq!(text(&line), r#""a.exe" "C:\folder\\""#);
        let arguments = [r"C:\folder\", "", "my skin"].map(OsStr::new);
        let line = command_line(OsStr::new("a.exe"), &arguments).unwrap();
        assert_eq!(text(&line), r#""a.exe" "C:\folder\\" "" "my skin""#);
    }

    #[test]
    fn a_quotation_mark_cannot_be_passed_on() {
        assert_eq!(
            command_line(OsStr::new("a.exe"), &[OsStr::new(r#"x" /evil"#)]),
            Err(Unquotable)
        );
    }
}

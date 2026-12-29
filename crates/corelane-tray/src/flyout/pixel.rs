//! The lettering and the signs of the panel, drawn pixel by pixel for it.

use super::{visitor, visitor_large};
use corelane_core::skin::Letters;

/// Height of a capital in pixels of the skin.
pub(super) const HEIGHT: i32 = 6;

type Rows = &'static str;

/// Lettering four pixels wide with thin strokes.
fn small(c: char) -> Option<Rows> {
    Some(match c {
        'A' => ".##. #..# #..# #### #..# #..#",
        'B' => "###. #..# ###. #..# #..# ###.",
        'C' => ".### #... #... #... #... .###",
        'D' => "###. #..# #..# #..# #..# ###.",
        'E' => "#### #... ###. #... #... ####",
        'F' => "#### #... ###. #... #... #...",
        'G' => ".### #... #... #.## #..# .###",
        'H' => "#..# #..# #### #..# #..# #..#",
        'I' => "### .#. .#. .#. .#. ###",
        'J' => "..## ...# ...# ...# #..# .##.",
        'K' => "#..# #.#. ##.. ##.. #.#. #..#",
        'L' => "#... #... #... #... #... ####",
        'M' => "#...# ##.## #.#.# #.#.# #...# #...#",
        'N' => "#..# ##.# ##.# #.## #.## #..#",
        'O' | '0' => ".##. #..# #..# #..# #..# .##.",
        'P' => "###. #..# #..# ###. #... #...",
        'Q' => ".##. #..# #..# #..# #.## .###",
        'R' => "###. #..# #..# ###. #.#. #..#",
        'S' => ".### #... .##. ...# ...# ###.",
        'T' => "##### ..#.. ..#.. ..#.. ..#.. ..#..",
        'U' => "#..# #..# #..# #..# #..# .##.",
        'V' => "#...# #...# #...# .#.#. .#.#. ..#..",
        'W' => "#...# #...# #.#.# #.#.# ##.## #...#",
        'X' => "#..# #..# .##. .##. #..# #..#",
        'Y' => "#.# #.# #.# .#. .#. .#.",
        'Z' => "#### ...# ..#. .#.. #... ####",
        '1' => ".# ## .# .# .# .#",
        '2' => "###. ...# .##. #... #... ####",
        '3' => "###. ...# .##. ...# ...# ###.",
        '4' => "#..# #..# #### ...# ...# ...#",
        '5' => "#### #... ###. ...# ...# ###.",
        '6' => ".##. #... ###. #..# #..# .##.",
        '7' => "#### ...# ..#. ..#. .#.. .#..",
        '8' => ".##. #..# .##. #..# #..# .##.",
        '9' => ".##. #..# #..# .### ...# .##.",
        '%' => "##..# ##.#. ..#.. ..#.. .#.## #..##",
        '≥' => "##... ..##. ....# ..##. ##... #####",
        '.' => ". . . . . #",
        ',' => ".. .. .. .. .# #.",
        ':' => ". # . . # .",
        ';' => ".. .# .. .. .# #.",
        '\'' | '’' | '‘' => "# # . . . .",
        '"' | '“' | '”' => "#.# #.# ... ... ... ...",
        '!' => "# # # # . #",
        '?' => "###. ...# .##. .#.. .... .#..",
        '-' | '–' => "... ... ... ### ... ...",
        '—' => "..... ..... ..... ##### ..... .....",
        '+' => "..... ..#.. ..#.. ##### ..#.. ..#..",
        '*' => "..... #.#.# .###. #.#.# ..... .....",
        '&' => ".#... #.#.. .#... #.#.# #..#. .##.#",
        '(' => ".# #. #. #. #. .#",
        ')' => "#. .# .# .# .# #.",
        '/' => "...# ...# ..#. .#.. #... #...",
        '_' => ".... .... .... .... .... ####",
        '#' => ".#.#. ##### .#.#. .#.#. ##### .#.#.",
        '·' => ". . . # . .",
        '…' => "..... ..... ..... ..... ..... #.#.#",
        '™' => "######.# ..#.#### ..#.#..# ........ ........ ........",
        '®' => ".###. #.#.# #.##. .###. ..... .....",
        ' ' => "... ... ... ... ... ...",
        _ => return None,
    })
}

/// Small letters for the metal, where the tails go two rows further down.
fn lower(c: char) -> Option<Rows> {
    Some(match c {
        'a' => ".... .... .### #..# #..# .###",
        'b' => "#... #... ###. #..# #..# ###.",
        'c' => "... ... .## #.. #.. .##",
        'd' => "...# ...# .### #..# #..# .###",
        'e' => ".... .... .##. #.## ##.. .##.",
        'f' => ".## #.. ### #.. #.. #..",
        'g' => ".... .... .### #..# #..# .### ...# .##.",
        'h' => "#... #... ###. #..# #..# #..#",
        'i' => "# . # # # #",
        'k' => "#... #... #.#. ##.. #.#. #..#",
        'l' => "# # # # # #",
        'm' => "..... ..... ####. #.#.# #.#.# #.#.#",
        'n' => ".... .... ###. #..# #..# #..#",
        'o' => ".... .... .##. #..# #..# .##.",
        'p' => ".... .... ###. #..# #..# ###. #... #...",
        'r' => "... ... #.# ##. #.. #..",
        's' => "... ... .## #.. ..# ##.",
        't' => "#.. #.. ### #.. #.. .##",
        'u' => ".... .... #..# #..# #..# .###",
        'y' => ".... .... #..# #..# #..# .### ...# .##.",
        _ => return None,
    })
}

/// A letter to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Letter {
    /// Its rows.
    pub(super) rows: Rows,
    /// How many of them are above a line of [`HEIGHT`].
    pub(super) above: i32,
}

/// A set of letters in one size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Set {
    /// Mostly four pixels by six.
    Classic,
    /// Five pixels by five.
    Visitor,
    /// The same letters, seven pixels by seven.
    Large,
}

impl Set {
    /// The set for the letters of a skin. Only one kind comes in two sizes.
    pub(super) fn of(letters: Letters, large: bool) -> Self {
        match letters {
            Letters::Classic => Self::Classic,
            Letters::Visitor if large => Self::Large,
            Letters::Visitor => Self::Visitor,
        }
    }

    /// The next one with narrower letters, if there is one.
    pub(super) fn narrower(self) -> Option<Self> {
        match self {
            Self::Large => Some(Self::Visitor),
            Self::Visitor => Some(Self::Classic),
            Self::Classic => None,
        }
    }
}

/// Which letters to use: a set, and whether small ones are wanted. Without
/// them, or where the set has none, capitals stand for them.
pub(super) type Face = (Set, bool);

/// The letter of a set.
pub(super) fn letter((set, small): Face, c: char) -> Option<Letter> {
    match set {
        Set::Classic => {
            let rows = if small { metal(c) } else { rows(c) }?;
            Some(Letter { rows, above: 0 })
        }
        // One row less than a line has, which is left free at the top.
        Set::Visitor => visitor::letter(c).map(|(above, rows)| Letter {
            rows,
            above: above - 1,
        }),
        // One row more, which goes below the line.
        Set::Large => visitor_large::letter(c).map(|(above, rows)| Letter { rows, above }),
    }
}

/// The rows of a letter on the metal.
fn metal(c: char) -> Option<Rows> {
    lower(c).or_else(|| rows(c))
}

/// The rows of a letter. Capitals stand for small letters.
pub(super) fn rows(c: char) -> Option<Rows> {
    small(c.to_ascii_uppercase())
}

/// How wide rows are.
pub(super) fn across(rows: Rows) -> i32 {
    let row = rows.split(' ').next().unwrap_or_default();
    i32::try_from(row.len()).unwrap_or_default()
}

/// How high rows are.
pub(super) fn down(rows: Rows) -> i32 {
    i32::try_from(rows.split(' ').count()).unwrap_or_default()
}

/// How wide a text is in pixels of the skin, or none if a letter is missing.
pub(super) fn width(text: &str, face: Face) -> Option<i32> {
    let mut sum = 0;
    for c in text.chars() {
        sum += across(letter(face, c)?.rows) + 1;
    }
    Some(sum.max(1) - 1)
}

/// Whether a pixel is lit.
pub(super) fn lit(rows: Rows, x: i32, y: i32) -> bool {
    let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
        return false;
    };
    // All rows are as long as the first, and a space ends each.
    let rows = rows.as_bytes();
    let width = rows.iter().position(|b| *b == b' ').unwrap_or(rows.len());
    x < width && rows.get(y * (width + 1) + x) == Some(&b'#')
}

/// Small pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    /// The mark of the program: a processor.
    Chip,
    /// The game runs.
    Play,
    /// Paused.
    Pause,
    /// Parked, where there is less room.
    Parked,
    /// Stopped.
    Stop,
    /// Folded.
    Down,
    /// Unfolded.
    Up,
    /// Keeps the map on the screen.
    Pin,
    /// On the key that goes on.
    Go,
    /// On the key that pauses.
    Rest,
    /// On the key that opens the configuration.
    Eject,
}

impl Sign {
    pub(super) fn rows(self) -> Rows {
        match self {
            Self::Chip => {
                "..#.#.#.. .#######. ##.....## .#.###.#. ##.###.## .#.###.#. ##.....## .#######. ..#.#.#.."
            }
            Self::Play => "#.... ##... ###.. ####. ##### ####. ###.. ##... #....",
            Self::Pause => {
                "###..### ###..### ###..### ###..### ###..### ###..### ###..### ###..###"
            }
            Self::Parked => "##.## ##.## ##.## ##.## ##.## ##.## ##.##",
            Self::Stop => "######## ######## ######## ######## ######## ######## ######## ########",
            Self::Down => "#.....# .#...#. ..#.#.. ...#...",
            Self::Pin => {
                ".....##.. .....###. ....##### .##.####. ..#####.. ...###... ..#.##... .#...#... #........"
            }
            Self::Go => {
                "#........ ###...... #.###.... #...###.. #.....### #...###.. #.###.... ###...... #........"
            }
            Self::Rest => {
                "###..### #.#..#.# #.#..#.# #.#..#.# #.#..#.# #.#..#.# #.#..#.# #.#..#.# ###..###"
            }
            Self::Eject => {
                ".....#..... ....#.#.... ...#...#... ..#.....#.. .#.......#. ########### ........... ########### #.........# ###########"
            }
            Self::Up => "...#... ..#.#.. .#...#. #.....#",
        }
    }

    pub(super) fn size(self) -> (i32, i32) {
        let rows = self.rows();
        (across(rows), down(rows))
    }
}

/// How wide a letter of a title is, where capitals are six high.
pub(super) fn title_width(c: char) -> f64 {
    match c {
        'A' | 'V' => 6.6,
        'C' | 'P' | 'T' => 5.6,
        'E' => 4.8,
        'F' | 'L' => 4.6,
        'G' | 'O' | 'Q' | 'N' | 'H' => 6.2,
        'M' => 7.6,
        'R' => 6.,
        'S' => 5.4,
        '-' => 3.,
        _ => 2.4,
    }
}

/// Whether a point is on a letter of a title: heavy capitals with thin bars,
/// made of straight and round strokes, so they are smooth at every scale.
pub(super) fn title(c: char, x: f64, y: f64) -> bool {
    const STEM: f64 = 1.85;
    const BAR: f64 = 1.15;
    let w = title_width(c);
    if !(0. ..=w).contains(&x) || !(0. ..=6.).contains(&y) {
        return false;
    }
    let ring = |top: f64, end: f64| {
        let across = (x - w / 2.).abs();
        let down = (y - f64::midpoint(top, end)).abs();
        let (wide, high) = (w / 2., (end - top) / 2.);
        let round = |wide: f64, high: f64| (across / wide).powf(2.5) + (down / high).powf(2.5);
        round(wide, high) <= 1. && round(wide - STEM, high - BAR) > 1.
    };
    let bowl = || {
        if x < w / 2. {
            y < BAR || (2.55..3.7).contains(&y)
        } else {
            ring(0., 3.7)
        }
    };
    match c {
        'A' => {
            let half = 1.05 + y * 0.375;
            let off = (x - w / 2.).abs();
            off <= half && (off > half - 1.9 || (3.5..4.6).contains(&y))
        }
        'C' => ring(0., 6.) && !(x > w / 2. && (2.1..3.9).contains(&y)),
        'E' => x < STEM || y < BAR || y > 6. - BAR || ((y - 3.).abs() < BAR / 2. && x < w - 0.4),
        'F' => x < STEM || y < BAR || ((y - 3.).abs() < BAR / 2. && x < w - 0.4),
        'G' => {
            (ring(0., 6.) && !(x > w / 2. && (1.9..3.).contains(&y)))
                || ((2.9..3.95).contains(&y) && x > 3.3)
                || (x > w - STEM && y > 2.9 && y < 5.7)
        }
        'H' => x < STEM || x > w - STEM || (y - 3.).abs() < 0.6,
        'L' => x < STEM || y > 6. - BAR,
        'M' => {
            let side = (x - w / 2.).abs();
            side > w / 2. - 1.6 || (side - (w / 2. - 0.8) * (1. - y / 5.2)).abs() < 0.85 && y < 5.4
        }
        'N' => x < 1.75 || x > w - 1.75 || (x - 0.9 - (w - 1.8) * y / 6.).abs() < 1.15,
        'O' => ring(0., 6.),
        'Q' => ring(0., 6.) || (y > 3.7 && (x - 3.8 - (y - 3.7) * 0.7).abs() < 0.85),
        'P' => x < STEM || bowl(),
        'R' => x < STEM || bowl() || (y > 3.4 && (x - 3.1 - (y - 3.4) * 0.8).abs() < 1.05),
        'S' => {
            (ring(0., 3.55) && !(x > w / 2. && (1.5..3.).contains(&y)))
                || (ring(2.45, 6.) && !(x < w / 2. && (3.1..4.5).contains(&y)))
        }
        'T' => y < BAR || (x - w / 2.).abs() < STEM / 2.,
        'V' => {
            let half = 1.05 + (6. - y) * 0.375;
            let off = (x - w / 2.).abs();
            off <= half && off > half - 1.9
        }
        '-' => (y - 3.).abs() < 0.6,
        _ => false,
    }
}

/// Which segments a digit lights: top, upper left, upper right, middle,
/// lower left, lower right and bottom.
pub(super) fn segments(digit: u32) -> [bool; 7] {
    let bits: u8 = match digit {
        0 => 0b111_0111,
        1 => 0b001_0010,
        2 => 0b101_1101,
        3 => 0b101_1011,
        4 => 0b011_1010,
        5 => 0b110_1011,
        6 => 0b110_1111,
        7 => 0b101_0010,
        8 => 0b111_1111,
        9 => 0b111_1011,
        _ => 0,
    };
    std::array::from_fn(|i| bits & (0b100_0000 >> i) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn letters_are_six_rows_high_and_differ() {
        let mut seen = HashMap::new();
        for c in (' '..='~').chain("≥·…™®—".chars()) {
            // The rest is left to a font of Windows.
            let Some(rows) = rows(c).filter(|_| c != ' ' && !c.is_ascii_lowercase()) else {
                continue;
            };
            assert_eq!(rows.split(' ').count(), 6, "{c}");
            assert!(
                rows.split(' ')
                    .all(|row| row.len() == rows.split(' ').next().unwrap().len())
            );
            assert!(rows.bytes().all(|b| b"#. ".contains(&b)));
            // A quote is the same on both sides, and O is a zero, as ever.
            if let Some(other) = seen.insert(rows, c) {
                assert_eq!((other, c), ('0', 'O'));
            }
        }
        assert!(rows('ż').is_none() && width("aż", (Set::Classic, false)).is_none());
        assert_eq!(width("Tie", (Set::Classic, false)), Some(5 + 1 + 3 + 1 + 4));
        assert_eq!(width("Tie", (Set::Classic, true)), Some(5 + 1 + 1 + 1 + 4));
        assert_eq!(width("Tiż", (Set::Visitor, true)), Some(3 * 5 + 2));
        for c in 'a'..='z' {
            let Some(rows) = lower(c) else { continue };
            // Only tails go below the line.
            let high = if "gpy".contains(c) { 8 } else { 6 };
            assert_eq!(rows.split(' ').count(), high, "{c}");
            assert!(
                rows.split(' ')
                    .all(|row| i32::try_from(row.len()) == Ok(across(rows)))
            );
        }
    }

    #[test]
    fn signs_are_rectangles() {
        for sign in [
            Sign::Chip,
            Sign::Play,
            Sign::Pause,
            Sign::Parked,
            Sign::Stop,
            Sign::Down,
            Sign::Up,
            Sign::Pin,
            Sign::Go,
            Sign::Rest,
            Sign::Eject,
        ] {
            let wide = usize::try_from(sign.size().0).unwrap();
            assert!(sign.rows().split(' ').all(|row| row.len() == wide));
        }
    }

    #[test]
    fn titles_have_every_letter_they_need() {
        for c in super::super::layout::TITLES
            .concat()
            .chars()
            .filter(|c| !" -".contains(*c))
        {
            let ink = (0..60)
                .flat_map(|y| (0..80).map(move |x| (f64::from(x) / 10., f64::from(y) / 10.)))
                .filter(|(x, y)| title(c, *x, *y))
                .count();
            // Heavy, but not a block. A hyphen is only a bar.
            let room = title_width(c) * 6. * 100.;
            let part = f64::from(u32::try_from(ink).unwrap()) / room;
            assert!((0.3..0.85).contains(&part), "{c} {part}");
        }
    }

    #[test]
    fn digits_light_their_own_segments() {
        let count = |digit| segments(digit).into_iter().filter(|on| *on).count();
        let all: Vec<_> = (0..10).map(count).collect();
        assert_eq!(all, [6, 2, 5, 5, 4, 5, 6, 3, 7, 6]);
        assert_eq!(count(10), 0);
    }
}

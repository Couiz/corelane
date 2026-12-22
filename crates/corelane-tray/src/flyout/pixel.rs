//! The small lettering of the panel, drawn from pixels like that of the
//! players it is modelled on, and the segments of its large digits.

/// Height of a letter in pixels of the skin.
pub(super) const HEIGHT: i32 = 6;

/// Rows of five bits, and how many of the bits are used from the left.
fn letter(c: char) -> (i32, [u8; 6]) {
    match c {
        'A' => (5, [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001]),
        'B' => (5, [0b11110, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110]),
        'C' => (5, [0b01111, 0b10000, 0b10000, 0b10000, 0b10000, 0b01111]),
        'D' => (5, [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110]),
        'E' => (4, [0b11110, 0b10000, 0b11100, 0b10000, 0b10000, 0b11110]),
        'F' => (4, [0b11110, 0b10000, 0b11100, 0b10000, 0b10000, 0b10000]),
        'G' => (5, [0b01111, 0b10000, 0b10011, 0b10001, 0b10001, 0b01111]),
        'H' => (5, [0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
        'I' => (3, [0b11100, 0b01000, 0b01000, 0b01000, 0b01000, 0b11100]),
        'K' => (5, [0b10001, 0b10010, 0b11100, 0b10010, 0b10001, 0b10001]),
        'L' => (4, [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11110]),
        'M' => (5, [0b10001, 0b11011, 0b10101, 0b10001, 0b10001, 0b10001]),
        'N' => (5, [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001]),
        'O' => (5, [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
        'P' => (5, [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000]),
        'R' => (5, [0b11110, 0b10001, 0b10001, 0b11110, 0b10010, 0b10001]),
        'S' => (5, [0b01111, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110]),
        'T' => (5, [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100]),
        'U' => (5, [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
        'X' => (5, [0b10001, 0b01010, 0b00100, 0b00100, 0b01010, 0b10001]),
        'Y' => (5, [0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100]),
        '%' => (5, [0b11001, 0b11010, 0b00100, 0b01000, 0b10110, 0b00110]),
        // A space, and a gap for a letter that is missing here.
        _ => (3, [0; 6]),
    }
}

/// How wide a caption is in pixels of the skin.
pub(super) fn width(text: &str) -> i32 {
    text.chars().map(|c| letter(c).0 + 1).sum::<i32>().max(1) - 1
}

/// Whether a pixel of a caption is lit.
pub(super) fn lit(text: &str, mut x: i32, y: i32) -> bool {
    let Ok(row) = usize::try_from(y) else {
        return false;
    };
    for c in text.chars() {
        let (width, rows) = letter(c);
        if x < width {
            return x >= 0 && rows.get(row).is_some_and(|bits| bits & (0b10000 >> x) != 0);
        }
        x -= width + 1;
    }
    false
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

    #[test]
    fn every_caption_of_the_panel_has_its_letters() {
        for text in super::super::layout::CAPTIONS {
            for c in text.chars() {
                assert!(c == ' ' || letter(c).1 != [0; 6], "{c} of {text}");
            }
        }
    }

    #[test]
    fn letters_stand_one_pixel_apart() {
        assert_eq!(width(""), 0);
        assert_eq!(width("LIT"), 4 + 1 + 3 + 1 + 5);
        let row = |y| -> String {
            (0..width("LIT"))
                .map(|x| if lit("LIT", x, y) { '#' } else { '.' })
                .collect()
        };
        assert_eq!(row(0), "#....###.#####");
        assert_eq!(row(5), "####.###...#..");
        assert!(!lit("LIT", -1, 0) && !lit("LIT", 0, -1) && !lit("LIT", 0, 6));
        assert!(!lit("LIT", 14, 0));
    }

    #[test]
    fn digits_differ() {
        let all: std::collections::BTreeSet<_> = (0..10).map(segments).collect();
        assert_eq!(all.len(), 10);
        assert_eq!(segments(8), [true; 7]);
        assert_eq!(segments(10), [false; 7]);
    }
}

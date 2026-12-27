//! Colours and how well they are told apart.

/// A colour without an alpha channel: `0xRR_GG_BB`.
pub type Colour = u32;

/// Reads `#rrggbb` or `#rgb`.
pub(super) fn read(text: &str) -> Option<Colour> {
    let digits = text.strip_prefix('#')?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = Colour::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(value),
        3 => {
            let [b, g, r] = [value & 15, value >> 4 & 15, value >> 8];
            Some((r << 16 | g << 8 | b) * 17)
        }
        _ => None,
    }
}

/// The colour `part` of the way from one to another, of `whole` parts.
pub(super) fn between(from: Colour, to: Colour, part: usize, whole: usize) -> Colour {
    let whole = i64::try_from(whole).unwrap_or(1).max(1);
    let part = i64::try_from(part).unwrap_or(whole).min(whole);
    let mut mixed = from.to_le_bytes();
    for (channel, to) in mixed.iter_mut().zip(to.to_le_bytes()) {
        let (from, to) = (i64::from(*channel), i64::from(to));
        let sum = from * (whole - part) + to * part;
        *channel = u8::try_from((sum + whole / 2) / whole).unwrap_or(u8::MAX);
    }
    Colour::from_le_bytes(mixed)
}

/// Spreads some colours evenly over places, the first and the last in the
/// first and the last place.
pub(super) fn spread<const N: usize>(colours: &[Colour]) -> [Colour; N] {
    let steps = colours.len().saturating_sub(1);
    let places = N.saturating_sub(1).max(1);
    std::array::from_fn(|i| {
        let at = i * steps;
        let get = |n: usize| colours.get(n.min(steps)).copied().unwrap_or_default();
        between(get(at / places), get(at / places + 1), at % places, places)
    })
}

fn luminance(colour: Colour) -> f64 {
    let [b, g, r, _] = colour.to_le_bytes();
    let linear = |channel| {
        let v = f64::from(channel) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// How well two colours are told apart, from 1 for not at all to 21, as the
/// Web Content Accessibility Guidelines count.
#[must_use]
pub fn contrast(a: Colour, b: Colour) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The colour itself, or as much darker as it takes to stand out from a
/// light taskbar.
pub(super) fn on_light(colour: Colour, least: f64) -> Colour {
    const TASKBAR: Colour = 0xee_ee_ee;
    (0..=32)
        .map(|part| between(colour, 0, part, 32))
        .find(|darker| contrast(*darker, TASKBAR) >= least)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_read_as_on_the_web() {
        assert_eq!(read("#12aBef"), Some(0x12_ab_ef));
        assert_eq!(read("#1aF"), Some(0x11_aa_ff));
        for wrong in [
            "", "#", "123456", "#12345", "#1234567", "#+12345", "#ąą", "red",
        ] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_few_colours_are_spread_over_all_rows() {
        let all: [Colour; 16] = std::array::from_fn(|i| u32::try_from(i).unwrap() * 0x01_02_03);
        assert_eq!(spread::<16>(&all), all);
        assert_eq!(spread::<16>(&[7]), [7; 16]);
        let ramp = spread::<16>(&[0, 0x0f_1e_2d]);
        assert_eq!(ramp, all);
        let three = spread::<5>(&[0, 0x10_10_10, 0]);
        assert_eq!(three, [0, 0x08_08_08, 0x10_10_10, 0x08_08_08, 0]);
        assert_eq!(spread::<4>(&[]), [0; 4]);
    }

    #[test]
    fn a_light_taskbar_gets_darker_colours_where_it_has_to() {
        assert_eq!(on_light(0x00_00_80, 3.5), 0x00_00_80);
        for bright in [0xff_ff_ff, 0x22_b3_d4, 0xff_ff_00] {
            let darker = on_light(bright, 3.5);
            assert!(contrast(darker, 0xee_ee_ee) >= 3.5);
            assert!(contrast(darker, 0xee_ee_ee) < 5.);
        }
        assert!((contrast(0, 0xff_ff_ff) - 21.).abs() < 1e-9);
    }
}

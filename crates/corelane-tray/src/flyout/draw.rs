use super::{Display, Rect};
use crate::palette::{Colour, bgra};
use crate::spectrum::{Level, ROWS};

/// How to fill a shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// Plain ink.
    Solid,
    /// Brushed metal, from the shape's ink at the sides to this in the
    /// middle.
    Metal(Colour),
    /// A letter or a sign made of pixels.
    Pixels(&'static str),
    /// A letter of a title bar.
    Title(char),
    /// Light around a lit word, up to so many sixteenths of the ink.
    Glow(u8),
    /// A line of dots, every other one in this ink.
    Axis(Colour),
    /// The dots of a display.
    Screen,
    /// A bar of rows from the bottom and the cap above it.
    Bar {
        /// What is lit.
        level: Level,
        /// Ink for each row, lowest first. The shape's own is for the cap.
        rows: [Colour; 16],
        /// Width of each checker, or zero for solid.
        check: i32,
        /// Height of the gap between two rows, or zero for none.
        gap: i32,
    },
    /// Diagonal stripes with a thin outline.
    Extra,
    /// Horizontal stripes in a contrast theme.
    Hatch,
    /// Dashes along a horizontal line.
    Dashes,
    /// A frame, solid when the dash size is zero.
    Outline {
        /// Thickness in pixels.
        width: i32,
        /// Length of dash and gap.
        dash: i32,
    },
    /// Two strokes from corner to corner.
    Cross,
}

/// A single coloured shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    /// Bounds and clipping rectangle.
    pub rect: Rect,
    /// Corner radius in pixels.
    pub radius: i32,
    /// Ink.
    pub colour: Colour,
    /// Pattern within the bounds.
    pub pattern: Pattern,
    /// Scale of patterns as dots per inch.
    pub dpi: u32,
}

type Pixel = [u8; 4];

fn blend(dst: &mut Pixel, colour: Colour, coverage: f64) {
    if coverage <= 0. {
        return;
    }
    let ink = bgra(colour, 255);
    if coverage >= 1. {
        *dst = ink;
        return;
    }
    // Sixteen levels of edge coverage. All channels stay opaque.
    let alpha = (0_u16..16)
        .take_while(|i| f64::from(*i) + 0.5 < coverage * 16.)
        .count();
    let alpha = u16::try_from(alpha).unwrap_or_default();
    for (channel, new) in dst.iter_mut().zip(ink) {
        let value = u16::from(*channel) * (16 - alpha) + u16::from(new) * alpha;
        *channel = u8::try_from((value + 8) / 16).unwrap_or_default();
    }
}

// Positive inside. Straight edges and circular corners meet tangentially.
fn inside(x: f64, y: f64, radius: f64) -> f64 {
    if x >= radius || y >= radius {
        x.min(y)
    } else {
        radius - (radius - x).hypot(radius - y)
    }
}

/// Metal that is lighter in the middle. The grain hides the steps between
/// the shades, of which there are only a few.
fn metal(rect: Rect, side: Colour, middle: Colour, x: i32, y: i32) -> Colour {
    const GRAIN: [i32; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    if side == middle {
        return side;
    }
    let near = |at: i32, size: i32| 1024 * (size - (2 * at - size).abs()) / size.max(1);
    let across = near(x, rect.w).clamp(0, 1024);
    let down = near(y, rect.h).clamp(0, 1024);
    // A quarter comes from the height.
    let light = across * (768 + 256 * down / 1024) / 1024;
    let at = usize::try_from((y & 3) * 4 + (x & 3)).unwrap_or_default();
    let grain = GRAIN.get(at).copied().unwrap_or_default();
    let mut mixed = side.to_le_bytes();
    for (channel, middle) in mixed.iter_mut().zip(middle.to_le_bytes()) {
        let (from, to) = (i32::from(*channel), i32::from(middle));
        let parts = (from * 1024 + (to - from) * light) * 16 + grain * 1024;
        *channel = u8::try_from((parts / 16384).clamp(0, 255)).unwrap_or_default();
    }
    Colour::from_le_bytes(mixed)
}

impl Shape {
    /// What to paint again in the box of this shape after another one in its
    /// place. Of a bar, only the rows between the first and the last one that
    /// changed.
    pub(super) fn damage(&self, old: &Self) -> Rect {
        let (Pattern::Bar { level, .. }, Pattern::Bar { level: was, .. }) =
            (self.pattern, old.pattern)
        else {
            return self.rect;
        };
        let mut same = *old;
        if let Pattern::Bar { level: other, .. } = &mut same.pattern {
            *other = level;
        }
        if same != *self {
            return self.rect;
        }
        let mut rows = Vec::new();
        if level.bar != was.bar {
            rows.extend([level.bar, was.bar]);
        }
        if level.cap != was.cap {
            let caps = [level.cap, was.cap].into_iter().filter(|cap| *cap > 0);
            rows.extend(caps.flat_map(|cap| [cap - 1, cap]));
        }
        let end = |row: Option<&u8>| self.rect.h * i32::from(*row.unwrap_or(&0));
        let (low, high) = (end(rows.iter().min()), end(rows.iter().max()));
        // Whole pixels, also where they are not the same number for each row.
        let all = i32::from(ROWS);
        let (low, high) = (low / all, (high + all - 1) / all);
        Rect::new(
            self.rect.x,
            self.rect.bottom() - high,
            self.rect.w,
            high - low,
        )
    }

    /// Whether nothing under this shape can be seen in a part of the picture.
    fn hides(&self, part: Rect) -> bool {
        let filled = matches!(self.pattern, Pattern::Solid | Pattern::Metal(_));
        filled && self.radius == 0 && part.within(self.rect) == part
    }

    /// How far along a line a point is, from the left or from below.
    fn along(&self, x: i32, y: i32) -> i32 {
        if self.rect.w > self.rect.h {
            x
        } else {
            self.rect.h - 1 - y
        }
    }

    fn coverage(self, x: i32, y: i32) -> f64 {
        let Rect { w, h, .. } = self.rect;
        let dx = f64::from(x) + 0.5;
        let dy = f64::from(y) + 0.5;
        let across = dx.min(f64::from(w) - dx);
        let down = dy.min(f64::from(h) - dy);
        let distance = inside(
            across,
            down,
            f64::from(self.radius).min(f64::from(w.min(h)) / 2.),
        );
        let scale = f64::from(self.dpi.max(1)) / 96.;
        let coverage = (distance + 0.5).clamp(0., 1.);
        let on = match self.pattern {
            Pattern::Screen => {
                let dot = super::scale(1, self.dpi).max(1);
                x % (2 * dot) < dot && y % (2 * dot) < dot
            }
            Pattern::Bar { check, .. } => check <= 0 || (x / check) % 2 == (y / check) % 2,
            Pattern::Extra => {
                let phase = ((dx * 0.766 + dy * 0.643) / scale).rem_euclid(5.);
                let stripe = (1. - (phase - 1.).abs()) * scale + 0.5;
                return coverage * stripe.max(1.5 - distance).clamp(0., 1.);
            }
            Pattern::Hatch => (dy / scale).rem_euclid(4.) < 2.,
            Pattern::Dashes => (dx / scale).rem_euclid(8.) < 4.,
            Pattern::Outline { width, dash } => {
                let along = if across < down { y } else { x };
                if dash > 0 && (along / dash) % 2 != 0 {
                    return 0.;
                }
                return coverage * (f64::from(width) + 0.5 - distance).clamp(0., 1.);
            }
            Pattern::Axis(_) => {
                let dot = super::scale(1, self.dpi).max(1);
                self.along(x, y) % (2 * dot) < dot
            }
            Pattern::Glow(most) => {
                // Strong between the letters, gone three pixels away.
                let out = |edge: f64| (4. - edge / scale).max(0.);
                let away = out(across).hypot(out(down));
                return f64::from(most) / 16. * (1. - away / 4.).max(0.).powf(1.2);
            }
            Pattern::Title(letter) => {
                // Four samples each way.
                let unit = f64::from(h) / 6.;
                let lit = (0..16)
                    .filter(|i| {
                        let at = |i: i32| (f64::from(i) + 0.5) / 4.;
                        let (u, v) = (f64::from(x) + at(i % 4), f64::from(y) + at(i / 4));
                        super::pixel::title(letter, u / unit, v / unit)
                    })
                    .count();
                return f64::from(u32::try_from(lit).unwrap_or_default()) / 16.;
            }
            Pattern::Pixels(rows) => {
                let pixel = super::scale(1, self.dpi).max(1);
                super::pixel::lit(rows, x / pixel, y / pixel)
            }
            Pattern::Cross => {
                // Seven pixels of the skin, in the middle of the box.
                let (x, y) = (dx - f64::from(w) / 2., dy - f64::from(h) / 2.);
                let off = (x.abs() - y.abs()).abs() / 2_f64.sqrt();
                let end = 3.5 * scale - x.abs().max(y.abs());
                return ((0.75 * scale - off).min(end) + 0.5).clamp(0., 1.);
            }
            Pattern::Solid | Pattern::Metal(_) => true,
        };
        if on { coverage } else { 0. }
    }

    /// The ink at a point, or none where a bar is dark.
    fn ink(&self, x: i32, y: i32) -> Option<Colour> {
        if let Pattern::Metal(middle) = self.pattern {
            return Some(metal(self.rect, self.colour, middle, x, y));
        }
        if let Pattern::Axis(other) = self.pattern {
            let dot = super::scale(1, self.dpi).max(1);
            let odd = self.along(x, y) / (2 * dot) % 2 == 1;
            return Some(if odd { other } else { self.colour });
        }
        let Pattern::Bar {
            level, rows, gap, ..
        } = self.pattern
        else {
            return Some(self.colour);
        };
        let up = self.rect.h.saturating_sub(1).saturating_sub(y);
        let high = (self.rect.h / i32::from(ROWS)).max(1);
        if gap > 0 && up % high >= high.saturating_sub(gap) {
            return None;
        }
        let row = up.saturating_mul(ROWS.into()) / self.rect.h.max(1);
        let row = u8::try_from(row).ok()?;
        if row < level.bar {
            rows.get(usize::from(row)).copied()
        } else {
            (row + 1 == level.cap).then_some(self.colour)
        }
    }

    fn draw(self, display: &Display, clip: Rect, out: &mut [Pixel]) {
        let bounds = self.rect;
        let clip = clip.within(Rect::new(0, 0, display.width, display.height));
        let area = bounds.within(clip);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let Some(ink) = self.ink(x.saturating_sub(bounds.x), y.saturating_sub(bounds.y))
                else {
                    continue;
                };
                let Some(pixel) =
                    out.get_mut(usize::try_from(y * display.width + x).unwrap_or_default())
                else {
                    continue;
                };
                let (dx, dy) = (x.saturating_sub(bounds.x), y.saturating_sub(bounds.y));
                blend(pixel, ink, self.coverage(dx, dy));
            }
        }
    }
}

/// Paint the background and shapes as opaque top-down BGRA pixels.
pub fn paint(display: &Display) -> Vec<[u8; 4]> {
    if !(1..=4096).contains(&display.width) || !(1..=4096).contains(&display.height) {
        return Vec::new();
    }
    let mut pixels = vec![
        bgra(display.panel, 255);
        usize::try_from(display.width * display.height).unwrap_or_default()
    ];
    repaint(
        display,
        Rect::new(0, 0, display.width, display.height),
        &mut pixels,
    );
    pixels
}

/// Paint one part of the picture again, over what was there.
pub fn repaint(display: &Display, part: Rect, pixels: &mut [[u8; 4]]) {
    let panel = Shape {
        rect: Rect::new(0, 0, display.width, display.height),
        radius: 0,
        colour: display.panel,
        pattern: Pattern::Solid,
        dpi: 96,
    };
    // From the last shape on that hides all those before it.
    let first = display.shapes.iter().rposition(|shape| shape.hides(part));
    if first.is_none() {
        panel.draw(display, part, pixels);
    }
    let shapes = display.shapes.iter().skip(first.unwrap_or(0));
    for shape in shapes.chain(&display.song) {
        shape.draw(display, part, pixels);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn render(pattern: Pattern) -> Vec<Pixel> {
        paint(&Display {
            width: 24,
            height: 24,
            shapes: vec![Shape {
                rect: Rect::new(2, 2, 20, 20),
                radius: 3,
                colour: 0xff_ff_ff,
                pattern,
                dpi: 96,
            }],
            ..Default::default()
        })
    }
    #[test]
    fn rounded_corners_are_clipped_and_blended() {
        let pixels = render(Pattern::Solid);
        let pixel = |x: usize, y: usize| *pixels.get(24 * y + x).unwrap();
        assert_eq!(pixel(5, 12), bgra(0xff_ff_ff, 255));
        assert_eq!(pixel(4, 22), bgra(0, 255));
        let [red, ..] = pixel(2, 20);
        assert!(red > 0 && red < 255);
    }

    fn bars(levels: [Level; 2]) -> Display {
        let shape = |rect, pattern| Shape {
            rect,
            radius: 0,
            colour: 0xff_ff_ff,
            pattern,
            dpi: 96,
        };
        let mut rows = [0; 16];
        for (i, row) in (1..).zip(&mut rows) {
            *row = i;
        }
        let bar = |x, level| {
            let pattern = Pattern::Bar {
                level,
                rows,
                check: 0,
                gap: 0,
            };
            shape(Rect::new(x, 2, 8, 48), pattern)
        };
        let [a, b] = levels;
        Display {
            width: 24,
            height: 52,
            panel: 0x20_20_20,
            shapes: vec![
                shape(Rect::new(2, 2, 20, 48), Pattern::Screen),
                bar(2, a),
                bar(12, b),
            ],
            ..Display::default()
        }
    }

    #[test]
    fn a_bar_has_a_colour_for_each_row_and_a_cap_above_a_gap() {
        let pixels = paint(&bars([
            Level { bar: 15, cap: 16 },
            Level { bar: 2, cap: 5 },
        ]));
        let pixel = |x: usize, y: usize| *pixels.get(24 * y + x).unwrap();
        for up in 0..45 {
            let row = u32::try_from(up / 3).unwrap() + 1;
            assert_eq!(pixel(9, 49 - up), bgra(row, 255));
        }
        for up in 45..48 {
            assert_eq!(pixel(9, 49 - up), bgra(0xff_ff_ff, 255));
        }
        for up in 0..48 {
            let expected = match up {
                0..3 => 1,
                3..6 => 2,
                12..15 => 0xff_ff_ff,
                _ => 0x20_20_20,
            };
            // Between the dots of the display.
            assert_eq!(pixel(17, 49 - up), bgra(expected, 255));
        }
    }

    #[test]
    fn a_part_painted_again_is_the_same_as_the_whole() {
        let levels = [Level { bar: 9, cap: 12 }, Level { bar: 3, cap: 0 }];
        let old = bars(levels);
        let [kept, _] = levels;
        let new = bars([kept, Level { bar: 1, cap: 7 }]);
        assert_eq!(new.damage(&new), Some(vec![]));
        // From the second row, where the old bar went on, to the new cap.
        assert_eq!(new.damage(&old), Some(vec![Rect::new(12, 29, 8, 18)]));
        let mut pixels = paint(&old);
        for part in new.damage(&old).unwrap() {
            repaint(&new, part, &mut pixels);
        }
        assert_eq!(pixels, paint(&new));
        let moved = Display {
            panel: 1,
            ..bars(levels)
        };
        assert_eq!(moved.damage(&old), None);
    }
}

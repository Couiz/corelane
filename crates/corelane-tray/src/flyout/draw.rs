use super::glyph::Path;
use super::{Display, Glyph, Rect};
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
    /// Lettering made of pixels.
    Caption(&'static str),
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
    /// A line icon fitted to its box.
    Glyph(Glyph),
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

fn glyph(
    pixel: &mut Pixel,
    symbol: Glyph,
    path: &Path,
    point: (f64, f64),
    scale: f64,
    ink: Colour,
    panel: Colour,
) {
    let (x, y) = point;
    let (x, y) = (x / scale + 12., y / scale + 12.);
    let width = match symbol {
        Glyph::Ok => {
            blend(pixel, ink, 0.5 + (11. - (x - 12.).hypot(y - 12.)) * scale);
            1.2
        }
        Glyph::Stop => {
            let distance = inside(8. - (x - 12.).abs(), 8. - (y - 12.).abs(), 1.);
            blend(pixel, ink, 0.5 + distance * scale);
            return;
        }
        Glyph::Play => {
            // Distance to the three sides, the slanted ones 7 across 9 down.
            let slant = ((20. - x) * 8. - (y - 12.).abs() * 14.) / 260_f64.sqrt();
            blend(pixel, ink, 0.5 + slant.min(x - 6.) * scale);
            return;
        }
        Glyph::Pause => 2.,
        Glyph::Close | Glyph::Lanes => 1.8,
        _ => 0.9,
    };
    let colour = if symbol == Glyph::Ok { panel } else { ink };
    blend(pixel, colour, 0.5 + (width - path.distance(x, y)) * scale);
}

impl Shape {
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
            // One dot for every second row, as far apart across as down.
            Pattern::Screen => {
                let row = super::scale(3, self.dpi).max(1);
                x % (2 * row) < row.div_euclid(3).max(1) && (h - 1 - y) % (2 * row) == row / 2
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
            Pattern::Caption(text) => {
                let pixel = super::scale(1, self.dpi).max(1);
                super::pixel::lit(text, x / pixel, y / pixel)
            }
            Pattern::Solid | Pattern::Metal(_) | Pattern::Glyph(_) => true,
        };
        if on { coverage } else { 0. }
    }

    /// The ink at a point, or none where a bar is dark.
    fn ink(&self, x: i32, y: i32) -> Option<Colour> {
        if let Pattern::Metal(middle) = self.pattern {
            let wide = self.rect.w.max(1);
            let near = wide - (2 * x - wide).abs();
            let mut mixed = self.colour.to_le_bytes();
            for (channel, middle) in mixed.iter_mut().zip(middle.to_le_bytes()) {
                let (from, to) = (i32::from(*channel), i32::from(middle));
                *channel = u8::try_from(from + (to - from) * near / wide).unwrap_or_default();
            }
            return Some(Colour::from_le_bytes(mixed));
        }
        let Pattern::Bar { level, rows, .. } = self.pattern else {
            return Some(self.colour);
        };
        let up = self.rect.h.saturating_sub(1).saturating_sub(y);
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
        let path = match self.pattern {
            Pattern::Glyph(g) => Some((g, g.path())),
            _ => None,
        };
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
                if let Some((symbol, strokes)) = &path {
                    let center = |v, extent| f64::from(v) + 0.5 - f64::from(extent) / 2.;
                    let point = (center(dx, bounds.w), center(dy, bounds.h));
                    let scale = f64::from(bounds.h.max(1)) / 24.;
                    glyph(pixel, *symbol, strokes, point, scale, ink, display.panel);
                } else {
                    blend(pixel, ink, self.coverage(dx, dy));
                }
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
    for shape in std::iter::once(&panel).chain(&display.shapes) {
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
            assert_eq!(pixel(16, 49 - up), bgra(expected, 255));
        }
    }

    #[test]
    fn a_part_painted_again_is_the_same_as_the_whole() {
        let levels = [Level { bar: 9, cap: 12 }, Level { bar: 3, cap: 0 }];
        let old = bars(levels);
        let [kept, _] = levels;
        let new = bars([kept, Level { bar: 1, cap: 7 }]);
        assert_eq!(new.damage(&new), Some(vec![]));
        assert_eq!(new.damage(&old), Some(vec![Rect::new(12, 2, 8, 48)]));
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

    #[test]
    fn glyphs_stay_in_their_boxes() {
        for icon in [
            Glyph::Windows,
            Glyph::Controller,
            Glyph::Alert,
            Glyph::Ok,
            Glyph::Unclear,
            Glyph::Pause,
            Glyph::Stop,
            Glyph::Back,
            Glyph::Chevron(true),
            Glyph::Chevron(false),
            Glyph::Arrow,
            Glyph::Play,
            Glyph::Close,
            Glyph::Lanes,
        ] {
            let frame = render(Pattern::Glyph(icon));
            let ink = frame
                .iter()
                .enumerate()
                .filter(|(_, p)| **p != bgra(0, 255))
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            assert!(ink.len() > 12);
            assert!(
                ink.iter()
                    .all(|i| (2..22).contains(&(i % 24)) && (2..22).contains(&(i / 24)))
            );
        }
    }
}

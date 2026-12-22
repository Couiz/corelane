use super::glyph::Path;
use super::{Display, Glyph, Rect};
use crate::palette::{Colour, bgra};

/// How to fill a shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// Plain ink.
    Solid,
    /// Load from the bottom, optionally stippled.
    Load {
        /// Filled height.
        height: i32,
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
#[derive(Clone, Copy, Debug)]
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
        Glyph::Pause => 2.,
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
            Pattern::Load { height, check } => {
                y >= h.saturating_sub(height) && (check <= 0 || (x / check) % 2 == (y / check) % 2)
            }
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
            Pattern::Solid | Pattern::Glyph(_) => true,
        };
        if on { coverage } else { 0. }
    }

    fn draw(self, display: &Display, out: &mut [Pixel]) {
        let bounds = self.rect;
        let path = match self.pattern {
            Pattern::Glyph(g) => Some((g, g.path())),
            _ => None,
        };
        for y in bounds.y.max(0)..bounds.bottom().min(display.height) {
            for x in bounds.x.max(0)..bounds.right().min(display.width) {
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
                    glyph(
                        pixel,
                        *symbol,
                        strokes,
                        point,
                        scale,
                        self.colour,
                        display.panel,
                    );
                } else {
                    blend(pixel, self.colour, self.coverage(dx, dy));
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
    for shape in &display.shapes {
        shape.draw(display, &mut pixels);
    }
    pixels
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
    fn rounded_load_is_clipped_and_blended() {
        let pixels = render(Pattern::Load {
            height: 10,
            check: 0,
        });
        let pixel = |x: usize, y: usize| *pixels.get(24 * y + x).unwrap();
        assert_eq!(pixel(5, 11), bgra(0, 255));
        assert_eq!(pixel(5, 12), bgra(0xff_ff_ff, 255));
        assert_eq!(pixel(4, 22), bgra(0, 255));
        let [red, ..] = pixel(3, 21);
        assert!(red > 0 && red < 255);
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

//! The notification icon. Columns are grouped before they are sorted.
//! The core map keeps the original order.

use crate::model::Glyph;
pub use crate::palette::IconPalette;
use crate::palette::{Colour, bgra};
use corelane_core::meter::Load;

/// What is drawn on the taskbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    /// Starting or waiting for the first interval.
    Lanes,
    /// Two pillars.
    Pause,
    /// A square.
    Stop,
    /// Live load and placement.
    Bars(Bars),
}

impl Picture {
    /// The static look for a status.
    pub fn of_glyph(glyph: Glyph) -> Self {
        match glyph {
            Glyph::Lanes => Self::Lanes,
            Glyph::Pause => Self::Pause,
            Glyph::Stop => Self::Stop,
        }
    }
}

/// A frame of the live icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bars {
    /// All physical cores.
    pub rows: Rows,
    /// Game time, only while playing.
    pub stripe: Option<Stripe>,
}

/// One tall row or two facing rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rows {
    /// Two banks.
    Two {
        /// Bars grow up.
        upper: Row,
        /// Bars grow down.
        lower: Row,
    },
    /// No split.
    One(Row),
}

/// One bank before grouping.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// Load summed over siblings, and their count, in physical order.
    pub cores: Vec<(Load, u8)>,
    /// Break the baseline.
    pub alert: bool,
    /// Leave room for detached dashes.
    pub past: bool,
}

/// Evidence for the game stripe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stripe {
    /// The fraction whose pixels are solid.
    Share {
        /// Game time on this bank.
        on: u64,
        /// The time compared with it.
        of: u64,
    },
    /// No game delta this time.
    Missing,
}

/// Sort and group only in the icon, leaving the map in physical order.
pub fn picture(scene: &crate::scene::Scene) -> Picture {
    let row = |b: &crate::scene::Bank| Row {
        cores: b.cores.iter().map(|c| (c.load, c.siblings)).collect(),
        alert: b.alert,
        past: b.past,
    };
    let rows = match scene.banks.as_slice() {
        [first, second] => Rows::Two {
            upper: row(first),
            lower: row(second),
        },
        [all] => Rows::One(row(all)),
        _ => return Picture::of_glyph(Glyph::of(&scene.status)),
    };
    let stripe = scene.playing.then(|| {
        scene
            .share
            .map_or(Stripe::Missing, |s| Stripe::Share { on: s.on, of: s.of })
    });
    Picture::Bars(Bars { rows, stripe })
}

type Pixel = [u8; 4];

struct Ink {
    background: Pixel,
    load: [Colour; 2],
    alert: [Colour; 2],
    game: Colour,
    pause: Colour,
    stop: Colour,
    contrast: bool,
}

impl From<&IconPalette> for Ink {
    fn from(p: &IconPalette) -> Self {
        match *p {
            IconPalette::Normal {
                load,
                alert,
                game,
                pause,
                stop,
            } => Self {
                background: [0; 4],
                load,
                alert,
                game,
                pause,
                stop,
                contrast: false,
            },
            IconPalette::Contrast(c) => Self {
                background: bgra(c.canvas, 255),
                load: [c.text; 2],
                alert: [c.text; 2],
                game: c.text,
                pause: c.text,
                stop: c.text,
                contrast: true,
            },
        }
    }
}

fn bins(row: &Row, limit: usize) -> Vec<Load> {
    let n = row.cores.len();
    if n == 0 || limit == 0 {
        return Vec::new();
    }
    let count = n.div_ceil(n.div_ceil(limit));
    let mut cores = row.cores.iter();
    let mut bins = Vec::new();
    for i in 0..count {
        let length = n / count + usize::from(i < n % count);
        let load = cores
            .by_ref()
            .take(length)
            .try_fold(Load::default(), |sum, (load, _)| sum.combine(*load));
        bins.push(load.unwrap_or_default());
    }
    bins.sort_by(|a, b| {
        let weight =
            |x: &Load, y: &Load| u128::from(x.busy.min(x.total)) * u128::from(y.total.max(1));
        weight(b, a).cmp(&weight(a, b))
    });
    bins
}

#[derive(Clone, Copy)]
struct Grid {
    side: u32,
    unit: u32,
    dash: u32,
    pillar: (u32, u32),
    square: u32,
}

impl Grid {
    fn of(side: u32) -> Self {
        let (unit, dash, pillar, square) = match side {
            20 => (1, 2, (5, 14), 12),
            24 => (1, 3, (6, 18), 16),
            32 => (2, 4, (8, 24), 20),
            _ => (1, 2, (4, 12), 10),
        };
        Self {
            side,
            unit,
            dash,
            pillar,
            square,
        }
    }
}

struct Raster<'a> {
    grid: Grid,
    ink: &'a Ink,
    pixels: Vec<Pixel>,
}

impl Raster<'_> {
    fn dot(&mut self, x: u32, y: u32, c: Colour) {
        let at = y * self.grid.side + x;
        if let Some(pixel) = self.pixels.get_mut(at as usize) {
            *pixel = bgra(c, 255);
        }
    }

    fn block(&mut self, x: u32, y: u32, w: u32, h: u32, colour: Colour) {
        for j in y..y + h {
            for i in x..x + w {
                self.dot(i, j, colour);
            }
        }
    }

    fn row(&mut self, row: &Row, height: u32, lower: bool, single: bool) -> (u32, u32) {
        let Grid {
            side, unit, dash, ..
        } = self.grid;
        let bins = bins(row, if side == 32 { 16 } else { 8 });
        let count = u32::try_from(bins.len()).unwrap_or_default();
        let width = side.checked_div(count).unwrap_or_default();
        let start = (side - count * width) / 2;
        let y = |from_top| if lower { side - 1 - from_top } else { from_top };
        let alert = !single && row.alert;
        let past = !single && row.past;
        let reserve = if past { 3 * unit } else { 0 };
        let [even, odd] = if alert { self.ink.alert } else { self.ink.load };
        let [warn, _] = self.ink.alert;
        for (index, load) in (0..count).zip(bins) {
            let colour = if index % 2 == 0 { even } else { odd };
            let bar = load.pixels(height - unit - reserve);
            let left = start + index * width;
            for x in left..left + width {
                let on = ((x - start) / dash).is_multiple_of(2);
                if past && on {
                    for j in 0..2 * unit {
                        self.dot(x, y(j), warn);
                    }
                }
                if !alert || on {
                    for j in height - unit..height {
                        self.dot(x, y(j), if alert { warn } else { colour });
                    }
                }
                let stipple = self.ink.contrast && (alert || index % 2 == 1);
                for j in height - unit - bar..height - unit {
                    if !stipple || (x / unit + y(j) / unit).is_multiple_of(2) {
                        self.dot(x, y(j), colour);
                    }
                }
            }
        }
        (start, start + count * width)
    }

    fn bars(&mut self, bars: &Bars) {
        let Grid { side, unit, .. } = self.grid;
        let thickness = 2 * unit;
        let ((start, end), top) = match &bars.rows {
            Rows::One(all) => (
                self.row(all, side - 3 * unit, false, true),
                side - thickness,
            ),
            Rows::Two { upper, lower } => {
                let height = side / 2
                    - if bars.stripe.is_some() {
                        2 * unit
                    } else {
                        unit
                    };
                let (x1, x2) = self.row(upper, height, false, false);
                let (x3, x4) = self.row(lower, height, true, false);
                ((x1.min(x3), x2.max(x4)), (side - thickness) / 2)
            }
        };
        let Some(stripe) = bars.stripe else {
            return;
        };
        let solid = match stripe {
            Stripe::Share { on, of } => u128::from(end - start)
                .saturating_mul(u128::from(on))
                .checked_div(u128::from(of))
                .unwrap_or_default(),
            Stripe::Missing => 0,
        };
        for x in start..end {
            for j in 0..thickness {
                let period = if stripe == Stripe::Missing { 4 } else { 2 };
                if u128::from(x - start) < solid || (x / unit + j / unit).is_multiple_of(period) {
                    self.dot(x, top + j, self.ink.game);
                }
            }
        }
    }

    fn draw(&mut self, picture: &Picture) {
        let Grid {
            side,
            pillar: (w, h),
            square,
            ..
        } = self.grid;
        match picture {
            Picture::Bars(bars) => self.bars(bars),
            Picture::Pause => {
                let x = (side - 3 * w) / 2;
                for left in [x, side - x - w] {
                    self.block(left, (side - h) / 2, w, h, self.ink.pause);
                }
            }
            Picture::Stop => {
                let offset = (side - square) / 2;
                self.block(offset, offset, square, square, self.ink.stop);
            }
            Picture::Lanes => {}
        }
    }
}

fn lanes(size: u32, ink: &Ink) -> Vec<Pixel> {
    let overlap = |pixel: u32, from: u32, to: u32| {
        let start = (pixel * 32).max(from * size);
        ((pixel + 1) * 32).min(to * size).saturating_sub(start)
    };
    let mut pixels = Vec::new();
    for y in 0..size {
        let height = overlap(y, 4, 10) + overlap(y, 13, 19) + overlap(y, 22, 28);
        for x in 0..size {
            let covered = height * overlap(x, 2, 30);
            let alpha = u8::try_from(covered * 255 / 1024).unwrap_or(255);
            let pixel = if ink.contrast {
                if alpha >= 128 {
                    bgra(ink.pause, 255)
                } else {
                    ink.background
                }
            } else {
                bgra(ink.pause, alpha)
            };
            pixels.push(pixel);
        }
    }
    pixels
}

/// Top-down BGRA pixels. Draw at the largest whole scale that fits.
pub fn pixels(picture: &Picture, requested: u32, palette: &IconPalette) -> Vec<Pixel> {
    let ink = Ink::from(palette);
    if requested > 1024 {
        return Vec::new();
    }
    if requested < 16 || matches!(picture, Picture::Lanes) {
        return lanes(requested, &ink);
    }
    let (_, side) = [16, 20, 24, 32]
        .into_iter()
        .map(|s| (requested / s * s, s))
        .max()
        .unwrap_or((16, 16));
    let scale = requested / side;
    let offset = (requested - side * scale) / 2;
    let mut raster = Raster {
        grid: Grid::of(side),
        ink: &ink,
        pixels: vec![ink.background; (side * side) as usize],
    };
    raster.draw(picture);
    if side == requested {
        return raster.pixels;
    }
    let mut result = vec![ink.background; (requested * requested) as usize];
    for y in 0..side * scale {
        for x in 0..side * scale {
            let at = (offset + y) * requested + offset + x;
            let source = (y / scale) * side + x / scale;
            if let (Some(pixel), Some(value)) = (
                result.get_mut(at as usize),
                raster.pixels.get(source as usize),
            ) {
                *pixel = *value;
            }
        }
    }
    result
}

/// A Windows icon resource with a 32-bit bitmap and an empty mask.
pub fn image(picture: &Picture, size: u32, palette: &IconPalette) -> Vec<u8> {
    resource(&pixels(picture, size, palette), size)
}

pub(crate) fn resource(pixels: &[Pixel], size: u32) -> Vec<u8> {
    if size == 0 || size > 1024 || pixels.len() != (size * size) as usize {
        return Vec::new();
    }
    let mut image = Vec::new();
    for value in [40, size, 2 * size, 0x0020_0001, 0, 0, 0, 0, 0, 0] {
        image.extend(value.to_le_bytes());
    }
    let width = size as usize;
    for row in pixels.chunks_exact(width).rev() {
        image.extend(row.as_flattened());
    }
    image.resize(image.len() + width.div_ceil(32) * 4 * width, 0);
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::{Appearance, Contrast};

    fn dark() -> IconPalette {
        Appearance::default().icon()
    }
    fn row(n: usize, busy: u64) -> Row {
        Row {
            cores: vec![(Load { busy, total: 100 }, 2); n],
            ..Row::default()
        }
    }
    fn bars(row: &Row, stripe: Option<Stripe>) -> Picture {
        Picture::Bars(Bars {
            rows: Rows::Two {
                upper: row.clone(),
                lower: row.clone(),
            },
            stripe,
        })
    }
    fn at(p: &[Pixel], s: u32, x: u32, y: u32) -> Pixel {
        *p.get((y * s + x) as usize).unwrap()
    }
    fn lit(p: &[Pixel], s: u32, x: u32, y: u32) -> bool {
        let [_, _, _, alpha] = at(p, s, x, y);
        alpha != 0
    }

    #[test]
    fn lanes_keep_their_weight_and_soft_edges() {
        for size in [16, 20, 24, 32, 40, 48] {
            let frame = pixels(&Picture::Lanes, size, &dark());
            let opacity: u32 = frame.iter().map(|[_, _, _, a]| u32::from(*a)).sum();
            let expected = 3 * 28 * 6 * 255 * size * size / 1024;
            assert!(opacity <= expected && expected - opacity <= size * size);
        }
        let p = pixels(&Picture::Lanes, 20, &dark());
        assert_eq!(at(&p, 20, 10, 2), bgra(0xe7_ea_ef, 127));
        assert_eq!(at(&p, 20, 10, 3), bgra(0xe7_ea_ef, 255));
        assert!(!lit(&p, 20, 10, 7));
    }

    #[test]
    fn balanced_bins_are_stable_and_busiest_first() {
        let mut r = row(16, 50);
        assert_eq!(bins(&r, 8).len(), 8);
        assert_eq!(bins(&r, 16).len(), 16);
        r.cores = vec![
            (Load { busy: 1, total: 2 }, 1),
            (Load { busy: 2, total: 4 }, 2),
            (Load { busy: 3, total: 4 }, 2),
        ];
        assert_eq!(
            bins(&r, 8).iter().map(|l| l.busy).collect::<Vec<_>>(),
            [3, 1, 2]
        );
        assert_eq!(
            bins(&row(13, 50), 8)
                .iter()
                .map(|l| l.total)
                .collect::<Vec<_>>(),
            [200, 200, 200, 200, 200, 200, 100]
        );
        let frame = pixels(&bars(&row(8, 100), None), 16, &dark());
        for x in 0..16 {
            assert_eq!(
                at(&frame, 16, x, 0),
                bgra(if x % 4 < 2 { 0x65_75_89 } else { 0x82_92_a7 }, 255)
            );
        }
    }

    const FULL: Stripe = Stripe::Share { on: 1, of: 1 };

    #[test]
    fn stripe_stays_within_columns_and_floors_the_share() {
        let p = pixels(&bars(&row(6, 0), Some(FULL)), 16, &dark());
        for x in 0..16 {
            assert_eq!(lit(&p, 16, x, 7), (2..14).contains(&x));
        }
        let p = pixels(
            &bars(&row(8, 0), Some(Stripe::Share { on: 159, of: 160 })),
            16,
            &dark(),
        );
        assert!(lit(&p, 16, 13, 7));
        assert!(!lit(&p, 16, 15, 7));
        assert!(lit(&p, 16, 15, 8));
        let p = pixels(&bars(&row(8, 0), Some(Stripe::Missing)), 16, &dark());
        for x in 0..16 {
            assert_eq!(lit(&p, 16, x, 7), x % 4 == 0);
        }
    }

    #[test]
    fn bar_heights_and_detached_and_live_dashes() {
        for (s, u, d) in [(16, 1, 2), (20, 1, 2), (24, 1, 3), (32, 2, 4)] {
            for busy in [0, 50, 100] {
                let r = row(8, busy);
                for (stripe, h) in [(None, s / 2 - u), (Some(FULL), s / 2 - 2 * u)] {
                    let p = pixels(&bars(&r, stripe), s, &dark());
                    let expected = u + Load { busy, total: 100 }.pixels(h - u);
                    for y in 0..h {
                        assert_eq!(lit(&p, s, 2, y), y >= h - expected);
                        assert_eq!(lit(&p, s, 2, s - y - 1), y >= h - expected);
                    }
                }
                let single = Picture::Bars(Bars {
                    rows: Rows::One(r),
                    stripe: Some(FULL),
                });
                let p = pixels(&single, s, &dark());
                let h = s - 3 * u;
                assert_eq!(
                    (0..h).filter(|y| lit(&p, s, 2, *y)).count(),
                    (u + Load { busy, total: 100 }.pixels(h - u)) as usize
                );
            }
            let r = Row {
                past: true,
                alert: true,
                ..row(8, 100)
            };
            let p = pixels(&bars(&r, None), s, &dark());
            let start = (s % 8) / 2;
            for x in start..s - start {
                assert_eq!(lit(&p, s, x, s / 2 - u - 1), ((x - start) / d) % 2 == 0);
                assert_eq!(lit(&p, s, x, 0), ((x - start) / d) % 2 == 0);
                assert!(!lit(&p, s, x, 2 * u));
                assert!(lit(&p, s, x, 3 * u));
            }
        }
    }

    #[test]
    fn static_geometry_scaling_and_contrast() {
        for (s, w, h, q) in [
            (16, 4, 12, 10),
            (20, 5, 14, 12),
            (24, 6, 18, 16),
            (32, 8, 24, 20),
        ] {
            let pause = pixels(&Picture::Pause, s, &dark());
            let stop = pixels(&Picture::Stop, s, &dark());
            for x in 0..s {
                for y in 0..s {
                    let dx = x.min(s - 1 - x);
                    let dy = y.min(s - 1 - y);
                    let left = (s - 3 * w) / 2;
                    assert_eq!(
                        lit(&pause, s, x, y),
                        (left..left + w).contains(&dx) && dy >= (s - h) / 2
                    );
                    assert_eq!(lit(&stop, s, x, y), dx.min(dy) >= (s - q) / 2);
                }
            }
        }
        let picture = bars(&row(8, 50), Some(FULL));
        let small = pixels(&picture, 20, &dark());
        let big = pixels(&picture, 40, &dark());
        for y in 0..40 {
            for x in 0..40 {
                assert_eq!(at(&big, 40, x, y), at(&small, 20, x / 2, y / 2));
            }
        }
        let contrast = IconPalette::Contrast(Contrast {
            canvas: 0,
            text: 0xff_ff_ff,
            highlight: 0,
        });
        for pic in [picture, Picture::Lanes, Picture::Stop, Picture::Pause] {
            assert!(
                pixels(&pic, 28, &contrast)
                    .iter()
                    .all(|[_, _, _, a]| *a == 255)
            );
        }
    }

    #[test]
    fn the_image_is_laid_out_the_way_windows_reads_it() {
        let bytes = image(&Picture::Lanes, 16, &dark());
        assert_eq!(bytes.len(), 40 + 16 * 16 * 4 + 16 * 4);
        assert_eq!(bytes.get(..4).unwrap(), 40u32.to_le_bytes());
        assert_eq!(bytes.get(4..8).unwrap(), 16u32.to_le_bytes());
        assert_eq!(bytes.get(8..12).unwrap(), 32u32.to_le_bytes());
        assert_eq!(bytes.get(12..16).unwrap(), [1, 0, 32, 0]);
        assert!(bytes.get(16..40).unwrap().iter().all(|b| *b == 0));
        let p = pixels(&Picture::Lanes, 16, &dark());
        assert_eq!(bytes.get(40..44).unwrap(), at(&p, 16, 0, 15));
        assert_eq!(bytes.get(1000..1004).unwrap(), at(&p, 16, 0, 0));
        assert!(bytes.get(1064..).unwrap().iter().all(|b| *b == 0));
        assert_eq!(
            image(&Picture::Stop, 40, &dark()).len(),
            40 + 40 * 40 * 4 + 40 * 8
        );
        assert_eq!(image(&Picture::Stop, 0, &dark()), []);
    }
}

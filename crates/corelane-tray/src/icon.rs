//! The icon, drawn rather than stored: a few bars in one colour, at
//! whatever size the notification area asks for.

use crate::model::Glyph;

/// The side of the square the shapes are laid out in. A size that is not a
/// multiple of it gets soft edges.
const GRID: u32 = 32;

/// A rectangle on the grid: left, top, right, bottom.
type Bar = [u32; 4];

/// The bars of a glyph and their colour, as red, green and blue.
fn shape(glyph: Glyph) -> (&'static [Bar], [u8; 3]) {
    match glyph {
        Glyph::Lanes => (
            &[[2, 4, 30, 10], [2, 13, 30, 19], [2, 22, 30, 28]],
            [0x12, 0xb5, 0xa5],
        ),
        Glyph::Pause => (&[[7, 5, 13, 27], [19, 5, 25, 27]], [0x9a, 0xa0, 0xa6]),
        Glyph::Stop => (&[[7, 7, 25, 25]], [0xe5, 0x48, 0x4d]),
    }
}

/// How much of one pixel's side a bar's side covers, in parts of [`GRID`].
/// The pixel is the `pixel`th of `size`, and the bar runs from `from` to
/// `to` on the grid.
fn overlap(pixel: u32, size: u32, from: u32, to: u32) -> u32 {
    // In units of a pixel's `GRID`th part: the pixel is `GRID` of them
    // wide, and a step on the grid is `size` of them.
    let start = (pixel * GRID).max(from * size);
    let end = ((pixel + 1) * GRID).min(to * size);
    end.saturating_sub(start)
}

/// The pixels of a glyph, `size` by `size`, the top row first. Each is
/// blue, green, red and how opaque it is, in that order.
#[must_use]
pub fn pixels(glyph: Glyph, size: u32) -> Vec<[u8; 4]> {
    let (bars, [red, green, blue]) = shape(glyph);
    let mut pixels = Vec::new();
    for y in 0..size {
        for x in 0..size {
            // The bars of a glyph do not touch, so what they cover adds up.
            let covered: u32 = bars
                .iter()
                .map(|&[left, top, right, bottom]| {
                    overlap(x, size, left, right) * overlap(y, size, top, bottom)
                })
                .sum();
            let opacity = u8::try_from(covered * 255 / (GRID * GRID)).unwrap_or(u8::MAX);
            pixels.push([blue, green, red, opacity]);
        }
    }
    pixels
}

/// A glyph as the icon image Windows makes icons from: a header, the
/// pixels with the bottom row first, and a mask that leaves everything to
/// the pixels' own opacity.
#[must_use]
pub fn image(glyph: Glyph, size: u32) -> Vec<u8> {
    /// Size of the header in bytes.
    const HEADER: u32 = 40;

    let mut image = Vec::new();
    let mut field = |value: u32, bytes: usize| {
        image.extend_from_slice(&value.to_le_bytes()[..bytes]);
    };
    field(HEADER, 4);
    field(size, 4);
    // Twice the height: the pixels and the mask.
    field(size * 2, 4);
    field(1, 2); // planes
    field(32, 2); // bits to a pixel
    // Not compressed, and five fields that may be left at nothing.
    for _ in 0..6 {
        field(0, 4);
    }

    let pixels = pixels(glyph, size);
    let width = size as usize;
    for row in pixels.chunks(width).rev() {
        image.extend(row.iter().flatten());
    }
    // One bit to a pixel, each row filled up to a multiple of four bytes.
    let mask_row = width.div_ceil(32) * 4;
    image.resize(image.len() + mask_row * width, 0);
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLYPHS: [Glyph; 3] = [Glyph::Lanes, Glyph::Pause, Glyph::Stop];

    fn opacity(glyph: Glyph, size: u32, x: u32, y: u32) -> u8 {
        pixels(glyph, size)[(y * size + x) as usize][3]
    }

    #[test]
    fn at_the_size_of_the_grid_every_pixel_is_in_or_out() {
        for glyph in GLYPHS {
            let pixels = pixels(glyph, GRID);
            assert_eq!(pixels.len(), (GRID * GRID) as usize);
            assert!(pixels.iter().all(|pixel| matches!(pixel[3], 0 | 255)));
        }
        // Inside the top lane, between two lanes, and in a corner.
        assert_eq!(opacity(Glyph::Lanes, GRID, 16, 6), 255);
        assert_eq!(opacity(Glyph::Lanes, GRID, 16, 11), 0);
        assert_eq!(opacity(Glyph::Lanes, GRID, 0, 0), 0);
        // The middle of the pause sign is open; that of the square is not.
        assert_eq!(opacity(Glyph::Pause, GRID, 16, 16), 0);
        assert_eq!(opacity(Glyph::Pause, GRID, 10, 16), 255);
        assert_eq!(opacity(Glyph::Stop, GRID, 16, 16), 255);
    }

    #[test]
    fn at_the_smallest_size_the_shapes_are_still_there() {
        // Sixteen pixels: half the grid, so every edge falls between two.
        assert_eq!(opacity(Glyph::Lanes, 16, 8, 3), 255);
        assert_eq!(opacity(Glyph::Lanes, 16, 8, 5), 0);
        assert_eq!(opacity(Glyph::Lanes, 16, 8, 8), 255);
        assert_eq!(opacity(Glyph::Lanes, 16, 8, 12), 255);
        assert_eq!(opacity(Glyph::Stop, 16, 8, 8), 255);
        assert_eq!(opacity(Glyph::Stop, 16, 1, 1), 0);
    }

    #[test]
    fn sizes_in_between_get_soft_edges_and_keep_their_weight() {
        for size in [20, 24, 40, 48] {
            for glyph in GLYPHS {
                let pixels = pixels(glyph, size);
                assert_eq!(pixels.len(), (size * size) as usize);
                // What is covered is the same share of the square at every
                // size, give or take the rounding of each pixel.
                let covered: u32 = pixels.iter().map(|pixel| u32::from(pixel[3])).sum();
                let (bars, _) = shape(glyph);
                let area: u32 = bars
                    .iter()
                    .map(|[left, top, right, bottom]| (right - left) * (bottom - top))
                    .sum();
                let expected = area * 255 * size * size / (GRID * GRID);
                assert!(
                    covered <= expected && expected - covered <= size * size,
                    "{glyph:?} at {size}: {covered} of {expected}"
                );
            }
        }
        // Twenty pixels: the top lane begins at 2.5, so row 2 is half in.
        assert_eq!(opacity(Glyph::Lanes, 20, 10, 2), 127);
        assert_eq!(opacity(Glyph::Lanes, 20, 10, 3), 255);
    }

    #[test]
    fn every_glyph_has_a_colour_of_its_own() {
        let colour = |glyph| {
            let pixel = pixels(glyph, 16)[0];
            [pixel[0], pixel[1], pixel[2]]
        };
        assert_ne!(colour(Glyph::Lanes), colour(Glyph::Pause));
        assert_ne!(colour(Glyph::Pause), colour(Glyph::Stop));
        assert_ne!(colour(Glyph::Lanes), colour(Glyph::Stop));
        // Blue first: the lanes are more green than red.
        assert_eq!(colour(Glyph::Lanes), [0xa5, 0xb5, 0x12]);
    }

    #[test]
    fn the_image_is_laid_out_the_way_windows_reads_it() {
        let image = image(Glyph::Lanes, 16);
        // Header, sixteen rows of sixteen pixels, sixteen rows of mask.
        assert_eq!(image.len(), 40 + 16 * 16 * 4 + 16 * 4);
        assert_eq!(image[..4], 40u32.to_le_bytes());
        assert_eq!(image[4..8], 16u32.to_le_bytes());
        assert_eq!(image[8..12], 32u32.to_le_bytes());
        assert_eq!(image[12..16], [1, 0, 32, 0]);
        assert!(image[16..40].iter().all(|byte| *byte == 0));
        // The bottom row comes first: the first pixel of the image is the
        // first of the last row.
        let pixels = pixels(Glyph::Lanes, 16);
        assert_eq!(image[40..44], pixels[15 * 16]);
        assert_eq!(image[40 + 15 * 16 * 4..40 + 15 * 16 * 4 + 4], pixels[0]);
        assert!(image[40 + 16 * 16 * 4..].iter().all(|byte| *byte == 0));

        // A mask row is filled up to four bytes, however few pixels.
        assert_eq!(
            super::image(Glyph::Stop, 40).len(),
            40 + 40 * 40 * 4 + 40 * 8
        );
    }
}

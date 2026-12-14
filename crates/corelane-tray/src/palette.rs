//! One theme for the taskbar and the core map. Colours are 0xRRGGBB.

/// A colour without an alpha channel.
pub type Colour = u32;

/// The three system colours used in a contrast theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contrast {
    /// Background.
    pub canvas: Colour,
    /// All ink.
    pub text: Colour,
    /// Hover and focus outlines.
    pub highlight: Colour,
}

/// What the taskbar uses now.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appearance {
    /// Light taskbar.
    pub light: bool,
    /// System colours when high contrast is on.
    pub contrast: Option<Contrast>,
}

/// Colours of the small icon.
#[derive(Clone, Copy, Debug)]
pub enum IconPalette {
    /// Transparent background.
    Normal {
        /// Alternating load columns.
        load: [Colour; 2],
        /// Alternating columns of a live alert.
        alert: [Colour; 2],
        /// Game stripe.
        game: Colour,
        /// Pause and lanes.
        pause: Colour,
        /// Stopped.
        stop: Colour,
    },
    /// Opaque with patterns in place of colours.
    Contrast(Contrast),
}

/// Colours of the core map.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// Background.
    pub panel: Colour,
    /// Primary text.
    pub fg: Colour,
    /// Secondary text.
    pub dim: Colour,
    /// Game marks.
    pub ok: Colour,
    /// Alerts.
    pub warn: Colour,
    /// Stop sign.
    pub stop: Colour,
    /// Managed app marks.
    pub slate: Colour,
    /// Filled part of a bar.
    pub load: Colour,
    /// Empty part of a bar.
    pub track: Colour,
    /// Row under the pointer.
    pub hover: Colour,
    /// Borders.
    pub edge: Colour,
    /// Outline in a contrast theme.
    pub highlight: Option<Colour>,
}

impl Appearance {
    /// Colours against the taskbar.
    pub fn icon(self) -> IconPalette {
        if let Some(c) = self.contrast {
            IconPalette::Contrast(c)
        } else if self.light {
            IconPalette::Normal {
                load: [0x748195, 0x576578],
                alert: [0x8a2800, 0x601a00],
                game: 0x00090c,
                pause: 0x3a424e,
                stop: 0xb51e33,
            }
        } else {
            IconPalette::Normal {
                load: [0x657589, 0x8292a7],
                alert: [0xff9958, 0xffcb85],
                game: 0xfffff0,
                pause: 0xe7eaef,
                stop: 0xff7c72,
            }
        }
    }

    /// Colours of the panel and its contents.
    pub fn panel(self) -> Palette {
        if let Some(Contrast {
            canvas,
            text,
            highlight,
        }) = self.contrast
        {
            Palette {
                panel: canvas,
                fg: text,
                dim: text,
                ok: text,
                warn: text,
                stop: text,
                slate: text,
                load: text,
                track: canvas,
                hover: canvas,
                edge: text,
                highlight: Some(highlight),
            }
        } else if self.light {
            Palette {
                panel: 0xeeeeee,
                fg: 0x171717,
                dim: 0x455367,
                ok: 0x004331,
                warn: 0x8a3300,
                stop: 0xb51e33,
                slate: 0x576a8b,
                load: 0x50647c,
                track: 0xd2d7dd,
                hover: 0xe3e3e3,
                edge: 0xcecece,
                highlight: None,
            }
        } else {
            Palette {
                panel: 0x1c1c1c,
                fg: 0xfafafa,
                dim: 0xb5c3d6,
                ok: 0x70e6bc,
                warn: 0xffb277,
                stop: 0xff7c72,
                slate: 0x8295b4,
                load: 0x94a9c2,
                track: 0x34383d,
                hover: 0x292929,
                edge: 0x3e3e3e,
                highlight: None,
            }
        }
    }
}

pub(crate) fn bgra(rgb: Colour, alpha: u8) -> [u8; 4] {
    let [b, g, r, _] = rgb.to_le_bytes();
    [b, g, r, alpha]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(c: Colour) -> f64 {
        let [b, g, r, _] = bgra(c, 255);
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
    fn ratio(a: Colour, b: Colour) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }
    #[test]
    fn contrast_on_both_taskbars_and_panels() {
        for (light, expected, minimum) in [
            (false, [362, 537, 807, 1147, 1689, 1413, 680], 3.09),
            (true, [340, 512, 759, 1100, 1733, 875, 566], 3.08),
        ] {
            let theme = Appearance {
                light,
                contrast: None,
            };
            let p = theme.panel();
            let IconPalette::Normal {
                load: [a, b],
                alert: [c, d],
                game,
                pause,
                stop,
            } = theme.icon()
            else {
                unreachable!()
            };
            for (colour, hundredths) in [a, b, c, d, game, pause, stop].into_iter().zip(expected) {
                assert!((ratio(colour, p.panel) * 100. - f64::from(hundredths)).abs() < 0.5);
            }
            assert!(ratio(a, b) >= 1.48);
            for load in [a, b] {
                assert!(ratio(load, game) >= 3.14);
                assert!((ratio(load, p.hover) * 100.).round() >= minimum * 100.);
            }
            for alert in [c, d] {
                for other in [a, b, game] {
                    assert!(ratio(alert, other) >= 1.47);
                }
            }
            for ink in [p.ok, p.slate, p.warn] {
                assert!(ratio(ink, p.panel) >= 4.7);
            }
            assert!(ratio(p.ok, p.slate) >= 1.98);
            assert!(ratio(p.load, p.track) >= 4.1);
        }
    }
}

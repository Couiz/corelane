//! The colours of the icon and of the core map: those of a skin, or of the
//! system when a contrast theme is on.

use corelane_core::skin::{Bars, Colours, Look, ROWS, Style};

pub use corelane_core::skin::Colour;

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
        /// Rows of a bar, lowest first.
        load: [Colour; ROWS],
        /// Falling caps, if there are any.
        cap: Option<Colour>,
        /// The bars of a live alert.
        alert: Colour,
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

/// What the panel and its contents are drawn with: a skin, or the colours of a
/// contrast theme in its place.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// Its colours.
    pub colours: Colours,
    /// Its bars.
    pub bars: Bars,
    /// Which way all this is drawn.
    pub style: Style,
    /// Outline in a contrast theme.
    pub highlight: Option<Colour>,
}

impl Appearance {
    /// Colours against the taskbar.
    pub fn icon(self, look: &Look) -> IconPalette {
        if let Some(c) = self.contrast {
            IconPalette::Contrast(c)
        } else if self.light {
            IconPalette::Normal {
                load: look.light.rows,
                cap: look.bars.cap.and(Some(look.light.cap)),
                alert: look.light.alert,
                game: 0x00_09_0c,
                pause: 0x3a_42_4e,
                stop: look.light.stopped,
            }
        } else {
            IconPalette::Normal {
                load: look.bars.rows,
                cap: look.bars.cap,
                alert: look.colours.alert,
                game: 0xff_ff_f0,
                pause: 0xe7_ea_ef,
                stop: look.colours.stopped,
            }
        }
    }

    /// Colours of the panel and its contents.
    pub fn panel(self, look: &Look) -> Palette {
        if let Some(contrast) = self.contrast {
            return contrast.panel();
        }
        Palette {
            colours: look.colours,
            bars: look.bars,
            style: look.style,
            highlight: None,
        }
    }
}

impl Contrast {
    /// Three colours for everything, whatever the skin.
    fn panel(self) -> Palette {
        let Self {
            canvas,
            text,
            highlight,
        } = self;
        Palette {
            colours: Colours {
                window: [canvas; 2],
                edge: [text; 2],
                title: text,
                muted: text,
                stripes: [text, canvas, canvas, canvas, text],
                close: [text, canvas],
                screen: canvas,
                dots: None,
                text,
                selected: text,
                hover: canvas,
                main: text,
                apps: text,
                alert: text,
                stopped: text,
                scale: text,
                axis: [canvas; 2],
                number: text,
                key: [canvas; 2],
                key_edge: [text; 4],
                key_text: text,
                lamp: [text, canvas],
            },
            bars: Bars {
                rows: [text; ROWS],
                cap: Some(text),
                ..Bars::default()
            },
            style: Style {
                raised: true,
                stripes: true,
                ..Style::default()
            },
            highlight: Some(highlight),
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
    use corelane_core::skin::{BuiltIn, contrast as ratio};

    #[test]
    fn contrast_on_both_taskbars_and_panels() {
        for (skin, dark, light) in [
            (
                BuiltIn::Classic,
                [576, 807, 1689, 1413, 680],
                [542, 759, 1733, 875, 566],
            ),
            (
                BuiltIn::Corelane,
                [1566, 807, 1689, 1413, 680],
                [523, 875, 1733, 875, 566],
            ),
        ] {
            check(skin.look(), dark, light);
        }
    }

    fn check(look: &Look, dark: [i32; 5], bright: [i32; 5]) {
        for (light, strip, hover, expected) in [
            (false, 0x1c_1c_1c, 0x29_29_29, dark),
            (true, 0xee_ee_ee, 0xe3_e3_e3, bright),
        ] {
            let theme = Appearance {
                light,
                ..Appearance::default()
            };
            let panel = theme.panel(look);
            let IconPalette::Normal {
                load,
                cap,
                alert,
                game,
                pause,
                stop,
            } = theme.icon(look)
            else {
                unreachable!()
            };
            let cap = cap.unwrap();
            for (colour, hundredths) in [cap, alert, game, pause, stop].into_iter().zip(expected) {
                assert!((ratio(colour, strip) * 100. - f64::from(hundredths)).abs() < 0.5);
            }
            for row in load {
                assert!(ratio(row, strip) >= 3.2);
                assert!(ratio(row, hover) >= 2.7);
                assert!(ratio(row, game) >= 1.5);
            }
            // An alert changes the lowest row, which is always there.
            let [lowest, ..] = load;
            for other in [lowest, game] {
                assert!(ratio(alert, other) >= 1.8);
            }
            for ink in [
                panel.colours.text,
                panel.colours.selected,
                panel.colours.main,
                panel.colours.alert,
                panel.colours.stopped,
            ] {
                assert!(ratio(ink, panel.colours.screen) >= 7.);
            }
            assert!(ratio(panel.colours.apps, panel.colours.screen) >= 6.);
            assert!(ratio(panel.colours.scale, panel.colours.screen) >= 6.);
            assert!(ratio(panel.colours.number, panel.colours.screen) >= 4.);
            for metal in panel.colours.window {
                assert!(ratio(panel.colours.title, metal) >= 7.);
                assert!(ratio(panel.colours.alert, metal) >= 4.5);
                assert!(ratio(panel.colours.text, metal) >= 4.5);
                assert!(ratio(panel.colours.muted, metal) >= 3.);
                // A lit word at the brightest point of its glow.
                for (ink, most) in [
                    (panel.colours.text, 3),
                    (panel.colours.alert, 1),
                    (panel.colours.title, 3),
                ] {
                    let mut glow = metal.to_le_bytes();
                    for (under, over) in glow.iter_mut().zip(ink.to_le_bytes()) {
                        let mixed = u16::from(*under) * (16 - most) + u16::from(over) * most;
                        *under = u8::try_from(mixed / 16).unwrap();
                    }
                    let glow = Colour::from_le_bytes(glow);
                    assert!(ratio(ink, glow) >= 4.5, "{ink:06x} {}", ratio(ink, glow));
                }
            }
            assert!(ratio(panel.colours.selected, panel.colours.hover) >= 7.);
            let ([face, over], ink) = (panel.colours.key, panel.colours.key_text);
            assert!(ratio(ink, face) >= 7. && ratio(ink, over) >= 7.);
            for row in panel
                .bars
                .rows
                .into_iter()
                .chain([panel.bars.cap.unwrap(), panel.colours.alert])
            {
                assert!(ratio(row, panel.colours.screen) >= 3.9);
            }
            assert!(ratio(panel.colours.main, panel.colours.apps) >= 1.7);
        }
    }
}

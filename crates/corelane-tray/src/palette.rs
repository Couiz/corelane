//! The colours of the icon and of the core map: those of a skin, or of the
//! system when a contrast theme is on.

use corelane_core::skin::{Look, ROWS, Style};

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

/// Colours of the core map. It looks the same on either taskbar, so there
/// is one set for a skin and one for contrast themes.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// A window at the edges and in the middle.
    pub metal: [Colour; 2],
    /// Edges that catch the light.
    pub shine: Colour,
    /// Edges in the shade.
    pub shade: Colour,
    /// The stripes of a title bar from the top.
    pub gold: [Colour; 5],
    /// The cross that closes the map, and the plate under it.
    pub close: [Colour; 2],
    /// The scale beside the bars.
    pub axis: [Colour; 2],
    /// Lettering on a window.
    pub fg: Colour,
    /// Lettering that is switched off.
    pub dim: Colour,
    /// Text and digits on a display.
    pub lit: Colour,
    /// Chosen text on a display.
    pub bright: Colour,
    /// Alerts, and the bars of a live one.
    pub warn: Colour,
    /// Stop sign.
    pub stop: Colour,
    /// Game marks.
    pub ok: Colour,
    /// Managed app marks.
    pub slate: Colour,
    /// Rows of a bar, lowest first.
    pub load: [Colour; ROWS],
    /// Whether there is a gap between the rows.
    pub split: bool,
    /// The lines behind the bars at half and at full load.
    pub lines: Option<Colour>,
    /// The figures of the scale.
    pub scale: Colour,
    /// The number of a core that is not assigned.
    pub unlit: Colour,
    /// Falling caps, if there are any.
    pub cap: Option<Colour>,
    /// A display.
    pub screen: Colour,
    /// The dots on it.
    pub dots: Option<Colour>,
    /// The entry under the pointer.
    pub hover: Colour,
    /// The face of a key, and its face under the pointer.
    pub key: [Colour; 2],
    /// The edges of a key, from the light to the shade.
    pub rim: [Colour; 4],
    /// The lettering on a key.
    pub ink: Colour,
    /// The lamp on a key when it is on, and when it is off.
    pub led: [Colour; 2],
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
        let c = &look.colours;
        let [shine, shade] = c.edge;
        Palette {
            metal: c.window,
            shine,
            shade,
            gold: c.stripes,
            close: c.close,
            axis: c.axis,
            fg: c.title,
            dim: c.muted,
            lit: c.text,
            bright: c.selected,
            warn: c.alert,
            stop: c.stopped,
            ok: c.game,
            slate: c.apps,
            load: look.bars.rows,
            split: look.bars.split,
            lines: look.bars.lines,
            scale: c.scale,
            unlit: c.number,
            cap: look.bars.cap,
            screen: c.screen,
            dots: c.dots,
            hover: c.hover,
            key: c.key,
            rim: c.key_edge,
            ink: c.key_text,
            led: c.lamp,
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
            metal: [canvas; 2],
            shine: text,
            shade: text,
            gold: [text, canvas, canvas, canvas, text],
            close: [text, canvas],
            axis: [canvas; 2],
            fg: text,
            dim: text,
            lit: text,
            bright: text,
            warn: text,
            stop: text,
            ok: text,
            slate: text,
            load: [text; ROWS],
            split: false,
            lines: None,
            scale: text,
            unlit: text,
            cap: Some(text),
            screen: canvas,
            dots: None,
            hover: canvas,
            key: [canvas; 2],
            rim: [text; 4],
            ink: text,
            led: [text, canvas],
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
            for ink in [panel.lit, panel.bright, panel.ok, panel.warn, panel.stop] {
                assert!(ratio(ink, panel.screen) >= 7.);
            }
            assert!(ratio(panel.slate, panel.screen) >= 6.);
            assert!(ratio(panel.scale, panel.screen) >= 6.);
            assert!(ratio(panel.unlit, panel.screen) >= 4.);
            for metal in panel.metal {
                assert!(ratio(panel.fg, metal) >= 7.);
                assert!(ratio(panel.warn, metal) >= 4.5);
                assert!(ratio(panel.lit, metal) >= 4.5);
                assert!(ratio(panel.dim, metal) >= 3.);
                // A lit word at the brightest point of its glow.
                for (ink, most) in [(panel.lit, 3), (panel.warn, 1), (panel.fg, 3)] {
                    let mut glow = metal.to_le_bytes();
                    for (under, over) in glow.iter_mut().zip(ink.to_le_bytes()) {
                        let mixed = u16::from(*under) * (16 - most) + u16::from(over) * most;
                        *under = u8::try_from(mixed / 16).unwrap();
                    }
                    let glow = Colour::from_le_bytes(glow);
                    assert!(ratio(ink, glow) >= 4.5, "{ink:06x} {}", ratio(ink, glow));
                }
            }
            assert!(ratio(panel.bright, panel.hover) >= 7.);
            let ([face, over], ink) = (panel.key, panel.ink);
            assert!(ratio(ink, face) >= 7. && ratio(ink, over) >= 7.);
            for row in panel
                .load
                .into_iter()
                .chain([panel.cap.unwrap(), panel.warn])
            {
                assert!(ratio(row, panel.screen) >= 3.9);
            }
            assert!(ratio(panel.ok, panel.slate) >= 1.7);
        }
    }
}

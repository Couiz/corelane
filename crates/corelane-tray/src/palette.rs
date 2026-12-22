//! One theme for the taskbar and the core map. Colours are `0xRR_GG_BB`.

/// A colour without an alpha channel.
pub type Colour = u32;

/// The rows of Winamp's own spectrum analyser, lowest first.
const CLASSIC: [Colour; 16] = [
    0x18_84_08, 0x29_94_00, 0x31_9c_08, 0x39_b5_10, 0x32_be_10, 0x29_ce_10, 0x94_de_21, 0xbd_de_29,
    0xd6_b5_21, 0xde_a5_18, 0xc6_7b_08, 0xd6_73_00, 0xd6_66_00, 0xd6_5a_00, 0xce_29_10, 0xef_31_10,
];

/// The same, dark enough for a light taskbar.
const DARKER: [Colour; 16] = [
    0x18_84_08, 0x28_91_00, 0x2e_91_07, 0x2e_91_0d, 0x26_90_0c, 0x1d_92_0b, 0x5c_8a_14, 0x71_85_19,
    0x92_7b_17, 0xa0_77_11, 0xb2_6f_07, 0xbe_66_00, 0xc9_60_00, 0xd2_58_00, 0xce_29_10, 0xef_31_10,
];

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
        load: [Colour; 16],
        /// Falling caps.
        cap: Colour,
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

/// Colours of the core map. It looks like a classic player on either
/// taskbar, so there is one set and one for contrast themes.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// The metal at the edges and in the middle.
    pub metal: [Colour; 2],
    /// Edges that catch the light, and those in the shade.
    pub shine: Colour,
    /// Edges in the shade.
    pub shade: Colour,
    /// The stripes of a title bar from the top.
    pub gold: [Colour; 6],
    /// Lettering on the metal.
    pub fg: Colour,
    /// Lettering that is switched off.
    pub dim: Colour,
    /// Text and digits on a display.
    pub lit: Colour,
    /// Chosen text on a display.
    pub bright: Colour,
    /// Segments that are not lit.
    pub ghost: Colour,
    /// Alerts.
    pub warn: Colour,
    /// Stop sign.
    pub stop: Colour,
    /// Game marks.
    pub ok: Colour,
    /// Managed app marks.
    pub slate: Colour,
    /// Rows of a bar, lowest first.
    pub load: [Colour; 16],
    /// Falling caps.
    pub cap: Colour,
    /// The bars of a live alert.
    pub alert: Colour,
    /// A display.
    pub screen: Colour,
    /// The dots on it.
    pub dots: Colour,
    /// The entry under the pointer.
    pub hover: Colour,
    /// A button: its face, its face under the pointer, the edge in the
    /// light, the edge in the shade, and the lettering.
    pub button: [Colour; 5],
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
                load: DARKER,
                cap: 0x60_60_60,
                alert: 0x8a_28_00,
                game: 0x00_09_0c,
                pause: 0x3a_42_4e,
                stop: 0xb5_1e_33,
            }
        } else {
            IconPalette::Normal {
                load: CLASSIC,
                cap: 0x96_96_96,
                alert: 0xff_99_58,
                game: 0xff_ff_f0,
                pause: 0xe7_ea_ef,
                stop: 0xff_7c_72,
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
            return Palette {
                metal: [canvas; 2],
                shine: text,
                shade: text,
                gold: [canvas, text, canvas, canvas, text, canvas],
                fg: text,
                dim: text,
                lit: text,
                bright: text,
                ghost: canvas,
                warn: text,
                stop: text,
                ok: text,
                slate: text,
                load: [text; 16],
                cap: text,
                alert: text,
                screen: canvas,
                dots: canvas,
                hover: canvas,
                button: [canvas, canvas, text, text, text],
                highlight: Some(highlight),
            };
        }
        Palette {
            metal: [0x1f_1f_2b, 0x3a_38_5a],
            shine: 0x62_62_73,
            shade: 0x0b_0b_14,
            gold: [
                0x40_3a_2c, 0xff_ef_a6, 0xd0_d3_dc, 0x44_3e_33, 0xd4_bd_7b, 0x9a_84_44,
            ],
            fg: 0xf4_f4_fa,
            dim: 0x8c_8c_a2,
            lit: 0x00_e2_00,
            bright: 0xff_ff_ff,
            ghost: 0x08_24_0c,
            warn: 0xff_99_58,
            stop: 0xff_7c_72,
            ok: 0x00_e2_00,
            slate: 0x5c_8f_ff,
            load: CLASSIC,
            cap: 0x96_96_96,
            alert: 0xff_99_58,
            screen: 0,
            dots: 0x18_21_29,
            hover: 0x00_00_c6,
            button: [0xbd_ce_d6, 0xd8_e6_ec, 0xef_fd_ff, 0x69_79_87, 0x18_1c_2c],
            highlight: None,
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
    fn luminance(rgb: Colour) -> f64 {
        let [b, g, r, _] = bgra(rgb, 255);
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
        for (light, strip, hover, expected) in [
            (false, 0x1c_1c_1c, 0x29_29_29, [576, 807, 1689, 1413, 680]),
            (true, 0xee_ee_ee, 0xe3_e3_e3, [542, 759, 1733, 875, 566]),
        ] {
            let theme = Appearance {
                light,
                ..Appearance::default()
            };
            let panel = theme.panel();
            let IconPalette::Normal {
                load,
                cap,
                alert,
                game,
                pause,
                stop,
            } = theme.icon()
            else {
                unreachable!()
            };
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
            for metal in panel.metal {
                assert!(ratio(panel.fg, metal) >= 7.);
                assert!(ratio(panel.warn, metal) >= 4.5);
                assert!(ratio(panel.lit, metal) >= 4.5);
                assert!(ratio(panel.dim, metal) >= 3.);
            }
            assert!(ratio(panel.bright, panel.hover) >= 7.);
            let [face, over, _, _, ink] = panel.button;
            assert!(ratio(ink, face) >= 7. && ratio(ink, over) >= 7.);
            for row in panel.load.into_iter().chain([panel.cap, panel.alert]) {
                assert!(ratio(row, panel.screen) >= 3.9);
            }
            assert!(ratio(panel.ok, panel.slate) >= 1.7);
        }
    }
}

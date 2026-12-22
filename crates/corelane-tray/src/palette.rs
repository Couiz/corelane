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
    /// Animations are switched off in Windows.
    pub still: bool,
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
    /// Rows of a bar, lowest first.
    pub load: [Colour; 16],
    /// Falling caps.
    pub cap: Colour,
    /// The bars of a live alert.
    pub alert: Colour,
    /// The display behind the bars.
    pub screen: Colour,
    /// The dots on the display.
    pub dots: Colour,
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
            Palette {
                panel: canvas,
                fg: text,
                dim: text,
                ok: text,
                warn: text,
                stop: text,
                slate: text,
                load: [text; 16],
                cap: text,
                alert: text,
                screen: canvas,
                dots: canvas,
                hover: canvas,
                edge: text,
                highlight: Some(highlight),
            }
        } else if self.light {
            Palette {
                panel: 0xee_ee_ee,
                fg: 0x17_17_17,
                dim: 0x45_53_67,
                ok: 0x00_43_31,
                warn: 0x8a_33_00,
                stop: 0xb5_1e_33,
                slate: 0x57_6a_8b,
                load: CLASSIC,
                cap: 0x96_96_96,
                alert: 0xff_99_58,
                screen: 0,
                dots: 0x18_21_29,
                hover: 0xe3_e3_e3,
                edge: 0xce_ce_ce,
                highlight: None,
            }
        } else {
            Palette {
                panel: 0x1c_1c_1c,
                fg: 0xfa_fa_fa,
                dim: 0xb5_c3_d6,
                ok: 0x70_e6_bc,
                warn: 0xff_b2_77,
                stop: 0xff_7c_72,
                slate: 0x82_95_b4,
                load: CLASSIC,
                cap: 0x96_96_96,
                alert: 0xff_99_58,
                screen: 0,
                dots: 0x18_21_29,
                hover: 0x29_29_29,
                edge: 0x3e_3e_3e,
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
        for (light, expected) in [
            (false, [576, 807, 1689, 1413, 680]),
            (true, [542, 759, 1733, 875, 566]),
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
                assert!((ratio(colour, panel.panel) * 100. - f64::from(hundredths)).abs() < 0.5);
            }
            for row in load {
                assert!(ratio(row, panel.panel) >= 3.2);
                assert!(ratio(row, panel.hover) >= 2.7);
                assert!(ratio(row, game) >= 1.5);
            }
            // An alert changes the lowest row, which is always there.
            let [lowest, ..] = load;
            for other in [lowest, game] {
                assert!(ratio(alert, other) >= 1.8);
            }
            for row in panel.load.into_iter().chain([panel.cap, panel.alert]) {
                assert!(ratio(row, panel.screen) >= 3.9);
            }
            for ink in [panel.ok, panel.slate, panel.warn] {
                assert!(ratio(ink, panel.panel) >= 4.7);
            }
            assert!(ratio(panel.ok, panel.slate) >= 1.98);
        }
    }
}

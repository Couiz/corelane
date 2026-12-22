//! The panel in the manner of a classic player: a main window, one more for
//! each bank of cores and a list of alerts, stacked and drawn from scratch.

use super::{Action, Display, Glyph, Pattern, Rect, Shape, Style, Target, Text, pixel};
use crate::model::Status;
use crate::palette::{Colour, Palette};
use crate::scene::{Bank, Mark, Owner, Repair, Scene};
use crate::spectrum::ROWS;
use corelane_core::meter::{Finding, Load};

/// Every caption, for the test that looks for missing letters.
#[cfg(test)]
pub(super) const CAPTIONS: [&str; 22] = [
    NAME,
    "GAME CORES",
    "OTHER CORES",
    "P CORES",
    "E CORES",
    "ALL CORES",
    ALERTS,
    ASSIGNED,
    EXTRA,
    GAME,
    APPS,
    KEPT,
    ALERT,
    UNCLEAR,
    LOAD,
    MIN,
    SEC,
    HR,
    PERCENT,
    MIN_ON,
    MIN_ON_P,
    OF_BUSY,
];
const NAME: &str = "CORELANE";
const ALERTS: &str = "ALERTS";
const ASSIGNED: &str = "ASSIGNED";
const EXTRA: &str = "EXTRA";
const GAME: &str = "GAME";
const APPS: &str = "APPS";
const KEPT: &str = "KEPT";
const ALERT: &str = "ALERT";
const UNCLEAR: &str = "UNCLEAR";
const LOAD: &str = "LOAD";
const MIN: &str = "MIN";
const SEC: &str = "SEC";
const HR: &str = "HR";
const PERCENT: &str = "%";
const MIN_ON: &str = "% MIN ON GAME CORES";
const MIN_ON_P: &str = "% MIN ON P CORES";
const OF_BUSY: &str = "% MIN OF BUSY TIME";

/// Width of the panel, and where its displays start and end.
const WIDTH: i32 = 312;
const LEFT: i32 = 12;
const RIGHT: i32 = WIDTH - LEFT;
/// Where the first bar starts and the last one ends.
const BARS: (i32, i32) = (109, 293);

/// Measures the same font that will draw the text.
pub trait Measure {
    /// Width and height in device pixels, optionally wrapping to a width.
    fn size(&self, text: &str, style: Style, wrap_at: Option<i32>) -> (i32, i32);
}

/// Local state of the open window.
#[derive(Clone, Copy, Debug, Default)]
pub struct Interaction {
    /// What is under the pointer.
    pub hover: Option<Action>,
    /// What has a visible focus ring.
    pub focus: Option<Action>,
    /// Whether to include the proof.
    pub expanded: bool,
}

/// Convert device-independent pixels once, rounding to the nearest pixel.
pub fn scale(dip: i32, dpi: u32) -> i32 {
    let factor = i32::try_from(dpi.clamp(48, 768)).unwrap_or(96);
    dip.saturating_mul(factor).saturating_add(48) / 96
}

struct Builder<'a> {
    out: Display,
    dpi: u32,
    theme: Palette,
    input: Interaction,
    measure: &'a dyn Measure,
    y: i32,
}

/// Lay out the panel in client coordinates.
pub fn layout(scene: &Scene, dpi: u32, input: Interaction, measure: &dyn Measure) -> Display {
    let theme = scene.appearance.panel();
    let mut b = Builder {
        out: Display {
            width: scale(WIDTH, dpi),
            panel: theme.screen,
            ..Display::default()
        },
        theme,
        dpi,
        input,
        measure,
        y: 0,
    };
    b.main(scene);
    for bank in &scene.banks {
        b.bank(bank);
    }
    if !scene.banks.is_empty() {
        b.alerts(scene);
    }
    b.y += b.px(2);
    b.out.height = b.y;
    // The metal lies under everything, and its height is only known now.
    let [side, middle] = theme.metal;
    let frame = Rect::new(0, 0, b.out.width, b.y);
    b.shape(frame, side, Pattern::Metal(middle));
    b.out.shapes.rotate_right(1);
    b.bevel(frame, theme.shade, theme.shade);
    let one = b.px(1);
    b.bevel(inset(frame, one), theme.shine, theme.shine);
    // Last in tab order: what the panel offers comes first.
    b.close();
    b.out
}

fn inset(r: Rect, by: i32) -> Rect {
    Rect::new(r.x + by, r.y + by, r.w - 2 * by, r.h - 2 * by)
}

impl Builder<'_> {
    fn px(&self, n: i32) -> i32 {
        scale(n, self.dpi)
    }

    fn shape(&mut self, rect: Rect, colour: Colour, pattern: Pattern) {
        self.out.shapes.push(Shape {
            rect,
            radius: 0,
            colour,
            pattern,
            dpi: self.dpi,
        });
    }

    fn fill(&mut self, rect: Rect, colour: Colour) {
        self.shape(rect, colour, Pattern::Solid);
    }

    /// Edges of one pixel: above and on the left, below and on the right.
    fn bevel(&mut self, r: Rect, upper: Colour, lower: Colour) {
        let one = self.px(1);
        self.fill(Rect::new(r.x, r.bottom() - one, r.w, one), lower);
        self.fill(Rect::new(r.right() - one, r.y, one, r.h), lower);
        self.fill(Rect::new(r.x, r.y, r.w - one, one), upper);
        self.fill(Rect::new(r.x, r.y, one, r.h - one), upper);
    }

    /// A display let into the metal.
    fn screen(&mut self, r: Rect, dotted: bool) {
        self.fill(r, self.theme.screen);
        if dotted {
            self.shape(r, self.theme.dots, Pattern::Screen);
        }
        let around = inset(r, -self.px(1));
        self.bevel(around, self.theme.shade, self.theme.shine);
    }

    fn glyph(&mut self, icon: Glyph, colour: Colour, x: i32, center: i32, dip: i32) {
        let size = self.px(dip);
        self.shape(
            Rect::new(x, center - size / 2, size, size),
            colour,
            Pattern::Glyph(icon),
        );
    }

    fn caption_width(&self, text: &str) -> i32 {
        pixel::width(text) * self.px(1)
    }

    /// Lettering of the skin, centred on a line. Returns where it ends.
    fn caption(&mut self, text: &'static str, x: i32, center: i32, colour: Colour) -> i32 {
        let width = self.caption_width(text);
        let height = pixel::HEIGHT * self.px(1);
        let rect = Rect::new(x, center - height / 2, width, height);
        self.shape(rect, colour, Pattern::Caption(text));
        x + width
    }

    /// One large digit, with the segments that are not lit just visible.
    fn digit(&mut self, digit: Option<u32>, r: Rect, colour: Colour) {
        // Small digits have thin segments, or they would run together.
        let t = self.px(if r.w < self.px(10) { 1 } else { 2 });
        let half = r.h / 2;
        let on = digit.map_or([false; 7], pixel::segments);
        let across = |y| Rect::new(r.x + t, y, r.w - 2 * t, t);
        let down = |x, y: i32, end: i32| Rect::new(x, y, t, end - y);
        let (top, middle, bottom) = (r.y, r.y + half - t / 2, r.bottom() - t);
        let places = [
            across(top),
            down(r.x, top + t, middle),
            down(r.right() - t, top + t, middle),
            across(middle),
            down(r.x, middle + t, bottom),
            down(r.right() - t, middle + t, bottom),
            across(bottom),
        ];
        for (rect, on) in places.into_iter().zip(on) {
            self.fill(rect, if on { colour } else { self.theme.ghost });
        }
    }

    fn width(&self, text: &str, style: Style) -> i32 {
        self.measure
            .size(text, style, None)
            .0
            .clamp(0, self.out.width)
    }

    fn text(&mut self, text: &str, rect: Rect, style: Style, colour: Colour) {
        if rect.w <= 0 {
            return;
        }
        self.out.texts.push(Text {
            value: text.into(),
            rect,
            style,
            colour,
            wrap: false,
        });
    }

    fn wrapped(&mut self, text: &str, rect: Rect, colour: Colour) {
        self.out.texts.push(Text {
            value: text.into(),
            rect,
            style: Style::Body,
            colour,
            wrap: true,
        });
    }

    fn lines(&self, text: &str, width: i32, max: i32) -> i32 {
        let line = self.measure.size("Ag", Style::Body, None).1.max(1);
        let height = self.measure.size(text, Style::Body, Some(width)).1;
        (height.saturating_add(line - 1) / line).clamp(1, max)
    }

    /// The gold stripes with a name in the middle.
    fn title(&mut self, name: &'static str, colour: Colour, ends: (i32, i32)) {
        if self.y > self.px(1) {
            // Where one window ends and the next begins.
            let one = self.px(1);
            let line = Rect::new(one, self.y, self.out.width - 2 * one, one);
            self.fill(line, self.theme.shade);
            let below = Rect {
                y: self.y + one,
                ..line
            };
            self.fill(below, self.theme.shine);
            self.y += self.px(3);
        }
        let center = self.y + self.px(8);
        let width = self.caption_width(name);
        let start = (self.out.width - width) / 2;
        let gap = self.px(6);
        let one = self.px(1);
        for (from, to) in [
            (self.px(ends.0), start - gap),
            (start + width + gap, self.px(ends.1)),
        ] {
            for (y, ink) in (0..).zip(self.theme.gold) {
                self.fill(
                    Rect::new(from, center + (y - 3) * one, (to - from).max(0), one),
                    ink,
                );
            }
        }
        self.caption(name, start, center, colour);
        self.y += self.px(16);
    }

    fn close(&mut self) {
        let action = Action::Close;
        let rect = Rect::new(self.px(296), self.px(3), self.px(12), self.px(12));
        let ink = if self.input.hover == Some(action) {
            self.theme.bright
        } else {
            let [_, light, ..] = self.theme.gold;
            light
        };
        let center = rect.y + rect.h / 2;
        self.glyph(Glyph::Close, ink, rect.x + self.px(2), center, 9);
        self.focus(rect, action, 0);
        self.out.targets.push(Target { rect, action });
    }

    /// A dotted ring around what the keyboard would choose.
    fn focus(&mut self, rect: Rect, action: Action, by: i32) {
        let hover = self.input.hover == Some(action) && self.theme.highlight.is_some();
        if self.input.focus == Some(action) || hover {
            self.shape(
                inset(rect, self.px(by)),
                self.theme.highlight.unwrap_or(self.theme.bright),
                Pattern::Outline {
                    width: self.px(1),
                    dash: if hover { 0 } else { self.px(1) },
                },
            );
        }
    }

    fn main(&mut self, scene: &Scene) {
        self.y += self.px(1);
        self.title(NAME, self.theme.fg, (22, 290));
        let [_, _, _, _, gold, _] = self.theme.gold;
        self.glyph(Glyph::Lanes, gold, self.px(7), self.px(9), 11);
        self.y += self.px(3);
        self.clock(scene);
        let left = self.px(112);
        let right = self.px(RIGHT);
        let height = self.px(21);
        let song = Rect::new(left, self.y, right - left, height);
        self.screen(song, false);
        let room = song.w - self.px(10);
        let mut title = scene.title.clone();
        if self.width(&title, Style::Title) > room {
            while title.pop().is_some() && self.width(&format!("{title}…"), Style::Title) > room {
            }
            title.push('…');
        }
        self.text(
            &title,
            Rect::new(left + self.px(5), song.y, room, height),
            Style::Title,
            self.theme.lit,
        );
        self.share(scene, left);
        self.lamps(scene, left, right);
        self.y += self.px(54);
        let reason = match scene.finding {
            Finding::Unclear(_) => scene.verdict.as_ref(),
            _ => None,
        };
        for text in scene.subtitle.iter().chain(reason) {
            self.y += self.px(5);
            self.notice(text, self.theme.lit, 3);
        }
        self.y += self.px(3);
    }

    /// Wrapped text on a display of its own.
    fn notice(&mut self, text: &str, colour: Colour, most: i32) {
        let width = self.px(RIGHT - LEFT - 12);
        let height = self.lines(text, width, most) * self.px(16);
        let edge = self.px(3);
        let rect = Rect::new(
            self.px(LEFT),
            self.y,
            self.px(RIGHT) - self.px(LEFT),
            height + 2 * edge,
        );
        self.screen(rect, false);
        let inner = Rect::new(rect.x + self.px(6), rect.y + edge, width, height);
        self.wrapped(text, inner, colour);
        self.y += rect.h + self.px(1);
    }

    /// What corelane does, and for how long the game has been running, where
    /// a player has the time of the song.
    fn clock(&mut self, scene: &Scene) {
        let screen = Rect::new(self.px(LEFT), self.y, self.px(92), self.px(53));
        self.screen(screen, true);
        let (icon, ink) = match scene.status {
            Status::Starting => (Glyph::Lanes, self.theme.lit),
            Status::Paused => (Glyph::Pause, self.theme.lit),
            Status::Stopped(_) => (Glyph::Stop, self.theme.stop),
            Status::Running if scene.playing => (Glyph::Play, self.theme.lit),
            Status::Running => (Glyph::Controller, self.theme.lit),
        };
        let top = self.y + self.px(9);
        let height = self.px(25);
        self.glyph(icon, ink, screen.x + self.px(5), top + height / 2, 12);
        // Minutes and seconds, and from an hour on hours and minutes.
        let minutes = scene.played.map(|p| p.as_secs() / 60);
        let hours = minutes.is_some_and(|m| m >= 60);
        let pair = |n: u64| {
            let n = u32::try_from(n.min(99)).unwrap_or(99);
            [Some(n / 10), Some(n % 10)]
        };
        let digits = scene.played.map_or([[None; 2]; 2], |p| {
            let seconds = p.as_secs();
            if hours {
                [pair(seconds / 3600), pair(seconds / 60 % 60)]
            } else {
                [pair(seconds / 60), pair(seconds % 60)]
            }
        });
        let names = if hours { [HR, MIN] } else { [MIN, SEC] };
        let lit = scene.played.is_some();
        let dim = if lit {
            self.theme.lit
        } else {
            self.theme.ghost
        };
        for ((x, pair), name) in [22, 58].into_iter().zip(digits).zip(names) {
            let x = screen.x + self.px(x);
            for (i, digit) in (0..).zip(pair) {
                let at = Rect::new(x + self.px(15) * i, top, self.px(12), height);
                self.digit(digit, at, self.theme.lit);
            }
            let middle = x + (self.px(27) - self.caption_width(name)) / 2;
            self.caption(name, middle, screen.bottom() - self.px(10), dim);
        }
        for y in [8, 16] {
            let dot = Rect::new(
                screen.x + self.px(52),
                top + self.px(y),
                self.px(2),
                self.px(2),
            );
            self.fill(dot, dim);
        }
    }

    /// The least of the game's time that ran where it should.
    fn share(&mut self, scene: &Scene, left: i32) {
        let field = Rect::new(left, self.y + self.px(26), self.px(33), self.px(15));
        self.screen(field, false);
        let part = scene.share.filter(|_| scene.playing).map(|share| {
            // Never more than was measured, so rounded down.
            let of = u128::from(share.of.max(1));
            let percent = u128::from(share.on.min(share.of)) * 100 / of;
            u32::try_from(percent).unwrap_or(100)
        });
        self.number(part, field.x + self.px(3), field.y + self.px(3), (6, 9, 9));
        let on = match scene.banks.as_slice() {
            [_] => OF_BUSY,
            [bank, _] if bank.name == "P cores" => MIN_ON_P,
            _ => MIN_ON,
        };
        let ink = if part.is_some() {
            self.theme.fg
        } else {
            self.theme.dim
        };
        let center = field.y + field.h / 2;
        self.caption(on, field.right() + self.px(5), center, ink);
    }

    /// Up to three digits without leading zeros. Takes the width, the height
    /// and the pitch of a digit.
    fn number(&mut self, value: Option<u32>, x: i32, y: i32, size: (i32, i32, i32)) {
        let (width, height, pitch) = size;
        for (i, unit) in (0..).zip([100, 10, 1]) {
            let digit = value
                .filter(|v| *v >= unit || unit == 1)
                .map(|v| v / unit % 10);
            let at = Rect::new(x + self.px(pitch * i), y, self.px(width), self.px(height));
            self.digit(digit, at, self.theme.lit);
        }
    }

    /// Where a player says mono and stereo.
    fn lamps(&mut self, scene: &Scene, left: i32, right: i32) {
        let center = self.y + self.px(49);
        let (verdict, ink) = match scene.finding {
            Finding::None => (KEPT, None),
            Finding::Kept => (KEPT, Some(self.theme.lit)),
            Finding::Alert(_) => (ALERT, Some(self.theme.warn)),
            Finding::Unclear(_) => (UNCLEAR, Some(self.theme.fg)),
        };
        self.lamp(verdict, left, center, ink);
        let apps = right - self.caption_width(APPS);
        let game = apps - self.px(12) - self.lamp_width(GAME);
        let lit = |on: bool| on.then_some(self.theme.lit);
        let (playing, managed) = (lit(scene.playing), lit(scene.tag.is_some()));
        self.lamp(GAME, game, center, playing);
        self.lamp(APPS, apps - self.px(8), center, managed);
    }

    fn lamp_width(&self, text: &str) -> i32 {
        self.px(8) + self.caption_width(text)
    }

    fn lamp(&mut self, text: &'static str, x: i32, center: i32, ink: Option<Colour>) {
        let size = self.px(5);
        let lamp = Rect::new(x, center - size / 2, size, size);
        self.fill(lamp, ink.unwrap_or(self.theme.ghost));
        if self.theme.highlight.is_some() {
            self.bevel(lamp, self.theme.fg, self.theme.fg);
        }
        self.caption(text, x + self.px(8), center, ink.unwrap_or(self.theme.dim));
    }

    fn cells(&self, count: usize, height: i32) -> Vec<Rect> {
        let gap = self.px(if count > 8 { 2 } else { 4 });
        let (left, right) = (self.px(BARS.0), self.px(BARS.1));
        let n = i32::try_from(count.min(64)).unwrap_or_default();
        let at = |i: i32| left + i * (right - left + gap) / n.max(1);
        (0..n)
            .map(|i| Rect::new(at(i), self.y, at(i + 1) - gap - at(i), height))
            .collect()
    }

    fn bank(&mut self, bank: &Bank) {
        let name = match bank.name {
            "Game cores" => "GAME CORES",
            "Other cores" => "OTHER CORES",
            "P cores" => "P CORES",
            "E cores" => "E CORES",
            _ => "ALL CORES",
        };
        let ink = if bank.alert {
            self.theme.warn
        } else {
            self.theme.fg
        };
        self.title(name, ink, (LEFT - 1, RIGHT + 1));
        // Every row of the display is as high as the next.
        let height = self.px(3) * i32::from(ROWS);
        let marks = i32::try_from(bank.marks.len()).unwrap_or_default();
        let screen = Rect::new(
            self.px(LEFT),
            self.y,
            self.px(RIGHT) - self.px(LEFT),
            height + self.px(10) + marks * self.px(14) + if bank.alert { self.px(5) } else { 0 },
        );
        self.screen(screen, true);
        self.y += self.px(5);
        self.load(bank);
        self.bars(bank, height);
        self.y += height;
        if bank.alert {
            let (left, right) = (self.px(BARS.0), self.px(BARS.1));
            self.shape(
                Rect::new(left, self.y + self.px(2), right - left, self.px(2)),
                self.theme.warn,
                Pattern::Dashes,
            );
            self.y += self.px(5);
        }
        for mark in &bank.marks {
            self.mark(mark);
        }
        self.y = screen.bottom() + self.px(5);
    }

    /// The mean load of the bank in the last second, in large digits.
    fn load(&mut self, bank: &Bank) {
        let sum = bank
            .cores
            .iter()
            .try_fold(Load::default(), |sum, core| sum.combine(core.load));
        let x = self.px(LEFT + 9);
        self.number(sum.map(Load::percent), x, self.y + self.px(3), (15, 27, 19));
        let ink = self.theme.lit;
        let base = self.y + self.px(27);
        self.caption(PERCENT, x + self.px(57), base, ink);
        self.caption(LOAD, x, self.y + self.px(41), ink);
    }

    fn bars(&mut self, bank: &Bank, height: i32) {
        let contrast = self.theme.highlight.is_some();
        let cells = self.cells(bank.levels.len(), height);
        let rows = if bank.alert {
            [self.theme.alert; 16]
        } else {
            self.theme.load
        };
        let check = if contrast && bank.alert {
            self.px(2)
        } else {
            0
        };
        for (cell, (core, &level)) in cells.into_iter().zip(bank.cores.iter().zip(&bank.levels)) {
            if core.parked {
                let (width, dash) = (self.px(1), self.px(3));
                self.shape(cell, self.theme.alert, Pattern::Outline { width, dash });
                let size = self.px(14);
                let width = cell.w.min(size);
                let symbol = Rect::new(
                    cell.x + (cell.w - width) / 2,
                    cell.y + (cell.h - size) / 2,
                    width,
                    size,
                );
                self.shape(symbol, self.theme.alert, Pattern::Glyph(Glyph::Pause));
            } else {
                self.shape(cell, self.theme.cap, Pattern::Bar { level, rows, check });
                if contrast {
                    let (width, dash) = (self.px(1), self.px(1));
                    self.shape(cell, self.theme.fg, Pattern::Outline { width, dash });
                }
            }
        }
    }

    fn mark(&mut self, mark: &Mark) {
        let height = self.px(14);
        let (symbol, ink) = match mark.owner {
            Owner::Game => (Glyph::Controller, self.theme.ok),
            Owner::Apps => (Glyph::Windows, self.theme.slate),
        };
        let colour = if mark.extra { self.theme.warn } else { ink };
        let name = if mark.extra { EXTRA } else { ASSIGNED };
        let center = self.y + self.px(9);
        self.caption(name, self.px(LEFT + 9), center, colour);
        self.glyph(symbol, colour, self.px(91), center, 13);
        let pattern = if mark.extra {
            Pattern::Extra
        } else if self.theme.highlight.is_some() && mark.owner == Owner::Apps {
            Pattern::Hatch
        } else {
            Pattern::Solid
        };
        let size = self.px(6);
        for (mut cell, lit) in self
            .cells(mark.cells.len(), size)
            .into_iter()
            .zip(&mark.cells)
        {
            if *lit {
                cell.y = center - size / 2;
                self.shape(cell, colour, pattern);
            }
        }
        self.y += height;
    }

    /// The live alert, the earlier ones and the repair, if there are any.
    fn alerts(&mut self, scene: &Scene) {
        let past = scene.history.iter().any(|p| Some(p.bank) == scene.latest);
        if !past && scene.repair.is_none() && scene.note.is_none() && scene.failure.is_none() {
            return;
        }
        self.title(ALERTS, self.theme.fg, (LEFT - 1, RIGHT + 1));
        if let Some(repair) = &scene.repair {
            self.button(repair);
        } else if let Some(note) = &scene.note {
            self.notice(note, self.theme.warn, 2);
            self.y += self.px(3);
        }
        if let Some(failure) = &scene.failure {
            self.notice(failure, self.theme.warn, 2);
            self.y += self.px(3);
        }
        self.review(scene);
    }

    fn button(&mut self, repair: &Repair) {
        let action = Action::Fix;
        let rect = Rect::new(
            self.px(LEFT),
            self.y,
            self.px(RIGHT) - self.px(LEFT),
            self.px(26),
        );
        let [face, over, light, shade, ink] = self.theme.button;
        let hover = repair.enabled && self.input.hover == Some(action);
        self.fill(rect, if hover { over } else { face });
        self.bevel(rect, light, shade);
        let around = inset(rect, -self.px(1));
        self.bevel(around, self.theme.shade, self.theme.shade);
        let center = rect.y + rect.h / 2;
        // Lit while it can be pressed.
        let size = self.px(5);
        let lamp = Rect::new(rect.x + self.px(8), center - size / 2, size, size);
        self.fill(
            lamp,
            if repair.enabled {
                self.theme.warn
            } else {
                shade
            },
        );
        self.bevel(lamp, ink, ink);
        let colour = if repair.enabled { ink } else { shade };
        let left = rect.x + self.px(20);
        let arrow = rect.right() - self.px(20);
        let width = arrow - self.px(6) - left;
        // Shorten the name, not the end, so the button still says what it
        // does and where to.
        let mut label = repair.label.clone();
        let mut name = repair.name.clone();
        while self.width(&label, Style::Bold) > width && name.pop().is_some() {
            label = Repair::text(repair.owner, &format!("{name}…"));
        }
        self.text(
            &label,
            Rect::new(left, rect.y, width, rect.h),
            Style::Bold,
            colour,
        );
        self.glyph(Glyph::Arrow, colour, arrow, center, 13);
        if repair.enabled {
            self.focus(rect, action, 3);
            self.out.targets.push(Target { rect, action });
        }
        self.y += rect.h + self.px(4);
    }

    /// Earlier alerts, set out like the songs of a list.
    fn review(&mut self, scene: &Scene) {
        let Some(past) = scene.history.iter().find(|p| Some(p.bank) == scene.latest) else {
            return;
        };
        let action = Action::Review;
        let available = scene.repair.is_none();
        let open = available && self.input.expanded;
        let (left, right) = (self.px(LEFT), self.px(RIGHT));
        let line = self.px(17);
        let inner = left + self.px(6);
        let width = right - self.px(6) - inner;
        let entry = Rect::new(left, self.y, right - left, self.px(22));
        let mut height = entry.h;
        if open {
            for past in &scene.history {
                height += (1 + self.lines(&past.proof, width, 8)) * line + self.px(6);
            }
        }
        self.screen(Rect::new(left, self.y, right - left, height), false);
        let hover = available && self.input.hover == Some(action);
        if hover {
            self.fill(entry, self.theme.hover);
        }
        let ink = if hover {
            self.theme.bright
        } else {
            self.theme.lit
        };
        let time = self.width(&past.time, Style::Small).min(self.px(80));
        self.text(
            &past.time,
            Rect::new(inner, entry.y, time, entry.h),
            Style::Small,
            ink,
        );
        let x = inner + time + self.px(8);
        let end = if available {
            right - self.px(22)
        } else {
            right - self.px(6)
        };
        self.text(
            &past.issue,
            Rect::new(x, entry.y, end - x, entry.h),
            Style::Small,
            ink,
        );
        self.y += entry.h;
        if available {
            let center = entry.y + entry.h / 2;
            let chevron = Glyph::Chevron(self.input.expanded);
            self.glyph(chevron, ink, right - self.px(18), center, 12);
            self.focus(entry, action, 1);
            self.out.targets.push(Target {
                rect: entry,
                action,
            });
        }
        if open {
            for past in &scene.history {
                self.text(
                    &past.heading,
                    Rect::new(inner, self.y, width, line),
                    Style::Bold,
                    self.theme.bright,
                );
                self.y += line;
                let height = self.lines(&past.proof, width, 8) * line;
                self.wrapped(
                    &past.proof,
                    Rect::new(inner, self.y, width, height),
                    self.theme.lit,
                );
                self.y += height + self.px(6);
            }
        }
        self.y += self.px(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::Contrast;
    use crate::scene::{
        self, BenchView,
        tests::{frame, reading, take},
    };
    use std::time::Instant;

    struct Fixed(u32);
    impl Measure for Fixed {
        fn size(&self, text: &str, style: Style, wrap: Option<i32>) -> (i32, i32) {
            let width = i32::try_from(text.chars().count()).unwrap() * scale(7, self.0);
            let line = scale(style.height(), self.0);
            let limit = wrap.unwrap_or(width).max(1);
            (
                width.min(limit),
                line * ((width + limit - 1) / limit).max(1),
            )
        }
    }

    fn panel(scene: &Scene) -> Display {
        layout(scene, 96, Interaction::default(), &Fixed(96))
    }

    fn loads(display: &Display) -> Vec<Rect> {
        display
            .shapes
            .iter()
            .filter(|s| matches!(s.pattern, Pattern::Bar { .. }))
            .map(|s| s.rect)
            .collect()
    }

    #[test]
    fn heights_and_dpi_follow_the_contents() {
        let scene = frame(reading());
        let normal = panel(&scene);
        assert_eq!((normal.width, normal.height), (312, 271));
        let double = layout(&scene, 192, Interaction::default(), &Fixed(192));
        assert_eq!((double.width, double.height), (624, 542));
        for (a, b) in normal.texts.iter().zip(&double.texts) {
            assert_eq!(a.value, b.value);
            assert_eq!(b.rect.h, 2 * a.rect.h);
            assert_eq!(b.rect.x, 2 * a.rect.x);
            assert_eq!(b.rect.y, 2 * a.rect.y);
            assert_eq!(b.rect.w, 2 * a.rect.w);
        }
        let mut r = reading();
        r.game = None;
        assert_eq!(panel(&frame(r.clone())).height, 243);
        r.split = None;
        assert_eq!(panel(&frame(r)).height, 161);
        let mut r = reading();
        r.split = None;
        assert_eq!(panel(&frame(r)).height, 189);
        for (status, height) in [
            (Status::Starting, 79),
            (Status::Paused, 79),
            (Status::Stopped("Problem".into()), 107),
        ] {
            let solo = panel(&scene::compose(
                &status,
                &BenchView::default(),
                Instant::now(),
            ));
            assert_eq!(solo.height, height);
            assert_eq!(solo.tab(None, false), Some(Action::Close));
            assert_eq!(solo.targets.len(), 1);
        }
    }

    #[test]
    fn cells_use_the_full_width_and_unselected_marks_are_blank() {
        let mut scene = frame(reading());
        let bank = scene.banks.first_mut().unwrap();
        bank.marks.first_mut().unwrap().cells.fill(false);
        let display = panel(&scene);
        let boxes = loads(&display);
        assert_eq!(boxes.len(), 16);
        assert!(boxes.iter().all(|rect| matches!(rect.w, 19 | 20)));
        assert_eq!(boxes.first().unwrap().x, 109);
        assert_eq!(boxes.last().unwrap().right(), 293);
        assert!(
            display
                .shapes
                .iter()
                .any(|s| matches!(s.pattern, Pattern::Bar { level, .. } if level.bar == 8))
        );
        // Every mark of the lower bank and none of the upper.
        let theme = scene.appearance.panel();
        let marks = |ink| {
            let mark = |s: &&Shape| s.colour == ink && s.pattern == Pattern::Solid;
            let in_cell = |s: &&Shape| boxes.iter().any(|b| b.x == s.rect.x && b.w == s.rect.w);
            display.shapes.iter().filter(mark).filter(in_cell).count()
        };
        assert_eq!((marks(theme.ok), marks(theme.slate)), (0, 8));
        let mut r = reading();
        r.lower.extend(r.upper.clone());
        r.upper.first_mut().unwrap().parked = true;
        let display = panel(&frame(r));
        let boxes = loads(&display);
        assert_eq!(boxes.len(), 23);
        assert_eq!(boxes.first().unwrap().x, 132);
        assert_eq!(boxes.last().unwrap().right(), 293);
        assert_eq!(
            boxes.last().unwrap().x - boxes.iter().rev().nth(1).unwrap().right(),
            2
        );
        assert!(
            display
                .shapes
                .iter()
                .any(|s| s.pattern == Pattern::Glyph(Glyph::Pause))
        );
    }

    #[test]
    fn only_a_live_problem_gets_dashes_and_matching_extra_marks() {
        let mut r = reading();
        let game = r.game.as_mut().unwrap();
        game.game_sets = corelane_core::meter::Assignment::Known {
            assigned: vec![true; 8],
            extra: vec![true; 8],
            offenders: vec![],
        };
        let quiet = panel(&frame(r.clone()));
        assert!(!quiet.shapes.iter().any(|s| s.pattern == Pattern::Extra));
        r.game.as_mut().unwrap().b.max = 25;
        r.game.as_mut().unwrap().a.max = 75;
        let mut bench = BenchView::default();
        take(&mut bench, r);
        let live = panel(&scene::compose(&Status::Running, &bench, Instant::now()));
        let inks = |display: &Display| {
            let ink = |s: &Shape| match s.pattern {
                Pattern::Bar { rows, .. } => Some(rows),
                _ => None,
            };
            display.shapes.iter().filter_map(ink).collect::<Vec<_>>()
        };
        let theme = crate::palette::Appearance::default().panel();
        assert_eq!(
            inks(&live),
            [[theme.load; 8], [[theme.alert; 16]; 8]].concat()
        );
        assert_eq!(live.height, 335);
        assert_eq!(
            live.shapes
                .iter()
                .filter(|s| s.pattern == Pattern::Dashes)
                .count(),
            1
        );
        assert_eq!(
            live.shapes
                .iter()
                .filter(|s| s.pattern == Pattern::Extra)
                .count(),
            8
        );
        assert_eq!(live.tab(None, false), Some(Action::Close));
        take(&mut bench, reading());
        let scene = scene::compose(&Status::Running, &bench, Instant::now());
        let closed = panel(&scene);
        assert_eq!(closed.tab(None, false), Some(Action::Review));
        assert_eq!(closed.tab(Some(Action::Review), true), Some(Action::Close));
        for target in &closed.targets {
            let r = target.rect;
            assert_eq!(
                closed.hit(r.x + r.w / 2, r.y + r.h / 2),
                Some(target.action)
            );
        }
        let open = layout(
            &scene,
            96,
            Interaction {
                expanded: true,
                ..Default::default()
            },
            &Fixed(96),
        );
        assert!(open.height > closed.height);
        assert!(open.texts.iter().any(|t| t.value.contains("25%")));
    }

    #[test]
    fn a_long_title_stays_on_its_display_and_contrast_uses_patterns() {
        let mut scene = frame(reading());
        scene.title = "long".repeat(10);
        scene.appearance.contrast = Some(Contrast {
            canvas: 0,
            text: 1,
            highlight: 2,
        });
        let display = panel(&scene);
        let title = display
            .texts
            .iter()
            .find(|t| t.style == Style::Title)
            .unwrap();
        assert!(title.value.ends_with('…'));
        let width = i32::try_from(title.value.chars().count()).unwrap() * 7;
        assert!(width <= title.rect.w && title.rect.right() < display.width);
        assert!(display.shapes.iter().any(|s| s.pattern == Pattern::Hatch));
        let checks = |display: &Display| {
            let check = |s: &Shape| match s.pattern {
                Pattern::Bar { check, .. } => Some(check),
                _ => None,
            };
            display.shapes.iter().filter_map(check).collect::<Vec<_>>()
        };
        assert_eq!(checks(&display), [0; 16]);
        scene.banks.last_mut().unwrap().alert = true;
        assert_eq!(checks(&panel(&scene)), [[0; 8], [2; 8]].concat());
    }

    #[test]
    fn repair_precedes_review_and_waiting_is_inert() {
        use crate::scene::{Fix, tests::contention};
        let mut bench = BenchView::default();
        take(&mut bench, contention(0));
        take(&mut bench, reading());
        take(&mut bench, contention(1));
        let show = |b: &BenchView| panel(&scene::compose(&Status::Running, b, Instant::now()));
        let ready = show(&bench);
        assert_eq!(ready.targets.len(), 2);
        assert_eq!(ready.tab(None, false), Some(Action::Fix));
        assert!(
            ready
                .shapes
                .iter()
                .any(|s| s.pattern == Pattern::Glyph(Glyph::Arrow))
        );
        assert!(ready.texts.iter().any(|t| t.value == "08:05"));
        assert!(
            !ready
                .shapes
                .iter()
                .any(|s| matches!(s.pattern, Pattern::Glyph(Glyph::Chevron(_))))
        );
        bench.fix = Fix::Asked {
            since: Instant::now(),
        };
        let waiting = show(&bench);
        assert_eq!(waiting.tab(None, false), Some(Action::Close));
        assert_eq!(waiting.height, ready.height);
        for why in [
            "the cores read back differ",
            "nothing to change",
            "corelane did not answer",
            "corelane could not take that just now",
            "Windows denied access to the process",
        ] {
            bench.fix = Fix::Failed(why.into());
            let failed = show(&bench);
            assert_eq!(failed.tab(None, false), Some(Action::Fix));
            assert!(failed.height > ready.height);
            assert!(
                failed
                    .texts
                    .iter()
                    .any(|t| t.value == format!("Not confirmed: {why}"))
            );
        }
    }

    #[test]
    fn a_long_name_gives_way_before_where_the_repair_goes() {
        use crate::scene::tests::contention;
        let mut bench = BenchView::default();
        for _ in 0..3 {
            take(&mut bench, contention(1));
        }
        let mut scene = scene::compose(&Status::Running, &bench, Instant::now());
        let repair = scene.repair.as_mut().unwrap();
        repair.name = "a-very-long-background-program".into();
        repair.label = Repair::text(repair.owner, &repair.name);
        let shown = panel(&scene);
        let label = shown
            .texts
            .iter()
            .find(|t| t.value.starts_with("Move "))
            .unwrap();
        assert!(label.value.ends_with("… to other cores"), "{}", label.value);
        assert!(label.value.len() < "Move a-very-long-background-program to other cores".len());
        assert!(i32::try_from(label.value.chars().count()).unwrap() * 7 <= label.rect.w);
    }

    fn captions(display: &Display) -> Vec<&'static str> {
        let caption = |s: &Shape| match s.pattern {
            Pattern::Caption(text) => Some(text),
            _ => None,
        };
        display.shapes.iter().filter_map(caption).collect()
    }

    #[test]
    fn the_clock_changes_from_minutes_to_hours() {
        let mut scene = frame(reading());
        let mut show = |seconds| {
            scene.played = Some(std::time::Duration::from_secs(seconds));
            let display = panel(&scene);
            let lit = scene.appearance.panel().lit;
            // Only the digits of the clock, which are the first ones.
            let on = |s: &&Shape| s.pattern == Pattern::Solid && s.rect.x > 30 && s.rect.x < 100;
            let count = display.shapes.iter().filter(on).filter(|s| s.rect.y < 60);
            (
                count.filter(|s| s.colour == lit).count(),
                captions(&display).contains(&HR),
            )
        };
        // Segments of 0, 1, 5 and 1, then of 0, 1, 0 and 2, and two dots.
        assert_eq!(show(111), (6 + 2 + 5 + 2 + 2, false));
        assert_eq!(show(3600 + 120), (6 + 2 + 6 + 5 + 2, true));
    }

    #[test]
    fn everything_fits_in_the_panel_at_every_scale() {
        use crate::scene::tests::contention;
        let mut bench = BenchView::default();
        take(&mut bench, contention(0));
        take(&mut bench, reading());
        take(&mut bench, contention(1));
        let mut scene = scene::compose(&Status::Running, &bench, Instant::now());
        scene.played = Some(std::time::Duration::from_secs(5999));
        for dpi in [96, 120, 144, 168, 192, 240, 288] {
            let shown = layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
            let all = Rect::new(0, 0, shown.width, shown.height);
            let boxes = shown.shapes.iter().map(|s| s.rect);
            for r in boxes.chain(shown.texts.iter().map(|t| t.rect)) {
                assert_eq!(r.within(all), r, "at {dpi}");
            }
            // Lettering never runs into other lettering.
            let captions: Vec<_> = shown
                .shapes
                .iter()
                .filter(|s| matches!(s.pattern, Pattern::Caption(_)))
                .collect();
            for (i, a) in captions.iter().enumerate() {
                for b in captions.iter().skip(i + 1) {
                    let both = a.rect.within(b.rect);
                    assert!(both.w == 0 || both.h == 0, "{a:?} {b:?}");
                }
            }
        }
    }
}

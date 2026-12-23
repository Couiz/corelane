//! The panel in the manner of a classic player: a main window, one more for
//! each bank of cores and a list of alerts, stacked and drawn from scratch.

use super::{Action, Display, Pattern, Rect, Shape, Sign, Style, Target, Text, pixel};
use crate::model::Status;
use crate::palette::{Colour, Palette};
use crate::scene::{Bank, Mark, Owner, Repair, Scene};
use crate::spectrum::ROWS;
use corelane_core::meter::{Finding, Load};

/// Every title bar, for the test that looks for missing letters.
#[cfg(test)]
pub(super) const TITLES: [&str; 7] = [
    NAME,
    ALERTS,
    GAME_CORES,
    OTHER_CORES,
    P_CORES,
    E_CORES,
    ALL_CORES,
];
const NAME: &str = "CORELANE";
const ALERTS: &str = "ALERTS";
const GAME_CORES: &str = "GAME CORES";
const OTHER_CORES: &str = "OTHER CORES";
const P_CORES: &str = "P CORES";
const E_CORES: &str = "E CORES";
const ALL_CORES: &str = "ALL CORES";
const ASSIGNED: &str = "ASSIGNED";
const EXTRA_APPS: &str = "EXTRA APPS";
const EXTRA_GAME: &str = "EXTRA GAME";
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
const AT_LEAST: &str = "≥";
const ON_GAME: &str = "% ON GAME CORES";
const ON_P: &str = "% ON P CORES";
const OF_BUSY: &str = "% OF BUSY TIME";

/// Width of the panel, and where its displays start and end.
const WIDTH: i32 = 312;
const LEFT: i32 = 12;
const RIGHT: i32 = WIDTH - LEFT;
/// Where the text on a display starts.
const INNER: i32 = LEFT + 6;
/// Where the first bar starts and the last one ends.
const BARS: (i32, i32) = (86, 294);
/// Width, height and pitch of the digits of the clock.
const DIGIT: (i32, i32, i32) = (9, 13, 12);
/// What a title too long for its display has before it starts again.
const AGAIN: &str = "  ***  ";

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
    /// How many letters a long title has moved on.
    pub scroll: usize,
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
    /// Where the window being drawn starts, in shapes and in pixels.
    start: (usize, i32),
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
        start: (0, 0),
    };
    b.main(scene);
    for bank in &scene.banks {
        b.bank(bank);
    }
    if !scene.banks.is_empty() {
        b.alerts(scene);
    }
    b.out.height = b.y;
    // Last in tab order: what the panel offers comes first.
    b.close();
    b.out
}

fn inset(r: Rect, by: i32) -> Rect {
    Rect::new(r.x + by, r.y + by, r.w - 2 * by, r.h - 2 * by)
}

fn mix(a: Colour, b: Colour) -> Colour {
    let mut out = a.to_le_bytes();
    for (a, b) in out.iter_mut().zip(b.to_le_bytes()) {
        *a = a.midpoint(b);
    }
    Colour::from_le_bytes(out)
}

impl Builder<'_> {
    fn px(&self, n: i32) -> i32 {
        scale(n, self.dpi)
    }

    /// Whether a contrast theme is on.
    fn plain(&self) -> bool {
        self.theme.highlight.is_some()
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

    /// A small picture, centred on a line.
    fn sign(&mut self, sign: Sign, x: i32, center: i32, colour: Colour) {
        let (w, h) = sign.size();
        let one = self.px(1);
        let rect = Rect::new(x, center - h * one / 2, w * one, h * one);
        self.shape(rect, colour, Pattern::Pixels(sign.rows()));
    }

    /// Width of lettering, or none if a letter is missing.
    fn letters_width(&self, text: &str) -> Option<i32> {
        Some(pixel::width(text)? * self.px(1))
    }

    /// Lettering of the skin, centred on a line. Returns where it ends.
    fn letters(&mut self, text: &str, x: i32, center: i32, colour: Colour) -> i32 {
        let one = self.px(1);
        let height = pixel::HEIGHT * one;
        let mut x = x;
        for c in text.chars() {
            let Some(rows) = pixel::rows(c) else {
                continue;
            };
            let width = pixel::across(rows) * one;
            if c != ' ' {
                let rect = Rect::new(x, center - height / 2, width, height);
                self.shape(rect, colour, Pattern::Pixels(rows));
            }
            x += width + one;
        }
        x - one
    }

    fn caption_width(&self, text: &str) -> i32 {
        self.letters_width(text).unwrap_or_default()
    }

    fn caption(&mut self, text: &str, x: i32, center: i32, colour: Colour) -> i32 {
        self.letters(text, x, center, colour)
    }

    /// One digit of segments this thick, which meet at the corners but do not
    /// fill them.
    fn digit(&mut self, digit: u32, r: Rect, t: i32, colour: Colour) {
        let [top, left, right, middle, low_left, low_right, bottom] = pixel::segments(digit);
        let half = r.y + (r.h - t) / 2;
        let end = r.bottom() - t;
        for (on, y) in [(top, r.y), (middle, half), (bottom, end)] {
            if on {
                self.fill(Rect::new(r.x + t, y, r.w - 2 * t, t), colour);
            }
        }
        for (upper, lower, x) in [(left, low_left, r.x), (right, low_right, r.right() - t)] {
            // Without a bar in the middle the side runs through.
            let gap = if middle { t } else { 0 };
            if upper {
                self.fill(Rect::new(x, r.y + t, t, half + t - gap - r.y - t), colour);
            }
            if lower {
                self.fill(Rect::new(x, half + gap, t, end - half - gap), colour);
            }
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

    /// Starts a window with its title bar. What follows lies on its metal.
    fn open(&mut self, name: &str, ink: Colour, ends: (i32, i32)) {
        self.start = (self.out.shapes.len(), self.y);
        let one = self.px(1);
        let top = self.y + self.px(4);
        let height = pixel::HEIGHT * one;
        let unit = f64::from(one);
        #[allow(clippy::cast_possible_truncation)]
        let whole = |v: f64| (v * unit).ceil() as i32;
        let step = |c| whole(pixel::title_width(c) + 0.6);
        let width = name.chars().map(step).sum::<i32>();
        let start = (self.out.width - width) / 2;
        let gap = self.px(5);
        for (from, to) in [
            (self.px(ends.0), start - gap),
            (start + width + gap, self.px(ends.1)),
        ] {
            // Stripes with dark edges and rounded ends.
            let long = (to - from).max(0);
            let edge = self.theme.shade;
            if !self.plain() {
                self.fill(Rect::new(from + one, top, long - 2 * one, 7 * one), edge);
                self.fill(Rect::new(from, top + one, long, 5 * one), edge);
            }
            for (y, ink) in (1..).zip(self.theme.gold) {
                let y = top + y * one;
                let end = if self.plain() { ink } else { mix(ink, edge) };
                self.fill(Rect::new(from + one, y, long - 2 * one, one), end);
                self.fill(Rect::new(from + 2 * one, y, long - 4 * one, one), ink);
            }
        }
        let mut x = start;
        for c in name.chars() {
            if c != ' ' {
                let rect = Rect::new(x, top + one, whole(pixel::title_width(c)), height);
                self.shape(rect, ink, Pattern::Title(c));
            }
            x += step(c);
        }
        self.y = self.head(self.y) + self.px(8);
    }

    /// Where the line under a title bar is.
    fn head(&self, top: i32) -> i32 {
        top + self.px(4) + 7 * self.px(1) + self.px(2)
    }

    /// Ends the window under what was drawn last, and puts metal behind it.
    fn shut(&mut self) {
        let (first, top) = self.start;
        let one = self.px(1);
        let (shine, shade) = (self.theme.shine, self.theme.shade);
        let low = self.y + self.px(4);
        let end = low + self.px(6);
        let drawn = self.out.shapes.len();
        let frame = Rect::new(0, top, self.out.width, end - top);
        let [side, middle] = self.theme.metal;
        self.shape(frame, side, Pattern::Metal(middle));
        if self.plain() {
            self.bevel(frame, shine, shine);
        } else {
            // Raised: light from above on the left, and a dark edge all round.
            self.bevel(inset(frame, one), shine, shade);
            self.bevel(frame, shade, shade);
            // A line engraved around the contents: dark, then light.
            let head = self.head(top);
            let (left, right) = (self.px(5), self.out.width - self.px(4));
            let line = Rect::new(left, head, right - left, low + 2 * one - head);
            self.bevel(line, shade, shade);
            let wide = Rect::new(left - one, head, one, line.h);
            self.fill(wide, shade);
            let wide = Rect::new(right - 2 * one, head + one, one, line.h - one);
            self.fill(wide, shade);
            let wide = Rect::new(left, low, line.w, one);
            self.fill(wide, shade);
            let light = Rect::new(left + one, head + one, right - left, low + 2 * one - head);
            self.bevel(light, shine, shine);
        }
        let behind = self.out.shapes.len() - drawn;
        if let Some(window) = self.out.shapes.get_mut(first..) {
            window.rotate_right(behind);
        }
        self.y = end;
    }

    /// A gold cross on a dark plate, as far from the edge as the stripes.
    fn close(&mut self) {
        let action = Action::Close;
        let size = 9 * self.px(1);
        let top = self.px(4) - self.px(1);
        let plate = Rect::new(self.out.width - self.px(5) - size, top, size, size);
        let [gold, light, ..] = self.theme.gold;
        let ink = match self.input.hover {
            Some(Action::Close) => light,
            _ if self.plain() => self.theme.fg,
            _ => mix(gold, mix(gold, self.theme.shade)),
        };
        if !self.plain() {
            self.fill(plate, mix(self.theme.shade, 0x5a_57_1a));
        }
        self.shape(plate, ink, Pattern::Cross);
        let rect = inset(plate, -self.px(2));
        self.focus(rect, action, 0, self.theme.bright);
        self.out.targets.push(Target { rect, action });
    }

    /// A dotted ring around what the keyboard would choose.
    fn focus(&mut self, rect: Rect, action: Action, by: i32, ink: Colour) {
        let hover = self.input.hover == Some(action) && self.plain();
        if self.input.focus == Some(action) || hover {
            self.shape(
                inset(rect, self.px(by)),
                self.theme.highlight.unwrap_or(ink),
                Pattern::Outline {
                    width: self.px(1),
                    dash: if hover { 0 } else { self.px(1) },
                },
            );
        }
    }

    fn main(&mut self, scene: &Scene) {
        self.open(NAME, self.theme.fg, (19, 293));
        let one = self.px(1);
        let [gold, ..] = self.theme.gold;
        let ink = if self.plain() { self.theme.fg } else { gold };
        let center = self.px(4) + 7 * one / 2;
        self.sign(Sign::Mark, self.px(6), center, ink);
        self.clock(scene);
        let left = self.px(112);
        let right = self.px(RIGHT);
        let song = Rect::new(left, self.y, right - left, self.px(13));
        self.screen(song, false);
        self.song(&scene.title, song);
        self.share(scene, left);
        self.lamps(scene, left, right);
        self.y += self.px(43);
        let reason = match scene.finding {
            Finding::Unclear(_) => scene.verdict.as_ref(),
            _ => None,
        };
        for text in scene.subtitle.iter().chain(reason) {
            self.y += self.px(5);
            self.notice(text, self.theme.lit, 3);
        }
        self.shut();
    }

    /// The name of the game in the lettering of the skin. A long one goes
    /// round letter by letter. Windows writes one that has other letters.
    fn song(&mut self, title: &str, screen: Rect) {
        self.out.strip = screen;
        let x = screen.x + self.px(5);
        let room = screen.w - self.px(9);
        let ink = self.theme.lit;
        let Some(width) = self.letters_width(title) else {
            let rect = Rect::new(x, screen.y, room, screen.h);
            self.text(title, rect, Style::Body, ink);
            return;
        };
        let mut shown = title.to_owned();
        if width > room {
            let round = title.chars().count() + AGAIN.chars().count();
            let from = self.input.scroll % round;
            shown = title
                .chars()
                .chain(AGAIN.chars())
                .cycle()
                .skip(from)
                .take(round)
                .collect();
            // Only whole letters, so nothing has to be cut off.
            while self.caption_width(&shown) > room && shown.pop().is_some() {}
        }
        let first = self.out.shapes.len();
        self.letters(&shown, x, screen.y + screen.h / 2, ink);
        self.out.song = self.out.shapes.split_off(first);
    }

    /// Words on a display of their own: in the lettering of the skin if they
    /// fit on a line, else wrapped.
    fn notice(&mut self, text: &str, colour: Colour, most: i32) {
        let mut text = text.to_owned();
        if let Some(first) = text.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        let inner = self.px(INNER);
        let width = self.px(RIGHT) - self.px(6) - inner;
        let short = self.letters_width(&text).is_some_and(|w| w <= width);
        let edge = self.px(3);
        let height = if short {
            self.px(13)
        } else {
            self.lines(&text, width, most) * self.px(14) + 2 * edge
        };
        let rect = Rect::new(
            self.px(LEFT),
            self.y,
            self.px(RIGHT) - self.px(LEFT),
            height,
        );
        self.screen(rect, false);
        if short {
            self.caption(&text, inner, rect.y + height / 2, colour);
        } else {
            let inner = Rect::new(inner, rect.y + edge, width, height - 2 * edge);
            self.wrapped(&text, inner, colour);
        }
        self.y += rect.h;
    }

    /// What corelane does, and for how long the game has been running, where
    /// a player has the time of the song.
    fn clock(&mut self, scene: &Scene) {
        let screen = Rect::new(self.px(LEFT), self.y, self.px(92), self.px(43));
        self.screen(screen, true);
        let lit = self.theme.lit;
        let (width, height, pitch) = DIGIT;
        let top = self.y + self.px(8);
        let center = top + self.px(height) / 2;
        let sign = match scene.status {
            Status::Paused => Some((Sign::Pause, lit)),
            Status::Stopped(_) => Some((Sign::Stop, self.theme.stop)),
            Status::Running if scene.playing => Some((Sign::Play, lit)),
            Status::Starting | Status::Running => None,
        };
        if let Some((sign, ink)) = sign {
            self.sign(sign, screen.x + self.px(14), center, ink);
        }
        if matches!(scene.status, Status::Running) {
            // It watches, whether there is a game or not.
            let size = self.px(3);
            let at = Rect::new(screen.x + self.px(9), center - self.px(4), size, size);
            self.fill(at, lit);
        }
        let Some(played) = scene.played else {
            return;
        };
        // Minutes and seconds, and from an hour on hours and minutes.
        let seconds = played.as_secs();
        let (pairs, names) = if seconds >= 3600 {
            ([seconds / 3600, seconds / 60 % 60], [HR, MIN])
        } else {
            ([seconds / 60, seconds % 60], [MIN, SEC])
        };
        for ((x, n), name) in [36, 66].into_iter().zip(pairs).zip(names) {
            let x = screen.x + self.px(x);
            let n = u32::try_from(n.min(99)).unwrap_or(99);
            for (i, digit) in (0..).zip([n / 10, n % 10]) {
                let at = Rect::new(x + self.px(pitch) * i, top, self.px(width), self.px(height));
                self.digit(digit, at, self.px(1), lit);
            }
            let middle = x + (self.px(pitch + width) - self.caption_width(name)) / 2;
            self.caption(name, middle, screen.y + self.px(31), lit);
        }
        for y in [3, 8] {
            let dash = Rect::new(
                screen.x + self.px(60),
                top + self.px(y),
                self.px(3),
                self.px(1),
            );
            self.fill(dash, lit);
        }
    }

    /// The least of the game's time that ran where it should.
    fn share(&mut self, scene: &Scene, left: i32) {
        let field = Rect::new(left, self.y + self.px(18), self.px(31), self.px(10));
        self.screen(field, false);
        let center = field.y + field.h / 2;
        let part = scene.share.filter(|_| scene.playing).map(|share| {
            // Never more than was measured, so rounded down.
            let of = u128::from(share.of.max(1));
            let percent = u128::from(share.on.min(share.of)) * 100 / of;
            format!("{AT_LEAST}{percent}")
        });
        let ink = if part.is_some() {
            self.theme.fg
        } else {
            self.theme.dim
        };
        if let Some(part) = part {
            let x = field.right() - self.px(3) - self.caption_width(&part);
            self.caption(&part, x, center, self.theme.lit);
        }
        let on = match scene.banks.as_slice() {
            [_] => OF_BUSY,
            [bank, _] if bank.name == "P cores" => ON_P,
            _ => ON_GAME,
        };
        self.caption(on, field.right() + self.px(4), center, ink);
    }

    /// A number in digits twice as large as those of the clock and without
    /// leading zeros. Returns where it ends.
    fn number(&mut self, value: u32, x: i32, y: i32, colour: Colour) -> i32 {
        let (width, height, pitch) = DIGIT;
        let (thick, gap) = (self.px(2), self.px(2 * (pitch - width)));
        let mut x = x;
        for unit in [100, 10, 1] {
            if value >= unit || unit == 1 {
                let digit = value / unit % 10;
                // A clock keeps its places. Here a one would only leave a
                // hole, so it is as wide as it looks.
                let width = if digit == 1 {
                    thick
                } else {
                    self.px(2 * width)
                };
                let at = Rect::new(x, y, width, self.px(2 * height));
                self.digit(digit, at, thick, colour);
                x += width + gap;
            }
        }
        x - gap
    }

    /// Where a player says mono and stereo.
    fn lamps(&mut self, scene: &Scene, left: i32, right: i32) {
        let center = self.y + self.px(38);
        let (verdict, ink) = match scene.finding {
            Finding::None => (KEPT, None),
            Finding::Kept => (KEPT, Some(self.theme.lit)),
            Finding::Alert(_) => (ALERT, Some(self.theme.warn)),
            Finding::Unclear(_) => (UNCLEAR, Some(self.theme.fg)),
        };
        self.lamp(verdict, left + self.px(2), center, ink);
        let lit = |on: bool| on.then_some(self.theme.lit);
        let (playing, managed) = (lit(scene.playing), lit(scene.tag.is_some()));
        let apps = right - self.px(2) - self.lamp_width(APPS);
        let game = apps - self.px(10) - self.lamp_width(GAME);
        self.lamp(GAME, game, center, playing);
        self.lamp(APPS, apps, center, managed);
    }

    /// Room for the box that stands for light in a contrast theme.
    fn lamp_room(&self) -> i32 {
        if self.plain() {
            self.px(5) + 3 * self.px(1)
        } else {
            0
        }
    }

    fn lamp_width(&self, text: &str) -> i32 {
        self.lamp_room() + self.caption_width(text)
    }

    /// A word that glows while it is true.
    fn lamp(&mut self, text: &str, x: i32, center: i32, ink: Option<Colour>) {
        let one = self.px(1);
        let word = x + self.lamp_room();
        if self.plain() {
            let size = self.px(5);
            let lamp = Rect::new(x, center - size / 2, size, size);
            self.fill(lamp, ink.unwrap_or(self.theme.screen));
            self.bevel(lamp, self.theme.fg, self.theme.fg);
        } else if let Some(ink) = ink {
            let height = pixel::HEIGHT * one;
            let around = Rect::new(word, center - height / 2, self.caption_width(text), height);
            // Orange on orange is harder to read than green on green.
            let most = if ink == self.theme.warn { 1 } else { 3 };
            self.shape(inset(around, -self.px(4)), ink, Pattern::Glow(most));
        }
        self.caption(text, word, center, ink.unwrap_or(self.theme.dim));
    }

    /// Columns of the same width, whole pixels apart. A quarter is the gap.
    fn cells(&self, count: usize, height: i32) -> Vec<Rect> {
        let n = i32::try_from(count.min(64)).unwrap_or_default();
        let (left, right) = (self.px(BARS.0), self.px(BARS.1));
        let pitch = (4 * (right - left) / (4 * n - 1).max(1)).min(self.px(26));
        let gap = (pitch / 4).max(1);
        // What is left over goes between the scale and the first bar.
        let left = right + gap - n * pitch;
        (0..n)
            .map(|i| Rect::new(left + i * pitch, self.y, (pitch - gap).max(1), height))
            .collect()
    }

    fn bank(&mut self, bank: &Bank) {
        let name = match bank.name {
            "Game cores" => GAME_CORES,
            "Other cores" => OTHER_CORES,
            "P cores" => P_CORES,
            "E cores" => E_CORES,
            _ => ALL_CORES,
        };
        let ink = if bank.alert {
            self.theme.warn
        } else {
            self.theme.fg
        };
        self.open(name, ink, (6, WIDTH - 5));
        // Every row of the display is as high as the next.
        let height = self.px(3) * i32::from(ROWS);
        let marks = i32::try_from(bank.marks.len()).unwrap_or_default();
        let screen = Rect::new(
            self.px(LEFT),
            self.y,
            self.px(RIGHT) - self.px(LEFT),
            height + self.px(11) + marks * self.px(12) + if bank.alert { self.px(4) } else { 0 },
        );
        self.screen(screen, true);
        self.y += self.px(5);
        self.load(bank);
        self.axis(bank, height);
        self.bars(bank, height);
        self.y += height;
        if bank.alert {
            let cells = self.cells(bank.levels.len(), 1);
            let left = cells.first().map_or(0, |c| c.x);
            let right = cells.last().map_or(left, |c| c.right());
            self.shape(
                Rect::new(left, self.y + self.px(2), right - left, self.px(2)),
                self.theme.warn,
                Pattern::Dashes,
            );
            self.y += self.px(4);
        }
        self.y += self.px(3);
        for mark in &bank.marks {
            self.mark(mark);
        }
        self.y = screen.bottom();
        self.shut();
    }

    /// Dots along the bars and under them, one for every two pixels.
    fn axis(&mut self, bank: &Bank, height: i32) {
        let cells = self.cells(bank.levels.len(), 1);
        let (Some(first), Some(last)) = (cells.first(), cells.last()) else {
            return;
        };
        let one = self.px(1);
        let [ink, other] = self.theme.axis;
        let x = first.x - 3 * one;
        let end = self.y + height + 2 * one;
        let up = Rect::new(x, self.y, one, end - self.y);
        self.shape(up, ink, Pattern::Axis(other));
        if !bank.alert {
            let along = Rect::new(x, end - one, last.right() - x, one);
            self.shape(along, ink, Pattern::Axis(other));
        }
    }

    /// The mean load of the bank in the last second.
    fn load(&mut self, bank: &Bank) {
        let sum = bank
            .cores
            .iter()
            .try_fold(Load::default(), |sum, core| sum.combine(core.load));
        let x = self.px(INNER);
        let top = self.y + self.px(4);
        let ink = self.theme.lit;
        if let Some(load) = sum {
            let end = self.number(load.percent(), x, top, ink);
            let (_, height, _) = DIGIT;
            let base = top + self.px(2 * height) - pixel::HEIGHT * self.px(1) / 2;
            self.caption(PERCENT, end + self.px(3), base, ink);
        }
        self.caption(LOAD, x, self.y + self.px(39), ink);
    }

    fn bars(&mut self, bank: &Bank, height: i32) {
        let contrast = self.plain();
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
                let wide = Sign::Parked.size().0 * self.px(1);
                if wide + 2 * width <= cell.w {
                    self.sign(
                        Sign::Parked,
                        cell.x + (cell.w - wide) / 2,
                        cell.y + cell.h / 2,
                        self.theme.alert,
                    );
                }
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
        let ink = match mark.owner {
            Owner::Game => self.theme.ok,
            Owner::Apps => self.theme.slate,
        };
        let colour = if mark.extra { self.theme.warn } else { ink };
        let name = match (mark.extra, mark.owner) {
            (false, _) => ASSIGNED,
            (true, Owner::Game) => EXTRA_GAME,
            (true, Owner::Apps) => EXTRA_APPS,
        };
        let center = self.y + self.px(6);
        self.caption(name, self.px(INNER), center, colour);
        let pattern = if mark.extra {
            Pattern::Extra
        } else if self.plain() && mark.owner == Owner::Apps {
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
        self.y += self.px(12);
    }

    /// The live alert, the earlier ones and the repair, if there are any.
    fn alerts(&mut self, scene: &Scene) {
        let past = scene.history.iter().any(|p| Some(p.bank) == scene.latest);
        if !past && scene.repair.is_none() && scene.note.is_none() && scene.failure.is_none() {
            return;
        }
        self.open(ALERTS, self.theme.fg, (6, WIDTH - 5));
        let first = self.y;
        if let Some(repair) = &scene.repair {
            self.button(repair);
        } else if let Some(note) = &scene.note {
            self.notice(note, self.theme.warn, 2);
        }
        if let Some(failure) = &scene.failure {
            self.y += self.px(if self.y > first { 5 } else { 0 });
            self.notice(failure, self.theme.warn, 2);
        }
        if past {
            self.y += self.px(if self.y > first { 5 } else { 0 });
            self.review(scene);
        }
        self.shut();
    }

    /// A silver key with its lamp, as wide as its words.
    fn button(&mut self, repair: &Repair) {
        let action = Action::Fix;
        let one = self.px(1);
        let [face, over, light, shade, ink] = self.theme.button;
        let room = self.px(RIGHT) - self.px(LEFT);
        let (before, after) = (self.px(17), self.px(8));
        // Shorten the name, not the end, so the button still says what it
        // does and where to.
        let mut label = repair.label.clone();
        let mut name = repair.name.clone();
        let skin = self.letters_width(&label).is_some();
        let wide = |b: &Self, label: &str| {
            b.letters_width(label)
                .filter(|_| skin)
                .unwrap_or_else(|| b.width(label, Style::Bold))
        };
        while wide(self, &label) > room - before - after && name.pop().is_some() {
            label = Repair::text(repair.owner, &format!("{name}…"));
        }
        let width = wide(self, &label);
        let rect = Rect::new(self.px(LEFT), self.y, before + width + after, self.px(17));
        let hover = repair.enabled && self.input.hover == Some(action);
        if self.plain() {
            self.fill(rect, face);
            self.bevel(rect, light, shade);
        } else {
            let mid = mix(face, 0x9d_9c_b6);
            self.fill(rect, if hover { over } else { face });
            self.bevel(inset(rect, 2 * one), if hover { over } else { face }, mid);
            self.bevel(inset(rect, one), light, 0x7b_84_94);
            self.bevel(rect, mid, shade);
        }
        let center = rect.y + rect.h / 2;
        // Lit while it can be pressed.
        let lamp = Rect::new(
            rect.x + self.px(8),
            center - self.px(2),
            self.px(4),
            self.px(3),
        );
        self.bevel(
            inset(lamp, -one),
            shade,
            if self.plain() { shade } else { over },
        );
        self.fill(
            lamp,
            match (repair.enabled, self.plain()) {
                (true, _) => self.theme.led,
                (false, true) => face,
                (false, false) => 0x18_4a_18,
            },
        );
        let colour = if repair.enabled { ink } else { shade };
        let left = rect.x + before;
        if skin {
            self.caption(&label, left, center, colour);
        } else {
            let rect = Rect::new(left, rect.y, width, rect.h);
            self.text(&label, rect, Style::Bold, colour);
        }
        if repair.enabled {
            self.focus(rect, action, 3, ink);
            self.out.targets.push(Target { rect, action });
        }
        self.y += rect.h;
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
        let line = self.px(14);
        let inner = self.px(INNER);
        let width = right - self.px(6) - inner;
        let entry = Rect::new(left, self.y, right - left, self.px(16));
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
        // The time stands where a list has the length of the song.
        let time = self.width(&past.time, Style::Body).min(self.px(80));
        let mut end = right - self.px(6);
        if available {
            let center = entry.y + entry.h / 2;
            let sign = if self.input.expanded {
                Sign::Up
            } else {
                Sign::Down
            };
            end -= sign.size().0 * self.px(1);
            self.sign(sign, end, center, ink);
            end -= self.px(7);
        }
        self.text(
            &past.time,
            Rect::new(end - time, entry.y, time, entry.h),
            Style::Body,
            ink,
        );
        self.text(
            &past.issue,
            Rect::new(inner, entry.y, end - time - self.px(8) - inner, entry.h),
            Style::Body,
            ink,
        );
        self.y += entry.h;
        if available {
            self.focus(entry, action, 1, self.theme.bright);
            self.out.targets.push(Target {
                rect: entry,
                action,
            });
        }
        if open {
            self.y += self.px(2);
            for past in &scene.history {
                // One alert has its time in the row above.
                let heading = past
                    .heading
                    .split_once(" · ")
                    .filter(|_| scene.history.len() == 1)
                    .map_or(past.heading.as_str(), |(_, game)| game);
                self.text(
                    heading,
                    Rect::new(inner, self.y, width, line),
                    Style::Body,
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
            self.y -= self.px(2);
        }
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
        fn size(&self, text: &str, _: Style, wrap: Option<i32>) -> (i32, i32) {
            let width = i32::try_from(text.chars().count()).unwrap() * scale(7, self.0);
            let line = scale(Style::HEIGHT, self.0);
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

    /// What is written in the lettering of the panel, a line for each run.
    fn written(display: &Display) -> Vec<String> {
        let mut lines: Vec<(Rect, String)> = Vec::new();
        for shape in display.shapes.iter().chain(&display.song) {
            let Pattern::Pixels(rows) = shape.pattern else {
                continue;
            };
            let letters = "≥%*:,.'()-…".chars().chain('A'..='Z').chain('0'..='9');
            let Some(letter) = letters.rev().find(|c| pixel::rows(*c) == Some(rows)) else {
                continue;
            };
            let one = scale(1, shape.dpi).max(1);
            match lines.last_mut() {
                Some((last, line))
                    if last.y == shape.rect.y
                        && (0..=5 * one).contains(&(shape.rect.x - last.right())) =>
                {
                    if shape.rect.x - last.right() > one {
                        line.push(' ');
                    }
                    line.push(letter);
                    *last = shape.rect;
                }
                _ => lines.push((shape.rect, letter.into())),
            }
        }
        let line = |(_, line): (_, String)| line.replace('0', "O");
        lines.into_iter().map(line).collect()
    }

    fn says(display: &Display, text: &str) -> bool {
        written(display).contains(&text.to_uppercase().replace('0', "O"))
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
        assert_eq!((normal.width, normal.height), (312, 278));
        let double = layout(&scene, 192, Interaction::default(), &Fixed(192));
        assert_eq!((double.width, double.height), (624, 556));
        for (a, b) in normal.texts.iter().zip(&double.texts) {
            assert_eq!(a.value, b.value);
            assert_eq!(b.rect.h, 2 * a.rect.h);
            assert_eq!(b.rect.x, 2 * a.rect.x);
            assert_eq!(b.rect.y, 2 * a.rect.y);
            assert_eq!(b.rect.w, 2 * a.rect.w);
        }
        let mut r = reading();
        r.game = None;
        assert_eq!(panel(&frame(r.clone())).height, 254);
        r.split = None;
        assert_eq!(panel(&frame(r)).height, 164);
        let mut r = reading();
        r.split = None;
        assert_eq!(panel(&frame(r)).height, 182);
        for (status, height) in [
            (Status::Starting, 74),
            (Status::Paused, 74),
            (Status::Stopped("Problem".into()), 92),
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
        assert!(boxes.iter().all(|rect| rect.w == 20));
        assert_eq!(boxes.first().unwrap().x, 92);
        assert_eq!(boxes.last().unwrap().right(), 294);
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
        assert_eq!(boxes.last().unwrap().right(), 294);
        assert_eq!(
            boxes.last().unwrap().x - boxes.iter().rev().nth(1).unwrap().right(),
            3
        );
        assert!(
            display
                .shapes
                .iter()
                .any(|s| s.pattern == Pattern::Pixels(Sign::Parked.rows()))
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
        assert_eq!(live.height, 338);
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
    fn a_contrast_theme_uses_patterns() {
        let mut scene = frame(reading());
        scene.appearance.contrast = Some(Contrast {
            canvas: 0,
            text: 1,
            highlight: 2,
        });
        let display = panel(&scene);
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
        assert!(written(&ready).iter().any(|line| line.starts_with("MOVE ")));
        assert!(ready.texts.iter().any(|t| t.value == "08:05"));
        assert!(
            !ready
                .shapes
                .iter()
                .any(|s| s.pattern == Pattern::Pixels(Sign::Down.rows()))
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
            // Short enough for one line, or wrapped by Windows.
            let text = format!("Not confirmed: {why}");
            let wrapped = failed.texts.iter().any(|t| t.value == text);
            assert!(wrapped || says(&failed, &text), "{:?}", written(&failed));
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
        repair.name = "a-very-long-name-of-a-background-program".into();
        repair.label = Repair::text(repair.owner, &repair.name);
        let shown = panel(&scene);
        let lines = written(&shown);
        let label = lines.iter().find(|l| l.starts_with("MOVE ")).unwrap();
        assert!(label.ends_with("… TO OTHER CORES"), "{label}");
        assert!(label.starts_with("MOVE A-VERY-LONG-"), "{label}");
        let button = shown.targets.first().unwrap().rect;
        assert!(button.right() <= 300);
        // Letters the panel does not have are left to Windows.
        let repair = scene.repair.as_mut().unwrap();
        repair.name = "Żółw".into();
        repair.label = Repair::text(repair.owner, &repair.name);
        let shown = panel(&scene);
        assert!(
            shown
                .texts
                .iter()
                .any(|t| t.value == "Move Żółw to other cores")
        );
    }

    #[test]
    fn a_long_title_goes_round_inside_its_display() {
        let mut scene = frame(reading());
        let show = |scene: &Scene, scroll, dpi| {
            let input = Interaction {
                scroll,
                ..Interaction::default()
            };
            layout(scene, dpi, input, &Fixed(dpi))
        };
        // A short one stays where it is.
        let still = show(&scene, 0, 96);
        assert!(says(&still, &scene.title), "{:?}", written(&still));
        assert_eq!(show(&scene, 3, 96).song, still.song);
        scene.title = "Warhammer 40,000: Space Marine 2 (Anniversary Edition)".into();
        let round = scene.title.chars().count() + AGAIN.chars().count();
        for dpi in [96, 120, 144, 192] {
            for scroll in 0..round {
                let shown = show(&scene, scroll, dpi);
                assert!(shown.song.len() > 20);
                for letter in &shown.song {
                    assert_eq!(letter.rect.within(shown.strip), letter.rect);
                }
            }
        }
        let first = show(&scene, 0, 96);
        assert!(
            written(&first)
                .last()
                .unwrap()
                .starts_with("WARHAMMER 4O,OOO: SPACE")
        );
        assert_eq!(show(&scene, round, 96).song, first.song);
        // Only its display has to be painted again.
        let next = show(&scene, 1, 96);
        assert_eq!(next.damage(&first), Some(vec![next.strip]));
        let mut pixels = crate::flyout::paint(&first);
        crate::flyout::repaint(&next, next.strip, &mut pixels);
        assert_eq!(pixels, crate::flyout::paint(&next));
        // One in other letters is cut off by Windows.
        scene.title = "Ведьмак".into();
        let other = show(&scene, 0, 96);
        assert_eq!(other.song, []);
        assert!(other.texts.iter().any(|t| t.value == "Ведьмак"));
    }

    #[test]
    fn the_lettering_has_every_caption() {
        for text in [
            ASSIGNED, EXTRA_APPS, EXTRA_GAME, GAME, APPS, KEPT, ALERT, UNCLEAR, LOAD, MIN, SEC, HR,
            PERCENT, AT_LEAST, ON_GAME, ON_P, OF_BUSY, AGAIN,
        ] {
            assert!(pixel::width(text).is_some(), "{text}");
        }
    }

    #[test]
    fn a_full_load_leaves_room_for_the_scale() {
        let mut r = reading();
        for core in &mut r.upper {
            core.load = Load {
                busy: 100,
                total: 100,
            };
        }
        let shown = panel(&frame(r));
        let axis = |s: &&Shape| matches!(s.pattern, Pattern::Axis(_));
        let axis = shown.shapes.iter().find(axis).unwrap().rect;
        let percent = Pattern::Pixels(pixel::rows('%').unwrap());
        // The first one is beside the share, the next beside the digits.
        let sign = shown.shapes.iter().filter(|s| s.pattern == percent).nth(1);
        let sign = sign.unwrap().rect;
        assert!(
            sign.x > 60 && sign.right() + 6 < axis.x,
            "{sign:?} {axis:?}"
        );
    }

    #[test]
    fn the_clock_changes_from_minutes_to_hours() {
        let mut scene = frame(reading());
        let mut show = |seconds| {
            scene.played = Some(std::time::Duration::from_secs(seconds));
            let display = panel(&scene);
            let lit = scene.appearance.panel().lit;
            // Only the digits of the clock, which are the first ones.
            let on = |s: &&Shape| s.pattern == Pattern::Solid && s.rect.x > 40 && s.rect.x < 104;
            let count = display.shapes.iter().filter(on).filter(|s| s.rect.y < 60);
            (
                count.filter(|s| s.colour == lit).count(),
                says(&display, HR),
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
            let boxes = shown.shapes.iter().chain(&shown.song).map(|s| s.rect);
            for r in boxes.chain(shown.texts.iter().map(|t| t.rect)) {
                assert_eq!(r.within(all), r, "at {dpi}");
            }
            // Lettering never runs into other lettering.
            let captions: Vec<_> = shown
                .shapes
                .iter()
                .filter(|s| matches!(s.pattern, Pattern::Pixels(_)))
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

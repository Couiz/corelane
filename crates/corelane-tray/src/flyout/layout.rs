//! The panel in the manner of a classic player: a main window, one more for
//! each bank of cores and one for trouble, stacked and drawn from scratch.

use super::pixel::{self, Face, Letter, Set};
use super::{Action, Display, Part, Pattern, Rect, Shape, Sign, Style, Target, Text, Turned, View};
use crate::model::Status;
use crate::palette::{Colour, Palette};
use crate::scene::{Bank, Mark, Owner, Past, Repair, Scene, total};
use crate::spectrum::{Level, ROWS};
use corelane_core::meter::{Finding, Load, Why};
use std::time::Duration;

/// Every title bar, for the test that looks for missing letters.
#[cfg(test)]
pub(super) const TITLES: [&str; 8] = [
    NAME,
    ALERT,
    LOGS,
    "V-CACHE CORES",
    "FREQ CORES",
    "P CORES",
    "E CORES",
    "ALL CORES",
];
#[cfg(not(all(feature = "demo", not(test))))]
const NAME: &str = "CORELANE";
#[cfg(all(feature = "demo", not(test)))]
const NAME: &str = "CORELANE DEMO";
const ALERT: &str = "ALERT";
const LOGS: &str = "LOGS";
/// What that window says when there is nothing to tell.
const NOTHING: &str = "Nothing yet";
/// Most lines it has.
const MOST_LINES: i32 = 10;
/// Whose cores the numbers of a row are, in the words of the configuration
/// and of the lamps.
const ON_MAIN: &str = "MAIN";
const ON_FRONT: &str = "IN FOCUS";
const ON_APPS: &str = "BACKGROUND";
const EXTRA_APPS: &str = "EXTRA APPS";
const EXTRA_MAIN: &str = "EXTRA MAIN";
const MAIN: &str = "main program";
const FRONT: &str = "in focus";
const APPS: &str = "background";
const LOAD: &str = "LOAD";
const HOURS: &str = "H";
const CPU: &str = "CPU";
const CORE: &str = "CORE";
const CORES: &str = "CORES";
const PERCENT: &str = "%";
/// The longest share there is.
const FULL: &str = "100%";
const OF_THREADS: &str = "of threads";
const OF: &str = "of";
const THREADS: &str = "threads";

/// The measures of the panel that go with the size of its letters. What is
/// around larger letters grows with them.
struct Room {
    /// Width of the panel.
    width: i32,
    /// From its edges to the displays.
    left: i32,
    /// From its edge to the words on a display.
    inner: i32,
    /// From the end of a display to what is written up to there.
    end: i32,
    /// Where the first bar starts, and where the last one may end.
    bars: (i32, i32),
    /// Most from one bar to the next.
    pitch: i32,
    /// From the top of a window to the middle of a plain title.
    title: i32,
    /// How much further down a window starts under a plain title.
    head: i32,
    /// From the contents of a window to its end.
    tail: i32,
    /// Height of a display with one line.
    song: i32,
    /// From the edge of the title's display to the title.
    song_from: i32,
    /// From the top of the clock to its digits.
    clock: i32,
    /// Height of what is above the keys.
    main: i32,
    /// Where the share is and how high.
    share: (i32, i32),
    /// From the share to the edge of its display.
    share_end: i32,
    /// From there to what it is the share of.
    share_after: i32,
    /// Where the middle of the lit words is.
    lamps: i32,
    /// What is free above the keys, and between two groups of them.
    above_keys: i32,
    /// Width and height of a key with a sign.
    key: (i32, i32),
    /// Height of a key with a word.
    switch: i32,
    /// On such a key, where the lamp and the word start, and what is free
    /// after it.
    switch_in: (i32, i32, i32),
    /// What is free above the bars, under them and at the end of a display.
    bank: (i32, i32, i32),
    /// Where the middle of the word under the load is.
    load: i32,
    /// Height and middle of a row under the bars.
    row: (i32, i32),
    /// Height of a line where the lettering has several.
    line: i32,
    /// What is free above several lines, and in all.
    lines: (i32, i32),
    /// Between two messages.
    apart: i32,
    /// Height of the key of a repair, and where on it the lamp and the word
    /// start, and what is free after it.
    button: (i32, i32, i32, i32),
}

/// For letters five or six pixels high.
const SMALL: Room = Room {
    width: 312,
    left: 12,
    inner: 18,
    end: 6,
    bars: (105, 294),
    pitch: 24,
    title: 8,
    head: 0,
    tail: 6,
    song: 13,
    song_from: 5,
    clock: 4,
    main: 43,
    share: (18, 10),
    share_end: 3,
    share_after: 4,
    lamps: 38,
    above_keys: 6,
    key: (23, 18),
    switch: 14,
    switch_in: (5, 12, 6),
    bank: (5, 3, 3),
    load: 39,
    row: (12, 6),
    line: 10,
    lines: (2, 3),
    apart: 5,
    button: (17, 8, 17, 8),
};

/// For letters seven pixels high.
const LARGE: Room = Room {
    width: 352,
    left: 14,
    inner: 22,
    end: 8,
    bars: (128, 330),
    pitch: 26,
    title: 10,
    head: 4,
    tail: 8,
    song: 17,
    song_from: 7,
    clock: 6,
    main: 51,
    share: (23, 13),
    share_end: 5,
    share_after: 6,
    lamps: 45,
    above_keys: 8,
    key: (25, 20),
    switch: 16,
    switch_in: (6, 15, 8),
    bank: (6, 4, 4),
    load: 41,
    row: (15, 7),
    line: 13,
    lines: (4, 7),
    apart: 6,
    button: (19, 9, 20, 10),
};

/// Width, height and pitch of the digits of the clock.
const DIGIT: (i32, i32, i32) = (9, 13, 12);
/// Between the name of a program and its file.
const BESIDE: &str = " · ";

/// Measures the same font that will draw the text.
pub trait Measure {
    /// Width and height in device pixels, optionally wrapping to a width.
    fn size(&self, text: &str, style: Style, wrap_at: Option<i32>) -> (i32, i32);
}

/// Local state of the open window.
#[derive(Clone, Copy, Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // Each is a choice of its own.
pub struct Interaction {
    /// What is under the pointer.
    pub hover: Option<Action>,
    /// What has a visible focus ring.
    pub focus: Option<Action>,
    /// Whether the window stays when something else is clicked.
    pub pinned: bool,
    /// Whether the banks are hidden.
    pub hide_cores: bool,
    /// Whether what went wrong is shown.
    pub logs: bool,
    /// What the displays show.
    pub turned: Turned,
    /// Whether the screen has no room for them.
    pub cramped: bool,
}

impl Interaction {
    /// The state for the next time the window opens: what was hidden stays
    /// hidden, and what was pinned stays pinned.
    #[must_use]
    pub fn fresh(self) -> Self {
        Self {
            pinned: self.pinned,
            hide_cores: self.hide_cores,
            logs: self.logs,
            turned: self.turned,
            ..Self::default()
        }
    }
}

/// Convert device-independent pixels once, rounding to the nearest pixel.
pub fn scale(dip: i32, dpi: u32) -> i32 {
    let factor = i32::try_from(dpi.clamp(48, 768)).unwrap_or(96);
    dip.saturating_mul(factor).saturating_add(48) / 96
}

/// Whether the larger letters have room. A pixel of the skin is a whole
/// number of pixels. Where that is rounded up, letters grow more than the
/// window does, and the small ones are as large as there is room for.
fn large_fits(dpi: u32) -> bool {
    scale(1, dpi) * 96 <= scale(96, dpi)
}

struct Builder<'a> {
    out: Display,
    dpi: u32,
    theme: Palette,
    set: Set,
    room: &'static Room,
    input: Interaction,
    measure: &'a dyn Measure,
    y: i32,
    /// The keys of the main window, which come after the repair in tab order.
    keys: Vec<Target>,
    /// The displays that can be clicked, which come after those.
    displays: Vec<Target>,
    /// Where the window being drawn starts, in shapes and in pixels.
    start: (usize, i32),
}

/// More than the height of the panel with the smaller letters, whatever is on
/// it. A screen with that much room is not asked about in every frame.
const HIGHEST: i32 = 700;

/// Lays out the panel as [`layout`] does, but with the smaller letters if it
/// would be higher than `most` with the larger ones: its end would be off the
/// screen. Where even that is too high, as with an alert on a small screen,
/// the windows of the cores give way to what is written.
pub fn layout_within(
    scene: &Scene,
    dpi: u32,
    input: Interaction,
    measure: &dyn Measure,
    most: i32,
) -> Display {
    let draw = |large, input| {
        let mut scene = scene.clone();
        scene.large = large;
        layout(&scene, dpi, input, measure)
    };
    let mut large = scene.large;
    let mut shown = layout(scene, dpi, input, measure);
    if shown.height > most && shown.width != scale(SMALL.width, dpi) {
        large = false;
        shown = draw(large, input);
    }
    // Also while they are hidden: the key could not show them.
    let high = if input.hide_cores && most < scale(HIGHEST, dpi) {
        let hide_cores = false;
        draw(
            false,
            Interaction {
                hide_cores,
                ..input
            },
        )
        .height
    } else {
        shown.height
    };
    if high > most {
        let cramped = true;
        shown = draw(large, Interaction { cramped, ..input });
    }
    shown
}

/// Lay out the panel in client coordinates.
pub fn layout(scene: &Scene, dpi: u32, input: Interaction, measure: &dyn Measure) -> Display {
    let theme = scene.appearance.panel(&scene.look);
    let set = Set::of(theme.style.letters, scene.large && large_fits(dpi));
    let room = match set {
        Set::Large => &LARGE,
        _ => &SMALL,
    };
    let mut b = Builder {
        out: Display {
            width: scale(room.width, dpi),
            panel: theme.colours.screen,
            ..Display::default()
        },
        set,
        room,
        theme,
        dpi,
        input,
        measure,
        y: 0,
        keys: Vec::new(),
        displays: Vec::new(),
        start: (0, 0),
    };
    b.main(scene);
    if !input.hide_cores && !input.cramped {
        for bank in &scene.banks {
            b.bank(bank, scene.front);
        }
    }
    if scene.repair.is_some() || scene.failure.is_some() {
        b.alert(scene);
    }
    if input.logs {
        b.logs(scene);
    }
    b.out.height = b.y;
    // Last in tab order: what the panel offers comes first.
    for targets in [&mut b.keys, &mut b.displays] {
        b.out.targets.append(targets);
    }
    b.pin();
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

    /// Where the displays end.
    fn right(&self) -> i32 {
        self.px(self.room.width - self.room.left)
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

    /// A shape without a size where another picture has one, so that the two
    /// can still be compared shape by shape.
    fn nothing(&mut self) {
        self.fill(Rect::default(), 0);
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
        self.fill(r, self.theme.colours.screen);
        if let Some(dots) = self.theme.colours.dots.filter(|_| dotted) {
            self.shape(r, dots, Pattern::Screen);
        }
        if self.theme.style.raised {
            let around = inset(r, -self.px(1));
            let [light, shade] = self.theme.colours.edge;
            self.bevel(around, shade, light);
        }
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
        Some(pixel::width(text, (self.set, false))? * self.px(1))
    }

    /// Lettering of the skin, centred on a line. Returns where it ends.
    fn letters(&mut self, text: &str, x: i32, center: i32, colour: Colour) -> i32 {
        let face = (self.set, false);
        self.write(text, face, (x, center), colour)
    }

    fn write(&mut self, text: &str, face: Face, (x, center): (i32, i32), colour: Colour) -> i32 {
        let one = self.px(1);
        let mut x = x;
        for c in text.chars() {
            let Some(Letter { rows, above }) = pixel::letter(face, c) else {
                continue;
            };
            let width = pixel::across(rows) * one;
            if c != ' ' {
                let top = center - pixel::HEIGHT * one / 2 - above * one;
                let rect = Rect::new(x, top, width, pixel::down(rows) * one);
                self.shape(rect, colour, Pattern::Pixels(rows));
            }
            x += width + one;
        }
        x - one
    }

    fn caption_width(&self, text: &str) -> i32 {
        self.width_in(self.set, text)
    }

    fn width_in(&self, set: Set, text: &str) -> i32 {
        pixel::width(text, (set, true)).unwrap_or_default() * self.px(1)
    }

    /// A caption, in which small letters are small. Returns where it ends.
    fn caption(&mut self, text: &str, x: i32, center: i32, colour: Colour) -> i32 {
        let face = (self.set, true);
        self.write(text, face, (x, center), colour)
    }

    /// One digit of segments this thick, which meet at the corners but do not
    /// fill them. One that is dark is there without a size, so two pictures
    /// with other digits can still be compared shape by shape.
    fn digit(&mut self, digit: u32, r: Rect, t: i32, colour: Colour) {
        let [top, left, right, middle, low_left, low_right, bottom] = pixel::segments(digit);
        let half = r.y + (r.h - t) / 2;
        let end = r.bottom() - t;
        for (on, y) in [(top, r.y), (middle, half), (bottom, end)] {
            let width = if on { r.w - 2 * t } else { 0 };
            self.fill(Rect::new(r.x + t, y, width, t), colour);
        }
        for (upper, lower, x) in [(left, low_left, r.x), (right, low_right, r.right() - t)] {
            // Without a bar in the middle the side runs through.
            let gap = if middle { t } else { 0 };
            let width = |on: bool| if on { t } else { 0 };
            let high = half + t - gap - r.y - t;
            self.fill(Rect::new(x, r.y + t, width(upper), high), colour);
            let high = end - half - gap;
            self.fill(Rect::new(x, half + gap, width(lower), high), colour);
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
        let after = self.px(if self.theme.style.raised { 8 } else { 3 });
        if self.theme.style.stripes {
            self.stripes(name, ink, ends);
        } else {
            let mut left = self.px(self.room.left);
            if self.y == 0 {
                // The sign of the program and its name, together in the middle.
                let before = Sign::Chip.size().0 * self.px(1) + self.px(5);
                let width = before + self.letters_width(name).unwrap_or(0);
                left = (self.out.width - width) / 2;
                self.sign(Sign::Chip, left, self.level(), self.theme.colours.text);
                left += before;
            }
            self.letters(name, left, self.y + self.px(self.room.title), ink);
        }
        self.y = self.head(self.y) + after;
    }

    /// A title in the middle of its stripes.
    fn stripes(&mut self, name: &str, ink: Colour, ends: (i32, i32)) {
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
        let end = if self.y == 0 {
            self.corner(1).x - gap
        } else {
            self.px(self.room.width - ends.1)
        };
        for (from, to) in [(self.px(ends.0), start - gap), (start + width + gap, end)] {
            // Stripes with dark edges and rounded ends.
            let long = (to - from).max(0);
            let [_, edge] = self.theme.colours.edge;
            if !self.plain() {
                self.fill(Rect::new(from + one, top, long - 2 * one, 7 * one), edge);
                self.fill(Rect::new(from, top + one, long, 5 * one), edge);
            }
            for (y, ink) in (1..).zip(self.theme.colours.stripes) {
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
    }

    /// Where the line under a title bar is.
    fn head(&self, top: i32) -> i32 {
        let line = self.px(4) + 7 * self.px(1) + self.px(2);
        if self.theme.style.stripes {
            return top + line;
        }
        // Under the cross and the sign too, which some scales round down less.
        let size = 9 * self.px(1);
        let signs = self.level() - size / 2 + size;
        top + signs.max(line + self.px(self.room.head))
    }

    /// Ends the window under what was drawn last, and puts metal behind it.
    fn shut(&mut self) {
        let (first, top) = self.start;
        let one = self.px(1);
        let [shine, shade] = self.theme.colours.edge;
        let low = self.y + self.px(4);
        let end = low + self.px(self.room.tail);
        let drawn = self.out.shapes.len();
        let frame = Rect::new(0, top, self.out.width, end - top);
        let [side, middle] = self.theme.colours.window;
        self.shape(frame, side, Pattern::Metal(middle));
        if self.plain() {
            self.bevel(frame, shine, shine);
        } else if !self.theme.style.raised {
            // One line between two windows is enough.
            self.bevel(frame, side, shine);
            for x in [0, frame.w - one] {
                self.fill(Rect::new(x, top, one, frame.h), shine);
            }
            if top == 0 {
                self.fill(Rect::new(0, 0, frame.w, one), shine);
            }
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

    /// The middle of the letters of a plain title, which are centred half a
    /// pixel of the skin lower than signs are.
    fn level(&self) -> i32 {
        self.px(self.room.title) + self.px(1) / 2
    }

    /// The plate of a sign in the corner, counted from the edge: as far from
    /// it as the stripes, or level with a plain title.
    fn corner(&self, place: i32) -> Rect {
        let size = 9 * self.px(1);
        let top = if self.theme.style.stripes {
            self.px(4) - self.px(1)
        } else {
            self.level() - size / 2
        };
        // What can be clicked is larger, and does not overlap.
        let step = size + 2 * self.px(2);
        let x = self.out.width - self.px(5) - size - place * step;
        Rect::new(x, top, size, size)
    }

    /// A sign in the corner that can be clicked, and may be lit.
    fn choice(&mut self, plate: Rect, action: Action, lit: bool, pattern: Pattern) {
        let [still, under] = self.theme.colours.close;
        let (ink, under) = if lit && self.plain() {
            // A contrast theme has no colour for a lamp.
            (under, still)
        } else if lit {
            // Also under the pointer, which is there when it is clicked.
            (self.led_ink(true), under)
        } else if self.input.hover == Some(action) {
            (self.theme.colours.selected, under)
        } else {
            (still, under)
        };
        self.fill(plate, under);
        self.shape(plate, ink, pattern);
        let rect = inset(plate, -self.px(2));
        self.focus(rect, action, 0, self.theme.colours.selected);
        self.out.targets.push(Target { rect, action });
    }

    fn close(&mut self) {
        self.choice(self.corner(0), Action::Close, false, Pattern::Cross);
    }

    /// Lit while the map is pinned.
    fn pin(&mut self) {
        let pattern = Pattern::Pixels(Sign::Pin.rows());
        self.choice(self.corner(1), Action::Pin, self.input.pinned, pattern);
    }

    /// A dotted ring around what the keyboard would choose, this far inside.
    fn focus(&mut self, rect: Rect, action: Action, by: i32, ink: Colour) {
        self.ring(inset(rect, self.px(by)), action, ink);
    }

    fn ring(&mut self, rect: Rect, action: Action, ink: Colour) {
        let hover = self.input.hover == Some(action) && self.plain();
        if self.input.focus == Some(action) || hover {
            self.shape(
                rect,
                self.theme.highlight.unwrap_or(ink),
                Pattern::Outline {
                    width: self.px(1),
                    dash: if hover { 0 } else { self.px(1) },
                },
            );
        }
    }

    fn main(&mut self, scene: &Scene) {
        self.open(NAME, self.theme.colours.title, (19, 19));
        if self.theme.style.stripes {
            let [gold, ..] = self.theme.colours.stripes;
            let center = self.px(4) + 7 * self.px(1) / 2;
            self.sign(Sign::Chip, self.px(6), center, gold);
        }
        self.clock(scene);
        let left = self.px(self.room.left + 92 + 8);
        let right = self.right();
        let song = Rect::new(left, self.y, right - left, self.px(self.room.song));
        self.screen(song, false);
        self.song(&scene.song, scene.file.as_deref(), song);
        // One that is only known by its file has nothing to choose.
        if scene.file.is_some() {
            self.turns(song, Part::Title);
        }
        self.usage(scene, left, right);
        self.words(scene, left, right);
        self.y += self.px(self.room.main);
        self.controls(scene);
        // The other reasons for no verdict change nothing for anybody. They
        // are in the tooltip.
        let reason = match scene.finding {
            Finding::Unclear(Why::GameUnrestricted) => scene.verdict.as_ref(),
            _ => None,
        };
        for text in scene.subtitle.iter().chain(reason) {
            self.y += self.px(self.room.apart);
            self.notice(text, self.theme.colours.text, 3);
        }
        if let Some(flaw) = &scene.flaw {
            self.y += self.px(self.room.apart);
            self.notice(flaw, self.theme.colours.alert, 4);
        }
        self.shut();
    }

    /// The name of the program in the lettering of the skin, its file, or the
    /// file less bright beside the name. What is too long is cut off: a title
    /// that moves cannot be read at a glance. Windows writes those that have
    /// other letters.
    fn song(&mut self, name: &str, file: Option<&str>, screen: Rect) {
        self.out.strip = screen;
        let (name, beside) = self.input.turned.title(name, file);
        let x = screen.x + self.px(self.room.song_from);
        let room = screen.w - self.px(2 * self.room.song_from - 1);
        let ink = self.theme.colours.text;
        let wide = self.letters_width(name);
        let written = beside.is_none_or(|file| self.letters_width(file).is_some());
        let Some(wide) = wide.filter(|_| written) else {
            // Windows cuts off the end of what is too long, and that is not
            // to be the file.
            let title = match beside {
                Some(file) => [file, BESIDE, name].concat(),
                None => name.to_owned(),
            };
            let rect = Rect::new(x, screen.y, room, screen.h);
            self.text(&title, rect, Style::Body, ink);
            return;
        };
        let one = self.px(1);
        // The file is what somebody turned to this for: the name makes room,
        // up to two thirds of it.
        let most = (2 * room / 3).max(room - wide - one);
        let beside = beside.map(|file| {
            let before = self.letters_width(BESIDE).unwrap_or_default() + one;
            [BESIDE, &self.shorten(file, most - before)].concat()
        });
        let width = beside.as_ref().and_then(|text| self.letters_width(text));
        let name = self.shorten(name, room - width.map_or(0, |width| width + one));
        let first = self.out.shapes.len();
        let center = screen.y + screen.h / 2;
        let end = self.letters(&name, x, center, ink) + one;
        if let Some(beside) = beside {
            let dim = mix(ink, self.theme.colours.number);
            self.letters(&beside, end, center, dim);
        }
        self.out.song = self.out.shapes.split_off(first);
    }

    /// A text in the lettering of the skin, with its end cut off if there is
    /// not enough room.
    fn shorten(&self, text: &str, room: i32) -> String {
        if self.letters_width(text).is_none_or(|wide| wide <= room) {
            return text.to_owned();
        }
        let width = |text: &str| self.letters_width(text).unwrap_or_default();
        let room = room - width("…");
        let (mut wide, mut end) = (0, 0);
        for (at, c) in text.char_indices() {
            wide += width(c.encode_utf8(&mut [0; 4])) + self.px(1);
            if wide > room {
                break;
            }
            // There is no space before the dots.
            if !c.is_whitespace() {
                end = at + c.len_utf8();
            }
        }
        format!("{}…", text.get(..end).unwrap_or_default())
    }

    /// Breaks a text into lines of lettering. There are none if a letter is
    /// missing or a word is too long, which is then left to Windows, and in
    /// the classic letters, where only single lines are written with them.
    fn flow(&self, text: &str, width: i32) -> Option<Vec<String>> {
        if self.set == Set::Classic {
            return None;
        }
        let between = self.letters_width(" ")? + 2 * self.px(1);
        let mut lines: Vec<String> = Vec::new();
        let mut long = 0;
        for word in text.split_whitespace() {
            let wide = self.letters_width(word)?;
            match lines.last_mut() {
                _ if wide > width => return None,
                Some(line) if long + between + wide <= width => {
                    line.push(' ');
                    line.push_str(word);
                    long += between + wide;
                }
                _ => {
                    lines.push(word.to_owned());
                    long = wide;
                }
            }
        }
        Some(lines)
    }

    /// From one line of lettering to the next. Never less than in pixels of
    /// the skin, or accents would run into the line above where those are
    /// rounded up.
    fn line(&self) -> i32 {
        let line = self.room.line;
        self.px(line).max(line * self.px(1))
    }

    /// Wraps a text into at most so many lines. Returns them if they can be
    /// written in the lettering, or else Windows breaks them, and how high
    /// they are.
    fn wrap(&self, text: &str, width: i32, most: i32) -> (Option<Vec<String>>, i32) {
        let count = |lines: &Vec<String>| i32::try_from(lines.len()).unwrap_or(i32::MAX);
        let lines = self.flow(text, width).filter(|l| count(l) <= most);
        let height = match &lines {
            Some(lines) => count(lines) * self.line(),
            None => self.lines(text, width, most) * self.px(14),
        };
        (lines, height)
    }

    /// Writes a text that [`Builder::wrap`] has wrapped.
    fn paragraph(&mut self, text: &str, lines: Option<Vec<String>>, rect: Rect, colour: Colour) {
        let Some(lines) = lines else {
            self.wrapped(text, rect, colour);
            return;
        };
        let mut center = rect.y + self.line() / 2;
        for line in lines {
            self.letters(&line, rect.x, center, colour);
            center += self.line();
        }
    }

    /// Words on a display of their own: in the lettering of the skin if they
    /// fit on a line, else wrapped.
    fn notice(&mut self, text: &str, colour: Colour, most: i32) {
        let mut text = text.to_owned();
        if let Some(first) = text.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        let inner = self.px(self.room.inner);
        let width = self.right() - self.px(self.room.end) - inner;
        let (left, room) = (
            self.px(self.room.left),
            self.right() - self.px(self.room.left),
        );
        let rect = if self.letters_width(&text).is_some_and(|w| w <= width) {
            let rect = Rect::new(left, self.y, room, self.px(self.room.song));
            self.screen(rect, false);
            self.letters(&text, inner, rect.y + rect.h / 2, colour);
            rect
        } else {
            let (lines, height) = self.wrap(&text, width, most);
            let (above, around) = if lines.is_some() {
                let (above, around) = self.room.lines;
                (self.px(above), self.px(around))
            } else {
                (self.px(3), 2 * self.px(3))
            };
            let rect = Rect::new(left, self.y, room, height + around);
            self.screen(rect, false);
            let at = Rect::new(inner, rect.y + above, width, height);
            self.paragraph(&text, lines, at, colour);
            rect
        };
        self.y += rect.h;
    }

    /// A part of the main window that shows something else when it is
    /// clicked. It is no key to look at, only the pointer tells.
    fn turns(&mut self, rect: Rect, part: Part) {
        let action = Action::Turn(part);
        // The letters of the title may be as high as its display.
        let by = if part == Part::Title { self.px(1) } else { 0 };
        self.ring(inset(rect, -by), action, self.theme.colours.selected);
        self.displays.push(Target { rect, action });
    }

    /// What corelane does, the load of the processor or for how long the
    /// program of the title has been running, and all cores at once, where a
    /// player has the time and its analyser.
    fn clock(&mut self, scene: &Scene) {
        let screen = Rect::new(
            self.px(self.room.left),
            self.y,
            self.px(92),
            self.px(self.room.main),
        );
        self.screen(screen, true);
        if self.input.turned.shows(View::Minute) {
            self.minute(scene, screen);
        } else {
            self.overview(scene, screen);
        }
        let lit = self.theme.colours.text;
        let (_, height, _) = DIGIT;
        let top = self.y + self.px(self.room.clock);
        let center = top + self.px(height) / 2;
        let sign = match scene.status {
            Status::Paused => Some((Sign::Pause, lit)),
            Status::Stopped(_) => Some((Sign::Stop, self.theme.colours.stopped)),
            Status::Running if scene.playing || scene.front => Some((Sign::Play, lit)),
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
        // Where there is only one of the two, there is nothing to choose.
        match (scene.load, scene.played) {
            (_, Some(played)) if self.input.turned.shows(View::Time) => {
                self.time(played, screen.x, top);
            }
            (Some(load), _) => self.percent(load, screen.x, top),
            _ => {}
        }
        let high = top + self.px(height) + self.px(2) - screen.y;
        let above = Rect::new(screen.x, screen.y, screen.w, high);
        if scene.load.is_some() && scene.played.is_some() {
            self.turns(above, Part::Digits);
        }
        if !scene.banks.is_empty() {
            let below = Rect::new(screen.x, above.bottom(), screen.w, screen.h - high);
            self.turns(below, Part::Chart);
        }
    }

    /// The letters beside the digits. Those do not grow with the letters, so
    /// these stay small.
    fn small(&self) -> Set {
        match self.set {
            Set::Large => Set::Visitor,
            set => set,
        }
    }

    /// Stands in for a digit that is not shown: as many shapes as it has
    /// segments.
    fn no_digit(&mut self, digit: u32) {
        for _ in pixel::segments(digit) {
            self.nothing();
        }
    }

    /// The load of the whole processor, on the display that starts at `left`
    /// with digits from `top` on.
    fn percent(&mut self, load: Load, left: i32, top: i32) {
        let lit = self.theme.colours.text;
        let (width, height, pitch) = DIGIT;
        let small = self.small();
        let center = top + self.px(height) / 2;
        let title = self.theme.colours.title;
        let x = left + self.px(27);
        self.write(CPU, (small, true), (x, center), title);
        let percent = load.percent();
        let mut x = left + self.px(47);
        for unit in [100, 10, 1] {
            let digit = percent / unit % 10;
            if percent >= unit || unit == 1 {
                let at = Rect::new(x, top, self.px(width), self.px(height));
                self.digit(digit, at, self.px(1), lit);
            } else {
                self.no_digit(digit);
            }
            x += self.px(pitch);
        }
        // On the line the digits stand on, as units do.
        let low = top + self.px(height) - pixel::HEIGHT * self.px(1) / 2;
        let x = x - self.px(pitch - width) + self.px(2);
        self.write(PERCENT, (small, true), (x, low), lit);
    }

    /// How long the program of the title has been running, in the same place.
    fn time(&mut self, played: Duration, left: i32, top: i32) {
        let lit = self.theme.colours.text;
        let (width, height, pitch) = DIGIT;
        // Minutes and seconds, and from an hour on hours and minutes.
        // It stops at the last time it has room for.
        let seconds = played.as_secs().min(99 * 3600 + 59 * 60);
        let long = seconds >= 3600;
        let pairs = if long {
            [seconds / 3600, seconds / 60 % 60]
        } else {
            [seconds / 60, seconds % 60]
        };
        for (x, n) in [36, 66].into_iter().zip(pairs) {
            let x = left + self.px(x);
            let n = u32::try_from(n.min(99)).unwrap_or(99);
            for (i, digit) in (0..).zip([n / 10, n % 10]) {
                let at = Rect::new(x + self.px(pitch) * i, top, self.px(width), self.px(height));
                self.digit(digit, at, self.px(1), lit);
            }
        }
        // The colon, or the letter that says these are hours.
        let middle = left + self.px(60);
        if long {
            let set = self.small();
            // In the middle between the digits on its left and right.
            let from = left + self.px(36) + self.px(pitch) + self.px(width);
            let free = left + self.px(66) - from - self.width_in(set, HOURS);
            // On the line the digits stand on, as units do.
            let low = top + self.px(height) - pixel::HEIGHT * self.px(1) / 2;
            let at = (from + (free + 1) / 2, low);
            self.write(HOURS, (set, true), at, lit);
            // The colon has two dots.
            self.nothing();
        } else {
            for y in [3, 8] {
                let dash = Rect::new(middle, top + self.px(y), self.px(3), self.px(1));
                self.fill(dash, lit);
            }
        }
    }

    /// The bars of all banks side by side, in rows of one pixel.
    fn overview(&mut self, scene: &Scene, screen: Rect) {
        let count: usize = scene.banks.iter().map(|b| b.levels.len()).sum();
        let Ok(count @ 1..) = i32::try_from(count) else {
            return;
        };
        let one = self.px(1);
        let chart = self.chart(screen);
        // Three pixels and a gap, less if there are many, and a bar of
        // nothing between the banks.
        let pitch = (chart.w / (count + 1)).clamp(1, 4 * one);
        let gap = if pitch > one { one } else { 0 };
        let mut x = chart.x;
        for bank in &scene.banks {
            let (rows, check) = self.inks(bank);
            for (core, &level) in bank.cores.iter().zip(&bank.levels) {
                if core.parked {
                    self.nothing();
                } else {
                    let cell = Rect::new(x, chart.y, pitch - gap, chart.h);
                    self.bar(cell, level, (rows, check.min(one)), 0);
                }
                x += pitch;
            }
            x += pitch;
        }
        self.scale(chart);
    }

    /// Where the bars or the lines of the first display are.
    fn chart(&self, screen: Rect) -> Rect {
        let one = self.px(1);
        // Whole pixels, unless lettering is larger than the rest.
        let low = screen.bottom() - self.px(5);
        let digits = screen.y + self.px(self.room.clock) + self.px(DIGIT.1);
        let height = (i32::from(ROWS) * one).min(low - digits - self.px(2));
        let left = screen.x + self.px(11);
        let room = screen.right() - self.px(5) - left;
        Rect::new(left, low - height, room, height)
    }

    /// Dots on the left of a small chart and under it.
    fn scale(&mut self, chart: Rect) {
        let one = self.px(1);
        let [ink, other] = self.theme.colours.axis;
        let x = chart.x - 3 * one;
        let low = chart.bottom() + one;
        let up = Rect::new(x, chart.y, one, low + one - chart.y);
        self.shape(up, ink, Pattern::Axis(other));
        let along = Rect::new(x, low, chart.right() - x, one);
        self.shape(along, ink, Pattern::Axis(other));
    }

    /// The mean load of each bank over the last minute, a column for each
    /// second and the newest on the right.
    fn minute(&mut self, scene: &Scene, screen: Rect) {
        if scene.banks.is_empty() {
            return;
        }
        let one = self.px(1);
        let chart = self.chart(screen);
        let loads: Vec<_> = scene.past.loads().collect();
        let first = Past::MOST - loads.len().min(Past::MOST);
        // The upper one last, over the other.
        for (at, bank) in scene.banks.iter().enumerate().rev() {
            let ink = match at {
                _ if bank.alert => self.theme.colours.alert,
                0 => self.theme.colours.text,
                _ => self.theme.colours.apps,
            };
            let mut before = None;
            for column in 0..Past::MOST {
                let load = column.checked_sub(first).and_then(|i| loads.get(i));
                let load = load.and_then(|load| load.get(at));
                // One colour for everything tells the lines apart by dots.
                let hidden = at > 0 && self.plain() && column % 2 == 1;
                let Some(load) = load.filter(|_| !hidden) else {
                    self.nothing();
                    continue;
                };
                let top = chart.bottom() - one - (chart.h - one) * i32::from(*load) / 100;
                let last = before.replace(top).unwrap_or(top);
                let (from, to) = (top.min(last), top.max(last));
                let step = i32::try_from(column).unwrap_or_default();
                let (x, end) = (self.px(step), self.px(step + 1));
                let line = Rect::new(chart.x + x, from, end - x, to - from + one);
                self.fill(line, ink);
            }
        }
        self.scale(chart);
    }

    fn bar(&mut self, cell: Rect, level: Level, (rows, check): ([Colour; 16], i32), gap: i32) {
        let cap = self.theme.bars.cap;
        let level = Level {
            cap: if cap.is_some() { level.cap } else { 0 },
            ..level
        };
        let pattern = Pattern::Bar {
            level,
            rows,
            check,
            gap,
        };
        self.shape(cell, cap.unwrap_or_default(), pattern);
    }

    /// The rows of the bars of a bank, and their checkers.
    fn inks(&self, bank: &Bank) -> ([Colour; 16], i32) {
        if !bank.alert {
            (self.theme.bars.rows, 0)
        } else if self.plain() {
            ([self.theme.colours.alert; 16], self.px(2))
        } else {
            ([self.theme.colours.alert; 16], 0)
        }
    }

    /// The face of a key.
    fn key(&mut self, rect: Rect, down: bool, hover: bool) {
        let one = self.px(1);
        let [face, over] = self.theme.colours.key;
        let [light, middle, low, shade] = self.theme.colours.key_edge;
        if self.plain() {
            self.fill(rect, face);
            self.bevel(rect, light, shade);
            if down {
                self.bevel(inset(rect, one), light, shade);
            }
            return;
        }
        if !self.theme.style.raised {
            let [on, _] = self.theme.colours.lamp;
            let (face, edge) = match (down, hover) {
                (true, _) => (mix(on, face), on),
                (_, true) => (over, light),
                _ => (face, light),
            };
            self.fill(rect, face);
            self.bevel(rect, edge, edge);
        } else if down {
            self.fill(rect, mix(face, low));
            self.bevel(inset(rect, one), shade, mix(face, low));
            let [_, edge] = self.theme.colours.edge;
            self.bevel(rect, edge, middle);
        } else {
            let face = if hover { over } else { face };
            self.fill(rect, face);
            self.bevel(inset(rect, 2 * one), face, middle);
            self.bevel(inset(rect, one), light, low);
            self.bevel(rect, middle, shade);
        }
    }

    /// A small lamp let into a key.
    fn led(&mut self, x: i32, center: i32, colour: Colour) {
        let one = self.px(1);
        let ([_, over], [.., shade]) = (self.theme.colours.key, self.theme.colours.key_edge);
        let lamp = Rect::new(x, center - self.px(2), self.px(4), self.px(3));
        if self.theme.style.raised {
            let light = if self.plain() { shade } else { over };
            self.bevel(inset(lamp, -one), shade, light);
        }
        self.fill(lamp, colour);
    }

    /// The colour of a lamp that is on or off.
    fn led_ink(&self, on: bool) -> Colour {
        let [lit, dark] = self.theme.colours.lamp;
        if on { lit } else { dark }
    }

    /// The lettering on a key that does nothing now.
    fn idle_ink(&self) -> Colour {
        let ([face, _], [.., shade]) = (self.theme.colours.key, self.theme.colours.key_edge);
        if self.theme.style.raised {
            shade
        } else {
            mix(self.theme.colours.key_text, face)
        }
    }

    /// The keys under the display. Each does what the menu of the icon does.
    fn controls(&mut self, scene: &Scene) {
        self.y += self.px(self.room.above_keys);
        let status = &scene.status;
        let paused = matches!(status, Status::Paused);
        let stopped = matches!(status, Status::Stopped(_));
        let going = !paused && !stopped;
        let (width, height) = self.room.key;
        let (width, height) = (self.px(width), self.px(height));
        let mut x = self.px(self.room.left);
        for (sign, action, down, works) in [
            (Sign::Go, Action::Play, going, !going),
            (Sign::Rest, Action::Pause, paused, !stopped),
            (Sign::Eject, Action::Open, false, true),
        ] {
            if action == Action::Open {
                x += self.px(self.room.above_keys);
            }
            let rect = Rect::new(x, self.y, width, height);
            let ink = self.press(rect, action, down, works);
            // A flat key does not sink, so its sign stays where it is.
            let sunk = down && self.theme.style.raised;
            let push = if sunk { self.px(1) } else { 0 };
            let left = x + (width - sign.size().0 * self.px(1)) / 2 + push;
            self.sign(sign, left, self.y + height / 2 + push, ink);
            x += width;
        }
        // What can be hidden.
        let shown = !scene.banks.is_empty();
        let cramped = self.input.cramped;
        let cores = self.led_ink(shown && !self.input.hide_cores && !cramped);
        let logs = match self.input.logs {
            // Something went wrong, and nobody has looked.
            false if scene.unseen => self.theme.colours.alert,
            open => self.led_ink(open),
        };
        let right = self.right();
        let left = right - self.switch_width(CORES);
        // Side by side, as a player has the keys of its other windows.
        self.switch(LOGS, left, (Action::Logs, true), logs);
        self.switch(CORES, right, (Action::Cores, shown && !cramped), cores);
        self.y += height;
    }

    fn switch_width(&self, name: &str) -> i32 {
        let (_, before, after) = self.room.switch_in;
        self.px(before) + self.caption_width(name) + self.px(after)
    }

    /// A key with a word and a lamp in this colour, which ends at `right`.
    fn switch(&mut self, name: &str, right: i32, (action, works): (Action, bool), lamp: Colour) {
        let (lit, before, _) = self.room.switch_in;
        let width = self.switch_width(name);
        let rect = Rect::new(
            right - width,
            self.y + self.px(2),
            width,
            self.px(self.room.switch),
        );
        let ink = self.press(rect, action, false, works);
        let center = rect.y + rect.h / 2;
        self.led(rect.x + self.px(lit), center, lamp);
        self.caption(name, rect.x + self.px(before), center, ink);
    }

    /// A key that does something if it works. Returns the ink for its face.
    fn press(&mut self, rect: Rect, action: Action, down: bool, works: bool) -> Colour {
        let ink = self.theme.colours.key_text;
        self.key(rect, down, works && self.input.hover == Some(action));
        if works {
            // Just inside the edge, and clear of the letters at every size:
            // rounded down, where the letters are rounded up.
            let by = i32::try_from(self.dpi / 96).unwrap_or(1).max(1);
            self.ring(inset(rect, by), action, ink);
            self.keys.push(Target { rect, action });
        }
        // The one held down says what is going on, and is not grey.
        if works || down { ink } else { self.idle_ink() }
    }

    /// Which threads the program of the title runs on, and how much of them
    /// it takes. Both are on displays, with plain words around them.
    fn usage(&mut self, scene: &Scene, left: i32, right: i32) {
        let (top, height) = self.room.share;
        let (end, after) = (self.px(self.room.share_end), self.px(self.room.share_after));
        let width = self.caption_width(FULL) + 2 * end;
        let field = Rect::new(left, self.y + self.px(top), width, self.px(height));
        self.screen(field, false);
        let center = field.y + field.h / 2;
        let load = scene.usage.and_then(|usage| usage.load);
        let part = load.map_or_else(String::new, |load| format!("{}%", load.percent()));
        let bright = self.theme.colours.text;
        let x = field.right() - end - self.caption_width(&part);
        self.share(&part, x, center, bright);
        let x = field.right() + after;
        let cpus = scene.usage.map(|usage| usage.cpus);
        let list = cpus.map_or_else(String::new, |cpus| cpus.to_string());
        let around = self.caption_width(OF_THREADS) + after + 2 * end;
        // A long list, as without the second thread of each core, gives way
        // to how many there are.
        let (before, shown, behind) = match cpus {
            Some(cpus) if x + around + self.caption_width(&list) > right => {
                (OF, cpus.count().to_string(), THREADS)
            }
            _ => (OF_THREADS, list, ""),
        };
        let ink = match cpus {
            Some(_) => self.theme.colours.title,
            None => self.theme.colours.muted,
        };
        self.caption(before, x, center, ink);
        // Where nothing is known, it is as empty and as wide as the first.
        let wide = match cpus {
            Some(_) => self.caption_width(&shown) + 2 * end,
            None => field.w,
        };
        let x = x + self.caption_width(before) + after;
        let field = Rect::new(x, field.y, wide, field.h);
        self.screen(field, false);
        self.caption(&shown, field.x + end, center, bright);
        self.caption(behind, field.right() + after, center, ink);
    }

    /// A number in digits twice as large as those of the clock and without
    /// leading zeros. Returns where it ends.
    fn number(&mut self, value: u32, x: i32, y: i32, colour: Colour) -> i32 {
        let (width, height, pitch) = DIGIT;
        let (thick, gap) = (self.px(2), self.px(2 * (pitch - width)));
        let mut x = x;
        for unit in [100, 10, 1] {
            let digit = value / unit % 10;
            if value >= unit || unit == 1 {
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
            } else {
                self.no_digit(digit);
            }
        }
        x - gap
    }

    /// Where a player says mono and stereo: what the title is, or what takes
    /// the most apart from that.
    fn words(&mut self, scene: &Scene, left: i32, right: i32) {
        // Without the cores nothing was looked at, and in a pause nothing is
        // told of programs.
        let known = matches!(scene.status, Status::Running) && scene.load.is_some();
        if known && self.input.turned.shows(View::Busiest) {
            self.busiest(scene, left, right);
        } else {
            self.kind(scene, left);
        }
        if known {
            let center = self.y + self.px(self.room.lamps);
            // As far down as the display on the left goes, and as far up.
            let half = self.y + self.px(self.room.main) - center;
            let rect = Rect::new(left, center - half, right - left, 2 * half);
            self.turns(rect, Part::Words);
        }
    }

    /// The program in the background that takes the most, and how much of the
    /// whole processor that is.
    fn busiest(&mut self, scene: &Scene, left: i32, right: i32) {
        let center = self.y + self.px(self.room.lamps);
        let gap = self.px(5);
        let busy = scene.busiest.as_ref();
        let ink = match busy {
            Some(_) => self.theme.colours.apps,
            None => self.theme.colours.muted,
        };
        let x = self.caption(APPS, left + self.px(2), center, ink) + gap;
        let Some(busy) = busy else {
            return;
        };
        let ink = self.theme.colours.title;
        let percent = busy.load.percent();
        // Which one is first among those that do nothing means nothing.
        let mut end = x;
        if percent > 0 {
            let room = right - self.caption_width(FULL) - gap - x;
            end = self.name(&busy.name, Rect::new(x, center, room, 0), ink) + gap;
        }
        let part = format!("{percent}%");
        self.share(&part, end, center, ink);
    }

    /// A share of the processor, with as many letters as the longest has.
    fn share(&mut self, part: &str, x: i32, center: i32, ink: Colour) {
        self.caption(part, x, center, ink);
        for _ in part.chars().count()..FULL.len() {
            self.nothing();
        }
    }

    /// The name of a program on the line where `room` starts, cut off where
    /// that ends. Windows writes one that has other letters. Returns where it
    /// ends.
    fn name(&mut self, name: &str, room: Rect, ink: Colour) -> i32 {
        if self.letters_width(name).is_none() {
            let width = self.width(name, Style::Body).min(room.w);
            let height = self.px(self.room.song);
            let rect = Rect::new(room.x, room.y - height / 2, width, height);
            self.text(name, rect, Style::Body, ink);
            return rect.right();
        }
        let shown = self.shorten(name, room.w);
        self.letters(&shown, room.x, room.y, ink)
    }

    /// What the title is.
    fn kind(&mut self, scene: &Scene, left: i32) {
        let one = self.px(1);
        let center = self.y + self.px(self.room.lamps);
        let name = if scene.front { FRONT } else { MAIN };
        let lit = (scene.playing || scene.front).then_some(self.theme.colours.text);
        let mut x = left + self.px(2);
        if self.plain() {
            // A box stands for light in a contrast theme.
            let size = self.px(5);
            let lamp = Rect::new(x, center - size / 2, size, size);
            self.fill(lamp, lit.unwrap_or(self.theme.colours.screen));
            self.bevel(lamp, self.theme.colours.title, self.theme.colours.title);
            x += size + 3 * one;
        } else if let Some(ink) = lit.filter(|_| self.theme.style.glow) {
            let height = pixel::HEIGHT * one;
            let around = Rect::new(x, center - height / 2, self.caption_width(name), height);
            self.shape(inset(around, -self.px(4)), ink, Pattern::Glow(3));
        }
        self.caption(name, x, center, lit.unwrap_or(self.theme.colours.muted));
    }

    /// Columns of the same width, whole pixels apart. A quarter is the gap.
    fn cells(&self, count: usize, height: i32) -> Vec<Rect> {
        let n = i32::try_from(count.min(64)).unwrap_or_default();
        let (left, right) = (self.px(self.room.bars.0), self.px(self.room.bars.1));
        let pitch = (4 * (right - left) / (4 * n - 1).max(1)).min(self.px(self.room.pitch));
        let gap = (pitch / 4).max(1);
        (0..n)
            .map(|i| Rect::new(left + i * pitch, self.y, (pitch - gap).max(1), height))
            .collect()
    }

    fn bank(&mut self, bank: &Bank, front: bool) {
        let ink = if bank.alert {
            self.theme.colours.alert
        } else {
            self.theme.colours.title
        };
        self.open(&bank.name.to_uppercase(), ink, (6, 5));
        // Every row of the display is as high as the next.
        let height = self.px(3) * i32::from(ROWS);
        let marks = i32::try_from(bank.marks.len().max(1)).unwrap_or_default();
        let (above, under, end) = self.room.bank;
        let rows = marks * self.px(self.room.row.0) + if bank.alert { self.px(4) } else { 0 };
        let screen = Rect::new(
            self.px(self.room.left),
            self.y,
            self.right() - self.px(self.room.left),
            height + self.px(above + under + end) + rows,
        );
        self.screen(screen, true);
        self.y += self.px(above);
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
                self.theme.colours.alert,
                Pattern::Dashes,
            );
            self.y += self.px(4);
        }
        self.y += self.px(under);
        if bank.marks.is_empty() {
            let theme = self.theme;
            self.caption(
                CORE,
                self.px(self.room.inner),
                self.y + self.px(self.room.row.1),
                theme.colours.number,
            );
            self.numbers(bank, None, theme.colours.number);
        }
        for mark in &bank.marks {
            self.mark(bank, mark, front);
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
        let [ink, other] = self.theme.colours.axis;
        let x = first.x - 3 * one;
        let end = self.y + height + 2 * one;
        let up = Rect::new(x, self.y, one, end - self.y);
        self.shape(up, ink, Pattern::Axis(other));
        for (figure, row) in [("100", 1), ("50", 8), ("0", 15)] {
            let mut y = self.y + self.px(3 * row);
            if let Some(line) = self.theme.bars.lines {
                // Where a bar of that load ends, for the figure too. At some
                // scales the rows are higher than the rest of the window has
                // grown. Without lines the figures stay where Classic has
                // always had them.
                y = self.y + height / i32::from(ROWS) * row;
                if row < 15 {
                    let line_at = Rect::new(first.x, y, last.right() - first.x, one);
                    self.shape(line_at, line, Pattern::Dashes);
                }
            }
            let left = x - self.px(3) - self.caption_width(figure);
            self.caption(figure, left, y, self.theme.colours.scale);
        }
        if !bank.alert {
            let along = Rect::new(x, end - one, last.right() - x, one);
            self.shape(along, ink, Pattern::Axis(other));
        }
    }

    /// The mean load of the bank in the last second.
    fn load(&mut self, bank: &Bank) {
        let x = self.px(self.room.inner);
        let top = self.y + self.px(4);
        let ink = self.theme.colours.text;
        if let Some(load) = total(&bank.cores) {
            let end = self.number(load.percent(), x, top, ink);
            let (_, height, _) = DIGIT;
            let base = top + self.px(2 * height) - pixel::HEIGHT * self.px(1) / 2;
            self.caption(PERCENT, end + self.px(3), base, ink);
        }
        self.caption(LOAD, x, self.y + self.px(self.room.load), ink);
    }

    fn bars(&mut self, bank: &Bank, height: i32) {
        let contrast = self.plain();
        let cells = self.cells(bank.levels.len(), height);
        let inks = self.inks(bank);
        let gap = if self.theme.bars.split { self.px(1) } else { 0 };
        for (cell, (core, &level)) in cells.into_iter().zip(bank.cores.iter().zip(&bank.levels)) {
            if core.parked {
                let (width, dash) = (self.px(1), self.px(3));
                self.shape(
                    cell,
                    self.theme.colours.alert,
                    Pattern::Outline { width, dash },
                );
                let wide = Sign::Parked.size().0 * self.px(1);
                if wide + 2 * width <= cell.w {
                    self.sign(
                        Sign::Parked,
                        cell.x + (cell.w - wide) / 2,
                        cell.y + cell.h / 2,
                        self.theme.colours.alert,
                    );
                } else {
                    self.nothing();
                }
            } else {
                self.bar(cell, level, inks, gap);
                if contrast {
                    let (width, dash) = (self.px(1), self.px(1));
                    self.shape(
                        cell,
                        self.theme.colours.title,
                        Pattern::Outline { width, dash },
                    );
                } else {
                    self.nothing();
                }
            }
        }
    }

    /// The number of every core under its bar, or nothing if there is no
    /// room. Those in the mark glow.
    fn numbers(&mut self, bank: &Bank, mark: Option<&Mark>, colour: Colour) -> bool {
        let cells = self.cells(bank.cores.len(), 1);
        let texts: Vec<_> = bank.cores.iter().map(|c| c.number.to_string()).collect();
        let pitch = match cells.as_slice() {
            [a, b, ..] => b.x - a.x,
            _ => self.px(self.room.pitch),
        };
        let one = self.px(1);
        // Narrower figures where those of the skin do not fit, with the line
        // of a box on both sides in a contrast theme.
        let room = pitch - self.px(2).max(if self.plain() { 2 * one } else { 0 });
        let fits = |set: &Set| texts.iter().all(|t| self.width_in(*set, t) <= room);
        let mut sets = std::iter::successors(Some(self.set), |set| set.narrower());
        let Some(set) = sets.find(fits) else {
            return false;
        };
        let center = self.y + self.px(self.room.row.1);
        for (i, (cell, text)) in cells.iter().zip(&texts).enumerate() {
            let width = self.width_in(set, text);
            // Boxes stay inside their column, so they do not meet.
            let column = cell.x - (pitch - cell.w) / 2;
            let x = if self.plain() {
                column + (pitch - width) / 2
            } else {
                cell.x + (cell.w - width) / 2
            };
            let lit = mark.is_some_and(|m| m.cells.get(i) == Some(&true));
            if lit {
                let height = pixel::HEIGHT * one;
                let around = Rect::new(x, center - height / 2, width, height);
                if self.plain() {
                    // Clear of the row below.
                    let above = ((self.px(self.room.row.0) - height) / 2).min(2 * one);
                    let beside = ((pitch - width) / 2).min(2 * one);
                    let around = Rect::new(
                        x - beside,
                        around.y - above,
                        width + 2 * beside,
                        height + 2 * above,
                    );
                    let apps = mark.is_some_and(|m| m.owner == Owner::Apps);
                    let dash = if apps { one } else { 0 };
                    self.shape(around, colour, Pattern::Outline { width: one, dash });
                } else if self.theme.style.glow {
                    self.shape(inset(around, -self.px(4)), colour, Pattern::Glow(4));
                }
            }
            let ink = if lit {
                colour
            } else {
                self.theme.colours.number
            };
            self.write(text, (set, true), (x, center), ink);
        }
        true
    }

    fn mark(&mut self, bank: &Bank, mark: &Mark, front: bool) {
        let ink = match mark.owner {
            Owner::Game => self.theme.colours.main,
            Owner::Apps => self.theme.colours.apps,
        };
        let colour = if mark.extra {
            self.theme.colours.alert
        } else {
            ink
        };
        let name = match (mark.extra, mark.owner) {
            (false, Owner::Game) if front => ON_FRONT,
            (false, Owner::Game) => ON_MAIN,
            (false, Owner::Apps) => ON_APPS,
            (true, Owner::Game) => EXTRA_MAIN,
            (true, Owner::Apps) => EXTRA_APPS,
        };
        let center = self.y + self.px(self.room.row.1);
        self.caption(name, self.px(self.room.inner), center, colour);
        if mark.extra || !self.numbers(bank, Some(mark), colour) {
            self.blocks(mark, center, colour);
        }
        self.y += self.px(self.room.row.0);
    }

    /// The cores of a mark without their numbers.
    fn blocks(&mut self, mark: &Mark, center: i32, colour: Colour) {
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
    }

    /// What is wrong and the key that puts it right, or why that failed.
    fn alert(&mut self, scene: &Scene) {
        self.open(ALERT, self.theme.colours.alert, (6, 5));
        let first = self.y;
        if let Some(repair) = &scene.repair {
            if let Some(verdict) = &scene.verdict {
                self.notice(verdict, self.theme.colours.alert, 2);
                self.y += self.px(self.room.apart);
            }
            self.button(repair);
        }
        if let Some(failure) = &scene.failure {
            self.y += self.px(if self.y > first { self.room.apart } else { 0 });
            self.notice(failure, self.theme.colours.alert, 2);
        }
        self.shut();
    }

    /// What went wrong and when the configuration was read, the newest first
    /// and as many as there is room for, with the time in front.
    fn logs(&mut self, scene: &Scene) {
        self.open(LOGS, self.theme.colours.title, (6, 5));
        let left = self.px(self.room.left);
        let inner = self.px(self.room.inner);
        let end = self.right() - self.px(self.room.end);
        let (above, around) = self.room.lines;
        let (above, around) = (self.px(above), self.px(around));
        let line = self.line();
        // The texts start below each other.
        let times = scene.logs.iter().map(|(when, ..)| self.caption_width(when));
        let from = inner + times.max().unwrap_or_default() + self.px(8);
        let mut rows = Vec::new();
        let mut high = 0;
        for (when, what, trouble) in &scene.logs {
            let short = self.letters_width(what).is_some_and(|w| w <= end - from);
            let (lines, height) = if short {
                (Some(vec![what.clone()]), line)
            } else {
                self.wrap(what, end - from, 5)
            };
            if high + height > MOST_LINES * line {
                break;
            }
            rows.push((when, what, *trouble, lines, high, height));
            high += height;
        }
        let top = self.y + above;
        let screen = Rect::new(left, self.y, self.right() - left, high.max(line) + around);
        self.screen(screen, false);
        if rows.is_empty() {
            let ink = self.theme.colours.scale;
            self.letters(NOTHING, inner, top + line / 2, ink);
        }
        for (when, what, trouble, lines, down, height) in rows {
            let y = top + down;
            // Level with the first line, whoever writes that.
            let first = if lines.is_some() { line } else { self.px(14) };
            self.caption(when, inner, y + first / 2, self.theme.colours.scale);
            let ink = if trouble {
                self.theme.colours.alert
            } else {
                self.theme.colours.text
            };
            let rect = Rect::new(from, y, end - from, height);
            self.paragraph(what, lines, rect, ink);
        }
        self.y = screen.bottom();
        self.shut();
    }

    /// A key with its lamp, as wide as its words.
    fn button(&mut self, repair: &Repair) {
        let action = Action::Fix;
        let room = self.right() - self.px(self.room.left);
        let (height, lamp, before, after) = self.room.button;
        let (before, after) = (self.px(before), self.px(after));
        // Shorten the name, not the end, so the button still says what it
        // does and where to.
        let mut label = repair.label();
        let mut name = repair.name.clone();
        let skin = self.letters_width(&label).is_some();
        let wide = |b: &Self, label: &str| {
            b.letters_width(label)
                .filter(|_| skin)
                .unwrap_or_else(|| b.width(label, Style::Bold))
        };
        while wide(self, &label) > room - before - after && name.pop().is_some() {
            label = repair.text(&format!("{name}…"));
        }
        let width = wide(self, &label);
        let rect = Rect::new(
            self.px(self.room.left),
            self.y,
            before + width + after,
            self.px(height),
        );
        let hover = repair.enabled && self.input.hover == Some(action);
        self.key(rect, false, hover);
        let center = rect.y + rect.h / 2;
        // Lit while it can be pressed.
        self.led(rect.x + self.px(lamp), center, self.led_ink(repair.enabled));
        let colour = if repair.enabled {
            self.theme.colours.key_text
        } else {
            self.idle_ink()
        };
        let left = rect.x + before;
        if skin {
            self.letters(&label, left, center, colour);
        } else {
            let rect = Rect::new(left, rect.y, width, rect.h);
            self.text(&label, rect, Style::Bold, colour);
        }
        if repair.enabled {
            // Around the key, where accents would run into it. The classic
            // letters have none.
            let (by, ink) = match self.set {
                Set::Classic => (3, self.theme.colours.key_text),
                _ => (-2, self.theme.colours.selected),
            };
            self.focus(rect, action, by, ink);
            self.out.targets.push(Target { rect, action });
        }
        self.y += rect.h;
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::palette::Contrast;
    use crate::scene::{
        self, BenchView,
        tests::{frame, reading, take},
    };
    use corelane_core::meter::{Busy, Share};
    use corelane_core::skin::BuiltIn;
    use std::time::Instant;

    pub(super) struct Fixed(pub(super) u32);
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

    pub(super) fn look(skin: BuiltIn, scene: &Scene) -> Scene {
        let mut scene = scene.clone();
        scene.look = *skin.look();
        scene
    }

    /// Most of these tests are about the classic look.
    fn layout(scene: &Scene, dpi: u32, input: Interaction, measure: &dyn Measure) -> Display {
        super::layout(&look(BuiltIn::Classic, scene), dpi, input, measure)
    }

    fn theme() -> Palette {
        crate::palette::Appearance::default().panel(BuiltIn::Classic.look())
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
            .filter(|s| matches!(s.pattern, Pattern::Bar { .. }) && s.rect.h > 30)
            .map(|s| s.rect)
            .collect()
    }

    #[test]
    fn heights_and_dpi_follow_the_contents() {
        let scene = frame(reading());
        let normal = panel(&scene);
        assert_eq!((normal.width, normal.height), (312, 302));
        let double = layout(&scene, 192, Interaction::default(), &Fixed(192));
        assert_eq!((double.width, double.height), (624, 604));
        for (a, b) in normal.texts.iter().zip(&double.texts) {
            assert_eq!(a.value, b.value);
            assert_eq!(b.rect.h, 2 * a.rect.h);
            assert_eq!(b.rect.x, 2 * a.rect.x);
            assert_eq!(b.rect.y, 2 * a.rect.y);
            assert_eq!(b.rect.w, 2 * a.rect.w);
        }
        let mut r = reading();
        r.game = None;
        assert_eq!(panel(&frame(r.clone())).height, 302);
        r.split = None;
        assert_eq!(panel(&frame(r)).height, 200);
        let mut r = reading();
        r.split = None;
        let game = r.game.as_mut().unwrap();
        game.home = corelane_core::meter::Home::Both;
        assert_eq!(panel(&frame(r)).height, 200);
        let (play, pause, open) = (Action::Play, Action::Pause, Action::Open);
        let (pin, close) = (Action::Pin, Action::Close);
        let logs = Action::Logs;
        for (status, height, wanted) in [
            (Status::Starting, 98, vec![pause, open, logs, pin, close]),
            (
                Status::Paused,
                98,
                vec![play, pause, open, logs, pin, close],
            ),
            (
                Status::Stopped("Problem".into()),
                116,
                vec![play, open, logs, pin, close],
            ),
        ] {
            let solo = panel(&scene::compose(
                &status,
                &BenchView::default(),
                Instant::now(),
            ));
            assert_eq!(solo.height, height);
            let keys: Vec<_> = solo.targets.iter().map(|t| t.action).collect();
            assert_eq!(keys, wanted);
        }
        // A pause leaves the cores where they were.
        let mut bench = BenchView::default();
        take(&mut bench, reading());
        let paused = panel(&scene::compose(&Status::Paused, &bench, Instant::now()));
        assert_eq!(paused.height, 302);
        assert_eq!(loads(&paused), loads(&normal));
        assert!(paused.targets.iter().any(|t| t.action == Action::Cores));
    }

    #[test]
    fn cells_use_the_full_width_and_unselected_marks_are_blank() {
        let mut scene = frame(reading());
        let bank = scene.banks.first_mut().unwrap();
        bank.marks.first_mut().unwrap().cells.fill(false);
        let display = panel(&scene);
        let boxes = loads(&display);
        assert_eq!(boxes.len(), 16);
        assert!(boxes.iter().all(|rect| rect.w == 18));
        assert_eq!(boxes.first().unwrap().x, 105);
        assert_eq!(boxes.last().unwrap().right(), 291);
        assert!(
            display
                .shapes
                .iter()
                .any(|s| matches!(s.pattern, Pattern::Bar { level, .. } if level.bar == 8))
        );
        // Every number of the lower bank glows and none of the upper.
        let theme = theme();
        let glows = |ink| {
            let glow = |s: &&Shape| s.colour == ink && s.pattern == Pattern::Glow(4);
            display.shapes.iter().filter(glow).count()
        };
        assert_eq!(
            (glows(theme.colours.main), glows(theme.colours.apps)),
            (0, 8)
        );
        for (core, ink) in [("7", theme.colours.number), ("8", theme.colours.apps)] {
            assert!(says(&display, core));
            let first = Pattern::Pixels(pixel::rows(core.chars().next().unwrap()).unwrap());
            let lit = |s: &Shape| s.pattern == first && s.colour == ink;
            assert!(display.shapes.iter().any(lit), "{core}");
        }
        let mut r = reading();
        r.lower.extend(r.upper.clone());
        for (core, number) in r.lower.iter_mut().zip(8..) {
            core.number = number;
        }
        r.upper.first_mut().unwrap().parked = true;
        let scene = frame(r);
        let display = panel(&scene);
        let boxes = loads(&display);
        assert_eq!(boxes.len(), 23);
        assert_eq!(boxes.last().unwrap().right(), 294);
        // Lettering is twice as large at 150%, so there the numbers give way
        // to blocks.
        assert!(
            !display
                .shapes
                .iter()
                .any(|s| s.pattern == Pattern::Solid && s.rect.h == 6 && s.rect.w > 1)
        );
        let wide = layout(&scene, 144, Interaction::default(), &Fixed(144));
        let block = |s: &&Shape| s.pattern == Pattern::Solid && s.rect.h == 9 && s.rect.w > 9;
        assert!(wide.shapes.iter().filter(block).count() >= 8);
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
        let theme = theme();
        assert_eq!(
            inks(&live),
            // The small bars under the clock come first.
            [[theme.bars.rows; 8], [[theme.colours.alert; 16]; 8]]
                .concat()
                .repeat(2)
        );
        assert_eq!(live.height, 318);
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
        // Nothing to press, so nothing is said either.
        assert_eq!(live.tab(None, false), Some(Action::Pause));
        for target in &live.targets {
            let r = target.rect;
            assert_eq!(live.hit(r.x + r.w / 2, r.y + r.h / 2), Some(target.action));
        }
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
        let checks = |display: &Display| {
            let check = |s: &Shape| match s.pattern {
                Pattern::Bar { check, .. } => Some(check),
                _ => None,
            };
            display.shapes.iter().filter_map(check).collect::<Vec<_>>()
        };
        assert_eq!(checks(&display), [0; 32]);
        scene.banks.last_mut().unwrap().alert = true;
        let wanted = [[0; 8], [1; 8], [0; 8], [2; 8]].concat();
        assert_eq!(checks(&panel(&scene)), wanted);
    }

    #[test]
    fn repair_comes_first_and_waiting_is_inert() {
        use crate::scene::{Fix, tests::contention};
        let mut bench = BenchView::default();
        take(&mut bench, contention(0));
        take(&mut bench, reading());
        take(&mut bench, contention(1));
        let show = |b: &BenchView| panel(&scene::compose(&Status::Running, b, Instant::now()));
        let ready = show(&bench);
        assert_eq!(ready.tab(None, false), Some(Action::Fix));
        assert!(written(&ready).iter().any(|line| line.starts_with("MOVE ")));
        assert!(says(&ready, "Render may use V-Cache cores"));
        let scene = scene::compose(&Status::Running, &bench, Instant::now());
        let what = scene.repair.unwrap();
        bench.fix = Fix::Asked {
            since: Instant::now(),
            what: what.clone(),
        };
        let waiting = show(&bench);
        assert_eq!(waiting.tab(None, false), Some(Action::Pause));
        assert_eq!(waiting.height, ready.height);
        for why in [
            "the cores read back differ",
            "nothing to change",
            "corelane did not answer",
            "corelane could not take that just now",
            "Windows denied access to the process",
        ] {
            bench.fix = Fix::failed(&what, why);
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
    fn a_key_hides_the_cores_and_trouble_has_a_window_of_its_own() {
        use crate::scene::tests::contention;
        let mut bench = BenchView::default();
        take(&mut bench, reading());
        let scene = scene::compose(&Status::Running, &bench, Instant::now());
        let show = |scene: &Scene, hide_cores| {
            let input = Interaction {
                hide_cores,
                ..Interaction::default()
            };
            assert_eq!(input.fresh().hide_cores, hide_cores);
            layout(scene, 96, input, &Fixed(96))
        };
        let lamps = |display: &Display, ink| {
            let lamp = |s: &&Shape| s.colour == ink && (s.rect.w, s.rect.h) == (4, 3);
            display.shapes.iter().filter(lamp).count()
        };
        let [on, _] = theme().colours.lamp;
        let all = show(&scene, false);
        assert_eq!(all, panel(&scene));
        assert_eq!((all.height, lamps(&all, on)), (302, 1));
        let least = show(&scene, true);
        assert_eq!((least.height, lamps(&least, on)), (98, 0));
        assert_eq!(loads(&least), []);
        // The keys stay, in the order they are seen, and the corner is last.
        let actions: Vec<_> = least.targets.iter().map(|t| t.action).collect();
        let wanted = [
            Action::Pause,
            Action::Open,
            Action::Logs,
            Action::Cores,
            Action::Turn(Part::Chart),
            Action::Turn(Part::Words),
            Action::Pin,
            Action::Close,
        ];
        assert_eq!(actions, wanted);
        // What can be put right shows with the cores hidden too.
        take(&mut bench, contention(1));
        let scene = scene::compose(&Status::Running, &bench, Instant::now());
        let trouble = show(&scene, true);
        assert!(trouble.height > least.height);
        assert!(says(&trouble, "Render may use V-Cache cores"));
        assert_eq!(trouble.tab(None, false), Some(Action::Fix));
        take(&mut bench, reading());
        let scene = scene::compose(&Status::Running, &bench, Instant::now());
        assert_eq!(show(&scene, true), least);
    }

    #[test]
    fn the_pin_is_lit_and_works_whatever_the_state() {
        let scenes = [
            frame(reading()),
            scene::compose(
                &Status::Stopped("why".into()),
                &BenchView::default(),
                Instant::now(),
            ),
        ];
        for scene in scenes {
            let show = |pinned| {
                let input = Interaction {
                    pinned,
                    hover: Some(Action::Pin),
                    ..Interaction::default()
                };
                assert_eq!(input.fresh().pinned, pinned);
                layout(&scene, 96, input, &Fixed(96))
            };
            let (loose, pinned) = (show(false), show(true));
            assert_eq!(loose.targets, pinned.targets);
            let key = pinned.targets.iter().find(|t| t.action == Action::Pin);
            let key = key.unwrap().rect;
            let changed: Vec<_> = pinned
                .shapes
                .iter()
                .zip(&loose.shapes)
                .filter(|(a, b)| a != b)
                .collect();
            // Only the sign.
            let [(lamp, _)] = changed.as_slice() else {
                panic!("{changed:?}");
            };
            let [on, _] = theme().colours.lamp;
            assert_eq!(lamp.colour, on);
            assert_eq!(lamp.rect.within(key), lamp.rect);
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
        let shown = panel(&scene);
        let lines = written(&shown);
        let label = lines.iter().find(|l| l.starts_with("MOVE ")).unwrap();
        assert!(label.ends_with("… TO FREQ CORES"), "{label}");
        assert!(label.starts_with("MOVE A-VERY-LONG-"), "{label}");
        let button = shown.targets.first().unwrap().rect;
        assert!(button.right() <= 300);
        // Letters the panel does not have are left to Windows.
        let repair = scene.repair.as_mut().unwrap();
        repair.name = "Żółw".into();
        let shown = panel(&scene);
        assert!(
            shown
                .texts
                .iter()
                .any(|t| t.value == "Move Żółw to freq cores")
        );
    }

    #[test]
    fn a_long_title_is_cut_off_and_stays_where_it_is() {
        let mut scene = frame(reading());
        let show = |scene: &Scene, dpi| layout(scene, dpi, Interaction::default(), &Fixed(dpi));
        let short = show(&scene, 96);
        assert!(says(&short, &scene.song), "{:?}", written(&short));
        scene.song = "Warhammer 40,000: Space Marine 2 (Anniversary Edition)".into();
        for dpi in [96, 120, 144, 192] {
            let shown = show(&scene, dpi);
            assert!(shown.song.len() > 20);
            for letter in &shown.song {
                assert_eq!(letter.rect.within(shown.strip), letter.rect);
            }
        }
        let long = show(&scene, 96);
        let title = written(&long).pop().unwrap();
        assert!(title.starts_with("WARHAMMER 4O,OOO: SPACE"), "{title}");
        assert!(title.ends_with('…'), "{title}");
        // Only its display has to be painted again.
        assert_eq!(long.damage(&short), Some(vec![long.strip]));
        let mut pixels = crate::flyout::paint(&short);
        crate::flyout::repaint(&long, long.strip, &mut pixels);
        assert_eq!(pixels, crate::flyout::paint(&long));
        // One in other letters is cut off by Windows.
        scene.song = "Ведьмак".into();
        let other = show(&scene, 96);
        assert_eq!(other.song, []);
        assert!(other.texts.iter().any(|t| t.value == "Ведьмак"));
    }

    fn showing(view: View) -> Interaction {
        let mut input = Interaction::default();
        input.turned.show(view);
        input
    }

    /// Something for the window LOGS.
    fn told(when: &str, what: &str, trouble: bool) -> (String, String, bool) {
        (when.into(), what.into(), trouble)
    }

    #[test]
    fn a_key_shows_what_went_wrong_and_its_lamp_calls_for_it() {
        let mut scene = look(BuiltIn::Corelane, &frame(reading()));
        let theme = crate::palette::Appearance::default().panel(BuiltIn::Corelane.look());
        let show = |scene: &Scene, logs| {
            let input = Interaction {
                logs,
                ..Interaction::default()
            };
            assert_eq!(input.fresh().logs, logs);
            super::layout(scene, 96, input, &Fixed(96))
        };
        let lamp = |display: &Display| {
            let key = display.targets.iter().find(|t| t.action == Action::Logs);
            let key = key.unwrap().rect;
            let small = |s: &&Shape| (s.rect.w, s.rect.h) == (4, 3) && s.rect.within(key) == s.rect;
            display.shapes.iter().find(small).unwrap().colour
        };
        let [lit, dark] = theme.colours.lamp;
        let closed = show(&scene, false);
        assert_eq!(lamp(&closed), dark);
        let key = |action| closed.targets.iter().find(|t| t.action == action);
        let [logs, cores] = [Action::Logs, Action::Cores].map(|action| key(action).unwrap().rect);
        assert_eq!((logs.right(), logs.y, logs.h), (cores.x, cores.y, cores.h));
        scene.unseen = true;
        assert_eq!(lamp(&show(&scene, false)), theme.colours.alert);
        scene.unseen = false;
        // It is as high as what is in it, up to a limit.
        let empty = show(&scene, true);
        assert_eq!(lamp(&empty), lit);
        assert!(empty.height > closed.height);
        scene.logs = vec![told("23:51:40", "Line 12: wrong", true)];
        let one = show(&scene, true);
        assert_eq!(one.height, empty.height);
        let inks = |display: &Display, ink| {
            let below = |s: &&Shape| s.rect.y > closed.height && s.colour == ink;
            display.shapes.iter().filter(below).count()
        };
        assert_eq!(inks(&one, theme.colours.alert), "Line12:wrong".len());
        scene.logs = vec![told("23:20:02", "Corelane is running", false)];
        assert_eq!(inks(&show(&scene, true), theme.colours.alert), 0);
        scene.logs = (0..30)
            .map(|i| told("12-30 23:47", &"many words ".repeat(1 + i % 9), true))
            .collect();
        let full = show(&scene, true);
        let line = |lines| lines * LARGE.line;
        assert!(full.height > one.height + line(5));
        assert!(full.height <= one.height + line(MOST_LINES - 1));
    }

    #[test]
    fn the_title_is_the_name_the_file_or_both() {
        let mut scene = frame(reading());
        scene.song = "A Browser".into();
        let show = |scene: &Scene, way, dpi| layout(scene, dpi, showing(way), &Fixed(dpi));
        let has = |d: &Display| {
            let title = Action::Turn(Part::Title);
            d.targets.iter().any(|t| t.action == title)
        };
        // With nothing but a file there is nothing to choose.
        let alone = show(&scene, View::Both, 96);
        assert!(!has(&alone));
        scene.file = Some("browser.exe".into());
        let name = show(&scene, View::Name, 96);
        assert!(has(&name));
        assert_eq!(name.song, alone.song);
        let file = show(&scene, View::File, 96);
        let bright = theme().colours.text;
        assert_eq!(file.song.len(), "browser.exe".len());
        assert!(file.song.iter().all(|s| s.colour == bright));
        // The file is less bright beside the name.
        let both = show(&scene, View::Both, 96);
        let (first, beside) = both.song.split_at(name.song.len());
        assert_eq!(first, name.song);
        // The dot in between and every letter of the file.
        assert_eq!(beside.len(), 1 + "browser.exe".len());
        assert!(beside.iter().all(|s| s.colour != bright));
        // As one text would be set.
        let one = Scene {
            song: "A Browser · browser.exe".into(),
            file: None,
            ..scene.clone()
        };
        let rects = |d: &Display| d.song.iter().map(|s| s.rect).collect::<Vec<_>>();
        assert_eq!(rects(&show(&one, View::Name, 96)), rects(&both));
        // A click turns it without another picture of the window.
        assert_eq!(both.damage(&name), Some(vec![both.strip]));
        // Windows cuts off the end, and that is not to be the file.
        scene.song = "Ведьмак".into();
        let other = show(&scene, View::Both, 96);
        let title = "browser.exe · Ведьмак";
        assert!(other.texts.iter().any(|t| t.value == title));
    }

    #[test]
    fn the_ring_of_the_keyboard_goes_around_the_letters_of_the_title() {
        let mut scene = frame(reading());
        // One letter goes below the others, and one above them.
        (scene.song, scene.file) = ("Ó_".into(), Some("a.exe".into()));
        for skin in BuiltIn::ALL {
            for dpi in [96, 120, 144, 192] {
                let input = Interaction {
                    focus: Some(Action::Turn(Part::Title)),
                    ..Interaction::default()
                };
                let shown = super::layout(&look(skin, &scene), dpi, input, &Fixed(dpi));
                let mut rings = shown.shapes.iter().filter_map(|s| match s.pattern {
                    Pattern::Outline { width, .. } if s.rect.meets(shown.strip) => {
                        Some(inset(s.rect, width))
                    }
                    _ => None,
                });
                let within = rings.next().unwrap();
                assert_eq!(rings.next(), None);
                // The classic letters have no accents, and Windows writes.
                assert_eq!(shown.song.is_empty(), skin == BuiltIn::Classic);
                for letter in &shown.song {
                    assert_eq!(letter.rect.within(within), letter.rect, "{skin:?} {dpi}");
                }
            }
        }
    }

    #[test]
    fn a_long_name_makes_room_for_the_file_beside_it() {
        let mut scene = frame(reading());
        // A long file is only cut off if there is no room for it.
        (scene.song, scene.file) = ("Foo".into(), Some("a-file-of-medium-length.exe".into()));
        let shown = layout(&scene, 96, showing(View::Both), &Fixed(96));
        assert_eq!(
            shown.song.len(),
            3 + 1 + "a-file-of-medium-length.exe".len()
        );
        assert!(shown.song.last().unwrap().rect.right() > shown.strip.x + 2 * shown.strip.w / 3);
        // The classic letters have one size.
        for (skin, large) in [
            (BuiltIn::Classic, true),
            (BuiltIn::Corelane, true),
            (BuiltIn::Corelane, false),
        ] {
            let mut scene = look(skin, &scene);
            scene.large = large;
            for (name, file) in [
                ("Warhammer 40,000: Space Marine 2 Edition", "marine.exe"),
                ("A Browser", "a-rather-long-name-of-a-browser.exe"),
                (
                    "Another long name of a browser",
                    "a-rather-long-name-of-a-browser.exe",
                ),
            ] {
                scene.song = name.into();
                scene.file = Some(file.into());
                for dpi in [96, 120, 144, 192] {
                    let shown = super::layout(&scene, dpi, showing(View::Both), &Fixed(dpi));
                    let inside = |s: &Shape| s.rect.within(shown.strip) == s.rect;
                    assert!(shown.song.iter().all(inside), "{name} {file} {dpi}");
                    let dim = shown.song.last().unwrap().colour;
                    let beside = shown.song.iter().filter(|s| s.colour == dim).count();
                    if file == "marine.exe" {
                        assert_eq!(beside, 1 + file.len());
                    }
                    // Some of the name is always left.
                    assert!(shown.song.len() - beside > 4, "{name} {file} {dpi}");
                }
            }
        }
    }

    #[test]
    fn the_lettering_has_every_caption() {
        for text in [
            ON_MAIN,
            ON_FRONT,
            ON_APPS,
            EXTRA_APPS,
            EXTRA_MAIN,
            MAIN,
            FRONT,
            APPS,
            LOAD,
            HOURS,
            CPU,
            CORE,
            CORES,
            ALERT,
            LOGS,
            NOTHING,
            PERCENT,
            OF_THREADS,
            OF,
            THREADS,
            "0123456789,-",
        ] {
            for set in [Set::Classic, Set::Visitor, Set::Large] {
                assert!(pixel::width(text, (set, true)).is_some(), "{text}");
            }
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
        let axis = |s: &&Shape| matches!(s.pattern, Pattern::Axis(_)) && s.rect.h > 30;
        let axis = shown.shapes.iter().find(axis).unwrap().rect;
        let percent = Pattern::Pixels(pixel::rows('%').unwrap());
        // Those of the processor and of the title come before the bank's.
        let sign = shown.shapes.iter().filter(|s| s.pattern == percent).nth(2);
        let sign = sign.unwrap().rect;
        // The figures of the scale are up to 12 wide and 3 away.
        assert!(
            sign.x > 60 && sign.right() + 15 < axis.x,
            "{sign:?} {axis:?}"
        );
    }

    #[test]
    fn lines_mark_half_and_full_load() {
        let skin = BuiltIn::Corelane;
        for dpi in [96, 120, 144, 192] {
            let theme = crate::palette::Appearance::default().panel(skin.look());
            let mut r = reading();
            let load = |busy| Load { busy, total: 100 };
            for (core, busy) in r.upper.iter_mut().zip([100, 50].into_iter().cycle()) {
                core.load = load(busy);
            }
            let scene = look(skin, &frame(r));
            let shown = super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
            let lines: Vec<_> = (shown.shapes.iter())
                .filter(|s| s.pattern == Pattern::Dashes && Some(s.colour) == theme.bars.lines)
                .map(|s| s.rect)
                .collect();
            // Two for each group of cores.
            assert_eq!(lines.len(), 4);
            // The first bar is full and the second one half full. Each ends
            // where its line is.
            // At 200% the small bars are higher than 30 pixels too.
            let mut bars = loads(&shown);
            bars.retain(|bar| bar.h > scale(30, dpi));
            for ((line, bar), rows) in lines.iter().zip(&bars).zip([15, 8]) {
                assert_eq!(line.y, bar.bottom() - rows * (bar.h / i32::from(ROWS)));
                assert_eq!((line.x, line.h), (bars[0].x, scale(1, dpi)));
            }
            let level = |bar: &Rect| {
                let shape = shown.shapes.iter().find(|s| s.rect == *bar);
                match shape.map(|s| s.pattern) {
                    Some(Pattern::Bar { level, .. }) => level.bar,
                    _ => 0,
                }
            };
            assert_eq!([level(&bars[0]), level(&bars[1])], [15, 8]);
        }
        let classic = panel(&frame(reading()));
        assert!(!classic.shapes.iter().any(|s| s.pattern == Pattern::Dashes));
    }

    #[test]
    fn signs_are_in_line_in_the_flat_skin() {
        let scene = look(BuiltIn::Corelane, &frame(reading()));
        for dpi in [96, 120, 144, 192] {
            let shown = super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
            let sign = |sign: Sign| {
                let same = |s: &&Shape| s.pattern == Pattern::Pixels(sign.rows());
                shown.shapes.iter().find(same).unwrap().rect
            };
            // The key that is held down is flat, so its sign does not sink.
            let (go, rest) = (sign(Sign::Go), sign(Sign::Rest));
            assert_eq!((go.y, go.h), (rest.y, rest.h), "at {dpi}");
            // The processor and the name are in the middle, level with each
            // other and with the pin and the cross.
            let chip = sign(Sign::Chip);
            let cross = |s: &&Shape| s.pattern == Pattern::Cross;
            let cross = shown.shapes.iter().find(cross).unwrap().rect;
            assert_eq!((chip.y, chip.h), (cross.y, cross.h), "at {dpi}");
            let pin = sign(Sign::Pin);
            assert_eq!((pin.y, pin.h), (cross.y, cross.h), "at {dpi}");
            let set = if dpi == 144 { Set::Visitor } else { Set::Large };
            let rows = pixel::letter((set, false), 'C').unwrap().rows;
            let letter = |s: &&Shape| s.pattern == Pattern::Pixels(rows);
            let first = shown.shapes.iter().find(letter).unwrap().rect;
            assert_eq!(chip.y - first.y, first.bottom() - chip.bottom());
            assert_eq!(first.x, chip.right() + scale(5, dpi));
            let last = (shown.shapes.iter())
                .filter(|s| s.rect.y == first.y && s.rect.right() < pin.x)
                .map(|s| s.rect.right())
                .max()
                .unwrap();
            assert!((chip.x - (shown.width - last)).abs() <= 1, "at {dpi}");
        }
    }

    #[test]
    fn larger_letters_are_used_where_they_have_room() {
        let mut scene = look(BuiltIn::Corelane, &frame(reading()));
        scene.song = "Game".into();
        let mut width = |large, dpi| {
            scene.large = large;
            let shown = super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
            let last = shown.song.last().unwrap().rect.right();
            last - shown.song.first().unwrap().rect.x
        };
        for (dpi, small, large) in [
            (96, 23, 31),
            (120, 23, 31),
            (144, 46, 46),
            (168, 46, 46),
            (192, 46, 62),
        ] {
            let found = (width(false, dpi), width(true, dpi));
            assert_eq!(found, (small, large), "at {dpi}");
        }
        // Lines of them are further apart.
        let mut lines = |large| {
            scene.large = large;
            scene.flaw = Some("word ".repeat(20));
            super::layout(&scene, 96, Interaction::default(), &Fixed(96)).height
        };
        // Two lines of small ones, three of large ones.
        assert!(lines(true) > lines(false) + LARGE.line);
        // The other skin has letters of one size.
        let mut scene = frame(reading());
        let as_it_is = panel(&scene);
        scene.large = !scene.large;
        assert_eq!(panel(&scene), as_it_is);
    }

    /// The map with these displays turned.
    fn turned(parts: &[Part]) -> Interaction {
        let mut input = Interaction::default();
        for part in parts {
            input.turned.turn(*part);
        }
        input
    }

    #[test]
    fn a_display_can_be_turned_if_there_is_something_behind_it() {
        let turns = |scene: &Scene, input| {
            let shown = layout(scene, 96, input, &Fixed(96));
            let part = |t: &Target| match t.action {
                Action::Turn(part) => Some(part),
                _ => None,
            };
            shown.targets.iter().filter_map(part).collect::<Vec<_>>()
        };
        let all = [Part::Digits, Part::Chart, Part::Words];
        for input in [Interaction::default(), turned(&all)] {
            let mut scene = frame(reading());
            scene.played = Some(Duration::from_secs(60));
            assert_eq!(turns(&scene, input), all);
            assert_eq!(input.fresh().turned, input.turned);
            // Without a program there is no time, and the load stays.
            scene.played = None;
            assert_eq!(turns(&scene, input), [Part::Chart, Part::Words]);
            assert!(says(&layout(&scene, 96, input, &Fixed(96)), CPU));
            let mut bench = BenchView::default();
            take(&mut bench, reading());
            let paused = scene::compose(&Status::Paused, &bench, Instant::now());
            assert_eq!(turns(&paused, input), [Part::Chart]);
            let starting = scene::compose(&Status::Starting, &bench, Instant::now());
            assert_eq!(turns(&starting, input), []);
        }
        // They lie on their displays and beside each other.
        for (skin, dpi) in [96, 120, 144, 192]
            .into_iter()
            .flat_map(|dpi| BuiltIn::ALL.map(|skin| (skin, dpi)))
        {
            let mut scene = look(skin, &frame(reading()));
            scene.played = Some(Duration::from_secs(60));
            let shown = super::layout(&scene, dpi, turned(&all), &Fixed(dpi));
            for (i, a) in shown.targets.iter().enumerate() {
                for b in &shown.targets[i + 1..] {
                    assert!(!a.rect.meets(b.rect), "at {dpi}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn the_load_of_the_processor_has_one_to_three_digits() {
        let mut scene = frame(reading());
        let mut show = |busy| {
            scene.load = Some(Load { busy, total: 100 });
            let display = panel(&scene);
            let lit = theme().colours.text;
            // Only the digits of the first display, which come first.
            let on = |s: &&Shape| {
                s.pattern == Pattern::Solid && s.rect.x > 40 && s.rect.x < 104 && s.rect.w > 0
            };
            let count = display.shapes.iter().filter(on).filter(|s| s.rect.y < 60);
            let count = count.filter(|s| s.colour == lit).count();
            (count, display.shapes.len())
        };
        let (one, all) = show(8);
        assert_eq!(one, 7);
        // Segments of 1 and 5, and of 1, 0 and 0.
        assert_eq!(show(15), (2 + 5, all));
        assert_eq!(show(100), (2 + 6 + 6, all));
    }

    #[test]
    fn the_parts_of_the_first_display_keep_apart() {
        for (large, dpi) in [false, true]
            .into_iter()
            .flat_map(|l| (96..=288).map(move |d| (l, d)))
        {
            let mut scene = look(BuiltIn::Corelane, &frame(reading()));
            scene.large = large;
            for busy in [100, 88, 0] {
                scene.load = Some(Load { busy, total: 100 });
                let shown = super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
                let end = scale(if large && large_fits(dpi) { 14 } else { 12 } + 92, dpi);
                let below = shown.strip.y + scale(21, dpi);
                let sign = |s: &Shape| s.pattern == Pattern::Pixels(Sign::Play.rows());
                let from = shown.shapes.iter().position(sign).unwrap();
                // The sign, three letters, three digits and the unit.
                let parts: Vec<_> = shown.shapes[from..]
                    .iter()
                    .filter(|s| s.rect.w > 0 && s.rect.bottom() <= below && s.rect.right() < end)
                    .filter(|s| !matches!(s.pattern, Pattern::Bar { .. } | Pattern::Axis(_)))
                    // The lamp beside the sign.
                    .filter(|s| s.rect.x >= shown.shapes[from].rect.x)
                    .map(|s| s.rect)
                    .collect();
                assert!(parts.len() >= 5 + 6, "at {dpi}: {parts:?}");
                for (i, a) in parts.iter().enumerate() {
                    for b in &parts[i + 1..] {
                        // Strokes of one digit meet at its corners.
                        let near = (a.x - b.x).abs() < scale(9, dpi);
                        let digit = near && a.w.min(a.h) == b.w.min(b.h) && a.w != a.h;
                        assert!(digit || !a.meets(*b), "{busy} at {dpi}: {a:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_last_minute_is_a_line_for_each_bank_and_stays_on_its_display() {
        let start = Instant::now();
        let mut scene = frame(reading());
        let add = |seconds: std::ops::Range<u64>, scene: &mut Scene| {
            for second in seconds {
                let mut r = reading();
                r.taken = start + Duration::from_secs(second);
                for core in &mut r.upper {
                    core.load.busy = second % 2 * core.load.total;
                }
                scene.past.take(&r);
            }
        };
        let lines = |scene: &Scene, skin, dpi| {
            let input = turned(&[Part::Chart]);
            let shown = super::layout(&look(skin, scene), dpi, input, &Fixed(dpi));
            let sign = |s: &Shape| matches!(s.pattern, Pattern::Axis(_));
            let end = shown.shapes.iter().position(sign).unwrap();
            let up = shown.shapes[end].rect;
            let from = end - 2 * Past::MOST;
            let lines: Vec<_> = shown.shapes[from..end].iter().map(|s| s.rect).collect();
            for line in lines.iter().filter(|r| r.w > 0) {
                assert!(line.y >= up.y && line.bottom() < up.bottom(), "{line:?}");
                assert!(line.x > up.x && line.right() <= scale(106, dpi), "{line:?}");
            }
            (lines, shown.shapes.len())
        };
        add(0..3, &mut scene);
        let (few, all) = lines(&scene, BuiltIn::Classic, 96);
        let there = |lines: &[Rect]| lines.iter().filter(|r| r.w > 0).count();
        assert_eq!(there(&few), 2 * 3);
        // The newest is at the right end, and goes from the bottom to the top
        // and back.
        let [.., before, last] = few.as_slice() else {
            panic!();
        };
        assert_eq!((last.x, last.h), (before.x + 1, before.h));
        assert!(last.h > 10);
        add(3..200, &mut scene);
        for skin in BuiltIn::ALL {
            for dpi in [96, 120, 144, 192, 288] {
                let (full, _) = lines(&scene, skin, dpi);
                assert_eq!(there(&full), 2 * Past::MOST);
            }
        }
        // So that it can be painted anew without the rest.
        assert_eq!(lines(&scene, BuiltIn::Classic, 96).1, all);
    }

    #[test]
    fn the_busiest_program_is_named_unless_nothing_works() {
        let input = turned(&[Part::Words]);
        let show = |skin, name: &str, busy, dpi| {
            let mut scene = look(skin, &frame(reading()));
            scene.busiest = Some(Busy {
                name: name.into(),
                load: Load { busy, total: 100 },
            });
            super::layout(&scene, dpi, input, &Fixed(dpi))
        };
        let classic = BuiltIn::Classic;
        let shown = show(classic, "BACKUP", 6, 96);
        assert!(says(&shown, "BACKUP 6%"));
        let idle = show(classic, "BACKUP", 0, 96);
        assert!(!says(&idle, "BACKUP") && says(&idle, "0%"));
        // One that is too long ends in dots, before the number.
        for skin in BuiltIn::ALL {
            for dpi in [96, 120, 144, 192] {
                let long = "a name far too long for the display it is on";
                let shown = show(skin, long, 100, dpi);
                let dots = |set| pixel::letter((set, false), '…').unwrap().rows;
                let dots = [Set::Classic, Set::Visitor, Set::Large].map(dots);
                let end = |s: &&Shape| dots.iter().any(|dots| s.pattern == Pattern::Pixels(dots));
                assert_eq!(shown.shapes.iter().filter(end).count(), 1, "at {dpi}");
                // Nor does it run into the edge of the window.
                let letters = shown.shapes.iter();
                let letters = letters.filter(|s| matches!(s.pattern, Pattern::Pixels(_)));
                let edge = shown.strip.right() + scale(1, dpi);
                assert!(letters.map(|s| s.rect.right()).all(|end| end <= edge));
            }
        }
        // One in other letters is left to Windows.
        assert_eq!(show(classic, "Ведьмак", 6, 96).texts.len(), 1);
    }

    #[test]
    fn the_clock_changes_from_minutes_to_hours() {
        let mut scene = frame(reading());
        let input = turned(&[Part::Digits]);
        let mut show = |seconds| {
            scene.played = Some(std::time::Duration::from_secs(seconds));
            let display = layout(&scene, 96, input, &Fixed(96));
            let lit = theme().colours.text;
            // Only the digits of the clock, which are the first ones.
            let on = |s: &&Shape| {
                s.pattern == Pattern::Solid && s.rect.x > 40 && s.rect.x < 104 && s.rect.w > 0
            };
            let count = display.shapes.iter().filter(on).filter(|s| s.rect.y < 60);
            (
                count.filter(|s| s.colour == lit).count(),
                says(&display, HOURS),
            )
        };
        // Segments of 0, 1, 5 and 1 and a colon, then of 0, 1, 0 and 2.
        assert_eq!(show(111), (6 + 2 + 5 + 2 + 2, false));
        assert_eq!(show(3600 + 120), (6 + 2 + 6 + 5, true));
        let most = show(99 * 3600 + 59 * 60);
        assert_eq!(show(100 * 3600), most);
    }

    /// The pixels of what is written in letters.
    fn dots(shape: &Shape) -> Vec<(i32, i32)> {
        let Pattern::Pixels(rows) = shape.pattern else {
            return Vec::new();
        };
        let one = scale(1, shape.dpi);
        let mut out = Vec::new();
        for (y, row) in (0..).zip(rows.split(' ')) {
            for (x, _) in (0..).zip(row.chars()).filter(|(_, c)| *c == '#') {
                out.push((shape.rect.x + x * one, shape.rect.y + y * one));
            }
        }
        out
    }

    #[test]
    fn the_hours_stand_free_between_the_digits() {
        for (large, dpi) in [false, true]
            .into_iter()
            .flat_map(|l| (96..=288).map(move |d| (l, d)))
        {
            let mut scene = look(BuiltIn::Corelane, &frame(reading()));
            scene.large = large;
            let mut show = |seconds| {
                scene.played = Some(std::time::Duration::from_secs(seconds));
                super::layout(&scene, dpi, turned(&[Part::Digits]), &Fixed(dpi))
            };
            // It is the only letter on the clock.
            let shown = show(3600);
            let clock = Rect::new(0, 0, scale(104, dpi), shown.height);
            let letter = |s: &&Shape| {
                let rows = pixel::letter((Set::Visitor, true), 'H').unwrap().rows;
                s.pattern == Pattern::Pixels(rows) && s.rect.right() < clock.w
            };
            let hours = shown.shapes.iter().find(letter).unwrap().rect;
            let digits = (shown.shapes.iter())
                .filter(|s| s.pattern == Pattern::Solid && s.colour == shown_ink(&shown, hours))
                .filter(|s| s.rect.w > 0 && s.rect.y < hours.bottom() && s.rect.right() < clock.w);
            let mut end = 0;
            for digit in digits {
                end = end.max(digit.rect.bottom());
                let free = digit.rect.right() < hours.x || digit.rect.x > hours.right();
                assert!(free, "at {dpi}: {:?} {hours:?}", digit.rect);
            }
            assert_eq!(hours.bottom(), end, "at {dpi}");
            assert_eq!(show(3599).shapes.len(), shown.shapes.len());
        }
    }

    fn shown_ink(shown: &Display, at: Rect) -> Colour {
        shown.shapes.iter().find(|s| s.rect == at).unwrap().colour
    }

    #[test]
    fn accents_keep_clear_of_what_is_above_them() {
        let mut scene = look(BuiltIn::Corelane, &frame(reading()));
        scene.flaw = Some("ĄĘ,;".repeat(7) + " " + &"ŚĆ".repeat(14));
        for (large, dpi) in [false, true]
            .into_iter()
            .flat_map(|l| (96..=288).map(move |d| (l, d)))
        {
            scene.large = large;
            let shown = super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
            let mut seen = std::collections::HashSet::new();
            for dot in shown.shapes.iter().flat_map(dots) {
                assert!(seen.insert(dot), "{dot:?} at {dpi}, {large}");
            }
        }
    }

    #[test]
    fn the_ring_of_the_repair_keeps_clear_of_its_words() {
        use crate::scene::tests::contention;
        let mut scene = look(BuiltIn::Corelane, &frame(contention(1)));
        let repair = scene.repair.as_mut().unwrap();
        repair.name = "Światło".into();
        let input = Interaction {
            focus: Some(Action::Fix),
            ..Interaction::default()
        };
        for (large, dpi) in [false, true]
            .into_iter()
            .flat_map(|l| (96..=288).map(move |d| (l, d)))
        {
            scene.large = large;
            let shown = super::layout(&scene, dpi, input, &Fixed(dpi));
            let ring = |s: &&Shape| matches!(s.pattern, Pattern::Outline { .. });
            let ring = shown.shapes.iter().find(ring).unwrap().rect;
            let key = (shown.targets.iter())
                .find(|t| t.action == Action::Fix)
                .unwrap()
                .rect;
            assert!(ring.y + scale(1, dpi) <= key.y && ring.bottom() > key.bottom());
        }
    }

    #[test]
    fn signs_stay_above_the_engraved_line() {
        let mut scene = look(BuiltIn::Corelane, &frame(reading()));
        scene.look.style.raised = true;
        for (large, dpi) in [false, true]
            .into_iter()
            .flat_map(|l| (96..=288).map(move |d| (l, d)))
        {
            scene.large = large;
            let shown = super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
            let cross = (shown.shapes.iter()).find(|s| s.pattern == Pattern::Cross);
            let cross = cross.unwrap().rect;
            // The line on the left, from under the title to the end.
            let line = (shown.shapes.iter())
                .filter(|s| s.rect.x == scale(5, dpi) && s.rect.h > cross.h)
                .map(|s| s.rect.y)
                .min();
            assert!(
                line.unwrap() >= cross.bottom(),
                "at {dpi}: {line:?} {cross:?}"
            );
        }
    }

    #[test]
    fn threads_are_listed_on_a_display_while_there_is_room() {
        use corelane_core::meter::Usage;
        use corelane_core::topology::Cpus;
        for skin in [BuiltIn::Corelane, BuiltIn::Classic] {
            for dpi in [96, 120, 144, 192] {
                let mut scene = look(skin, &frame(reading()));
                let screen = crate::palette::Appearance::default()
                    .panel(skin.look())
                    .colours
                    .screen;
                let mut show = |cpus: Option<&[u8]>| {
                    let cpus = cpus.map(|cpus| Cpus::of(cpus.iter().copied()).unwrap());
                    scene.usage = cpus.map(|cpus| Usage {
                        cpus,
                        cores: None,
                        load: None,
                    });
                    super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi))
                };
                // The display beside that of the share, and what is on it.
                let list = |shown: &Display| {
                    let solid = |s: &&Shape| s.pattern == Pattern::Solid && s.colour == screen;
                    let all: Vec<_> = shown.shapes.iter().filter(solid).map(|s| s.rect).collect();
                    let title = all.iter().find(|r| **r == shown.strip).unwrap();
                    let mut fields = all.iter().filter(|r| r.y > title.y && r.x >= title.x);
                    let (share, list) = (fields.next().unwrap(), fields.next().unwrap());
                    assert_eq!((share.y, share.h), (list.y, list.h));
                    assert!(list.x > share.right() && list.right() <= title.right());
                    let within = |s: &&Shape| {
                        let r = s.rect;
                        matches!(s.pattern, Pattern::Pixels(_))
                            && (r.x >= list.x && r.right() <= list.right())
                            && (r.y >= list.y && r.bottom() <= list.bottom())
                    };
                    shown.shapes.iter().filter(within).count()
                };
                let every: Vec<u8> = (0..16).collect();
                let half: Vec<u8> = (0..32).step_by(2).collect();
                let apart: Vec<u8> = (0..2).chain(16..32).collect();
                assert_eq!(list(&show(Some(&every))), "0-15".len());
                // Letters come in whole pixels, so they are wider for their
                // window at 150 %.
                if dpi != 144 {
                    assert_eq!(list(&show(Some(&apart))), "0-1,16-31".len());
                }
                // Not sixteen numbers, but how many there are.
                assert_eq!(list(&show(Some(&half))), "16".len());
                assert_eq!(list(&show(None)), 0);
            }
        }
    }

    #[test]
    fn letters_get_smaller_before_the_end_is_off_the_screen() {
        let scene = look(BuiltIn::Corelane, &frame(reading()));
        let show = |scene: &Scene, most| {
            layout_within(scene, 96, Interaction::default(), &Fixed(96), most)
        };
        let large = show(&scene, i32::MAX);
        assert_eq!(large.width, LARGE.width);
        assert_eq!(show(&scene, large.height), large);
        let small = show(&scene, large.height - 1);
        assert_eq!(small.width, SMALL.width);
        assert!(small.height < large.height);
        // Then the cores give way, and there is nothing smaller than that.
        let least = show(&scene, small.height - 1);
        assert!(least.height < small.height);
        // The key for them would do nothing that shows, also if they are
        // hidden already.
        let has = |d: &Display| d.targets.iter().any(|t| t.action == Action::Cores);
        assert!(has(&small) && !has(&least));
        let hidden = |most| {
            let input = Interaction {
                hide_cores: true,
                ..Interaction::default()
            };
            layout_within(&scene, 96, input, &Fixed(96), most)
        };
        let closed = hidden(small.height);
        assert!(has(&closed) && closed.width == LARGE.width);
        let stuck = hidden(small.height - 1);
        assert!(!has(&stuck));
        assert_eq!((stuck.width, stuck.height), (closed.width, closed.height));
        assert_eq!(show(&scene, 1), least);
    }

    #[test]
    fn nothing_makes_the_panel_higher_than_is_reckoned_with() {
        use crate::scene::tests::contention;
        let words = "Word ".repeat(80);
        let mut scene = frame(contention(1));
        scene.subtitle = Some(words.clone());
        scene.finding = Finding::Unclear(Why::GameUnrestricted);
        scene.verdict = Some(words.clone());
        scene.flaw = Some(words.clone());
        scene.failure = Some(words);
        for bank in &mut scene.banks {
            bank.alert = true;
            bank.marks = vec![bank.marks[0].clone(); 3];
        }
        for skin in [BuiltIn::Corelane, BuiltIn::Classic] {
            let mut scene = look(skin, &scene);
            scene.large = false;
            // Also in letters that are left to Windows.
            for other in [false, true] {
                if other {
                    for text in [&mut scene.subtitle, &mut scene.flaw, &mut scene.failure] {
                        *text = Some("Żółw ".repeat(80));
                    }
                }
                for dpi in (96..=288).step_by(12) {
                    let shown = super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
                    let most = scale(HIGHEST, dpi);
                    assert!(shown.height < most, "{skin:?} at {dpi}: {}", shown.height);
                }
            }
        }
    }

    #[test]
    fn the_ring_of_the_keyboard_is_clear_of_the_words_on_the_keys() {
        let mut scene = frame(reading());
        for skin in [BuiltIn::Corelane, BuiltIn::Classic] {
            scene = look(skin, &scene);
            for (large, dpi, focus) in [true, false].into_iter().flat_map(|large| {
                [96, 120, 144, 168, 192, 288]
                    .into_iter()
                    .flat_map(move |dpi| {
                        [Action::Cores, Action::Pause, Action::Open]
                            .map(|action| (large, dpi, action))
                    })
            }) {
                scene.large = large;
                let input = Interaction {
                    focus: Some(focus),
                    ..Interaction::default()
                };
                let shown = super::layout(&scene, dpi, input, &Fixed(dpi));
                let ring = (shown.shapes.iter())
                    .position(|s| matches!(s.pattern, Pattern::Outline { .. }))
                    .unwrap();
                let Pattern::Outline { width, .. } = shown.shapes[ring].pattern else {
                    unreachable!()
                };
                let free = inset(shown.shapes[ring].rect, width);
                let key = (shown.targets.iter()).find(|t| t.action == focus).unwrap();
                for shape in &shown.shapes[ring + 1..] {
                    let r = shape.rect;
                    let on_key = r.x >= key.rect.x
                        && r.right() <= key.rect.right()
                        && r.y >= key.rect.y
                        && r.bottom() <= key.rect.bottom();
                    if on_key && r.w > 0 && r.h > 0 {
                        assert!(
                            r.x >= free.x
                                && r.right() <= free.right()
                                && r.y >= free.y
                                && r.bottom() <= free.bottom(),
                            "{skin:?} {dpi} {focus:?}: {r:?} in {free:?}"
                        );
                    }
                }
            }
        }
    }

    /// It once had the colour of what lies under it.
    #[test]
    fn the_cross_shows_under_the_pointer_in_a_contrast_theme() {
        for skin in BuiltIn::ALL {
            let mut scene = look(skin, &frame(reading()));
            scene.appearance.contrast = Some(Contrast {
                canvas: 0x10_10_10,
                text: 0xff_ff_ff,
                highlight: 0x20_c0_ff,
            });
            let input = Interaction {
                hover: Some(Action::Close),
                ..Interaction::default()
            };
            let shown = super::layout(&scene, 96, input, &Fixed(96));
            let cross = (shown.shapes.iter()).find(|s| s.pattern == Pattern::Cross);
            assert_eq!(cross.unwrap().colour, 0xff_ff_ff);
        }
    }

    #[test]
    fn two_rows_of_numbers_can_be_told_apart_in_a_contrast_theme() {
        let mut scene = look(BuiltIn::Corelane, &frame(reading()));
        scene.appearance.contrast = Some(Contrast {
            canvas: 0x10_10_10,
            text: 0xff_ff_ff,
            highlight: 0x20_c0_ff,
        });
        let bank = scene.banks.first_mut().unwrap();
        let mut apps = bank.marks.first().unwrap().clone();
        apps.owner = Owner::Apps;
        bank.marks.push(apps);
        scene.banks.truncate(1);
        for (large, dpi) in [true, false]
            .into_iter()
            .flat_map(|large| [96, 120, 144, 192, 288].map(|dpi| (large, dpi)))
        {
            scene.large = large;
            let shown = super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
            let last = shown
                .shapes
                .iter()
                .rposition(|s| matches!(s.pattern, Pattern::Bar { .. }));
            let boxes = shown.shapes[last.unwrap() + 2..]
                .iter()
                .filter_map(|s| match s.pattern {
                    Pattern::Outline { dash, .. } => Some((s.rect, dash > 0)),
                    _ => None,
                });
            let (dashed, whole): (Vec<_>, Vec<_>) = boxes.partition(|(_, dash)| *dash);
            assert_eq!((whole.len(), dashed.len()), (8, 8), "at {dpi}");
            for ((above, _), (below, _)) in whole.iter().zip(&dashed) {
                assert!(above.bottom() <= below.y, "at {dpi}: {above:?} {below:?}");
            }
        }
        // Many numbers of two digits stand close together.
        let core = scene.banks[0].cores[0].clone();
        let level = scene.banks[0].levels[0];
        let mut numbers = 0;
        for (first, count) in [(0, 16), (8, 15), (8, 16), (8, 24)] {
            let bank = scene.banks.first_mut().unwrap();
            bank.cores = (first..first + count)
                .map(|number| corelane_core::meter::CoreReading { number, ..core })
                .collect();
            bank.levels = vec![level; usize::from(count)];
            bank.marks.truncate(1);
            bank.marks[0].cells = vec![true; usize::from(count)];
            for dpi in (96..=288).step_by(12) {
                let shown = super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
                let line = scale(1, dpi);
                let last = (shown.shapes.iter())
                    .rposition(|s| matches!(s.pattern, Pattern::Bar { .. }))
                    .unwrap();
                let mut boxes: Vec<Rect> = Vec::new();
                for shape in &shown.shapes[last + 2..] {
                    match shape.pattern {
                        Pattern::Outline { dash: 0, .. } => boxes.push(shape.rect),
                        // The figures are clear of the line around them.
                        // The signs of the title bar come after them.
                        Pattern::Pixels(_)
                            if let Some(around) = boxes.last()
                                && shape.rect.y >= around.y =>
                        {
                            let inside = inset(*around, line);
                            assert!(
                                shape.rect.x >= inside.x && shape.rect.right() <= inside.right(),
                                "at {dpi}: {around:?} {shape:?}"
                            );
                        }
                        _ => {}
                    }
                }
                // Where they do not fit there are blocks.
                assert!([0, usize::from(count)].contains(&boxes.len()), "at {dpi}");
                numbers += usize::from(!boxes.is_empty());
                for pair in boxes.windows(2) {
                    assert!(pair[0].right() <= pair[1].x, "at {dpi}: {pair:?}");
                }
            }
        }
        assert!(numbers >= 20, "{numbers}");
    }

    #[test]
    fn a_row_says_whose_cores_it_lights() {
        let captions = |r: &corelane_core::meter::Reading, held| {
            let mut bench = BenchView::default();
            let mut front = crate::scene::tests::front();
            front.usage.as_mut().unwrap().cores = held;
            bench.front = Some(front);
            take(&mut bench, r.clone());
            let shown = panel(&scene::compose(&Status::Running, &bench, Instant::now()));
            [ON_MAIN, ON_FRONT, ON_APPS, CORE].map(|text| {
                let same = |line: &&String| line.as_str() == text;
                written(&shown).iter().filter(same).count()
            })
        };
        let mut r = reading();
        assert_eq!(captions(&r, None), [1, 0, 1, 0]);
        r.game = None;
        // The words under the title say IN FOCUS as well, in small letters.
        assert_eq!(captions(&r, None)[3], 2);
        let held = captions(&r, Some(corelane_core::meter::Cores::of([0])));
        assert_eq!((held[0], held[2], held[3]), (0, 0, 1));
        assert_eq!(held[1], captions(&r, None)[1] + 1);
    }

    #[test]
    fn the_pin_tells_its_state_in_a_contrast_theme() {
        let mut scene = look(BuiltIn::Corelane, &frame(reading()));
        scene.appearance.contrast = Some(Contrast {
            canvas: 0x10_10_10,
            text: 0xff_ff_ff,
            highlight: 0x20_c0_ff,
        });
        for hover in [None, Some(Action::Pin)] {
            let [loose, pinned] = [false, true].map(|pinned| {
                let input = Interaction {
                    hover,
                    pinned,
                    ..Interaction::default()
                };
                let shown = super::layout(&scene, 96, input, &Fixed(96));
                let sign = Pattern::Pixels(Sign::Pin.rows());
                let at = shown.shapes.iter().position(|s| s.pattern == sign);
                let at = at.unwrap();
                [shown.shapes[at - 1].colour, shown.shapes[at].colour]
            });
            assert_eq!(loose, [0x10_10_10, 0xff_ff_ff]);
            assert_eq!(pinned, [0xff_ff_ff, 0x10_10_10]);
        }
    }

    #[test]
    fn only_what_changed_is_painted_again() {
        use crate::scene::tests::contention;
        use corelane_core::meter::Usage;
        use corelane_core::topology::Cpus;
        let mut bench = BenchView::default();
        for r in [contention(0), reading()] {
            take(&mut bench, r);
        }
        let scene = scene::compose(&Status::Running, &bench, Instant::now());
        let all = BuiltIn::ALL.map(|skin| [96, 120, 144, 192].map(|dpi| (skin, dpi)));
        let every = turned(&[Part::Digits, Part::Chart, Part::Words]).turned;
        let all = [Turned::default(), every].map(|turned| {
            let all = all.into_iter().flatten();
            all.map(move |(skin, dpi)| (turned, skin, dpi))
        });
        for (turned, skin, dpi) in all.into_iter().flatten() {
            let mut scene = look(skin, &scene);
            let mut show = |seconds: u64, busy, hover, parked| {
                let mut r = reading();
                r.taken += Duration::from_secs(seconds % 7);
                r.upper.iter_mut().for_each(|core| core.load.busy = 0);
                scene.past.take(&r);
                scene.load = Some(Load { busy, total: 100 });
                scene.busiest = Some(Busy {
                    name: "backup".into(),
                    load: Load { busy, total: 100 },
                });
                scene.played = Some(std::time::Duration::from_secs(seconds));
                scene.share = Some(Share { on: busy, of: 100 });
                scene.usage.as_mut().unwrap().load = Some(Load { busy, total: 100 });
                for bank in &mut scene.banks {
                    for core in &mut bank.cores {
                        core.load = Load { busy, total: 100 };
                    }
                    bank.levels.fill(Level::of(Load { busy, total: 100 }));
                    bank.cores[0].parked = parked;
                }
                let input = Interaction {
                    hover,
                    turned,
                    ..Interaction::default()
                };
                super::layout(&scene, dpi, input, &Fixed(dpi))
            };
            let new = show(3599, 74, Some(Action::Pin), false);
            for (old, most) in [
                // Every digit of the clock, the load of a bank, a lit key.
                (show(1427, 38, None, false), 6),
                // Loads and shares of one digit and of three, a parked core.
                (show(3599, 9, None, false), 3),
                (show(3599, 100, None, true), 4),
            ] {
                let parts = new.damage(&old).unwrap();
                let size = |r: &Rect| r.w * r.h;
                assert!(parts.iter().map(size).sum::<i32>() < new.width * new.height / most);
                let mut pixels = crate::flyout::paint(&old);
                for part in parts {
                    crate::flyout::repaint(&new, part, &mut pixels);
                }
                assert_eq!(pixels, crate::flyout::paint(&new));
            }
            // Whatever comes and goes on the line of the threads.
            let usage = |cpus: &[u8], load: Option<u64>| {
                let mut scene = scene.clone();
                scene.usage = Some(Usage {
                    cpus: Cpus::of(cpus.iter().copied()).unwrap(),
                    cores: None,
                    load: load.map(|busy| Load { busy, total: 100 }),
                });
                super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi))
            };
            let all: Vec<u8> = (0..32).collect();
            let odd: Vec<u8> = (1..32).step_by(2).collect();
            let looks = [
                usage(&all, None),
                usage(&all, Some(9)),
                usage(&all, Some(74)),
                usage(&all, Some(100)),
                usage(&[0, 1, 16], Some(9)),
                usage(&odd, None),
            ];
            for pair in looks.windows(2) {
                let (old, new) = (&pair[0], &pair[1]);
                // Words that come and go are other shapes, and need the whole
                // window. The same words with other figures do not.
                let count = |d: &Display| d.shapes.len();
                let parts = new.damage(old);
                assert_eq!(parts.is_some(), count(old) == count(new));
                let Some(parts) = parts else {
                    continue;
                };
                let mut pixels = crate::flyout::paint(old);
                for part in parts {
                    crate::flyout::repaint(new, part, &mut pixels);
                }
                assert_eq!(pixels, crate::flyout::paint(new));
            }
            // Text that Windows wrote would be painted over.
            scene.song = "Ведьмак".into();
            let written = super::layout(&scene, dpi, Interaction::default(), &Fixed(dpi));
            assert_eq!(written.damage(&new), None);
        }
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
        let scales = [96, 120, 144, 168, 192, 240, 288];
        let contrast = Contrast {
            canvas: 0x10_10_10,
            text: 0xff_ff_ff,
            highlight: 0x20_c0_ff,
        };
        let kinds = [
            (BuiltIn::Classic, true, None),
            (BuiltIn::Corelane, false, None),
            (BuiltIn::Corelane, true, None),
            (BuiltIn::Corelane, true, Some(contrast)),
        ];
        let all = kinds.map(|kind| scales.map(|dpi| (kind, dpi)));
        for ((skin, large, contrast), dpi) in all.into_iter().flatten() {
            let mut scene = look(skin, &scene);
            scene.large = large;
            scene.appearance.contrast = contrast;
            let every = turned(&[Part::Digits, Part::Chart, Part::Words]);
            // Both ways at the odd scales, so that none is left out.
            let input = if dpi % 48 == 0 {
                Interaction {
                    logs: true,
                    ..every
                }
            } else {
                Interaction::default()
            };
            scene.logs = vec![
                told("23:51:40", "Configuration not read: line 12", true),
                told("12-30 23:47", &"many words ".repeat(9), true),
                told("12-30 23:46", "Żółw, Ведьмак", false),
            ];
            let show = |scene: &Scene| super::layout(scene, dpi, input, &Fixed(dpi));
            let without = show(&scene).height;
            let flaw = "Ember, line 12: there is no `windw` in [colors]; did you mean `window`?";
            scene.flaw = Some(format!("{flaw} (and 3 more)"));
            let shown = show(&scene);
            assert!(shown.height >= without + scale(18, dpi));
            // Nor does one key lie on another.
            for (i, a) in shown.targets.iter().enumerate() {
                for b in shown.targets.iter().skip(i + 1) {
                    assert!(!a.rect.meets(b.rect), "{skin:?} at {dpi}: {a:?} {b:?}");
                }
            }
            let all = Rect::new(0, 0, shown.width, shown.height);
            let boxes = shown.shapes.iter().chain(&shown.song).map(|s| s.rect);
            for r in boxes.chain(shown.texts.iter().map(|t| t.rect)) {
                assert_eq!(r.within(all), r, "at {dpi}");
            }
            // The small bars start below the digits of the clock.
            let digits = shown.strip.y + scale(4, dpi) + scale(13, dpi);
            let small = |s: &&Shape| {
                matches!(s.pattern, Pattern::Bar { .. })
                    && s.rect.y < shown.strip.y + scale(40, dpi)
            };
            let bars = if input.turned.shows(View::Minute) {
                0
            } else {
                16
            };
            assert_eq!(shown.shapes.iter().filter(small).count(), bars);
            assert!(shown.shapes.iter().filter(small).all(|s| s.rect.y > digits));
            // Lettering never runs into other lettering.
            let captions: Vec<_> = shown
                .shapes
                .iter()
                .filter(|s| matches!(s.pattern, Pattern::Pixels(_)))
                .collect();
            for (i, a) in captions.iter().enumerate() {
                for b in captions.iter().skip(i + 1) {
                    assert!(!a.rect.meets(b.rect), "{a:?} {b:?}");
                }
                // Nor into the bars or the marks under them.
                let other = |s: &&Shape| matches!(s.pattern, Pattern::Bar { .. } | Pattern::Extra);
                let mut others = shown.shapes.iter().filter(other);
                assert!(!others.any(|b| a.rect.meets(b.rect)), "{a:?} at {dpi}");
            }
        }
    }
}

/// The picture of the classic look must not change by accident. These are
/// sums over every pixel, text and key of it.
#[cfg(test)]
mod unchanged {
    use super::tests::{Fixed, look};
    use super::*;
    use crate::palette::Contrast;
    use crate::scene::{
        self, BenchView, Fix,
        tests::{busy, contention, front, reading, take},
    };
    use corelane_core::meter::{Assignment, Bounds, Cores, Home, Reading};
    use corelane_core::skin::BuiltIn;
    use std::time::{Duration, Instant};

    fn sum(display: &Display) -> u64 {
        let words = format!("{:?}{:?}", display.texts, display.targets);
        let pixels = crate::flyout::paint(display);
        let bytes = pixels.iter().flatten().copied().chain(words.bytes());
        bytes.fold(0xcbf2_9ce4_8422_2325, |sum: u64, byte| {
            (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// Somebody at work, without a main program.
    fn working(reading: &Reading) -> BenchView {
        let mut bench = BenchView::default();
        bench.front = Some(front());
        take(&mut bench, reading.clone());
        bench
    }

    /// What the keys and the displays that can be clicked show.
    fn chosen(mut scene: Scene) -> Vec<(&'static str, Scene, Interaction)> {
        let still = Interaction::default();
        let turned = Turned::of("time minute background");
        let mut out = Vec::new();
        scene.busiest = Some(busy());
        out.push(("turned", scene.clone(), Interaction { turned, ..still }));
        scene.busiest = None;
        let logs = Interaction {
            hide_cores: true,
            logs: true,
            ..still
        };
        out.push(("nothing in the logs", scene.clone(), logs));
        scene.unseen = true;
        out.push(("unseen", scene.clone(), still));
        scene.logs = vec![
            ("23:51:40".into(), "Line 12: wrong".into(), true),
            ("23:20:02".into(), "Corelane is running".into(), false),
        ];
        out.push(("logs", scene.clone(), logs));
        out.push(("not known yet", scene, Interaction { turned, ..still }));
        out
    }

    fn scenes() -> Vec<(&'static str, Scene, Interaction)> {
        let show = |status: &Status, bench: &BenchView| {
            let scene = scene::compose(status, bench, Instant::now());
            let mut scene = look(BuiltIn::Classic, &scene);
            scene.played = scene.playing.then(|| Duration::from_secs(1427));
            scene
        };
        let still = Interaction::default();
        let of = |r| {
            let mut bench = BenchView::default();
            take(&mut bench, r);
            show(&Status::Running, &bench)
        };
        let mut out = vec![("game", of(reading()), still)];
        for (name, action) in [
            ("hover play", Action::Pause),
            ("hover pin", Action::Pin),
            ("hover close", Action::Close),
        ] {
            let input = Interaction {
                hover: Some(action),
                focus: Some(Action::Open),
                pinned: true,
                ..still
            };
            out.push((name, of(reading()), input));
        }
        let mut r = reading();
        r.game = None;
        out.push(("no game", of(r.clone()), still));
        out.push(("in front", show(&Status::Running, &working(&r)), still));
        r.split = None;
        out.push(("one bank", of(r), still));
        let mut r = reading();
        r.lower.extend(r.lower.clone());
        for (number, core) in (8..).zip(&mut r.lower) {
            core.number = number;
        }
        if let Some(Assignment::Known {
            assigned, extra, ..
        }) = r.game.as_mut().map(|game| &mut game.app_sets)
        {
            assigned.resize(16, true);
            extra.resize(16, false);
        }
        r.upper.first_mut().unwrap().parked = true;
        out.push(("many cores", of(r), still));
        let mut astray = reading();
        let game = astray.game.as_mut().unwrap();
        game.a = Bounds { min: 75, max: 75 };
        game.b = Bounds { min: 25, max: 25 };
        out.push(("astray", of(astray), still));
        let mut other = reading();
        let game = other.game.as_mut().unwrap();
        (game.home, game.aside) = (Home::Lower, Home::Upper);
        out.push(("on the lower cores", of(other.clone()), still));
        let game = other.game.as_mut().unwrap();
        (game.home, game.aside) = (Home::Both, Home::Lower);
        game.game_sets = Assignment::Absent;
        game.usage.as_mut().unwrap().cores = None;
        out.push(("on every core", of(other.clone()), still));
        let game = other.game.as_mut().unwrap();
        game.usage.as_mut().unwrap().cores = Some(Cores::of([0].into_iter().chain(8..16)));
        out.push(("held to some cores", of(other), still));
        let mut bench = BenchView::default();
        take(&mut bench, contention(1));
        out.push(("repair", show(&Status::Running, &bench), still));
        let what = show(&Status::Running, &bench).repair.unwrap();
        bench.fix = Fix::failed(&what, "nothing to change");
        out.push(("failed repair", show(&Status::Running, &bench), still));
        let input = Interaction {
            hide_cores: true,
            ..still
        };
        out.push(("hidden", show(&Status::Running, &bench), input));
        out.push(("paused", show(&Status::Paused, &bench), still));
        let stopped = Status::Stopped("Problem".into());
        out.push(("stopped", show(&stopped, &bench), still));
        out.extend(chosen(of(reading())));
        let mut scene = show(&Status::Running, &bench);
        scene.appearance.contrast = Some(Contrast {
            canvas: 0x10_10_10,
            text: 0xff_ff_ff,
            highlight: 0x20_c0_ff,
        });
        let input = Interaction {
            hover: Some(Action::Pin),
            focus: Some(Action::Fix),
            ..still
        };
        out.push(("contrast", scene, input));
        out
    }

    #[test]
    fn classic_looks_as_it_did() {
        let line = |(name, scene, input): (&str, Scene, Interaction)| {
            let sum = |dpi| sum(&layout(&scene, dpi, input, &Fixed(dpi)));
            let [a, b, c, d] = [96, 120, 144, 192].map(sum);
            format!("{name}: {a:016x} {b:016x} {c:016x} {d:016x}\n")
        };
        let found: String = scenes().into_iter().map(line).collect();
        assert_eq!(found, include_str!("classic.sums"));
    }
}

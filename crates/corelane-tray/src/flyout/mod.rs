//! The core map in device pixels. Windows supplies text measurements and
//! draws the text over the finished bitmap.

mod draw;
mod layout;
mod pixel;
mod place;
mod visitor;
mod visitor_large;

pub use draw::{Pattern, Shape, paint, repaint};
pub use layout::{Interaction, Measure, layout, layout_within, scale};
pub use pixel::Sign;
pub use place::{Toggle, drag, place, stay};

use crate::palette::Colour;

/// A rectangle in device pixels, excluding its right and bottom edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub w: i32,
    /// Height.
    pub h: i32,
}

impl Rect {
    /// A box starting at (x, y).
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    /// Exclusive right edge.
    pub fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }
    /// Exclusive bottom edge.
    pub fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }
    /// The part of this box inside another.
    #[must_use]
    pub fn within(self, other: Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let w = self.right().min(other.right()).saturating_sub(x);
        let h = self.bottom().min(other.bottom()).saturating_sub(y);
        Self::new(x, y, w.max(0), h.max(0))
    }
    /// Whether the two boxes have a point in common.
    pub fn meets(self, other: Self) -> bool {
        let both = self.within(other);
        both.w > 0 && both.h > 0
    }
    /// Whether this point is inside the box.
    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }
}

/// The fonts used where the lettering of the panel does not do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Actions.
    Bold,
    /// Everything else.
    Body,
}

impl Style {
    /// Height in device-independent pixels.
    pub const HEIGHT: i32 = 11;
}

/// A run of text clipped to its box.
#[derive(Debug, PartialEq, Eq)]
pub struct Text {
    /// What to draw.
    pub value: String,
    /// Text box.
    pub rect: Rect,
    /// Font.
    pub style: Style,
    /// Ink.
    pub colour: Colour,
    /// Whether to wrap words.
    pub wrap: bool,
}

/// What activating a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Request the configured cores for the displayed offenders.
    Fix,
    /// Go on after a pause, or start again.
    Play,
    /// Put everything back for a while.
    Pause,
    /// Open the configuration.
    Open,
    /// Keep the core map on the screen, or let it close again.
    Pin,
    /// Show or hide the banks.
    Cores,
    /// Show or hide what went wrong.
    Logs,
    /// Have a part of the main window show something else.
    Turn(Part),
    /// Shut the core map.
    Close,
}

/// A part of the main window that can show something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The digits.
    Digits,
    /// The small chart.
    Chart,
    /// The words under the title.
    Words,
    /// The title.
    Title,
}

/// One of the things a part of the main window can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The digits: the load of the processor.
    Load,
    /// The digits: how long the program of the title has been running.
    Time,
    /// The small chart: the cores now.
    Now,
    /// The small chart: the last minute.
    Minute,
    /// The words: what the title is.
    Kind,
    /// The words: which program in the background takes the most.
    Busiest,
    /// The title: what the program calls itself. One that is only known by
    /// its file is called by that.
    Name,
    /// The title: the file of its process.
    File,
    /// The title: both of them.
    Both,
}

impl View {
    /// All of them, those of a part in the order in which a click goes
    /// through them.
    pub const ALL: [Self; 9] = [
        Self::Load,
        Self::Time,
        Self::Now,
        Self::Minute,
        Self::Kind,
        Self::Busiest,
        Self::Name,
        Self::File,
        Self::Both,
    ];

    /// The part that can show it.
    #[must_use]
    pub fn part(self) -> Part {
        match self {
            Self::Load | Self::Time => Part::Digits,
            Self::Now | Self::Minute => Part::Chart,
            Self::Kind | Self::Busiest => Part::Words,
            Self::Name | Self::File | Self::Both => Part::Title,
        }
    }

    /// The word for the file it is kept in. What a part shows at first has
    /// none.
    fn word(self) -> Option<&'static str> {
        match self {
            Self::Load | Self::Now | Self::Kind | Self::Name => None,
            Self::Time => Some("time"),
            Self::Minute => Some("minute"),
            Self::Busiest => Some("background"),
            Self::File => Some("file"),
            Self::Both => Some("both"),
        }
    }
}

/// What the parts of the main window show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turned {
    digits: View,
    chart: View,
    words: View,
    title: View,
}

impl Default for Turned {
    fn default() -> Self {
        Self {
            digits: View::Load,
            chart: View::Now,
            words: View::Kind,
            title: View::Name,
        }
    }
}

impl Turned {
    fn part(&mut self, part: Part) -> &mut View {
        match part {
            Part::Digits => &mut self.digits,
            Part::Chart => &mut self.chart,
            Part::Words => &mut self.words,
            Part::Title => &mut self.title,
        }
    }

    /// Has the part of this view show it.
    pub fn show(&mut self, view: View) {
        *self.part(view.part()) = view;
    }

    /// Whether the part of this view shows it.
    #[must_use]
    pub fn shows(mut self, view: View) -> bool {
        *self.part(view.part()) == view
    }

    /// What the title says of a program with this name and this file, and what
    /// comes beside that. Without a file there is nothing but the name.
    pub fn title<'a>(self, name: &'a str, file: Option<&'a str>) -> (&'a str, Option<&'a str>) {
        match file {
            Some(file) if self.shows(View::File) => (file, None),
            Some(file) if self.shows(View::Both) => (name, Some(file)),
            _ => (name, None),
        }
    }

    /// Has a part show the next thing, and after the last the first.
    pub fn turn(&mut self, part: Part) {
        let views = View::ALL.into_iter().filter(|view| view.part() == part);
        let mut after = views.cycle().skip_while(|view| !self.shows(*view));
        if let Some(next) = after.nth(1) {
            self.show(next);
        }
    }

    /// Reads what [`Turned::text`] wrote. Words it does not know are nothing.
    pub fn of(text: &str) -> Self {
        let has = |name| text.split_whitespace().any(|word| word == name);
        let mut turned = Self::default();
        // Backwards: of two for the same part, the first one counts.
        for view in View::ALL.into_iter().rev() {
            if view.word().is_some_and(has) {
                turned.show(view);
            }
        }
        turned
    }

    /// A line for each part that does not show its first thing.
    pub fn text(self) -> String {
        let shown = View::ALL.into_iter().filter(|view| self.shows(*view));
        let words = shown.filter_map(View::word);
        words.flat_map(|word| [word, "\n"]).collect()
    }
}

/// A keyboard and mouse target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    /// Area that accepts a click.
    pub rect: Rect,
    /// What to do there.
    pub action: Action,
}

/// Everything to draw, already scaled.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Display {
    /// Client width.
    pub width: i32,
    /// Client height.
    pub height: i32,
    /// Opaque background.
    pub panel: Colour,
    /// In paint order.
    pub shapes: Vec<Shape>,
    /// The letters of the title, over the shapes.
    pub song: Vec<Shape>,
    /// The display they are on.
    pub strip: Rect,
    /// Drawn over the shapes.
    pub texts: Vec<Text>,
    /// In tab order.
    pub targets: Vec<Target>,
}

impl Display {
    /// What to paint again after another picture with the same shapes, or
    /// nothing if that is not enough: when the window itself changed, or
    /// something under a text that Windows wrote, which would be lost.
    pub fn damage(&self, old: &Self) -> Option<Vec<Rect>> {
        let same = (self.width, self.height, self.panel) == (old.width, old.height, old.panel)
            && self.shapes.len() == old.shapes.len()
            && self.strip == old.strip
            && self.texts == old.texts;
        if !same {
            return None;
        }
        let mut parts = Vec::new();
        for (new, old) in self.shapes.iter().zip(&old.shapes) {
            if new == old {
                continue;
            }
            parts.push(new.damage(old));
            if new.rect != old.rect {
                parts.push(old.rect);
            }
        }
        if self.song != old.song {
            parts.push(self.strip);
        }
        parts.retain(|r| r.w > 0 && r.h > 0);
        let written = self.texts.iter().any(|text| {
            // A single line may be taller than its box. Of several lines,
            // Windows cuts off what is outside.
            let Rect { x, y, w, h } = text.rect;
            let around = if text.wrap {
                text.rect
            } else {
                Rect::new(x, y - h, w, 3 * h)
            };
            parts.iter().any(|part| part.meets(around))
        });
        (!written).then_some(parts)
    }

    /// The enabled row under the pointer.
    pub fn hit(&self, x: i32, y: i32) -> Option<Action> {
        self.targets
            .iter()
            .find(|t| t.rect.contains(x, y))
            .map(|t| t.action)
    }

    /// The next enabled row in tab order, wrapping at both ends.
    pub fn tab(&self, current: Option<Action>, back: bool) -> Option<Action> {
        let mut actions = self.targets.iter().map(|t| t.action).collect::<Vec<_>>();
        if back {
            actions.reverse();
        }
        let mut iter = actions.iter().copied();
        let _ = iter.find(|a| Some(*a) == current);
        iter.next().or_else(|| actions.first().copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_turned_is_read_as_it_was_written() {
        assert_eq!(Turned::default().text(), "");
        let mut turned = Turned::default();
        for part in [Part::Chart, Part::Digits, Part::Words, Part::Chart] {
            turned.turn(part);
            assert_eq!(Turned::of(&turned.text()), turned);
        }
        assert_eq!(turned.text(), "time\nbackground\n");
        for word in ["file\n", "both\n", ""] {
            turned.turn(Part::Title);
            assert_eq!(turned.text(), format!("time\nbackground\n{word}"));
            assert_eq!(Turned::of(&turned.text()), turned);
        }
        assert_eq!(Turned::of("something else"), Turned::default());
        assert!(Turned::of("both file").shows(View::File));
    }

    #[test]
    fn what_moves_beside_a_text_of_several_lines_does_not_need_the_whole_window() {
        let picture = |y, wrap| Display {
            shapes: vec![Shape {
                rect: Rect::new(0, y, 10, 4),
                radius: 0,
                colour: Colour::default(),
                pattern: Pattern::Solid,
                dpi: 96,
            }],
            texts: vec![Text {
                value: "words".into(),
                rect: Rect::new(0, 20, 10, 30),
                style: Style::Body,
                colour: Colour::default(),
                wrap,
            }],
            ..Display::default()
        };
        assert!(picture(4, true).damage(&picture(5, true)).is_some());
        // A single line may stand out of its box.
        assert_eq!(picture(4, false).damage(&picture(5, false)), None);
        assert_eq!(picture(24, true).damage(&picture(25, true)), None);
    }

    #[test]
    fn a_click_goes_through_the_views_of_its_part_in_their_order() {
        for part in [Part::Digits, Part::Chart, Part::Words, Part::Title] {
            let mut turned = Turned::default();
            let views = View::ALL.into_iter().filter(|view| view.part() == part);
            for view in views.clone() {
                // One of them at a time, and nothing else has changed.
                let shown: Vec<_> = views.clone().filter(|view| turned.shows(*view)).collect();
                assert_eq!(shown, [view]);
                let mut chosen = Turned::default();
                chosen.show(view);
                assert_eq!(chosen, turned);
                turned.turn(part);
            }
            assert_eq!(turned, Turned::default());
        }
    }
}

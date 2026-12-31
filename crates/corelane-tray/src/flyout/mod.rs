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
    /// Have a part of the main window show something else.
    Turn(Part),
    /// Shut the core map.
    Close,
}

/// A part of the main window that can show one of two things.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The digits: the load of the processor, or how long the program of the
    /// title has been running.
    Digits,
    /// The small chart: the cores now, or the last minute.
    Chart,
    /// The words under the title: what the title is, or which program in the
    /// background takes the most.
    Words,
}

/// Which parts of the main window show the second of their two things.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Turned {
    /// See [`Part::Digits`].
    pub digits: bool,
    /// See [`Part::Chart`].
    pub chart: bool,
    /// See [`Part::Words`].
    pub words: bool,
}

impl Turned {
    /// The names of the second things, for the file they are kept in.
    const NAMES: [(Part, &'static str); 3] = [
        (Part::Digits, "time"),
        (Part::Chart, "minute"),
        (Part::Words, "background"),
    ];

    fn part(&mut self, part: Part) -> &mut bool {
        match part {
            Part::Digits => &mut self.digits,
            Part::Chart => &mut self.chart,
            Part::Words => &mut self.words,
        }
    }

    /// Has a part show the other thing.
    pub fn turn(&mut self, part: Part) {
        let turned = self.part(part);
        *turned = !*turned;
    }

    /// Reads what [`Turned::text`] wrote. Words it does not know are nothing.
    pub fn of(text: &str) -> Self {
        let mut turned = Self::default();
        for (part, name) in Self::NAMES {
            *turned.part(part) = text.split_whitespace().any(|word| word == name);
        }
        turned
    }

    /// A line for each part that shows its second thing.
    pub fn text(mut self) -> String {
        let names = Self::NAMES.into_iter();
        let names = names.filter(|(part, _)| *self.part(*part));
        names.flat_map(|(_, name)| [name, "\n"]).collect()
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
            // A line may be taller than its box.
            let Rect { x, y, w, h } = text.rect;
            let around = Rect::new(x, y - h, w, 3 * h);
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
        assert_eq!(Turned::of("something else"), Turned::default());
    }
}

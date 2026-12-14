//! The core map in device pixels. Windows supplies text measurements and
//! draws the text over the finished bitmap.

mod draw;
mod glyph;
mod layout;
mod place;

pub use draw::{Pattern, Shape, paint};
pub use glyph::Glyph;
pub use layout::{Interaction, Measure, layout, scale};
pub use place::{Toggle, place};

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
    /// Whether this point is inside the box.
    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }
}

/// The four fonts used by the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Game name or state.
    Title,
    /// Bank names and actions.
    Bold,
    /// Notices and proof.
    Body,
    /// Captions and history.
    Small,
}

impl Style {
    /// Height in device-independent pixels.
    pub fn height(self) -> i32 {
        match self {
            Self::Title => 18,
            Self::Bold | Self::Body => 13,
            Self::Small => 12,
        }
    }
}

/// A run of text clipped to its box.
#[derive(Debug)]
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
    /// Expand or collapse the proof.
    Review,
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
#[derive(Debug, Default)]
pub struct Display {
    /// Client width.
    pub width: i32,
    /// Client height.
    pub height: i32,
    /// Opaque background.
    pub panel: Colour,
    /// In paint order.
    pub shapes: Vec<Shape>,
    /// Drawn over the shapes.
    pub texts: Vec<Text>,
    /// In tab order.
    pub targets: Vec<Target>,
}

impl Display {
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

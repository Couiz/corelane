//! corelane in the notification area.
//!
//! `corelane-tray` does what `corelane run` does, without a terminal: it
//! places programs as the person's configuration says for as long as they
//! are signed in, and shows an icon with a menu to pause it, to read the
//! configuration again, and to see what it did.
//!
//! What the icon and the menu show is worked out in [`model`], and the
//! icon is drawn in [`icon`]; both are plain functions. The part that
//! talks to Windows is behind [`run`].

/// Whether this is the demo. Tests are always about the program.
const DEMO: bool = cfg!(all(feature = "demo", not(test)));
/// What the program calls itself.
const BRAND: &str = if DEMO { "corelane demo" } else { "corelane" };

#[cfg(windows)]
mod app;
pub mod flyout;
pub mod icon;
pub mod logs;
pub mod model;
pub mod palette;
pub mod scene;
pub mod spectrum;
pub mod wide;

#[cfg(windows)]
pub use app::run;

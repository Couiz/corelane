//! How busy each core is and what the counters can tell us about a game.
//!
//! Only the counter reads need Windows. The same snapshots can be played
//! back here without running a game or changing any process.

mod map;

pub use map::{Bank, Core, CoreMap, Split};
mod times;
pub use times::{Bounds, CpuTimes, Load};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{MeterError, processor_times};
mod sample;
pub use sample::{Assignment, CoreReading, GameReading, Offender, Reading, Sampler, Tick};
mod judge;
pub use judge::{Alert, Finding, Share, Why, judge};

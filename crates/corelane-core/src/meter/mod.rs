//! How busy each core is and what the counters can tell us about a game.
//!
//! What the code calls a game is any main program, as in [`crate::engine`].
//!
//! Only the counter reads need Windows. The same snapshots can be played
//! back here without running a game or changing any process.

mod busiest;
mod judge;
mod map;
mod sample;
mod times;
mod track;
mod usage;
#[cfg(windows)]
mod windows;

pub use busiest::{Busiest, Busy};
pub use judge::{Alert, Finding, Share, Why, judge};
pub use map::{Bank, Core, CoreMap, Home, Split};
pub use sample::{Assignment, CoreReading, GameReading, Offender, Reading, Sampler, Tick};
pub use times::{Bounds, CpuTimes, Load};
pub use track::Monitor;
pub use usage::{Cores, Front, Usage, program_file, program_name};
#[cfg(windows)]
pub use windows::{MeterError, processor_times};

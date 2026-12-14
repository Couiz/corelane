//! How busy each core is and what the counters can tell us about a game.
//!
//! Only the counter reads need Windows. The same snapshots can be played
//! back here without running a game or changing any process.

mod map;

pub use map::{Bank, Core, CoreMap, Split};
mod times;
pub use times::{Bounds, CpuTimes, Load};

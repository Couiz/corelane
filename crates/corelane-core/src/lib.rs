//! Core library for corelane.
//!
//! corelane keeps games and background work on separate CPU cores by assigning
//! Windows CPU Sets to processes. This crate will hold everything that is not
//! user interface: CPU topology detection, the configuration model, and the
//! code that applies and reverts core assignments.
//!
//! Logic that does not need the operating system is kept platform independent
//! so that it can be tested anywhere; Windows API access lives behind
//! `cfg(windows)`.

pub mod apply;
pub mod config;
pub mod datadir;
pub mod engine;
pub mod foreign;
pub mod install;
pub mod journal;
pub mod logfile;
#[cfg(windows)]
pub mod machine;
pub mod meter;
pub mod output;
#[cfg(windows)]
pub mod paths;
pub mod power;
pub mod process;
pub mod release;
#[cfg(windows)]
pub mod run;
#[cfg(test)]
mod testing;
pub mod text;
pub mod topology;
pub mod watch;

/// Version of the corelane release this library was built for.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

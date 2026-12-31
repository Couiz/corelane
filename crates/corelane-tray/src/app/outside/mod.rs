//! What the app knows of the computer and what it does there comes through
//! here, so that the demo can put a made-up computer in the place of this one
//! and everything else stays what it is: see `demo`.

pub(super) mod desktop;
pub(super) mod unelevated;

pub(super) use corelane_core::datadir::DataDir;
pub(super) use corelane_core::meter::processor_times;
pub(super) use corelane_core::process::{System, description};
pub(super) use corelane_core::{install, paths, run, topology};

//! What the tests of more than one corelane crate need. No program is
//! built from it: the crates name it among their development dependencies
//! only.

#[cfg(windows)]
pub mod application_manifest;

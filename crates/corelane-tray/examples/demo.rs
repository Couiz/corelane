//! The program with a made-up computer: see `CONTRIBUTING.md`.

// No terminal is opened for it.
#![windows_subsystem = "windows"]

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    corelane_tray::run()
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("the demo only runs on Windows");
    ExitCode::FAILURE
}

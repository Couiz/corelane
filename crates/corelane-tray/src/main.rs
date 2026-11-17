//! corelane in the notification area: see the `corelane_tray` library.

// No terminal is opened for it.
#![windows_subsystem = "windows"]

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    corelane_tray::run()
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("corelane-tray only runs on Windows");
    ExitCode::FAILURE
}

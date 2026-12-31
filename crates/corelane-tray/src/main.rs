//! corelane in the notification area: see the `corelane_tray` library.

// No terminal is opened for it.
#![windows_subsystem = "windows"]

use std::process::ExitCode;

#[cfg(all(windows, not(feature = "demo")))]
fn main() -> ExitCode {
    corelane_tray::run()
}

// With the demo in the library this would be the demo under the name of the
// program, and ask for administrator rights.
#[cfg(all(windows, feature = "demo"))]
fn main() -> ExitCode {
    eprintln!("built with the demo, which is the example corelane-demo");
    ExitCode::FAILURE
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("corelane-tray only runs on Windows");
    ExitCode::FAILURE
}

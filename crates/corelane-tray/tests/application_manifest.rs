//! The application manifest in the `corelane-tray.exe` that was built. The
//! program is read, not started.

#![cfg(windows)]

use std::path::Path;

use corelane_test_support::application_manifest::{Requested, RunLevel, requested};

#[test]
#[cfg_attr(
    not(target_env = "msvc"),
    ignore = "the manifest is put in by Microsoft's linker, which this build did not use"
)]
fn the_program_carries_a_manifest_that_asks_for_administrator_rights() {
    let manifest = requested(Path::new(env!("CARGO_BIN_EXE_corelane-tray")))
        .expect("corelane-tray.exe should carry an application manifest that Windows accepts");

    assert_eq!(
        manifest,
        Requested {
            run_level: RunLevel::RequireAdministrator,
            ui_access: false,
        }
    );
}

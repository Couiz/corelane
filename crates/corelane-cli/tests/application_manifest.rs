//! The application manifest in the `corelane.exe` that was built.

#![cfg(windows)]

use std::path::Path;

use corelane_test_support::application_manifest::{Requested, RunLevel, requested};

#[test]
#[cfg_attr(
    not(target_env = "msvc"),
    ignore = "the manifest is put in by Microsoft's linker, which this build did not use"
)]
fn the_program_carries_a_manifest_that_asks_for_the_rights_of_whoever_starts_it() {
    let manifest = requested(Path::new(env!("CARGO_BIN_EXE_corelane")))
        .expect("corelane.exe should carry an application manifest that Windows accepts");

    assert_eq!(
        manifest,
        Requested {
            run_level: RunLevel::AsInvoker,
            ui_access: false,
        }
    );
}

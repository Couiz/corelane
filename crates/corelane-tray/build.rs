//! Puts the application manifest into `corelane-tray.exe`.
//!
//! The manifest is what makes Windows ask for administrator rights when the
//! program is started, rather than start it without them. Only the
//! executable gets it: a test program that carried it could not be run from
//! an ordinary terminal.

use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=corelane-tray.manifest");

    let target = |name: &str| env::var(name).unwrap_or_default();
    // The options below are those of Microsoft's linker, the only one
    // corelane is built with.
    if target("CARGO_CFG_TARGET_OS") != "windows" || target("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    let manifest = PathBuf::from(target("CARGO_MANIFEST_DIR")).join("corelane-tray.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );
    // The file says which rights are asked for; the linker must not add an
    // answer of its own.
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
}

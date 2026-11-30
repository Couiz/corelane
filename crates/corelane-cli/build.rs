//! Puts the application manifest into `corelane.exe`, and has it look for
//! what it is linked against in the Windows system folder and nowhere else.
//!
//! The program may be started with administrator rights, from the folder it
//! is installed to or from wherever it was downloaded to. A program that
//! has no manifest of its own is told which libraries to load by what lies
//! beside it, a `corelane.exe.local` or a `corelane.exe.manifest`, and
//! Windows then takes them from the program's folder ahead of the system
//! folder. With the manifest in the program, neither is looked at.
//!
//! The manifest asks for the rights of whoever starts the program, which
//! is what a program without one is started with: some commands work
//! without administrator rights, and those that need them say so.

use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=application.manifest");

    let target = |name: &str| env::var(name).unwrap_or_default();
    // The options below are those of Microsoft's linker, the only one
    // corelane is built with.
    if target("CARGO_CFG_TARGET_OS") != "windows" || target("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    let manifest = PathBuf::from(target("CARGO_MANIFEST_DIR")).join("application.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );
    // The file says which rights are asked for; the linker must not add an
    // answer of its own.
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    // A library the program is linked against that is not in the Windows
    // system folder must not be taken from the search path, where anyone
    // can put one.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
}

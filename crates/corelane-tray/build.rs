//! Puts the application manifest into `corelane-tray.exe`.
//!
//! The manifest is what makes Windows ask for administrator rights when the
//! program is started, rather than start it without them. It also keeps
//! Windows from being told which libraries to load by what lies beside the
//! program, a `corelane-tray.exe.local` or a `corelane-tray.exe.manifest`:
//! neither is looked at for a program that has a manifest of its own. Only
//! the executable gets it: a test program that carried it could not be run
//! from an ordinary terminal.

use std::env;
use std::fs;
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
    // What the program is linked against is looked for in the Windows
    // system folder and nowhere else: it runs with administrator rights
    // from a folder that holds the programs of corelane and nothing more,
    // and a library missing there must not be taken from the search path.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");

    // The demo looks like the program on every screen, and does nothing that
    // takes administrator rights.
    if env::var_os("CARGO_FEATURE_DEMO").is_some() {
        let text = fs::read_to_string(&manifest).expect("the manifest should be there");
        let plain = text.replace("requireAdministrator", "asInvoker");
        assert_ne!(
            plain, text,
            "the demo must not ask for administrator rights"
        );
        let manifest = PathBuf::from(target("OUT_DIR")).join("demo.manifest");
        fs::write(&manifest, plain).expect("the manifest should be written");
        println!("cargo:rustc-link-arg-examples=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-examples=/MANIFESTINPUT:{}",
            manifest.display()
        );
        println!("cargo:rustc-link-arg-examples=/MANIFESTUAC:NO");
    }
}

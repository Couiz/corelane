//! Has `corelane.exe` look for what it is linked against in the Windows
//! system folder and nowhere else.
//!
//! It is installed to a folder that holds its programs and nothing more,
//! and may be started with administrator rights. Left to the usual search,
//! a library it could not find there would be taken from the search path,
//! where anyone can put one.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = |name: &str| env::var(name).unwrap_or_default();
    // The option is one of the linker from Microsoft, the only one
    // corelane is built with.
    if target("CARGO_CFG_TARGET_OS") == "windows" && target("CARGO_CFG_TARGET_ENV") == "msvc" {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}

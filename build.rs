//! Embeds the application manifest in the executable.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("set by Cargo"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("set by Cargo"));
    let manifest = manifest_dir.join("res").join("launcher.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", manifest.display());

    let rc = out_dir.join("launcher.rc");
    fs::write(&rc, format!("1 24 \"{}\"\n", rc_path(&manifest)))
        .expect("write the resource script");

    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .expect("compile the resource script");
}

/// A path as a resource-script string literal body, with backslashes escaped.
fn rc_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "\\\\")
}

//! Embeds every recipe in `devices/` so a new headset is a new file, with no
//! Rust to touch.

use std::path::PathBuf;
use std::{env, fs};

fn main() {
    let devices = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("set by cargo")).join("../../devices");
    println!("cargo:rerun-if-changed={}", devices.display());

    let mut files: Vec<PathBuf> = fs::read_dir(&devices)
        .expect("devices/ sits at the workspace root")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();

    let entries: String = files
        .iter()
        .map(|path| {
            let name = path.file_name().expect("recipe has a file name").to_string_lossy();
            let absolute = path.canonicalize().expect("recipe path resolves");
            format!("    ({name:?}, include_str!({absolute:?})),\n")
        })
        .collect();
    let out = PathBuf::from(env::var("OUT_DIR").expect("set by cargo")).join("builtin_recipes.rs");
    fs::write(out, format!("pub const BUILTIN: &[(&str, &str)] = &[\n{entries}];\n")).expect("write table");
}

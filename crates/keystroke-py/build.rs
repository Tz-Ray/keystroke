//! Puts the geometry and every layout from `data/` into the extension module,
//! so that the package needs no data files of its own.

use std::fmt::Write;
use std::path::{Path, PathBuf};

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let data = root.join("../../data").canonicalize().expect("data/");
    println!("cargo:rerun-if-changed={}", data.display());

    let mut layouts: Vec<(String, PathBuf)> = std::fs::read_dir(data.join("layouts"))
        .expect("data/layouts/")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .map(|p| (p.file_stem().unwrap().to_str().unwrap().to_owned(), p))
        .filter(|(id, _)| id != "index")
        .collect();
    layouts.sort();

    let embed = |p: &Path| format!("include_str!({:?})", p.display().to_string());
    let mut out = String::new();
    let geometry = embed(&data.join("geometry.json"));
    let index = embed(&data.join("layouts/index.json"));
    writeln!(out, "pub const GEOMETRY: &str = {geometry};").unwrap();
    writeln!(out, "pub const INDEX: &str = {index};").unwrap();
    writeln!(out, "pub const LAYOUTS: &[(&str, &str)] = &[").unwrap();
    for (id, path) in &layouts {
        writeln!(out, "    ({id:?}, {}),", embed(path)).unwrap();
    }
    writeln!(out, "];").unwrap();
    let to = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("data.rs");
    std::fs::write(to, out).unwrap();
}

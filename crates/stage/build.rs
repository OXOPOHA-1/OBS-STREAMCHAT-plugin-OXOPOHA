//! Lists the files in `designs`, so that a new preset needs nothing but its file.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    let folder = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo names the folder")).join("designs");
    println!("cargo:rerun-if-changed={}", folder.display());
    let mut files: Vec<PathBuf> = fs::read_dir(&folder)
        .expect("the folder with the presets is there")
        .map(|entry| entry.expect("the folder with the presets can be read").path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    let mut list = String::from("&[\n");
    for file in &files {
        let id = file.file_stem().and_then(|s| s.to_str()).expect("the name of a preset's file is plain text");
        let path = file.to_str().expect("the way to a preset's file is plain text");
        writeln!(list, "    ({id:?}, include_str!({path:?})),").expect("text can always be added to text");
    }
    list.push_str("]\n");
    let out = env::var_os("OUT_DIR").expect("cargo names the folder for what is made here");
    fs::write(Path::new(&out).join("designs.rs"), list).expect("the list of presets can be written");
}

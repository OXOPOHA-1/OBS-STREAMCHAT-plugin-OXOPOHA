//! Appends the files to install to the built installer:
//! `pack <installer> <result> <name>=<file> ...` (used by `tools/package.ps1`).

#[path = "../src/payload.rs"]
#[allow(dead_code)]
mod payload;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [installer, result, files @ ..] = arguments.as_slice() else {
        return Err("usage: pack <installer> <result> <name>=<file> ...".into());
    };
    let mut carried = Vec::new();
    for file in files {
        let (name, path) = file.split_once('=').ok_or("a file is given as <name>=<file>")?;
        let bytes = std::fs::read(path).map_err(|error| format!("{path}: {error}"))?;
        carried.push(payload::Carried { name: name.to_owned(), bytes });
    }
    let packed = payload::pack(std::fs::read(installer)?, &carried)?;
    if payload::unpack(packed.clone()).is_none_or(|back| back.files != carried) {
        return Err("the packed installer cannot be read back".into());
    }
    std::fs::write(result, packed)?;
    Ok(())
}

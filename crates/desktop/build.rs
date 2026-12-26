//! Puts the built interface into the program, and on Windows its icon.
use std::fmt::Write;
use std::path::Path;
use std::{env, fs};

fn main() {
    let root = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..").canonicalize().unwrap();
    let dist = root.join("desktop/ui/dist");
    println!("cargo::rerun-if-changed={}", dist.display());
    let mut list = String::from("[\n");
    if dist.join("index.html").exists() {
        collect(&dist, "", &mut list);
    } else if env::var("PROFILE").unwrap() == "release" {
        panic!("the interface is not built: run `npm run build` in desktop/ui first");
    } else {
        println!("cargo::warning=the interface is not built; the window will stay empty");
    }
    list.push(']');
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("pages.rs"), list).unwrap();
    #[cfg(windows)]
    embed_resource::compile(root.join("desktop/branding/icon.rc"), embed_resource::NONE).manifest_optional().unwrap();
}

fn collect(folder: &Path, at: &str, list: &mut String) {
    let mut entries: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
    entries.sort();
    for path in entries {
        let name = format!("{at}/{}", path.file_name().unwrap().to_str().unwrap());
        if path.is_dir() {
            collect(&path, &name, list);
        } else {
            writeln!(list, "({name:?}, include_bytes!({:?}) as &[u8]),", path.to_str().unwrap()).unwrap();
        }
    }
}

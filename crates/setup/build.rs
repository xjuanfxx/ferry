//! Packs Ferry's files into the installer.
//!
//! With `FERRY_PAYLOAD=<folder>` every file in that folder goes in (that is
//! what the release build does: ferry.exe, aria2-next.exe and the licences).
//! Without it, a local build takes ferry.exe from target/release and
//! aria2-next.exe from builds/.
//!
//! Each file is deflated here and inflated by the installer, which keeps
//! Ferry-Setup.exe about half the size of the files it carries.

use std::path::{Path, PathBuf};

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    println!("cargo:rerun-if-env-changed=FERRY_PAYLOAD");

    let files: Vec<PathBuf> = match std::env::var_os("FERRY_PAYLOAD") {
        Some(dir) => {
            let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
                .expect("FERRY_PAYLOAD is not a folder")
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect();
            v.sort();
            println!("cargo:rerun-if-changed={}", Path::new(&dir).display());
            v
        }
        None => vec![root.join("target/release/ferry.exe"), root.join("builds/aria2-next.exe"), root.join("LICENSE")],
    };

    let pack = out.join("payload");
    std::fs::create_dir_all(&pack).unwrap();
    let mut list = String::from("pub const PAYLOAD: &[(&str, usize, &[u8])] = &[\n");
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let data = std::fs::read(f).unwrap_or_else(|_| {
            println!("cargo:warning=missing {}, the installer will not work", f.display());
            Vec::new()
        });
        // LICENSE has no extension; Windows users open .txt files.
        let name = if name == "LICENSE" { "LICENSE.txt".to_string() } else { name };
        let z = miniz_oxide::deflate::compress_to_vec(&data, 9);
        let zpath = pack.join(format!("{name}.z"));
        std::fs::write(&zpath, &z).unwrap();
        list.push_str(&format!("    ({name:?}, {}, include_bytes!({:?})),\n", data.len(), zpath.display().to_string()));
    }
    list.push_str("];\n");
    std::fs::write(out.join("payload.rs"), list).unwrap();

    slint_build::compile("ui/setup.slint").unwrap();

    // Same icon as Ferry (made by tools/make_icon.py).
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows") && target.contains("msvc") {
        let src = root.join("assets/ferry.res");
        println!("cargo:rerun-if-changed={}", src.display());
        println!("cargo:rerun-if-changed={}", root.join("tools/res_version.rs").display());
        let res = out.join("ferry-setup.res");
        versioned_res(&src, &res, env!("CARGO_PKG_VERSION"), "Ferry-Setup.exe", "Ferry Setup");
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}

include!("../../tools/res_version.rs");

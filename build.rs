fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        // English source strings, Spanish in lang/es/LC_MESSAGES/ferry.po
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    // Elsewhere the fonts Windows has are missing: Ferry carries its own.
    let ui = if windows { "ui/app.slint" } else { "ui/fonts.slint" };
    slint_build::compile_with_config(ui, config).unwrap();

    // The same files for the texts in the code (src/i18n.rs).
    println!("cargo:rerun-if-changed=lang");
    let lang = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("lang");
    let mut langs: Vec<_> = std::fs::read_dir(&lang)
        .unwrap()
        .flatten()
        .map(|d| (d.file_name().to_string_lossy().to_string(), d.path().join("LC_MESSAGES/ferry.po")))
        .filter(|x| x.1.is_file())
        .collect();
    langs.sort();
    let list: String = langs.iter().map(|(code, po)| format!("({code:?}, include_str!({:?})), ", po.to_string_lossy())).collect();
    std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("langs.rs"), format!("const LANGS: &[(&str, &str)] = &[{list}];")).unwrap();

    // App icon for Explorer and the taskbar: assets/ferry.res is made by
    // tools/make_icon.py, and the MSVC linker takes .res files directly.
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows") && target.contains("msvc") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rerun-if-changed=assets/ferry.res");
        println!("cargo:rerun-if-changed=tools/res_version.rs");
        let res = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("ferry.res");
        versioned_res(&std::path::Path::new(&dir).join("assets/ferry.res"), &res, env!("CARGO_PKG_VERSION"), "ferry.exe", "Ferry");
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}

include!("tools/res_version.rs");

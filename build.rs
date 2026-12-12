fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        // English source strings, Spanish in lang/es/LC_MESSAGES/ferry.po
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).unwrap();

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

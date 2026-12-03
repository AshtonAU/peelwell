//! Compresses the bundled label typefaces (`assets/fonts/label`) into the build folder, so each
//! program carries them at about half their size. `src/fonts.rs` restores the exact original
//! bytes the first time a face is used.
//!
//! Also compiles the interface's message catalogues (`i18n/<locale>.json`, listed in
//! `i18n/locales.json`) into the build folder; `src/i18n/mod.rs` includes them, so a key the
//! code names but English lacks fails the build.

use std::{env, fs, path::Path};

fn main() {
    println!(
        "cargo::rustc-env=PEELWELL_BUILD_SCRIPT={}",
        env::current_exe()
            .expect("path to the running build script")
            .display()
    );
    let source = Path::new("assets/fonts/label");
    println!("cargo::rerun-if-changed={}", source.display());
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR is set by cargo");
    rune_i18n::codegen::generate(Path::new("i18n"), Path::new(&out_dir))
        .unwrap_or_else(|e| panic!("compile the message catalogues in i18n/: {e}"));
    let out = Path::new(&out_dir).join("fonts");
    fs::create_dir_all(&out).expect("create the compressed font folder");
    let mut names: Vec<_> = fs::read_dir(source)
        .expect("read assets/fonts/label")
        .map(|entry| entry.expect("read a font entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "ttf"))
        .collect();
    names.sort();
    for path in names {
        println!("cargo::rerun-if-changed={}", path.display());
        let bytes = fs::read(&path).expect("read a bundled font");
        let packed = miniz_oxide::deflate::compress_to_vec(&bytes, 9);
        let name = path.file_name().expect("font file name").to_string_lossy();
        fs::write(out.join(format!("{name}.deflate")), packed).expect("write a compressed font");
    }
}

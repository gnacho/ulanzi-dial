//! Compiles `po/*.po` so `cargo run` is translated without installing anything.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=po");
    let locale_dir = Path::new(&std::env::var("OUT_DIR").unwrap()).join("locale");
    println!("cargo:rustc-env=BUILD_LOCALE_DIR={}", locale_dir.display());

    for entry in std::fs::read_dir("po").unwrap() {
        let po = entry.unwrap().path();
        if po.extension().is_none_or(|ext| ext != "po") {
            continue;
        }
        let messages = locale_dir.join(po.file_stem().unwrap()).join("LC_MESSAGES");
        std::fs::create_dir_all(&messages).unwrap();
        let status = Command::new("msgfmt")
            .arg("--check")
            .arg("-o")
            .arg(messages.join("ulanzi-dial.mo"))
            .arg(&po)
            .status();
        match status {
            Ok(status) if status.success() => {}
            Ok(_) => panic!("msgfmt rejected {}", po.display()),
            Err(e) => println!("cargo:warning=msgfmt not available ({e}): English only"),
        }
    }
}

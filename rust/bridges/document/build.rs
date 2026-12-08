use std::env;
use std::path::{Path, PathBuf};

fn main() {
    cxx_build::bridge("src/lib.rs")
        .file("src/document_lines.cc")
        .include("include")
        .include("../../../src/core/include")
        .std("c++23")
        .compile("hikari-document-bridge");
    println!("cargo:rerun-if-changed=src/lib.rs");
    println!("cargo:rerun-if-changed=src/document_lines.cc");
    println!("cargo:rerun-if-changed=include/hikari/rust/document_lines.h");
    println!("cargo:rerun-if-changed=../../../src/core/include/hikari/core/line_record.h");
    println!("cargo:rerun-if-env-changed=HIKARI_RUST_INCLUDE_DIR");
    if let Some(include_dir) = env::var_os("HIKARI_RUST_INCLUDE_DIR") {
        let generated = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"))
            .join("cxxbridge/include");
        copy_tree(&generated, Path::new(&include_dir));
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("the include folder can be made");
    for entry in std::fs::read_dir(from).expect("cxx-build wrote its headers") {
        let entry = entry.expect("the generated folder is readable");
        let target = to.join(entry.file_name());
        if std::fs::metadata(entry.path())
            .expect("the header is readable")
            .is_dir()
        {
            copy_tree(&entry.path(), &target);
        } else if target.extension().is_some_and(|extension| extension == "h")
            && std::fs::read(entry.path()).ok() != std::fs::read(&target).ok()
        {
            std::fs::copy(entry.path(), &target).expect("the header can be copied");
        }
    }
}

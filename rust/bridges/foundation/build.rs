use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    cxx_build::bridge("src/lib.rs")
        .std("c++20")
        .compile("hikari-foundation-bridge");
    println!("cargo:rerun-if-changed=src/lib.rs");
    println!("cargo:rerun-if-env-changed=HIKARI_RUST_INCLUDE_DIR");
    println!("cargo:rustc-env=HIKARI_RUSTC_RELEASE={}", rustc_release());
    if let Some(include_dir) = env::var_os("HIKARI_RUST_INCLUDE_DIR") {
        let generated = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"))
            .join("cxxbridge/include");
        copy_tree(&generated, Path::new(&include_dir));
    }
}

fn rustc_release() -> String {
    let rustc = env::var_os("RUSTC").expect("cargo sets RUSTC");
    let output = Command::new(rustc)
        .arg("--version")
        .output()
        .expect("rustc --version runs");
    let version = String::from_utf8(output.stdout).expect("rustc prints UTF-8");
    version
        .split_whitespace()
        .nth(1)
        .expect("rustc prints its release")
        .to_owned()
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

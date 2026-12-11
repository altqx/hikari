use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=c/AutomationLPeg.c");
    println!("cargo:rerun-if-changed=c/AutomationLPeg.h");
    println!("cargo:rerun-if-changed=c/stdio_guard.c");

    let luabins_dir = PathBuf::from("../../Thirdparty/luabins/src");
    let luabins_sources = [
        "fwrite.c",
        "load.c",
        "luabins.c",
        "luainternals.c",
        "save.c",
        "savebuffer.c",
        "write.c",
    ];
    for file in &luabins_sources {
        println!(
            "cargo:rerun-if-changed={}",
            luabins_dir.join(file).display()
        );
    }

    if std::env::var_os("CARGO_FEATURE_VCPKG").is_none() {
        return;
    }

    let prefix = hikari_vcpkg_build::VcpkgPrefix::discover()
        .unwrap_or_else(|e| panic!("hikari-luajit vcpkg discovery failed:\n{e}"));
    let luajit = prefix
        .probe_pkg_config(&["luajit"])
        .unwrap_or_else(|e| panic!("hikari-luajit pkg-config probe failed:\n{e}"));

    let mut build = cc::Build::new();
    build
        .file("c/AutomationLPeg.c")
        .file("c/stdio_guard.c")
        .include("c")
        .include(&luabins_dir)
        .warnings(false);
    for file in &luabins_sources {
        build.file(luabins_dir.join(file));
    }
    for dir in &luajit.include_dirs {
        build.include(dir);
    }
    for (key, value) in &luajit.defines {
        build.define(key, value.as_deref());
    }
    build.compile("hikari_lua_legacy_native");

    prefix.emit_probe(&luajit);
}

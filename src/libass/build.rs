fn main() {
    println!("cargo:rerun-if-changed=libass_shim.c");

    if std::env::var_os("CARGO_FEATURE_VCPKG").is_none() {
        return;
    }

    let prefix = hikari_vcpkg_build::VcpkgPrefix::discover()
        .unwrap_or_else(|e| panic!("hikari-libass vcpkg discovery failed:\n{e}"));
    let libass = prefix
        .probe_pkg_config(&["libass"])
        .unwrap_or_else(|e| panic!("hikari-libass pkg-config probe failed:\n{e}"));

    let mut build = cc::Build::new();
    build
        .file("libass_shim.c")
        .std("c11")
        .include(prefix.include_dir())
        .warnings(true);
    for dir in &libass.include_dirs {
        build.include(dir);
    }
    for (key, value) in &libass.defines {
        build.define(key, value.as_deref());
    }
    build.compile("hikari_libass_shim");

    prefix.emit_probe(&libass);
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // libass's DirectWrite provider calls GetDC/ReleaseDC from user32, which libass.pc omits.
        println!("cargo:rustc-link-lib=user32");
    }
    prefix.link_cpp_stdlib();
}

fn main() {
    println!("cargo:rerun-if-changed=font_sys_shim.c");

    if std::env::var_os("CARGO_FEATURE_VCPKG").is_none() {
        return;
    }

    let prefix = hikari_vcpkg_build::VcpkgPrefix::discover()
        .unwrap_or_else(|e| panic!("hikari-font-sys vcpkg discovery failed:\n{e}"));
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let packages: &[&str] = if target_os == "windows" {
        &["libass", "harfbuzz-subset"]
    } else {
        &["libass", "fontconfig", "harfbuzz-subset"]
    };
    let probe = prefix
        .probe_pkg_config(packages)
        .unwrap_or_else(|e| panic!("hikari-font-sys pkg-config probe failed:\n{e}"));

    let mut build = cc::Build::new();
    build
        .file("font_sys_shim.c")
        .std("c11")
        .include(prefix.include_dir())
        .warnings(true);
    for dir in &probe.include_dirs {
        build.include(dir);
    }
    for (key, value) in &probe.defines {
        build.define(key, value.as_deref());
    }
    build.compile("hikari_font_sys_shim");

    prefix.emit_probe(&probe);
    if target_os == "windows" {
        // libass's DirectWrite provider calls GetDC/ReleaseDC from user32, which libass.pc omits.
        println!("cargo:rustc-link-lib=user32");
        println!("cargo:rustc-link-lib=dwrite");
    }
    prefix.link_cpp_stdlib();
}

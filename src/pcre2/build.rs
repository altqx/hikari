fn main() {
    println!("cargo:rerun-if-changed=pcre2_c.c");
    println!("cargo:rerun-if-changed=pcre2_c.h");

    if std::env::var_os("CARGO_FEATURE_VCPKG").is_none() {
        return;
    }

    let prefix = hikari_vcpkg_build::VcpkgPrefix::discover()
        .unwrap_or_else(|e| panic!("hikari-pcre2 vcpkg discovery failed:\n{e}"));
    let pcre2 = prefix
        .probe_pkg_config(&["libpcre2-8"])
        .unwrap_or_else(|e| panic!("hikari-pcre2 libpcre2-8 pkg-config probe failed:\n{e}"));

    let mut build = cc::Build::new();
    build
        .file("pcre2_c.c")
        .std("c11")
        .define("PCRE2_STATIC", None)
        .include(prefix.include_dir())
        .warnings(true);
    for dir in &pcre2.include_dirs {
        build.include(dir);
    }
    for (key, value) in &pcre2.defines {
        build.define(key, value.as_deref());
    }
    build.compile("hikari_pcre2_c");

    prefix.emit_probe(&pcre2);
}

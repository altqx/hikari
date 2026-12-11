fn main() {
    println!("cargo:rerun-if-changed=mecab_c.c");
    println!("cargo:rerun-if-changed=mecab_c.h");

    if std::env::var_os("CARGO_FEATURE_VCPKG").is_none() {
        return;
    }

    let prefix = hikari_vcpkg_build::VcpkgPrefix::discover()
        .unwrap_or_else(|e| panic!("hikari-mecab vcpkg discovery failed:\n{e}"));

    let mut build = cc::Build::new();
    build
        .file("mecab_c.c")
        .std("c11")
        .define("MECAB_STATIC", None)
        .include(prefix.include_dir())
        .warnings(true);
    build.compile("hikari_mecab_c");

    prefix
        .link_static_lib("mecab")
        .unwrap_or_else(|e| panic!("hikari-mecab static library missing:\n{e}"));
    prefix.link_cpp_stdlib();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=advapi32");
    }

    let unidic_dir = prefix.prefix().join("share/hikari-unidic-lite/dicdir");
    println!("cargo:rustc-env=HIKARI_UNIDIC_DIR={}", unidic_dir.display());
}

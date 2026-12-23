fn main() {
    println!("cargo:rerun-if-changed=media_c.c");
    println!("cargo:rerun-if-changed=media_c.h");
    println!("cargo:rerun-if-changed=playback_c.c");
    println!("cargo:rerun-if-changed=playback_c.h");

    if std::env::var_os("CARGO_FEATURE_VCPKG").is_none() {
        return;
    }

    let prefix = hikari_vcpkg_build::VcpkgPrefix::discover()
        .unwrap_or_else(|e| panic!("hikari-ffms2 vcpkg discovery failed:\n{e}"));
    let ffmpeg = prefix
        .probe_pkg_config(&[
            "libavformat",
            "libavcodec",
            "libswresample",
            "libswscale",
            "libavutil",
        ])
        .unwrap_or_else(|e| panic!("hikari-ffms2 FFmpeg pkg-config probe failed:\n{e}"));

    let mut build = cc::Build::new();
    build
        .file("media_c.c")
        .file("playback_c.c")
        .std("c11")
        .define("FFMS_STATIC", None)
        .include(prefix.include_dir())
        .warnings(true);
    if !prefix.is_msvc() {
        build.define("_POSIX_C_SOURCE", "200809L");
    }
    for dir in &ffmpeg.include_dirs {
        build.include(dir);
    }
    for (key, value) in &ffmpeg.defines {
        build.define(key, value.as_deref());
    }
    build.compile("hikari_media_c");

    prefix
        .link_static_lib("hikari-ffms2")
        .unwrap_or_else(|e| panic!("hikari-ffms2 static library missing:\n{e}"));
    prefix.emit_probe(&ffmpeg);
    prefix.link_cpp_stdlib();
}

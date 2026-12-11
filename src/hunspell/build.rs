fn main() {
    if std::env::var_os("CARGO_FEATURE_VCPKG").is_none() {
        return;
    }

    let prefix = hikari_vcpkg_build::VcpkgPrefix::discover()
        .unwrap_or_else(|e| panic!("hikari-hunspell vcpkg discovery failed:\n{e}"));

    if let Ok(probe) = prefix.probe_pkg_config(&["hunspell"]) {
        prefix.emit_probe(&probe);
    } else {
        let linked = ["hunspell-1.7", "libhunspell", "hunspell"]
            .into_iter()
            .any(|name| prefix.link_static_lib(name).is_ok());
        assert!(
            linked,
            "hikari-hunspell could not locate hunspell via pkg-config or static archive in {}",
            prefix.lib_dir().display()
        );
    }

    prefix.link_cpp_stdlib();
}

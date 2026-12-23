use std::path::{Path, PathBuf};

const SOURCES: &str = "../../ports/hikari-cmath";

fn main() {
    println!("cargo:rerun-if-changed={SOURCES}");
    if std::env::var_os("CARGO_FEATURE_VCPKG").is_some() {
        let prefix = hikari_vcpkg_build::VcpkgPrefix::discover()
            .unwrap_or_else(|e| panic!("hikari-cmath-sys vcpkg discovery failed:\n{e}"));
        let probe = prefix
            .probe_pkg_config(&["hikari-cmath"])
            .unwrap_or_else(|e| panic!("hikari-cmath-sys pkg-config probe failed:\n{e}"));
        prefix.emit_probe(&probe);
        return;
    }

    let sources = Path::new(SOURCES);
    let functions = functions(&sources.join("core-math"));
    let x86 = std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64");
    let mut fma = variant(sources, "fma");
    if x86 {
        fma.flag("-mfma");
        variant(sources, "base")
            .files(&functions)
            .compile("hikari-cmath-base");
        exact(sources)
            .files([sources.join("musl/fma.c"), sources.join("roundeven.c")])
            .compile("hikari-cmath-soft");
    }
    fma.files(&functions).compile("hikari-cmath-fma");
    exact(sources)
        .file(sources.join("dispatch.c"))
        .compile("hikari-cmath-dispatch");
}

fn functions(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .expect("CORE-MATH sources")
        .filter_map(|entry| {
            let folder = entry.expect("CORE-MATH folder").path();
            let file = folder.join(folder.file_name()?).with_extension("c");
            file.is_file().then_some(file)
        })
        .collect();
    files.sort();
    files
}

fn exact(sources: &Path) -> cc::Build {
    let mut build = cc::Build::new();
    build.include(sources).opt_level(2).warnings(false);
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if msvc {
        build.compiler(clang_cl());
    }
    for flag in ["-ffp-contract=off", "-fno-math-errno", "-fno-fast-math"] {
        build.flag(if msvc {
            format!("/clang:{flag}")
        } else {
            flag.to_owned()
        });
    }
    build
}

fn clang_cl() -> PathBuf {
    [
        ("VCINSTALLDIR", "Tools/Llvm/x64/bin"),
        ("ProgramFiles", "LLVM/bin"),
    ]
    .into_iter()
    .filter_map(|(var, folder)| Some(PathBuf::from(std::env::var_os(var)?).join(folder)))
    .map(|folder| folder.join("clang-cl.exe"))
    .find(|program| program.is_file())
    .unwrap_or_else(|| "clang-cl".into())
}

fn variant(sources: &Path, name: &str) -> cc::Build {
    let mut build = exact(sources);
    let header = sources.join("variant.h");
    build.define("HK_VARIANT", name);
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        build.flag(format!("/FI{}", header.display()));
    } else {
        build.flag("-include").flag(header);
    }
    build
}

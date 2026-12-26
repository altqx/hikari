use std::path::{Path, PathBuf};

const SOURCES: &str = "../../ports/hikari-cmath";

fn main() {
    println!("cargo:rerun-if-changed={SOURCES}");
    if std::env::var_os("CARGO_FEATURE_VCPKG").is_some() {
        let prefix = hikari_vcpkg_build::VcpkgPrefix::discover()
            .unwrap_or_else(|e| panic!("hikari-cmath-sys vcpkg discovery failed:\n{e}"));
        link_alone(&prefix);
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

/// Links the library from a folder of its own. In the vcpkg one the linker would also find a static FreeType for
/// gpui's `-lfreetype`, without the libraries it needs.
fn link_alone(prefix: &hikari_vcpkg_build::VcpkgPrefix) {
    let name = prefix.static_lib_filename("hikari-cmath");
    let library = prefix.lib_dir().join(&name);
    let folder = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    std::fs::copy(&library, folder.join(&name))
        .unwrap_or_else(|e| panic!("{} can't be copied: {e}", library.display()));
    println!("cargo:rerun-if-changed={}", library.display());
    println!("cargo:rustc-link-search=native={}", folder.display());
    println!("cargo:rustc-link-lib=static=hikari-cmath");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        println!("cargo:rustc-link-lib=m");
    }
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
    let arm64_host = std::env::var("PROCESSOR_ARCHITECTURE")
        .is_ok_and(|v| v.eq_ignore_ascii_case("arm64"))
        || std::env::var("PROCESSOR_ARCHITEW6432").is_ok_and(|v| v.eq_ignore_ascii_case("arm64"));
    let mut candidates = Vec::new();
    if arm64_host {
        candidates.push(("VCINSTALLDIR", "Tools/Llvm/ARM64/bin"));
    }
    candidates.extend([
        ("VCINSTALLDIR", "Tools/Llvm/x64/bin"),
        ("VCINSTALLDIR", "Tools/Llvm/bin"),
        ("ProgramFiles", "LLVM/bin"),
    ]);
    candidates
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

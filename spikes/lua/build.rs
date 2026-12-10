use std::env;
use std::path::PathBuf;

fn find_luajit_src_include() -> Option<PathBuf> {
    let cargo_home = env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| {
        env::var_os("HOME")
            .or_else(|| env::var_os("USERPROFILE"))
            .map(|h| PathBuf::from(h).join(".cargo"))
    })?;
    let reg_src = cargo_home.join("registry").join("src");
    for index_dir in std::fs::read_dir(reg_src).ok()?.flatten() {
        for crate_dir in std::fs::read_dir(index_dir.path()).ok()?.flatten() {
            if crate_dir
                .file_name()
                .to_string_lossy()
                .starts_with("luajit-src-")
            {
                let cand = crate_dir.path().join("luajit2").join("src");
                if cand.join("lua.h").exists() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

fn find_lua_include() -> Option<PathBuf> {
    if let Ok(inc) = env::var("LUA_INC") {
        let p = PathBuf::from(inc);
        if p.join("lua.h").exists() {
            return Some(p);
        }
    }
    if cfg!(feature = "vendored")
        && let Some(p) = find_luajit_src_include()
    {
        return Some(p);
    }
    if let Ok(lib) = pkg_config::Config::new()
        .cargo_metadata(false)
        .probe("luajit")
    {
        for dir in lib.include_paths {
            if dir.join("lua.h").exists() {
                return Some(dir);
            }
        }
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR").ok()?);
    let build_root = out_dir.parent()?.parent()?;
    if let Ok(entries) = std::fs::read_dir(build_root) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("mlua-sys-") {
                for rel in [
                    "out/include",
                    "out/luajit-build/include/luajit-2.1",
                    "out/luajit-build/include",
                    "out/luajit-build/src",
                ] {
                    let cand = entry.path().join(rel);
                    if cand.join("lua.h").exists() {
                        return Some(cand);
                    }
                }
            }
        }
    }
    find_luajit_src_include()
}

fn main() {
    println!("cargo:rerun-if-changed=c/trampoline.c");
    println!("cargo:rerun-if-env-changed=LUA_INC");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");

    cc::Build::new()
        .file("c/trampoline.c")
        .warnings(true)
        .compile("hikari_lua_trampoline");

    if let Some(lua_inc) = find_lua_include() {
        let repo_root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("..")
            .join("..");
        let lpeg = repo_root.join("src/helpers/lua/AutomationLPeg.c");
        let luabins = repo_root.join("Thirdparty/luabins/src");
        if lpeg.exists() && luabins.exists() {
            println!("cargo:rerun-if-changed={}", lpeg.display());
            let mut build = cc::Build::new();
            build
                .include(&lua_inc)
                .file(&lpeg)
                .file(luabins.join("fwrite.c"))
                .file(luabins.join("load.c"))
                .file(luabins.join("luabins.c"))
                .file(luabins.join("luainternals.c"))
                .file(luabins.join("save.c"))
                .file(luabins.join("savebuffer.c"))
                .file(luabins.join("write.c"))
                .warnings(false);
            build.compile("hikari_lua_cmodules");
            println!("cargo:rustc-cfg=has_lua_cmodules");
        }
    }
    println!("cargo::rustc-check-cfg=cfg(has_lua_cmodules)");
}

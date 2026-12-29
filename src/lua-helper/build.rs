#![forbid(unsafe_code)]

use hikari_vcpkg_build::{LinkLib, PkgConfigProbe, VcpkgPrefix};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

struct SharedLibSpec<'a> {
    name: &'a str,
    rel_dir: &'a str,
    c_sources: &'a [&'a str],
    cpp_sources: &'a [&'a str],
    watch_headers: &'a [&'a str],
    defines: Vec<(String, Option<String>)>,
    include_dirs: Vec<PathBuf>,
    link_search: Vec<PathBuf>,
    libs: Vec<LinkLib>,
    hide_visibility_unix: bool,
    link_with_cpp: bool,
}

fn find_repo_root(manifest_dir: &Path) -> PathBuf {
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("src/lua-helper should sit two levels below repo root")
        .to_path_buf()
}

fn target_profile_dir(out_dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(out_dir);
    while let Some(dir) = cur {
        if dir.file_name().and_then(|n| n.to_str()) == Some("build") {
            return dir.parent().map(Path::to_path_buf);
        }
        cur = dir.parent();
    }
    None
}

fn shared_lib_filename(name: &str, is_windows: bool) -> String {
    if is_windows {
        format!("{name}.dll")
    } else {
        format!("lib{name}.so")
    }
}

fn mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn needs_rebuild(output: &Path, inputs: &[PathBuf]) -> bool {
    let Some(out_time) = mtime(output) else {
        return true;
    };
    inputs
        .iter()
        .any(|input| mtime(input).is_none_or(|t| t > out_time))
}

fn run_tool(mut cmd: Command, label: &str) {
    let output = cmd
        .output()
        .unwrap_or_else(|e| panic!("failed to spawn {label}: {e}"));
    if !output.status.success() {
        panic!(
            "{label} failed ({}):\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn compile_msvc(
    tool: &cc::Tool,
    src: &Path,
    obj: &Path,
    is_cpp: bool,
    include_dirs: &[PathBuf],
    defines: &[(String, Option<String>)],
) {
    let mut cmd = tool.to_command();
    cmd.arg("/nologo")
        .arg("/c")
        .arg("/O2")
        .arg("/MD")
        .arg("/DNDEBUG");
    if is_cpp {
        cmd.arg("/EHsc").arg("/std:c++17");
    } else {
        cmd.arg("/TC");
    }
    for dir in include_dirs {
        cmd.arg(format!("/I{}", dir.display()));
    }
    for (k, v) in defines {
        match v {
            Some(val) => cmd.arg(format!("/D{k}={val}")),
            None => cmd.arg(format!("/D{k}")),
        };
    }
    cmd.arg(format!("/Fo{}", obj.display())).arg(src);
    run_tool(cmd, &format!("cl.exe compile {}", src.display()));
}

fn compile_unix(
    tool: &cc::Tool,
    src: &Path,
    obj: &Path,
    is_cpp: bool,
    hide_visibility: bool,
    include_dirs: &[PathBuf],
    defines: &[(String, Option<String>)],
) {
    let mut cmd = tool.to_command();
    cmd.arg("-c").arg("-O2").arg("-fPIC").arg("-DNDEBUG");
    if is_cpp {
        cmd.arg("-std=c++17");
        if hide_visibility {
            cmd.arg("-fvisibility=hidden");
        }
    } else {
        cmd.arg("-std=c99");
    }
    for dir in include_dirs {
        cmd.arg("-I").arg(dir);
    }
    for (k, v) in defines {
        match v {
            Some(val) => cmd.arg(format!("-D{k}={val}")),
            None => cmd.arg(format!("-D{k}")),
        };
    }
    cmd.arg("-o").arg(obj).arg(src);
    run_tool(cmd, &format!("compile {}", src.display()));
}

fn build_shared_lib(
    spec: &SharedLibSpec<'_>,
    repo_root: &Path,
    out_dir: &Path,
    native_root: &Path,
    prefix: &VcpkgPrefix,
    c_tool: &cc::Tool,
    cpp_tool: &cc::Tool,
) -> PathBuf {
    let is_windows = prefix.is_msvc();
    let dst_dir = native_root.join(spec.rel_dir);
    fs::create_dir_all(&dst_dir).expect("create automation-native subdir");
    let output_path = dst_dir.join(shared_lib_filename(spec.name, is_windows));

    let mut inputs = vec![repo_root.join("src/lua-helper/build.rs")];
    for rel in spec
        .c_sources
        .iter()
        .chain(spec.cpp_sources.iter())
        .chain(spec.watch_headers.iter())
    {
        let p = repo_root.join(rel);
        println!("cargo:rerun-if-changed={}", p.display());
        inputs.push(p);
    }
    if !needs_rebuild(&output_path, &inputs) {
        return output_path;
    }

    let obj_dir = out_dir.join("native-obj").join(spec.name);
    fs::create_dir_all(&obj_dir).expect("create native-obj dir");
    let obj_ext = if is_windows { "obj" } else { "o" };
    let mut objects = Vec::new();

    for (idx, rel) in spec.c_sources.iter().enumerate() {
        let src = repo_root.join(rel);
        let obj = obj_dir.join(format!("c_{idx}.{obj_ext}"));
        if is_windows {
            compile_msvc(c_tool, &src, &obj, false, &spec.include_dirs, &spec.defines);
        } else {
            compile_unix(
                c_tool,
                &src,
                &obj,
                false,
                false,
                &spec.include_dirs,
                &spec.defines,
            );
        }
        objects.push(obj);
    }

    for (idx, rel) in spec.cpp_sources.iter().enumerate() {
        let src = repo_root.join(rel);
        let obj = obj_dir.join(format!("cpp_{idx}.{obj_ext}"));
        if is_windows {
            compile_msvc(
                cpp_tool,
                &src,
                &obj,
                true,
                &spec.include_dirs,
                &spec.defines,
            );
        } else {
            compile_unix(
                cpp_tool,
                &src,
                &obj,
                true,
                spec.hide_visibility_unix,
                &spec.include_dirs,
                &spec.defines,
            );
        }
        objects.push(obj);
    }

    if is_windows {
        let mut cmd = cpp_tool.to_command();
        cmd.arg("/nologo")
            .arg("/LD")
            .arg("/MD")
            .arg(format!("/Fe:{}", output_path.display()));
        for obj in &objects {
            cmd.arg(obj);
        }
        cmd.arg("/link")
            .arg(format!(
                "/IMPLIB:{}",
                obj_dir.join(format!("{}.lib", spec.name)).display()
            ))
            .arg(format!(
                "/PDB:{}",
                obj_dir.join(format!("{}.pdb", spec.name)).display()
            ));
        for dir in &spec.link_search {
            cmd.arg(format!("/LIBPATH:{}", dir.display()));
        }
        for lib in &spec.libs {
            match lib {
                LinkLib::Static(n) | LinkLib::System(n) => {
                    if n.ends_with(".lib") {
                        cmd.arg(n);
                    } else {
                        cmd.arg(format!("{n}.lib"));
                    }
                }
                LinkLib::Framework(_) => {}
            }
        }
        run_tool(cmd, &format!("cl.exe link {}", spec.name));
    } else {
        let linker = if spec.link_with_cpp { cpp_tool } else { c_tool };
        let mut cmd = linker.to_command();
        cmd.arg("-shared")
            .arg("-fPIC")
            .arg("-o")
            .arg(&output_path)
            .arg("-Wl,--exclude-libs,ALL");
        for obj in &objects {
            cmd.arg(obj);
        }
        for dir in &spec.link_search {
            cmd.arg("-L").arg(dir);
        }
        for lib in &spec.libs {
            match lib {
                LinkLib::Static(n) => {
                    let archive = prefix.lib_dir().join(format!("lib{n}.a"));
                    if archive.is_file() {
                        cmd.arg(archive);
                    } else {
                        cmd.arg(format!("-l{n}"));
                    }
                }
                LinkLib::System(n) => {
                    cmd.arg(format!("-l{n}"));
                }
                LinkLib::Framework(_) => {}
            }
        }
        run_tool(cmd, &format!("link {}", spec.name));
    }

    output_path
}

fn push_probe(
    include_dirs: &mut Vec<PathBuf>,
    defines: &mut Vec<(String, Option<String>)>,
    link_search: &mut Vec<PathBuf>,
    libs: &mut Vec<LinkLib>,
    probe: &PkgConfigProbe,
    prefix: &VcpkgPrefix,
) {
    include_dirs.push(prefix.include_dir());
    for dir in &probe.include_dirs {
        if !include_dirs.contains(dir) {
            include_dirs.push(dir.clone());
        }
    }
    for def in &probe.defines {
        if !defines.contains(def) {
            defines.push(def.clone());
        }
    }
    link_search.push(prefix.lib_dir());
    for dir in &probe.link_search {
        if !link_search.contains(dir) {
            link_search.push(dir.clone());
        }
    }
    libs.extend(probe.libs.iter().cloned());
}

fn stage_to_profile_dir(built: &Path, native_root: &Path, profile_dir: &Path) {
    let Ok(rel) = built.strip_prefix(native_root) else {
        return;
    };
    let dst = profile_dir.join("automation-native").join(rel);
    if let Some(parent) = dst.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::copy(built, &dst);
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var_os("CARGO_FEATURE_VCPKG").is_none() {
        return;
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let repo_root = find_repo_root(&manifest_dir);
    let prefix = VcpkgPrefix::discover()
        .unwrap_or_else(|e| panic!("hikari-lua-helper vcpkg discovery failed:\n{e}"));

    let c_tool = cc::Build::new()
        .cpp(false)
        .try_get_compiler()
        .expect("C compiler for vendored automation modules");
    let cpp_tool = cc::Build::new()
        .cpp(true)
        .try_get_compiler()
        .expect("C++ compiler for vendored automation modules");

    let native_root = out_dir.join("automation-native");
    fs::create_dir_all(&native_root).expect("create automation-native");

    let mut built_files = Vec::new();

    let bad_mutex = SharedLibSpec {
        name: "BadMutex",
        rel_dir: "BM/BadMutex",
        c_sources: &[],
        cpp_sources: &[
            "Thirdparty/DependencyControl/bad-mutex/BadMutex.cpp",
            "Thirdparty/DependencyControl/bad-mutex/BadMutexC.cpp",
        ],
        watch_headers: &[
            "Thirdparty/DependencyControl/bad-mutex/BadMutex.hpp",
            "Thirdparty/DependencyControl/bad-mutex/BadMutexC.h",
        ],
        defines: Vec::new(),
        include_dirs: Vec::new(),
        link_search: Vec::new(),
        libs: if prefix.is_msvc() {
            Vec::new()
        } else {
            vec![LinkLib::System("pthread".to_owned())]
        },
        hide_visibility_unix: false,
        link_with_cpp: true,
    };
    built_files.push(build_shared_lib(
        &bad_mutex,
        &repo_root,
        &out_dir,
        &native_root,
        &prefix,
        &c_tool,
        &cpp_tool,
    ));

    let precise_timer = SharedLibSpec {
        name: "PreciseTimer",
        rel_dir: "PT/PreciseTimer",
        c_sources: &[],
        cpp_sources: &[
            "Thirdparty/DependencyControl/precise-timer/PreciseTimer.cpp",
            "Thirdparty/DependencyControl/precise-timer/PreciseTimerC.cpp",
        ],
        watch_headers: &[
            "Thirdparty/DependencyControl/precise-timer/PreciseTimer.hpp",
            "Thirdparty/DependencyControl/precise-timer/PreciseTimerC.h",
        ],
        defines: Vec::new(),
        include_dirs: Vec::new(),
        link_search: Vec::new(),
        libs: Vec::new(),
        hide_visibility_unix: false,
        link_with_cpp: true,
    };
    built_files.push(build_shared_lib(
        &precise_timer,
        &repo_root,
        &out_dir,
        &native_root,
        &prefix,
        &c_tool,
        &cpp_tool,
    ));

    let curl_probe = prefix
        .probe_pkg_config(&["libcurl"])
        .unwrap_or_else(|e| panic!("hikari-lua-helper libcurl pkg-config probe failed:\n{e}"));
    let mut dm_inc = Vec::new();
    let mut dm_defs = vec![
        (
            "SHA1_Transform".to_owned(),
            Some("hikari_dm_SHA1_Transform".to_owned()),
        ),
        (
            "SHA1_Init".to_owned(),
            Some("hikari_dm_SHA1_Init".to_owned()),
        ),
        (
            "SHA1_Update".to_owned(),
            Some("hikari_dm_SHA1_Update".to_owned()),
        ),
        (
            "SHA1_Final".to_owned(),
            Some("hikari_dm_SHA1_Final".to_owned()),
        ),
    ];
    let mut dm_search = Vec::new();
    let mut dm_libs = Vec::new();
    push_probe(
        &mut dm_inc,
        &mut dm_defs,
        &mut dm_search,
        &mut dm_libs,
        &curl_probe,
        &prefix,
    );
    if prefix.is_msvc() {
        dm_libs.push(LinkLib::System("wininet".to_owned()));
    } else {
        dm_libs.push(LinkLib::System("pthread".to_owned()));
    }
    let download_manager = SharedLibSpec {
        name: "DownloadManager",
        rel_dir: "DM/DownloadManager",
        c_sources: &["Thirdparty/DependencyControl/threaded-libcurl/sha1.c"],
        cpp_sources: &[
            "Thirdparty/DependencyControl/threaded-libcurl/Downloader.cpp",
            "Thirdparty/DependencyControl/threaded-libcurl/DownloadManager.cpp",
            "Thirdparty/DependencyControl/threaded-libcurl/DownloadManagerC.cpp",
        ],
        watch_headers: &[
            "Thirdparty/DependencyControl/threaded-libcurl/DebugLog.h",
            "Thirdparty/DependencyControl/threaded-libcurl/Downloader.hpp",
            "Thirdparty/DependencyControl/threaded-libcurl/DownloadManager.hpp",
            "Thirdparty/DependencyControl/threaded-libcurl/DownloadManagerC.h",
            "Thirdparty/DependencyControl/threaded-libcurl/sha1.h",
        ],
        defines: dm_defs,
        include_dirs: dm_inc,
        link_search: dm_search,
        libs: dm_libs,
        hide_visibility_unix: false,
        link_with_cpp: true,
    };
    built_files.push(build_shared_lib(
        &download_manager,
        &repo_root,
        &out_dir,
        &native_root,
        &prefix,
        &c_tool,
        &cpp_tool,
    ));

    let clipper2 = SharedLibSpec {
        name: "clipper2",
        rel_dir: "clipper2/clipper2",
        c_sources: &[],
        cpp_sources: &["Thirdparty/ILL-clipper2/clipper.wrap.cpp"],
        watch_headers: &["Thirdparty/ILL-clipper2/clipper.wrap.h"],
        defines: Vec::new(),
        include_dirs: vec![prefix.include_dir()],
        link_search: vec![prefix.lib_dir()],
        libs: vec![LinkLib::Static("Clipper2".to_owned())],
        hide_visibility_unix: true,
        link_with_cpp: true,
    };
    built_files.push(build_shared_lib(
        &clipper2,
        &repo_root,
        &out_dir,
        &native_root,
        &prefix,
        &c_tool,
        &cpp_tool,
    ));

    if !prefix.is_msvc() {
        let libass_probe = prefix
            .probe_pkg_config(&["libass"])
            .unwrap_or_else(|e| panic!("hikari-lua-helper libass pkg-config probe failed:\n{e}"));
        let mut si_inc = Vec::new();
        let mut si_defs = vec![("NO_ZLIB".to_owned(), None)];
        let mut si_search = Vec::new();
        let mut si_libs = Vec::new();
        push_probe(
            &mut si_inc,
            &mut si_defs,
            &mut si_search,
            &mut si_libs,
            &libass_probe,
            &prefix,
        );
        let sub_inspector = SharedLibSpec {
            name: "SubInspector",
            rel_dir: "SubInspector/Inspector",
            c_sources: &["Thirdparty/SubInspector/src/SubInspector.c"],
            cpp_sources: &[],
            watch_headers: &[
                "Thirdparty/SubInspector/src/SubInspector.h",
                "Thirdparty/SubInspector/src/crc32table.h",
            ],
            defines: si_defs,
            include_dirs: si_inc,
            link_search: si_search,
            libs: si_libs,
            hide_visibility_unix: false,
            link_with_cpp: true,
        };
        built_files.push(build_shared_lib(
            &sub_inspector,
            &repo_root,
            &out_dir,
            &native_root,
            &prefix,
            &c_tool,
            &cpp_tool,
        ));
    }

    if let Some(profile_dir) = target_profile_dir(&out_dir) {
        for built in &built_files {
            stage_to_profile_dir(built, &native_root, &profile_dir);
        }
    }

    println!(
        "cargo:rustc-env=HIKARI_AUTOMATION_NATIVE_DIR={}",
        native_root.display()
    );
}

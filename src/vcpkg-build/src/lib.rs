#![forbid(unsafe_code)]

//! Shared `build.rs` discovery and linking helper for L1 crates consuming HikariSub's vcpkg SDK.
//!
//! Resolves the installed triplet prefix from `HIKARI_VCPKG_INSTALLED`, `VCPKG_INSTALLED_DIR`,
//! or `<repo>/out/sdk/vcpkg-installed/<triplet>`, probes `.pc` files strictly inside that prefix,
//! and emits Cargo link directives in topological static-archive order.

use std::collections::{HashMap, HashSet};
use std::env;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    UnsupportedTarget {
        os: String,
        arch: String,
    },
    PrefixNotFound {
        triplet: String,
        searched: Vec<PathBuf>,
    },
    MissingLibrary {
        name: String,
        expected: PathBuf,
    },
    PkgConfigSpawn {
        binary: PathBuf,
        message: String,
    },
    PkgConfigFailed {
        binary: PathBuf,
        modules: Vec<String>,
        stderr: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnsupportedTarget { os, arch } => {
                write!(
                    f,
                    "no vcpkg release triplet configured for target {arch}-{os}"
                )
            }
            Error::PrefixNotFound { triplet, searched } => {
                writeln!(
                    f,
                    "vcpkg installed prefix for triplet '{triplet}' was not found."
                )?;
                writeln!(f, "Searched:")?;
                for p in searched {
                    writeln!(f, "  - {}", p.display())?;
                }
                write!(
                    f,
                    "Run `python3 tools/sdk/provision-vcpkg.py --sdk-dir out/sdk --install` or set HIKARI_VCPKG_INSTALLED."
                )
            }
            Error::MissingLibrary { name, expected } => {
                write!(
                    f,
                    "required static library '{name}' not found at {}",
                    expected.display()
                )
            }
            Error::PkgConfigSpawn { binary, message } => {
                write!(
                    f,
                    "failed to run pkg-config '{}': {message}",
                    binary.display()
                )
            }
            Error::PkgConfigFailed {
                binary,
                modules,
                stderr,
            } => {
                write!(
                    f,
                    "pkg-config '{}' failed for [{}]: {}",
                    binary.display(),
                    modules.join(", "),
                    stderr.trim()
                )
            }
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LinkLib {
    Static(String),
    System(String),
    Framework(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PkgConfigProbe {
    pub include_dirs: Vec<PathBuf>,
    pub defines: Vec<(String, Option<String>)>,
    pub link_search: Vec<PathBuf>,
    pub libs: Vec<LinkLib>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcpkgPrefix {
    prefix: PathBuf,
    triplet: String,
    target_os: String,
    target_env: String,
}

impl VcpkgPrefix {
    /// Discovers the vcpkg installed triplet prefix for the current Cargo build target
    /// and emits `cargo:rerun-if-env-changed` directives for the discovery variables.
    pub fn discover() -> Result<Self, Error> {
        for var in [
            "HIKARI_VCPKG_INSTALLED",
            "VCPKG_INSTALLED_DIR",
            "PKG_CONFIG",
            "PKG_CONFIG_PATH",
        ] {
            println!("cargo:rerun-if-env-changed={var}");
        }

        let target_os =
            env::var("CARGO_CFG_TARGET_OS").unwrap_or_else(|_| env::consts::OS.to_owned());
        let target_arch =
            env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| env::consts::ARCH.to_owned());
        let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
        let manifest_dir = env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
        let hikari_env = env::var_os("HIKARI_VCPKG_INSTALLED").map(PathBuf::from);
        let vcpkg_env = env::var_os("VCPKG_INSTALLED_DIR").map(PathBuf::from);

        Self::discover_from(
            &target_os,
            &target_arch,
            &target_env,
            hikari_env.as_deref(),
            vcpkg_env.as_deref(),
            manifest_dir.as_deref(),
        )
    }

    pub fn discover_from(
        target_os: &str,
        target_arch: &str,
        target_env: &str,
        hikari_vcpkg_installed: Option<&Path>,
        vcpkg_installed_dir: Option<&Path>,
        manifest_dir: Option<&Path>,
    ) -> Result<Self, Error> {
        let triplet = default_triplet(target_os, target_arch)?;
        let mut searched = Vec::new();

        for env_path in [hikari_vcpkg_installed, vcpkg_installed_dir]
            .into_iter()
            .flatten()
        {
            if let Some(found) = resolve_prefix_candidate(env_path, triplet, &mut searched) {
                return Ok(Self {
                    prefix: found,
                    triplet: triplet.to_owned(),
                    target_os: target_os.to_owned(),
                    target_env: target_env.to_owned(),
                });
            }
        }

        if let Some(repo_root) = manifest_dir.and_then(find_repo_root) {
            let default_dir = repo_root.join("out/sdk/vcpkg-installed").join(triplet);
            if let Some(found) = resolve_prefix_candidate(&default_dir, triplet, &mut searched) {
                return Ok(Self {
                    prefix: found,
                    triplet: triplet.to_owned(),
                    target_os: target_os.to_owned(),
                    target_env: target_env.to_owned(),
                });
            }
        }

        Err(Error::PrefixNotFound {
            triplet: triplet.to_owned(),
            searched,
        })
    }

    pub fn prefix(&self) -> &Path {
        &self.prefix
    }

    pub fn triplet(&self) -> &str {
        &self.triplet
    }

    pub fn include_dir(&self) -> PathBuf {
        self.prefix.join("include")
    }

    pub fn lib_dir(&self) -> PathBuf {
        self.prefix.join("lib")
    }

    pub fn pkgconfig_dir(&self) -> PathBuf {
        self.lib_dir().join("pkgconfig")
    }

    pub fn is_msvc(&self) -> bool {
        self.target_os == "windows" && self.target_env == "msvc"
    }

    pub fn static_lib_filename(&self, name: &str) -> String {
        if self.is_msvc() {
            format!("{name}.lib")
        } else {
            format!("lib{name}.a")
        }
    }

    /// Resolves `pkg-config` / `pkgconf`, preferring `PKG_CONFIG`, then vcpkg's host `pkgconf`
    /// binary on Windows, then `pkg-config` / `pkgconf` on `PATH`.
    pub fn pkg_config_binary(&self) -> PathBuf {
        let explicit = env::var_os("PKG_CONFIG");
        self.pkg_config_binary_with(explicit.as_deref())
    }

    fn pkg_config_binary_with(&self, explicit: Option<&std::ffi::OsStr>) -> PathBuf {
        if let Some(explicit) = explicit.filter(|v| !v.is_empty()) {
            return PathBuf::from(explicit);
        }

        if self.target_os == "windows" {
            let mut candidates = vec![self.prefix.join("tools/pkgconf/pkgconf.exe")];
            if let Some(parent) = self.prefix.parent() {
                if self.triplet.starts_with("arm64-") {
                    candidates.push(parent.join("arm64-windows/tools/pkgconf/pkgconf.exe"));
                    candidates.push(
                        parent.join("arm64-hikari-windows-release/tools/pkgconf/pkgconf.exe"),
                    );
                }
                candidates.push(parent.join("x64-windows/tools/pkgconf/pkgconf.exe"));
                candidates
                    .push(parent.join("x64-hikari-windows-release/tools/pkgconf/pkgconf.exe"));
            }
            for cand in candidates {
                if cand.is_file() {
                    return cand;
                }
            }
            return PathBuf::from("pkgconf");
        }

        PathBuf::from("pkg-config")
    }

    fn pkg_config_command(&self, binary: &Path, modules: &[&str]) -> Command {
        let pc_dir = self.pkgconfig_dir();
        let mut cmd = Command::new(binary);
        cmd.arg("--static")
            .arg("--cflags")
            .arg("--libs")
            .args(modules)
            .env("PKG_CONFIG_PATH", &pc_dir)
            .env("PKG_CONFIG_LIBDIR", &pc_dir)
            .env_remove("PKG_CONFIG_SYSROOT_DIR");
        cmd
    }

    /// Probes one or more `.pc` modules exclusively inside this vcpkg prefix (`--static`).
    pub fn probe_pkg_config(&self, modules: &[&str]) -> Result<PkgConfigProbe, Error> {
        let binary = self.pkg_config_binary();
        let pc_dir = self.pkgconfig_dir();
        for module in modules {
            let pc_file = pc_dir.join(format!("{module}.pc"));
            if pc_file.is_file() {
                println!("cargo:rerun-if-changed={}", pc_file.display());
            }
        }

        let output = self
            .pkg_config_command(&binary, modules)
            .output()
            .map_err(|e| Error::PkgConfigSpawn {
                binary: binary.clone(),
                message: e.to_string(),
            })?;

        if !output.status.success() {
            return Err(Error::PkgConfigFailed {
                binary,
                modules: modules.iter().map(|s| (*s).to_owned()).collect(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            });
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(parse_pkg_config_output(&stdout, self))
    }

    /// Emits `cargo:rustc-link-search` and `cargo:rustc-link-lib` directives for a probe result.
    pub fn emit_probe(&self, probe: &PkgConfigProbe) {
        let mut emitted_search = HashSet::new();
        let lib_dir = self.lib_dir();
        if emitted_search.insert(lib_dir.clone()) {
            println!("cargo:rustc-link-search=native={}", lib_dir.display());
        }
        for dir in &probe.link_search {
            if emitted_search.insert(dir.clone()) {
                println!("cargo:rustc-link-search=native={}", dir.display());
            }
        }
        for lib in &probe.libs {
            match lib {
                LinkLib::Static(name) => println!("cargo:rustc-link-lib=static={name}"),
                LinkLib::System(name) => println!("cargo:rustc-link-lib={name}"),
                LinkLib::Framework(name) => println!("cargo:rustc-link-lib=framework={name}"),
            }
        }
    }

    /// Verifies that a static library exists in `<prefix>/lib` and emits its Cargo link directives.
    pub fn link_static_lib(&self, name: &str) -> Result<PathBuf, Error> {
        let lib_dir = self.lib_dir();
        let path = lib_dir.join(self.static_lib_filename(name));
        if !path.is_file() {
            return Err(Error::MissingLibrary {
                name: name.to_owned(),
                expected: path,
            });
        }
        println!("cargo:rustc-link-search=native={}", lib_dir.display());
        println!("cargo:rustc-link-lib=static={name}");
        println!("cargo:rerun-if-changed={}", path.display());
        Ok(path)
    }

    /// Emits the platform C++ standard library directive for C++ static archives (no-op on MSVC).
    pub fn link_cpp_stdlib(&self) {
        match self.target_os.as_str() {
            "linux" => println!("cargo:rustc-link-lib=stdc++"),
            "macos" => println!("cargo:rustc-link-lib=c++"),
            _ => {}
        }
    }
}

fn default_triplet(target_os: &str, target_arch: &str) -> Result<&'static str, Error> {
    match (target_os, target_arch) {
        ("linux", "x86_64") => Ok("x64-hikari-linux-release"),
        ("linux", "aarch64") => Ok("arm64-hikari-linux-release"),
        ("windows", "x86_64") => Ok("x64-hikari-windows-release"),
        ("windows", "aarch64") => Ok("arm64-hikari-windows-release"),
        _ => Err(Error::UnsupportedTarget {
            os: target_os.to_owned(),
            arch: target_arch.to_owned(),
        }),
    }
}

fn is_valid_prefix(path: &Path) -> bool {
    path.join("include").is_dir() && path.join("lib").is_dir()
}

fn resolve_prefix_candidate(
    candidate: &Path,
    triplet: &str,
    searched: &mut Vec<PathBuf>,
) -> Option<PathBuf> {
    searched.push(candidate.to_path_buf());
    if is_valid_prefix(candidate) {
        return Some(candidate.to_path_buf());
    }
    let nested = candidate.join(triplet);
    if nested != candidate {
        searched.push(nested.clone());
        if is_valid_prefix(&nested) {
            return Some(nested);
        }
    }
    None
}

fn find_repo_root(start: &Path) -> Option<PathBuf> {
    let mut cur = Some(start);
    while let Some(dir) = cur {
        if dir.join("vcpkg.json").is_file() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

fn split_shell_flags(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = input.chars().peekable();
    let mut in_token = false;

    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                in_token = true;
                while let Some(c) = chars.next() {
                    if c == '"' {
                        break;
                    }
                    if c == '\\' && chars.peek() == Some(&'"') {
                        current.push(chars.next().unwrap());
                    } else {
                        current.push(c);
                    }
                }
            }
            '\'' => {
                in_token = true;
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    current.push(c);
                }
            }
            c if c.is_ascii_whitespace() => {
                if in_token {
                    out.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            c => {
                in_token = true;
                current.push(c);
            }
        }
    }
    if in_token {
        out.push(current);
    }
    out
}

fn parse_pkg_config_output(stdout: &str, prefix: &VcpkgPrefix) -> PkgConfigProbe {
    let tokens = split_shell_flags(stdout);
    let mut probe = PkgConfigProbe::default();
    let mut raw_libs: Vec<LinkLib> = Vec::new();
    let mut i = 0;

    while i < tokens.len() {
        let tok = &tokens[i];
        if tok == "-I" || tok == "/I" {
            if let Some(dir) = tokens.get(i + 1) {
                push_unique(&mut probe.include_dirs, PathBuf::from(dir));
                i += 2;
                continue;
            }
        } else if let Some(dir) = tok.strip_prefix("-I").or_else(|| tok.strip_prefix("/I")) {
            if !dir.is_empty() {
                push_unique(&mut probe.include_dirs, PathBuf::from(dir));
            }
        } else if let Some(def) = tok.strip_prefix("-D").or_else(|| tok.strip_prefix("/D")) {
            if !def.is_empty() {
                let entry = match def.split_once('=') {
                    Some((k, v)) => (k.to_owned(), Some(v.to_owned())),
                    None => (def.to_owned(), None),
                };
                if !probe.defines.contains(&entry) {
                    probe.defines.push(entry);
                }
            }
        } else if tok == "-L" {
            if let Some(dir) = tokens.get(i + 1) {
                push_unique(&mut probe.link_search, PathBuf::from(dir));
                i += 2;
                continue;
            }
        } else if let Some(dir) = tok
            .strip_prefix("-L")
            .or_else(|| tok.strip_prefix("/LIBPATH:"))
            .or_else(|| tok.strip_prefix("-LIBPATH:"))
        {
            if !dir.is_empty() {
                push_unique(&mut probe.link_search, PathBuf::from(dir));
            }
        } else if tok == "-l" {
            if let Some(name) = tokens.get(i + 1) {
                raw_libs.push(classify_lib(name, prefix, &probe.link_search));
                i += 2;
                continue;
            }
        } else if let Some(name) = tok.strip_prefix("-l") {
            if !name.is_empty() {
                raw_libs.push(classify_lib(name, prefix, &probe.link_search));
            }
        } else if tok == "-pthread" {
            if prefix.target_os != "windows" {
                raw_libs.push(LinkLib::System("pthread".to_owned()));
            }
        } else if tok == "-framework" {
            if let Some(fw) = tokens.get(i + 1) {
                raw_libs.push(LinkLib::Framework(fw.clone()));
                i += 2;
                continue;
            }
        } else if !tok.starts_with('-') {
            let lower = tok.to_ascii_lowercase();
            let is_unix_archive = lower.ends_with(".a");
            let is_windows_lib = !tok.starts_with('/') && lower.ends_with(".lib");
            if is_unix_archive || is_windows_lib {
                let path = Path::new(tok);
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    push_unique(&mut probe.link_search, parent.to_path_buf());
                }
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    let lib_name = if is_unix_archive {
                        stem.strip_prefix("lib").unwrap_or(stem)
                    } else {
                        stem
                    };
                    raw_libs.push(classify_lib(lib_name, prefix, &probe.link_search));
                }
            }
        }
        i += 1;
    }

    probe.libs = dedup_keep_last(raw_libs)
        .into_iter()
        .filter(|lib| {
            !(prefix.is_msvc()
                && matches!(
                    lib,
                    LinkLib::System(n) if matches!(n.as_str(), "m" | "dl" | "pthread" | "atomic")
                ))
        })
        .collect();
    probe
}

fn classify_lib(raw_name: &str, prefix: &VcpkgPrefix, search_dirs: &[PathBuf]) -> LinkLib {
    let cleaned = raw_name
        .strip_prefix(':')
        .unwrap_or(raw_name)
        .trim_end_matches(".lib");
    let cleaned = cleaned
        .strip_prefix("lib")
        .filter(|_| raw_name.starts_with(':') && raw_name.ends_with(".a"))
        .map(|s| s.trim_end_matches(".a"))
        .unwrap_or(cleaned);

    let file_name = prefix.static_lib_filename(cleaned);
    if prefix.lib_dir().join(&file_name).is_file() {
        return LinkLib::Static(cleaned.to_owned());
    }
    for dir in search_dirs {
        if dir.join(&file_name).is_file() {
            return LinkLib::Static(cleaned.to_owned());
        }
    }
    LinkLib::System(cleaned.to_owned())
}

fn push_unique(list: &mut Vec<PathBuf>, item: PathBuf) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// Deduplicates libraries keeping the last occurrence so GNU `ld` sees every archive after its callers.
fn dedup_keep_last(libs: Vec<LinkLib>) -> Vec<LinkLib> {
    let mut last_idx = HashMap::new();
    for (idx, lib) in libs.iter().enumerate() {
        last_idx.insert(lib.clone(), idx);
    }
    libs.into_iter()
        .enumerate()
        .filter(|(idx, lib)| last_idx.get(lib) == Some(idx))
        .map(|(_, lib)| lib)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = env::temp_dir().join(format!(
                "hikari-vcpkg-build-{}-{tag}-{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn split_shell_flags_preserves_windows_backslashes_and_quoted_spaces() {
        let flags = split_shell_flags(
            r#""-IC:\a\my dir\include" "-LC:/sdk/lib" -lavformat C:\sdk\lib\avcodec.lib bcrypt.lib"#,
        );
        assert_eq!(
            flags,
            vec![
                r"-IC:\a\my dir\include",
                "-LC:/sdk/lib",
                "-lavformat",
                r"C:\sdk\lib\avcodec.lib",
                "bcrypt.lib",
            ]
        );
    }

    #[test]
    fn parse_linux_pkg_config_classifies_static_vs_system_and_keeps_last_order() {
        let tmp = TempDir::new("linux-pc");
        let prefix_dir = tmp.0.join("x64-hikari-linux-release");
        fs::create_dir_all(prefix_dir.join("include")).unwrap();
        fs::create_dir_all(prefix_dir.join("lib")).unwrap();
        for lib in ["libavformat.a", "libavcodec.a", "libdav1d.a", "libz.a"] {
            fs::write(prefix_dir.join("lib").join(lib), b"").unwrap();
        }
        let prefix = VcpkgPrefix {
            prefix: prefix_dir.clone(),
            triplet: "x64-hikari-linux-release".to_owned(),
            target_os: "linux".to_owned(),
            target_env: "gnu".to_owned(),
        };
        let raw = format!(
            "\"-I{}/include\" \"-L{}/lib\" -lavformat -lm -lz -lavcodec -pthread -lm -ldav1d -ldl -lz",
            prefix_dir.display(),
            prefix_dir.display()
        );
        let probe = parse_pkg_config_output(&raw, &prefix);
        assert_eq!(probe.include_dirs, vec![prefix_dir.join("include")]);
        assert_eq!(probe.link_search, vec![prefix_dir.join("lib")]);
        assert_eq!(
            probe.libs,
            vec![
                LinkLib::Static("avformat".to_owned()),
                LinkLib::Static("avcodec".to_owned()),
                LinkLib::System("pthread".to_owned()),
                LinkLib::System("m".to_owned()),
                LinkLib::Static("dav1d".to_owned()),
                LinkLib::System("dl".to_owned()),
                LinkLib::Static("z".to_owned()),
            ]
        );
    }

    #[test]
    fn parse_windows_msvc_pkg_config_handles_lib_files_and_libpath() {
        let tmp = TempDir::new("win-pc");
        let prefix_dir = tmp.0.join("x64-hikari-windows-release");
        fs::create_dir_all(prefix_dir.join("include")).unwrap();
        fs::create_dir_all(prefix_dir.join("lib")).unwrap();
        for lib in ["avformat.lib", "avcodec.lib", "zlib.lib"] {
            fs::write(prefix_dir.join("lib").join(lib), b"").unwrap();
        }
        let prefix = VcpkgPrefix {
            prefix: prefix_dir.clone(),
            triplet: "x64-hikari-windows-release".to_owned(),
            target_os: "windows".to_owned(),
            target_env: "msvc".to_owned(),
        };
        let raw = format!(
            "/I\"{}/include\" /LIBPATH:\"{}/lib\" avformat.lib avcodec.lib zlib.lib bcrypt.lib ws2_32.lib",
            prefix_dir.display(),
            prefix_dir.display()
        );
        let probe = parse_pkg_config_output(&raw, &prefix);
        assert_eq!(
            probe.libs,
            vec![
                LinkLib::Static("avformat".to_owned()),
                LinkLib::Static("avcodec".to_owned()),
                LinkLib::Static("zlib".to_owned()),
                LinkLib::System("bcrypt".to_owned()),
                LinkLib::System("ws2_32".to_owned()),
            ]
        );
    }

    #[test]
    fn discover_accepts_direct_triplet_prefix_or_parent_installed_dir() {
        let tmp = TempDir::new("discover");
        let installed = tmp.0.join("vcpkg-installed");
        let triplet_dir = installed.join("x64-hikari-linux-release");
        fs::create_dir_all(triplet_dir.join("include")).unwrap();
        fs::create_dir_all(triplet_dir.join("lib")).unwrap();

        let direct =
            VcpkgPrefix::discover_from("linux", "x86_64", "gnu", Some(&triplet_dir), None, None)
                .expect("direct triplet prefix");
        assert_eq!(direct.prefix(), triplet_dir);

        let via_parent =
            VcpkgPrefix::discover_from("linux", "x86_64", "gnu", Some(&installed), None, None)
                .expect("parent installed dir");
        assert_eq!(via_parent.prefix(), triplet_dir);

        let missing =
            VcpkgPrefix::discover_from("linux", "x86_64", "gnu", Some(&tmp.0), None, None);
        assert!(matches!(missing, Err(Error::PrefixNotFound { .. })));

        for (os, arch, env_name, expected_triplet) in [
            ("linux", "x86_64", "gnu", "x64-hikari-linux-release"),
            ("linux", "aarch64", "gnu", "arm64-hikari-linux-release"),
            ("windows", "x86_64", "msvc", "x64-hikari-windows-release"),
            ("windows", "aarch64", "msvc", "arm64-hikari-windows-release"),
        ] {
            let dir = installed.join(expected_triplet);
            fs::create_dir_all(dir.join("include")).unwrap();
            fs::create_dir_all(dir.join("lib")).unwrap();
            let resolved =
                VcpkgPrefix::discover_from(os, arch, env_name, Some(&installed), None, None)
                    .expect("triplet discovery");
            assert_eq!(resolved.triplet(), expected_triplet);
            assert_eq!(resolved.prefix(), dir);
        }

        let arm64_prefix =
            VcpkgPrefix::discover_from("windows", "aarch64", "msvc", Some(&installed), None, None)
                .expect("windows arm64 prefix");
        let host_pkgconf = installed.join("arm64-windows/tools/pkgconf/pkgconf.exe");
        fs::create_dir_all(host_pkgconf.parent().unwrap()).unwrap();
        fs::write(&host_pkgconf, b"").unwrap();
        assert_eq!(arm64_prefix.pkg_config_binary_with(None), host_pkgconf);
    }

    #[test]
    fn parse_linux_pkg_config_handles_absolute_unix_archive_paths() {
        let tmp = TempDir::new("linux-abs-a");
        let prefix_dir = tmp.0.join("x64-hikari-linux-release");
        let extra_dir = tmp.0.join("extra-lib");
        fs::create_dir_all(prefix_dir.join("include")).unwrap();
        fs::create_dir_all(prefix_dir.join("lib")).unwrap();
        fs::create_dir_all(&extra_dir).unwrap();
        let ass = prefix_dir.join("lib").join("libass.a");
        let hb = extra_dir.join("libharfbuzz.a");
        fs::write(&ass, b"").unwrap();
        fs::write(&hb, b"").unwrap();
        let prefix = VcpkgPrefix {
            prefix: prefix_dir.clone(),
            triplet: "x64-hikari-linux-release".to_owned(),
            target_os: "linux".to_owned(),
            target_env: "gnu".to_owned(),
        };
        let raw = format!(
            "\"-I{}/include\" {} {} -lm",
            prefix_dir.display(),
            ass.display(),
            hb.display()
        );
        let probe = parse_pkg_config_output(&raw, &prefix);
        assert_eq!(probe.link_search, vec![prefix_dir.join("lib"), extra_dir]);
        assert_eq!(
            probe.libs,
            vec![
                LinkLib::Static("ass".to_owned()),
                LinkLib::Static("harfbuzz".to_owned()),
                LinkLib::System("m".to_owned()),
            ]
        );
    }

    #[test]
    fn pkg_config_command_isolates_prefix_and_strips_sysroot() {
        let tmp = TempDir::new("sysroot-env");
        let prefix_dir = tmp.0.join("x64-hikari-linux-release");
        let pc_dir = prefix_dir.join("lib").join("pkgconfig");
        let prefix = VcpkgPrefix {
            prefix: prefix_dir,
            triplet: "x64-hikari-linux-release".to_owned(),
            target_os: "linux".to_owned(),
            target_env: "gnu".to_owned(),
        };

        let cmd = prefix.pkg_config_command(Path::new("pkg-config"), &["libavformat"]);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.contains(&(
            std::ffi::OsStr::new("PKG_CONFIG_PATH"),
            Some(pc_dir.as_os_str())
        )));
        assert!(envs.contains(&(
            std::ffi::OsStr::new("PKG_CONFIG_LIBDIR"),
            Some(pc_dir.as_os_str())
        )));
        assert!(envs.contains(&(std::ffi::OsStr::new("PKG_CONFIG_SYSROOT_DIR"), None)));
    }
}

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ICON_FILES: &[&str] = &[
    "FileTypeIcons.h",
    "HikariLargeIcon.ico",
    "HikariSmallIcon.ico",
    "HikariSub_ass.ico",
    "HikariSub_ssa.ico",
    "HikariSub_srt.ico",
    "HikariSub_sub.ico",
    "HikariSub_txt.ico",
    "HikariSub_hss.ico",
];

fn rc_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    trimmed.replace('\\', "/")
}

fn format_rc(
    assets_dir: &Path,
    major: &str,
    minor: &str,
    patch: &str,
    display_ver: &str,
) -> String {
    let dir = rc_path(assets_dir);
    format!(
        r#"#include <winver.h>
#include "{dir}/FileTypeIcons.h"

IDI_HIKARISUB_APP   ICON "{dir}/HikariLargeIcon.ico"
IDI_HIKARISUB_SMALL ICON "{dir}/HikariSmallIcon.ico"

IDI_FILETYPE_ASS ICON "{dir}/HikariSub_ass.ico"
IDI_FILETYPE_SSA ICON "{dir}/HikariSub_ssa.ico"
IDI_FILETYPE_SRT ICON "{dir}/HikariSub_srt.ico"
IDI_FILETYPE_SUB ICON "{dir}/HikariSub_sub.ico"
IDI_FILETYPE_TXT ICON "{dir}/HikariSub_txt.ico"
IDI_FILETYPE_HSS ICON "{dir}/HikariSub_hss.ico"

VS_VERSION_INFO VERSIONINFO
FILEVERSION     {major},{minor},{patch},0
PRODUCTVERSION  {major},{minor},{patch},0
FILEFLAGSMASK   VS_FFI_FILEFLAGSMASK
FILEFLAGS       0
FILEOS          VOS_NT_WINDOWS32
FILETYPE        VFT_APP
FILESUBTYPE     VFT2_UNKNOWN
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "altqx"
            VALUE "FileDescription", "HikariSub"
            VALUE "FileVersion", "{display_ver}"
            VALUE "InternalName", "HikariSub"
            VALUE "LegalCopyright", "GPL-3.0-or-later"
            VALUE "OriginalFilename", "HikariSub.exe"
            VALUE "ProductName", "HikariSub"
            VALUE "ProductVersion", "{display_ver}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    )
}

fn compile_windows_resources() {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("src/app sits two levels below repo root");
    let assets_dir = repo_root.join("assets").join("windows");
    for file in ICON_FILES {
        let path = assets_dir.join(file);
        assert!(path.is_file(), "missing Windows asset: {}", path.display());
        println!("cargo:rerun-if-changed={}", path.display());
    }

    let major = env::var("CARGO_PKG_VERSION_MAJOR").expect("CARGO_PKG_VERSION_MAJOR");
    let minor = env::var("CARGO_PKG_VERSION_MINOR").expect("CARGO_PKG_VERSION_MINOR");
    let patch = env::var("CARGO_PKG_VERSION_PATCH").expect("CARGO_PKG_VERSION_PATCH");
    let core = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let suffix = env::var("HIKARI_VERSION_SUFFIX").ok();
    let display_ver = match suffix.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => format!("{core}-{s}"),
        None => core,
    };

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let rc_file = out_dir.join("hikarisub.rc");
    let res_file = out_dir.join("hikarisub.res");
    let content = format_rc(&assets_dir, &major, &minor, &patch, &display_ver);
    fs::write(&rc_file, content).expect("write hikarisub.rc");

    let rc_exe = env::var_os("RC").unwrap_or_else(|| "rc.exe".into());
    let output = Command::new(&rc_exe)
        .arg("/nologo")
        .arg(format!("/fo{}", res_file.display()))
        .arg(&rc_file)
        .output()
        .unwrap_or_else(|err| panic!("failed to run {}: {err}", Path::new(&rc_exe).display()));
    if !output.status.success() {
        panic!(
            "rc.exe failed with status {}:\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    println!("cargo:rustc-link-arg-bin=hikarisub={}", res_file.display());
}

fn resolve_commit_hash() -> String {
    let is_valid =
        |s: &str| s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    for var in ["HIKARI_GIT_COMMIT", "HIKARI_COMMIT", "GITHUB_SHA"] {
        if let Ok(env_val) = env::var(var) {
            let trimmed = env_val.trim().to_ascii_lowercase();
            if is_valid(&trimmed) {
                return trimmed;
            }
        }
    }
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    if let Some(repo_root) = manifest_dir.parent().and_then(Path::parent)
        && let Ok(out) = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(repo_root)
            .output()
        && out.status.success()
    {
        let hash = String::from_utf8_lossy(&out.stdout)
            .trim()
            .to_ascii_lowercase();
        if is_valid(&hash) {
            return hash;
        }
    }
    "0000000000000000000000000000000000000000".to_owned()
}

fn emit_git_head_rerun() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let Some(repo_root) = manifest_dir.parent().and_then(Path::parent) else {
        return;
    };
    let dot_git = repo_root.join(".git");
    if dot_git.is_dir() {
        let head = dot_git.join("HEAD");
        if head.is_file() {
            println!("cargo:rerun-if-changed={}", head.display());
        }
    } else if dot_git.is_file()
        && let Ok(text) = fs::read_to_string(&dot_git)
        && let Some(gitdir) = text.trim().strip_prefix("gitdir:")
    {
        let dir = PathBuf::from(gitdir.trim());
        let resolved = if dir.is_absolute() {
            dir
        } else {
            repo_root.join(dir)
        };
        let head = resolved.join("HEAD");
        if head.is_file() {
            println!("cargo:rerun-if-changed={}", head.display());
        }
    }
}

fn main() {
    emit_git_head_rerun();
    println!("cargo:rerun-if-env-changed=HIKARI_VERSION_SUFFIX");
    println!("cargo:rerun-if-env-changed=HIKARI_GIT_COMMIT");
    println!("cargo:rerun-if-env-changed=HIKARI_COMMIT");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rustc-env=HIKARI_COMMIT={}", resolve_commit_hash());
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        compile_windows_resources();
    }
}

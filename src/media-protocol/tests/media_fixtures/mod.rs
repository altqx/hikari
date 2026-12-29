#![forbid(unsafe_code)]

pub mod ebml;
pub mod ffmpeg;
pub mod mpegts;

use hikari_media_protocol::digest::fnv1a;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const PINNED_FFMPEG_VERSION: &str = "7.1.2";

#[allow(dead_code)]
pub fn webm_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .join("tests/fixtures/webm")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixtureDigest {
    pub name: String,
    pub len: usize,
    pub hash: u64,
}

impl FixtureDigest {
    pub fn from_file(name: &str, path: &Path) -> Self {
        let bytes =
            fs::read(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        Self {
            name: name.to_owned(),
            len: bytes.len(),
            hash: fnv1a(&bytes),
        }
    }

    #[allow(dead_code)]
    pub fn golden_line(&self) -> String {
        format!(
            "fixture {} <{} fnv1a:{:016x}>",
            self.name, self.len, self.hash
        )
    }
}

fn tool_filename(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_owned()
    }
}

fn find_ffmpeg_tool(env_var: &str, base: &str) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(explicit) = env::var_os(env_var) {
        candidates.push(PathBuf::from(explicit));
    } else {
        if let Some(prefix) = env::var_os("HIKARI_VCPKG_INSTALLED") {
            let vcpkg_tool = PathBuf::from(prefix)
                .join("tools")
                .join("ffmpeg")
                .join(tool_filename(base));
            if vcpkg_tool.is_file() {
                candidates.push(vcpkg_tool);
            }
        }
        candidates.push(PathBuf::from(base));
    }
    for candidate in candidates {
        let ok = Command::new(&candidate)
            .arg("-version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            return Some(candidate);
        }
    }
    None
}

pub fn ffmpeg_binary() -> Option<PathBuf> {
    find_ffmpeg_tool("HIKARI_FFMPEG", "ffmpeg")
}

#[allow(dead_code)]
pub fn ffprobe_binary() -> Option<PathBuf> {
    find_ffmpeg_tool("HIKARI_FFPROBE", "ffprobe")
}

#[allow(dead_code)]
pub fn ffmpeg_version_line(ffmpeg: &Path) -> String {
    let output = Command::new(ffmpeg)
        .arg("-version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("cannot run {} -version: {e}", ffmpeg.display()));
    assert!(
        output.status.success(),
        "{} -version failed ({})",
        ffmpeg.display(),
        output.status
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .to_owned()
}

#[allow(dead_code)]
pub fn require_pinned_ffmpeg(ffmpeg: &Path) {
    let line = ffmpeg_version_line(ffmpeg);
    let prefix = format!("ffmpeg version {PINNED_FFMPEG_VERSION}");
    assert!(
        line.starts_with(&prefix),
        "expected pinned vcpkg FFmpeg {PINNED_FFMPEG_VERSION} ({prefix}...), got `{line}` from {} \
         (set HIKARI_VCPKG_INSTALLED or HIKARI_FFMPEG to the vcpkg 7.1.2 binary)",
        ffmpeg.display()
    );
}

#[allow(dead_code)]
pub fn generate_pure_ebml(out_dir: &Path) -> Vec<FixtureDigest> {
    fs::create_dir_all(out_dir).expect("create pure ebml output directory");
    let mut digests = Vec::new();
    for &kind in ebml::MKV_KINDS {
        let name = format!("mkv-{kind}.mkv");
        let path = out_dir.join(&name);
        ebml::write_mkv(kind, &path);
        digests.push(FixtureDigest::from_file(&name, &path));
    }
    digests
}

#[allow(dead_code)]
pub fn generate_mpegts(out_dir: &Path) -> FixtureDigest {
    fs::create_dir_all(out_dir).expect("create mpegts output directory");
    let path = out_dir.join("subs-ts.ts");
    mpegts::write_subs_ts(&path);
    FixtureDigest::from_file("subs-ts.ts", &path)
}

#[allow(dead_code)]
pub fn generate_ffmpeg_all(ffmpeg: &Path, out_dir: &Path, scratch: &Path) -> Vec<FixtureDigest> {
    fs::create_dir_all(out_dir).expect("create ffmpeg fixture output directory");
    fs::create_dir_all(scratch).expect("create scratch directory");
    let mut digests = Vec::with_capacity(ffmpeg::FFMPEG_FIXTURES.len());
    for &name in ffmpeg::FFMPEG_FIXTURES {
        let path = out_dir.join(name);
        ffmpeg::generate_ffmpeg_fixture(ffmpeg, name, &path, scratch);
        digests.push(FixtureDigest::from_file(name, &path));
    }
    digests
}

#[allow(dead_code)]
pub fn generate_all(ffmpeg: &Path, out_dir: &Path, scratch: &Path) -> Vec<FixtureDigest> {
    let mut digests = generate_pure_ebml(out_dir);
    digests.push(generate_mpegts(out_dir));
    digests.extend(generate_ffmpeg_all(ffmpeg, out_dir, scratch));
    digests.sort_by(|a, b| a.name.cmp(&b.name));
    digests
}

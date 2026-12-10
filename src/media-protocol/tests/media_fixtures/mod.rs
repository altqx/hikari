#![forbid(unsafe_code)]

pub mod ebml;
pub mod ffmpeg;
pub mod mpegts;

use hikari_media_protocol::digest::fnv1a;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

pub fn ffmpeg_binary() -> Option<PathBuf> {
    let candidate = env::var_os("HIKARI_FFMPEG")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("ffmpeg"));
    let ok = Command::new(&candidate)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(candidate)
}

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

pub fn generate_mpegts(out_dir: &Path) -> FixtureDigest {
    fs::create_dir_all(out_dir).expect("create mpegts output directory");
    let path = out_dir.join("subs-ts.ts");
    mpegts::write_subs_ts(&path);
    FixtureDigest::from_file("subs-ts.ts", &path)
}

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

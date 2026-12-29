use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_video::overlay::{FontLease, RenderSnapshot};

pub const TEST_FONT_FAMILY: &str = "ForkTest Sym0020";

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

pub fn fork_fixture(name: &str) -> Arc<[u8]> {
    let path = repo_root().join("tests/fixtures/libass-fork").join(name);
    fs::read(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
        .into()
}

pub fn test_font() -> Arc<[u8]> {
    fork_fixture("forktest-sym0020.ttf")
}

pub fn snapshot_of(script: impl Into<Vec<u8>>, font: Arc<[u8]>) -> RenderSnapshot {
    RenderSnapshot {
        script: script.into(),
        fonts: vec![FontLease {
            family: TEST_FONT_FAMILY.to_owned(),
            bytes: font,
        }],
        default_family: TEST_FONT_FAMILY.to_owned(),
        system_fonts: false,
    }
}

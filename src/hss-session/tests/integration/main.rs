mod convert;
mod edits;
mod rows;
mod session;

use hikari_document::SubtitleDocument;
use hikari_hss::{IncludeError, IncludeResolver};
use hikari_hss_session::{HssBinding, IncludeSource, open_hss};
use hikari_subtitle::{Line, LineId, SharedLine};
use std::collections::HashMap;
use std::path::PathBuf;

pub fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/hss")
}

pub struct MemoryIncludes(pub HashMap<&'static str, &'static str>);

impl IncludeResolver for MemoryIncludes {
    fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError> {
        self.0
            .get(rel_path)
            .map(|text| text.as_bytes().to_vec())
            .ok_or_else(|| IncludeError::NotFound(rel_path.to_owned()))
    }
}

pub fn open(text: &str, includes: &MemoryIncludes) -> (SubtitleDocument, HssBinding) {
    let opened = open_hss(
        text.as_bytes(),
        Some(IncludeSource {
            root_path: "ep.hss",
            resolver: includes,
        }),
    );
    (
        SubtitleDocument::new(opened.loaded.document),
        opened.binding,
    )
}

pub fn line_of(doc: &SubtitleDocument, binding: &HssBinding, id: &str, nth: usize) -> Line {
    doc.lines()
        .filter(|line| binding.hss_id(line.id).map(|h| h.as_str()) == Some(id))
        .nth(nth)
        .map(|line| (**line).clone())
        .expect("line for id")
}

pub fn replace(doc: &mut SubtitleDocument, line: Line) {
    assert!(doc.replace_line(SharedLine::new(line)));
}

pub fn ids(doc: &SubtitleDocument) -> Vec<LineId> {
    doc.lines().map(|line| line.id).collect()
}

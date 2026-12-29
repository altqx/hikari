mod bake;
mod changes;
mod convert;
mod edits;
mod file_data;
mod file_problems;
mod follow;
mod karaoke;
mod line_details;
mod rows;
mod session;
mod video_check;

use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_hss::{IncludeError, IncludeResolver};
use hikari_hss_session::{HssBinding, HssSave, HssSaveRefusal, IncludeSource, open_hss};
use hikari_subtitle::{GroupMarker, Line, LineId, SharedLine};
use std::collections::{BTreeSet, HashMap};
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

pub fn open(text: &str, includes: &MemoryIncludes) -> SubtitleDocument {
    SubtitleDocument::new(
        open_hss(
            text.as_bytes(),
            Some(IncludeSource {
                root_path: "ep.hss",
                resolver: includes,
                unsaved: false,
                folder: None,
            }),
        )
        .document,
    )
}

pub fn encode(doc: &SubtitleDocument) -> Result<HssSave, HssSaveRefusal> {
    HssBinding::of(doc).expect("an .hss document").encode(doc)
}

pub fn saved(session: &DocumentSession) -> String {
    String::from_utf8(encode(session.document()).unwrap().bytes).unwrap()
}

pub fn run(
    session: &mut DocumentSession,
    edit: impl FnOnce(&mut SubtitleDocument) -> bool,
) -> Result<(), CommandRefusal> {
    let revision = session.revision();
    session.run(Command::new("Edit", revision, BTreeSet::new(), false, edit))
}

pub fn line_of(doc: &SubtitleDocument, id: &str, nth: usize) -> Line {
    let binding = HssBinding::of(doc).expect("an .hss document");
    doc.lines()
        .filter(|line| binding.hss_id(line.id).is_some_and(|h| h.as_str() == id))
        .nth(nth)
        .map(|line| (**line).clone())
        .expect("line for id")
}

pub fn outline(doc: &SubtitleDocument) -> Vec<String> {
    doc.lines()
        .map(|line| {
            let name = if line.group == GroupMarker::Description {
                "+"
            } else {
                ""
            };
            format!(
                "{}{name}{}",
                "-".repeat(line.group_depth()),
                String::from_utf8_lossy(&line.text)
            )
        })
        .collect()
}

pub fn replace(doc: &mut SubtitleDocument, line: Line) {
    assert!(doc.replace_line(SharedLine::new(line)));
}

pub fn ids(doc: &SubtitleDocument) -> Vec<LineId> {
    doc.lines().map(|line| line.id).collect()
}

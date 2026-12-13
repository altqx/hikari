use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use hikari_document::document_files::{DocumentFiles, FileReadPort, OpenError, ReadError};
use hikari_document::{DestinationKey, FilePort, PermitId};
use hikari_export::srv3_import_hook;

const K_ASS: &str = "[Script Info]\nTitle: t\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n";

#[derive(Default, Clone)]
struct Disk {
    files: Rc<RefCell<BTreeMap<String, Vec<u8>>>>,
}

impl Disk {
    fn set(&self, path: &str, bytes: impl Into<Vec<u8>>) {
        self.files
            .borrow_mut()
            .insert(path.to_string(), bytes.into());
    }
}

impl FileReadPort for Disk {
    fn read(&self, destination: &DestinationKey) -> Result<Vec<u8>, ReadError> {
        self.files
            .borrow()
            .get(&destination.0)
            .cloned()
            .ok_or(ReadError::NotFound)
    }
}

#[derive(Default)]
struct NullPort;

impl FilePort for NullPort {
    fn start_write(&mut self, _permit: PermitId, _destination: &DestinationKey, _bytes: Vec<u8>) {}
    fn request_cancel(&mut self, _permit: PermitId) {}
}

// parity: Files.YouTubeTimedTextOpensAsAnUntitledImport
#[test]
fn youtube_timed_text_opens_as_an_untitled_import() {
    let disk = Disk::default();
    disk.set(
        "/clip.ytt",
        br#"<timedtext format="3"><body><p t="1000" d="2000">Hello <s t="500">there</s></p></body></timedtext>"#,
    );
    let mut service = DocumentFiles::new(disk, NullPort);
    service.set_import_hook(srv3_import_hook());

    let staged = service
        .stage_open(&DestinationKey::new("/clip.ytt"))
        .expect("stage ytt");
    assert!(staged.imported);
    let doc = service.activate(staged).expect("activate");
    assert!(service.destination(doc).unwrap().0.is_empty());
    assert!(service.session(doc).unwrap().is_dirty());
    let lines: Vec<_> = service.session(doc).unwrap().document().lines().collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].style, b"YTPlainBox");
    assert_eq!(
        lines[0].text,
        b"{\\c&HFFFFFF&\\1a&H0&\\3c&H080808&\\3a&H3F&\\k50}Hello {\\k150}there"
    );
}

// parity: Files.RefusedYouTubeTimedTextSaysWhyAndChangesNothing
#[test]
fn refused_youtube_timed_text_says_why_and_changes_nothing() {
    let disk = Disk::default();
    disk.set("/a.ass", K_ASS.as_bytes());
    disk.set("/bad.srv3", b"<timedtext><body><p>x</s></body></timedtext>");
    let mut service = DocumentFiles::new(disk, NullPort);
    service.set_import_hook(srv3_import_hook());

    let staged = service
        .stage_open(&DestinationKey::new("/a.ass"))
        .expect("stage ass");
    let doc = service.activate(staged).expect("activate ass");
    let l0 = service
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    assert!(
        service
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"work".to_vec())
    );

    let failed = service
        .stage_open(&DestinationKey::new("/bad.srv3"))
        .expect_err("malformed srv3");
    assert_eq!(failed.reason, OpenError::MalformedSrv3);
    let detail = failed.detail.expect("srv3 error detail");
    assert!(
        detail.starts_with("The 'p' start tag does not match the end tag of 's'."),
        "{detail}"
    );
    assert_eq!(
        service.session(doc).unwrap().draft_text(),
        Some(b"work".as_slice())
    );
}

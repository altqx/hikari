#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{Command, DocumentId, DocumentSession, Selection};
use hikari_matroska::{
    AttachmentReadLimits, EbmlMatroskaPort, MatroskaAttachment, MatroskaError, MatroskaFailure,
    MatroskaLoadState, MatroskaPort, MatroskaSubtitles, MatroskaTrack,
};
use hikari_subtitle::SubtitleFormat;
use hikari_workspace::{
    MatroskaImportAction, MatroskaImportNotice, MatroskaTabImporter, MkvDirtyChoice, SaveRoute,
    TabEntry, Workspace, save_ass_safely,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-mkv-import-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ebml_vint_size(len: usize) -> Vec<u8> {
    if len < 0x7f {
        vec![0x80 | (len as u8)]
    } else if len < 0x3fff {
        vec![0x40 | ((len >> 8) as u8), (len & 0xff) as u8]
    } else {
        vec![
            0x20 | ((len >> 16) as u8),
            ((len >> 8) & 0xff) as u8,
            (len & 0xff) as u8,
        ]
    }
}

fn ebml_elem(id: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(id.len() + 4 + payload.len());
    out.extend_from_slice(id);
    out.extend_from_slice(&ebml_vint_size(payload.len()));
    out.extend_from_slice(payload);
    out
}

fn ebml_uint(id: &[u8], v: u64) -> Vec<u8> {
    let bytes = v.to_be_bytes();
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    ebml_elem(id, &bytes[start..])
}

fn ebml_str(id: &[u8], s: &[u8]) -> Vec<u8> {
    ebml_elem(id, s)
}

fn ebml_header() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(ebml_uint(&[0x42, 0x86], 1));
    body.extend(ebml_uint(&[0x42, 0xf7], 1));
    body.extend(ebml_uint(&[0x42, 0xf2], 4));
    body.extend(ebml_uint(&[0x42, 0xf3], 8));
    body.extend(ebml_str(&[0x42, 0x82], b"matroska"));
    body.extend(ebml_uint(&[0x42, 0x87], 4));
    body.extend(ebml_uint(&[0x42, 0x85], 2));
    ebml_elem(&[0x1a, 0x45, 0xdf, 0xa3], &body)
}

fn write_cfr_mkv(path: &Path) {
    let mut info = Vec::new();
    info.extend(ebml_uint(&[0x2a, 0xd7, 0xb1], 1_000_000));
    let mut seg = Vec::new();
    seg.extend(ebml_elem(&[0x15, 0x49, 0xa9, 0x66], &info));
    let mut track = Vec::new();
    track.extend(ebml_uint(&[0xd7], 1));
    track.extend(ebml_uint(&[0x73, 0xc5], 1));
    track.extend(ebml_uint(&[0x83], 1));
    track.extend(ebml_str(&[0x86], b"V_VP8"));
    let tracks = ebml_elem(&[0x16, 0x54, 0xae, 0x6b], &ebml_elem(&[0xae], &track));
    seg.extend(tracks);
    let mut out = ebml_header();
    out.extend(ebml_elem(&[0x18, 0x53, 0x80, 0x67], &seg));
    fs::write(path, out).expect("write cfr.mkv");
}

fn block_group(track_num: u8, rel_ts: i16, duration_ms: u64, data: &[u8]) -> Vec<u8> {
    let mut block = Vec::with_capacity(4 + data.len());
    block.push(0x80 | track_num);
    block.extend_from_slice(&rel_ts.to_be_bytes());
    block.push(0);
    block.extend_from_slice(data);
    let mut bg = Vec::new();
    bg.extend(ebml_elem(&[0xa1], &block));
    bg.extend(ebml_uint(&[0x9b], duration_ms));
    ebml_elem(&[0xa0], &bg)
}

fn write_mkvextract_mkv(path: &Path) {
    let ass_private = b"[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 240\nYCbCr Matrix: TV.601\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

    let mut info = Vec::new();
    info.extend(ebml_uint(&[0x2a, 0xd7, 0xb1], 1_000_000));
    let mut seg = Vec::new();
    seg.extend(ebml_elem(&[0x15, 0x49, 0xa9, 0x66], &info));

    let mut track_entries = Vec::new();
    let mut t0 = Vec::new();
    t0.extend(ebml_uint(&[0xd7], 1));
    t0.extend(ebml_uint(&[0x73, 0xc5], 1));
    t0.extend(ebml_uint(&[0x83], 1));
    t0.extend(ebml_str(&[0x86], b"V_VP8"));
    track_entries.extend(ebml_elem(&[0xae], &t0));

    let mut t1 = Vec::new();
    t1.extend(ebml_uint(&[0xd7], 2));
    t1.extend(ebml_uint(&[0x73, 0xc5], 2));
    t1.extend(ebml_uint(&[0x83], 0x11));
    t1.extend(ebml_str(&[0x86], b"S_TEXT/ASS"));
    t1.extend(ebml_str(&[0x53, 0x6e], b"Signs"));
    t1.extend(ebml_str(&[0x22, 0xb5, 0x9c], b"eng"));
    t1.extend(ebml_elem(&[0x63, 0xa2], ass_private));
    track_entries.extend(ebml_elem(&[0xae], &t1));

    let mut t2 = Vec::new();
    t2.extend(ebml_uint(&[0xd7], 3));
    t2.extend(ebml_uint(&[0x73, 0xc5], 3));
    t2.extend(ebml_uint(&[0x83], 0x11));
    t2.extend(ebml_str(&[0x86], b"S_TEXT/UTF8"));
    t2.extend(ebml_str(&[0x53, 0x6e], b"Full"));
    t2.extend(ebml_str(&[0x22, 0xb5, 0x9c], b"pol"));
    track_entries.extend(ebml_elem(&[0xae], &t2));

    seg.extend(ebml_elem(&[0x16, 0x54, 0xae, 0x6b], &track_entries));

    let mut cluster = Vec::new();
    cluster.extend(ebml_uint(&[0xe7], 0));
    cluster.extend(block_group(2, 200, 400, b"1,0,Default,,0,0,0,,Sign one"));
    cluster.extend(block_group(3, 500, 1000, b"Pierwsza"));
    cluster.extend(block_group(
        2,
        1230,
        500,
        b"2,1,Default,Actor,0,0,0,,Sign two",
    ));
    seg.extend(ebml_elem(&[0x1f, 0x43, 0xb6, 0x75], &cluster));

    let mut out = ebml_header();
    out.extend(ebml_elem(&[0x18, 0x53, 0x80, 0x67], &seg));
    fs::write(path, out).expect("write mkvextract.mkv");
}

fn ensure_mkv(dir: &TempDir, name: &str) -> PathBuf {
    let path = dir.path().join(name);
    if !path.exists() {
        if name.eq_ignore_ascii_case("mkvextract.mkv") {
            write_mkvextract_mkv(&path);
        } else {
            write_cfr_mkv(&path);
        }
    }
    path
}

fn minimal_ass(dialogue: &str) -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 240\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
         OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, \
         Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         {dialogue}"
    )
}

fn write_ass_file(dir: &TempDir, name: &str, dialogue: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, minimal_ass(dialogue)).expect("write ass");
    path
}

fn open_file(
    workspace: &mut Workspace,
    tabs: &mut BTreeMap<DocumentId, TabEntry>,
    path: &Path,
) -> DocumentId {
    let bytes = fs::read(path).expect("read ass");
    let mut session = DocumentSession::from_loaded(load_ass(&bytes));
    let first_id = session.document().lines().next().map(|l| l.id);
    if let Some(id) = first_id {
        let mut sel = Selection::default();
        sel.selected.insert(id);
        sel.active = Some(id);
        session.set_selection(sel);
    }
    let title = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("subtitles.ass")
        .to_owned();
    let id = workspace.add(title);
    tabs.insert(id, TabEntry::from_file(path.to_path_buf(), session));
    workspace.set_editing_target(id);
    id
}

fn duplicate_first_line(session: &mut DocumentSession) {
    let first = session
        .document()
        .lines()
        .next()
        .expect("first line")
        .clone();
    let rev = session.revision();
    session
        .run(Command {
            name: b"Duplicate lines".to_vec(),
            expected_revision: rev,
            touches: BTreeSet::from([first.id]),
            keep_groups: false,
            apply: move |doc: &mut hikari_subtitle::Document<hikari_subtitle::SharedLine>| {
                doc.insert_line_after(first.id, &first).is_some()
            },
        })
        .expect("duplicate line");
}

struct ControllablePort {
    inner: EbmlMatroskaPort,
    fail_next_tracks: RefCell<bool>,
}

impl ControllablePort {
    fn new() -> Self {
        Self {
            inner: EbmlMatroskaPort::default(),
            fail_next_tracks: RefCell::new(false),
        }
    }

    fn simulate_helper_drop_next(&self) {
        *self.fail_next_tracks.borrow_mut() = true;
    }
}

impl MatroskaPort for ControllablePort {
    fn subtitle_tracks(
        &self,
        path: &str,
        done: Box<dyn FnOnce(Result<Vec<MatroskaTrack>, MatroskaError>)>,
    ) {
        if self.fail_next_tracks.replace(false) {
            done(Err(MatroskaError {
                failure: MatroskaFailure::Failed,
                text: "helper stopped".to_owned(),
            }));
            return;
        }
        self.inner.subtitle_tracks(path, done);
    }

    fn subtitles(
        &self,
        path: &str,
        track: i32,
        progress: Box<dyn FnMut(i64, i64)>,
        done: Box<dyn FnOnce(Result<MatroskaSubtitles, MatroskaError>)>,
    ) {
        self.inner.subtitles(path, track, progress, done);
    }

    fn attachments(
        &self,
        path: &str,
        limits: AttachmentReadLimits,
        done: Box<dyn FnOnce(Result<Vec<MatroskaAttachment>, MatroskaError>)>,
    ) {
        self.inner.attachments(path, limits, done);
    }

    fn cancel(&self) {
        self.inner.cancel();
    }
}

const EXPECTED_MKVEXTRACT_SIGNS: &str = "\
[Script Info]\r\n\
ScriptType: v4.00+\r\n\
PlayResX: 320\r\n\
PlayResY: 240\r\n\
YCbCr Matrix: TV.601\r\n\
\r\n\
[V4+ Styles]\r\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n\
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\r\n\
\r\n\
[Events]\r\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\
Dialogue: 0,0:00:00.20,0:00:00.60,Default,,0,0,0,,Sign one\r\n\
Dialogue: 1,0:00:01.23,0:00:01.73,Default,Actor,0,0,0,,Sign two\r\n";

// parity: ShellTest::matroskaSubtitlesLoadIntoTheTab
#[test]
fn matroska_subtitles_load_into_the_tab() {
    let dir = TempDir::new("tab");
    let subs = write_ass_file(
        &dir,
        "mkvtab.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,before\n",
    );
    let mut workspace = Workspace::new();
    let mut tabs = BTreeMap::new();
    let before = open_file(&mut workspace, &mut tabs, &subs);

    let port = Rc::new(ControllablePort::new());
    let mut importer = MatroskaTabImporter::new(Rc::clone(&port));
    assert!(!MatroskaTabImporter::<ControllablePort>::available(
        None, false
    ));

    let upper = dir.path().join("upper.MKV");
    write_cfr_mkv(&upper);
    let upper_str = upper.to_string_lossy().into_owned();
    assert!(MatroskaTabImporter::<ControllablePort>::available(
        Some(&upper_str),
        true
    ));
    assert_eq!(
        importer.start_from_video(Some(&upper_str), true, &workspace, &tabs, false),
        MatroskaImportAction::Started
    );
    assert_eq!(
        importer.notice(),
        Some(MatroskaImportNotice::NoSubtitleTracks)
    );
    assert_eq!(
        importer.notice().unwrap().default_message(),
        "The file does not contain any subtitle tracks."
    );
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.editing_target(), Some(before));

    let mkv = ensure_mkv(&dir, "mkvextract.mkv");
    let mkv_str = mkv.to_string_lossy().into_owned();
    assert!(MatroskaTabImporter::<ControllablePort>::available(
        Some(&mkv_str),
        true
    ));
    duplicate_first_line(&mut tabs.get_mut(&before).unwrap().session);
    assert!(tabs[&before].session.is_dirty());

    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, false),
        MatroskaImportAction::AskedDirtyPrompt
    );
    assert!(importer.dirty_prompt_shown());
    assert_eq!(
        importer.answer_dirty_prompt(MkvDirtyChoice::Cancel, &workspace, &mut tabs, |_, _| true),
        MatroskaImportAction::Cancelled
    );
    assert!(!importer.dirty_prompt_shown());
    assert_eq!(importer.state(), MatroskaLoadState::Idle);

    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, false),
        MatroskaImportAction::AskedDirtyPrompt
    );
    assert_eq!(
        importer.answer_dirty_prompt(MkvDirtyChoice::Load, &workspace, &mut tabs, |_, _| true),
        MatroskaImportAction::Started
    );
    assert!(importer.chooser_opened());
    assert_eq!(importer.chooser_title(), "Choose the subtitle track");
    assert_eq!(
        importer.chooser_labels(),
        vec!["1 Signs (eng, ass)", "2 Full (pol, srt)"]
    );
    importer.cancel();
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.editing_target(), Some(before));
    assert!(tabs[&before].session.is_dirty());

    port.simulate_helper_drop_next();
    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, true),
        MatroskaImportAction::Started
    );
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.editing_target(), Some(before));

    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, false),
        MatroskaImportAction::AskedDirtyPrompt
    );
    assert_eq!(
        importer.answer_dirty_prompt(MkvDirtyChoice::Save, &workspace, &mut tabs, |_, entry| {
            let path = entry.path.clone().expect("path");
            save_ass_safely(&path, &mut entry.session).is_ok()
        }),
        MatroskaImportAction::Started
    );
    assert!(importer.chooser_opened());
    importer.choose_current();
    let ass_id = importer
        .apply_pending_loaded(&mut workspace, &mut tabs, Some(&mkv_str))
        .expect("loaded ass");
    assert_ne!(ass_id, before);
    let saved_text = fs::read_to_string(&subs).expect("read saved subs");
    assert_eq!(saved_text.matches(",before").count(), 2);
    assert_eq!(importer.state(), MatroskaLoadState::Idle);

    let loaded = &tabs[&ass_id];
    let encoded = encode_ass(loaded.session.document().parts(), SaveOptions::default());
    assert_eq!(
        String::from_utf8(encoded).expect("utf8"),
        EXPECTED_MKVEXTRACT_SIGNS
    );
    assert!(loaded.session.is_dirty());
    assert!(loaded.untitled);
    assert_eq!(workspace.title(ass_id), Some("mkvextract.ass"));
    assert_eq!(loaded.save_route(), SaveRoute::Dialog);
    assert_eq!(
        loaded.save_dialog_file.as_deref(),
        Some(mkv.parent().unwrap().join("mkvextract").as_path())
    );

    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, false),
        MatroskaImportAction::AskedDirtyPrompt
    );
    assert_eq!(
        importer.answer_dirty_prompt(MkvDirtyChoice::Load, &workspace, &mut tabs, |_, _| true),
        MatroskaImportAction::Started
    );
    assert!(importer.chooser_opened());
    importer.set_chooser_row(1);
    importer.choose_current();
    let srt_id = importer
        .apply_pending_loaded(&mut workspace, &mut tabs, Some(&mkv_str))
        .expect("loaded srt");
    assert_ne!(srt_id, ass_id);
    let srt = &tabs[&srt_id];
    assert_eq!(srt.session.document().parts().format, SubtitleFormat::Srt);
    assert_eq!(srt.session.document().lines().count(), 1);
    let srt_line = srt.session.document().lines().next().expect("srt line");
    assert_eq!(srt_line.text, b"Pierwsza");
    assert_eq!(srt_line.start.value.microseconds(), 500_000);
    assert_eq!(srt_line.end.value.microseconds(), 1_500_000);
    assert_eq!(workspace.title(srt_id), Some("mkvextract.srt"));

    let edited = srt_id;
    let tab_count = workspace.tabs().len();
    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, false),
        MatroskaImportAction::AskedDirtyPrompt
    );
    assert_eq!(
        importer.answer_dirty_prompt(MkvDirtyChoice::Load, &workspace, &mut tabs, |_, _| true),
        MatroskaImportAction::Started
    );
    duplicate_first_line(&mut tabs.get_mut(&edited).unwrap().session);
    importer.choose_current();
    let after_edit_id = importer
        .apply_pending_loaded(&mut workspace, &mut tabs, Some(&mkv_str))
        .expect("loaded new tab after concurrent edit");
    assert_ne!(after_edit_id, edited);
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.tabs().len(), tab_count + 1);
    assert!(tabs.contains_key(&edited));
    assert_eq!(tabs[&edited].session.document().lines().count(), 2);

    workspace.set_editing_target(edited);
    assert_eq!(workspace.editing_target(), Some(edited));
    let active_line = tabs[&edited].session.document().lines().next().unwrap().id;
    assert!(
        tabs.get_mut(&edited)
            .unwrap()
            .session
            .edit_draft_text(active_line, b"before".to_vec())
    );
    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, false),
        MatroskaImportAction::AskedDirtyPrompt
    );
    assert_eq!(
        importer.answer_dirty_prompt(MkvDirtyChoice::Load, &workspace, &mut tabs, |_, _| true),
        MatroskaImportAction::Started
    );
    importer.choose_current();
    let drafted = importer
        .apply_pending_loaded(&mut workspace, &mut tabs, Some(&mkv_str))
        .expect("replaces tab with unchanged pre-existing draft");
    assert_ne!(drafted, edited);
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.tabs().len(), tab_count + 1);
    assert!(!tabs.contains_key(&edited));

    workspace.set_editing_target(drafted);
    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, false),
        MatroskaImportAction::AskedDirtyPrompt
    );
    assert_eq!(
        importer.answer_dirty_prompt(MkvDirtyChoice::Load, &workspace, &mut tabs, |_, _| true),
        MatroskaImportAction::Started
    );
    let draft_line = tabs[&drafted].session.document().lines().next().unwrap().id;
    assert!(
        tabs.get_mut(&drafted)
            .unwrap()
            .session
            .edit_draft_text(draft_line, b"typed".to_vec())
    );
    importer.choose_current();
    let after_draft_id = importer
        .apply_pending_loaded(&mut workspace, &mut tabs, Some(&mkv_str))
        .expect("keeps tab with newly typed draft");
    assert_ne!(after_draft_id, drafted);
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.tabs().len(), tab_count + 2);
    assert_eq!(
        tabs[&drafted].session.draft_text(),
        Some(b"typed".as_slice())
    );

    assert!(tabs.get_mut(&drafted).unwrap().session.commit_draft());
    workspace.set_editing_target(drafted);
    let lines = tabs[&drafted].session.document().lines().count();
    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, false),
        MatroskaImportAction::AskedDirtyPrompt
    );
    assert_eq!(
        importer.answer_dirty_prompt(MkvDirtyChoice::Load, &workspace, &mut tabs, |_, _| true),
        MatroskaImportAction::Started
    );
    let cfr_str = ensure_mkv(&dir, "cfr.mkv").to_string_lossy().into_owned();
    importer.choose_current();
    let after_video_switch = importer
        .apply_pending_loaded(&mut workspace, &mut tabs, Some(&cfr_str))
        .expect("keeps tab when video changed meanwhile");
    assert_ne!(after_video_switch, drafted);
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.tabs().len(), tab_count + 3);
    assert_eq!(tabs[&drafted].session.document().lines().count(), lines);
}

// parity: ShellTest::anMkvOpenedOnHomeKeepsADocumentOpenedMeanwhile
#[test]
fn an_mkv_opened_on_home_keeps_a_document_opened_meanwhile() {
    let dir = TempDir::new("home");
    let mut workspace = Workspace::new();
    let mut tabs = BTreeMap::new();
    let port = Rc::new(EbmlMatroskaPort::default());
    let mut importer = MatroskaTabImporter::new(port);

    assert!(workspace.editing_target().is_none());
    let mkv_str = ensure_mkv(&dir, "mkvextract.mkv")
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        importer.start_from_open_subtitles(&mkv_str, None, &workspace, &tabs),
        MatroskaImportAction::Started
    );
    assert!(importer.chooser_opened());
    assert_eq!(importer.origin_label(), "home");

    let home_ass = write_ass_file(
        &dir,
        "home.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,kept\n",
    );
    let opened = open_file(&mut workspace, &mut tabs, &home_ass);
    importer.choose_current();
    let loaded = importer
        .apply_pending_loaded(&mut workspace, &mut tabs, None)
        .expect("loaded mkv track");
    assert_ne!(loaded, opened);
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.tabs().len(), 2);
    assert!(tabs.contains_key(&opened));
    assert_eq!(tabs[&opened].session.document().lines().count(), 1);
    assert_eq!(workspace.title(loaded), Some("mkvextract.ass"));
}

// parity: ShellTest::anMkvReadKeepsATabReloadedMeanwhile
#[test]
fn an_mkv_read_keeps_a_tab_reloaded_meanwhile() {
    let dir = TempDir::new("reload");
    let subs = write_ass_file(
        &dir,
        "mkvreload.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,disk\n",
    );
    let mut workspace = Workspace::new();
    let mut tabs = BTreeMap::new();
    let reloaded = open_file(&mut workspace, &mut tabs, &subs);

    let mkv_str = ensure_mkv(&dir, "mkvextract.mkv")
        .to_string_lossy()
        .into_owned();
    let port = Rc::new(EbmlMatroskaPort::default());
    let mut importer = MatroskaTabImporter::new(port);
    let tab_count = workspace.tabs().len();
    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, true),
        MatroskaImportAction::Started
    );
    assert!(importer.chooser_opened());

    let bytes = fs::read(&subs).expect("reload disk");
    let entry = tabs.get_mut(&reloaded).unwrap();
    entry.session = DocumentSession::from_loaded(load_ass(&bytes));
    entry.reload_epoch += 1;

    importer.choose_current();
    let loaded = importer
        .apply_pending_loaded(&mut workspace, &mut tabs, Some(&mkv_str))
        .expect("loaded mkv track");
    assert_ne!(loaded, reloaded);
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.tabs().len(), tab_count + 1);
    assert!(tabs.contains_key(&reloaded));
    assert_eq!(tabs[&reloaded].session.document().lines().count(), 1);
}

// parity: ShellTest::anMkvReadReplacesATabLeftAndComeBackTo
#[test]
fn an_mkv_read_replaces_a_tab_left_and_come_back_to() {
    let dir = TempDir::new("back");
    let subs = write_ass_file(
        &dir,
        "mkvback.ass",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,disk\n",
    );
    let mut workspace = Workspace::new();
    let mut tabs = BTreeMap::new();
    let source = open_file(&mut workspace, &mut tabs, &subs);

    let mkv_str = ensure_mkv(&dir, "mkvextract.mkv")
        .to_string_lossy()
        .into_owned();
    let port = Rc::new(EbmlMatroskaPort::default());
    let mut importer = MatroskaTabImporter::new(port);
    assert_eq!(
        importer.start_from_video(Some(&mkv_str), true, &workspace, &tabs, true),
        MatroskaImportAction::Started
    );
    assert!(importer.chooser_opened());

    let other = workspace.add("Untitled");
    tabs.insert(other, TabEntry::untitled(DocumentSession::new_empty_ass()));
    workspace.set_editing_target(other);
    let total_tabs = workspace.tabs().len();
    workspace.set_editing_target(source);

    importer.choose_current();
    let loaded = importer
        .apply_pending_loaded(&mut workspace, &mut tabs, Some(&mkv_str))
        .expect("replaced source tab");
    assert_ne!(loaded, source);
    assert!(!tabs.contains_key(&source));
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.tabs().len(), total_tabs);
    assert_eq!(workspace.editing_target(), Some(loaded));
    assert_eq!(workspace.title(loaded), Some("mkvextract.ass"));
}

// parity: ShellTest::openingAnMkvFromOpenSubtitlesLoadsItsTrack
#[test]
fn opening_an_mkv_from_open_subtitles_loads_its_track() {
    let dir = TempDir::new("open-subs");
    let mut workspace = Workspace::new();
    let mut tabs = BTreeMap::new();
    let initial = workspace.add("Untitled");
    tabs.insert(
        initial,
        TabEntry::untitled(DocumentSession::new_empty_ass()),
    );
    workspace.set_editing_target(initial);

    let mkv = ensure_mkv(&dir, "mkvextract.mkv");
    let mkv_str = mkv.to_string_lossy().into_owned();
    let port = Rc::new(EbmlMatroskaPort::default());
    let mut importer = MatroskaTabImporter::new(port);

    assert_eq!(workspace.tabs().len(), 1);
    assert!(tabs[&initial].untitled);
    assert_eq!(
        importer.start_from_open_subtitles(&mkv_str, Some(&mkv_str), &workspace, &tabs),
        MatroskaImportAction::Started
    );
    assert!(!importer.dirty_prompt_shown());
    assert!(importer.chooser_opened());
    assert_eq!(
        importer.chooser_labels(),
        vec!["1 Signs (eng, ass)", "2 Full (pol, srt)"]
    );

    importer.choose_current();
    let first = importer
        .apply_pending_loaded(&mut workspace, &mut tabs, Some(&mkv_str))
        .expect("loaded track");
    assert_eq!(importer.state(), MatroskaLoadState::Idle);
    assert_eq!(workspace.tabs().len(), 1);
    assert_eq!(workspace.editing_target(), Some(first));
    assert_eq!(workspace.title(first), Some("mkvextract.ass"));
    let encoded = encode_ass(
        tabs[&first].session.document().parts(),
        SaveOptions::default(),
    );
    assert_eq!(
        String::from_utf8(encoded).expect("utf8"),
        EXPECTED_MKVEXTRACT_SIGNS
    );
    assert!(tabs[&first].session.is_dirty());
    assert!(tabs[&first].untitled);
    assert_eq!(
        tabs[&first].save_dialog_file.as_deref(),
        Some(mkv.parent().unwrap().join("mkvextract").as_path())
    );
}

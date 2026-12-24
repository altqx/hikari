use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hikari_document::{DocumentTime, DraftChange, RecoveryContent, RecoveryStore};
use hikari_subtitle::DetailsChange;

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-recovery-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn content(text: &str, written_ms: u64) -> RecoveryContent {
    RecoveryContent {
        extension: "ass".to_owned(),
        title: "Episode 1.ass".to_owned(),
        original_path: "/subs/Episode 1.ass".to_owned(),
        written_ms,
        bytes: text.as_bytes().to_vec(),
        draft_row: None,
        draft: None,
        frame_rate: None,
        files: Vec::new(),
    }
}

fn text_of(c: &RecoveryContent) -> String {
    String::from_utf8(c.bytes.clone()).expect("utf8 recovery bytes")
}

#[test]
fn keeps_the_last_three_generations() {
    let dir = TempDir::new("three");
    let store = RecoveryStore::new(dir.path().to_path_buf(), "first".into(), 3);
    for i in 1..=4u64 {
        store
            .write("doc", &content(&format!("v{i}"), i))
            .expect("write generation");
    }
    let later = RecoveryStore::new(dir.path().to_path_buf(), "second".into(), 3);
    let left = later.leftovers(|_| true);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].generations, vec![2, 3, 4]);
    assert_eq!(text_of(&left[0].latest), "v4");
    assert_eq!(left[0].latest.title, "Episode 1.ass");
    assert!(!dir.path().join("doc").join("1").exists());
    assert_eq!(text_of(&later.read("doc", 2).expect("read gen 2")), "v2");
}

fn qt_field(out: &mut Vec<u8>, name: &str, value: &[u8]) {
    out.extend_from_slice(format!("{name} {}\n", value.len()).as_bytes());
    out.extend_from_slice(value);
    out.push(b'\n');
}

fn qt_fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(1_469_598_103_934_665_603, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(1_099_511_628_211)
    })
}

fn qt_meta(bytes: &[u8], written_ms: u64) -> Vec<u8> {
    let mut meta = Vec::new();
    qt_field(&mut meta, "format", b"hikari-recovery 1");
    qt_field(&mut meta, "extension", b"ass");
    qt_field(&mut meta, "title", b"Episode 1.ass");
    qt_field(&mut meta, "original", b"/subs/Episode 1.ass");
    qt_field(&mut meta, "written", written_ms.to_string().as_bytes());
    qt_field(&mut meta, "size", bytes.len().to_string().as_bytes());
    qt_field(&mut meta, "hash", qt_fnv1a(bytes).to_string().as_bytes());
    meta
}

fn qt_manifest(session: &str, generations: &str) -> Vec<u8> {
    let mut manifest = Vec::new();
    qt_field(&mut manifest, "format", b"hikari-recovery 1");
    qt_field(&mut manifest, "session", session.as_bytes());
    qt_field(&mut manifest, "generations", generations.as_bytes());
    manifest
}

#[test]
fn bundles_match_qt_final_recovery_store_byte_for_byte() {
    let dir = TempDir::new("qt-layout");
    let bundle = dir.path().join("qt-doc");
    for (generation, text, written) in [(1, "q1", 1_000u64), (2, "q2", 2_000)] {
        let gen_dir = bundle.join(generation.to_string());
        std::fs::create_dir_all(&gen_dir).expect("qt generation dir");
        std::fs::write(gen_dir.join("content"), text).expect("qt content");
        std::fs::write(gen_dir.join("meta"), qt_meta(text.as_bytes(), written)).expect("qt meta");
    }
    std::fs::write(bundle.join("manifest"), qt_manifest("crashed", "1 2")).expect("qt manifest");
    let rust = RecoveryStore::new(dir.path().to_path_buf(), "second".into(), 3);
    let left = rust.leftovers(|_| true);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].generations, vec![1, 2]);
    assert_eq!(text_of(&left[0].latest), "q2");
    assert_eq!(text_of(&rust.read("qt-doc", 1).expect("qt gen 1")), "q1");

    let store = RecoveryStore::new(dir.path().to_path_buf(), "first".into(), 3);
    store.write("doc", &content("v1", 1_000)).expect("write 1");
    store.write("doc", &content("v2", 2_000)).expect("write 2");
    let ours = dir.path().join("doc");
    assert_eq!(
        std::fs::read(ours.join("manifest")).expect("manifest"),
        qt_manifest("first", "1 2")
    );
    assert_eq!(
        std::fs::read(ours.join("2").join("meta")).expect("meta"),
        qt_meta(b"v2", 2_000)
    );
    assert_eq!(
        std::fs::read(ours.join("2").join("content")).expect("content"),
        b"v2"
    );

    std::fs::rename(ours.join("2").join("meta"), ours.join("2.meta")).expect("move meta");
    std::fs::rename(ours.join("2").join("content"), ours.join("2.sub")).expect("move sub");
    std::fs::remove_dir(ours.join("2")).expect("drop gen dir");
    std::fs::write(ours.join("manifest"), qt_manifest("first", "1,2")).expect("beta.7 manifest");
    let beta7 = rust.read("doc", 2).expect("beta.7 generation");
    assert_eq!(text_of(&beta7), "v2");
    let listed = rust.leftovers(|_| true);
    let doc = listed
        .iter()
        .find(|e| e.key == "doc")
        .expect("beta.7 bundle");
    assert_eq!(doc.generations, vec![1, 2]);
}

#[test]
fn drafts_and_text_survive_exactly() {
    let dir = TempDir::new("drafts");
    let store = RecoveryStore::new(dir.path().to_path_buf(), "first".into(), 3);
    let mut c = content("[Events]\n", 1_000);
    c.title = "line\nbreak".to_owned();
    c.draft_row = Some(3);
    c.draft = Some(DraftChange {
        text: Some(b"typed\nnot committed".to_vec()),
        start: Some(DocumentTime::from_microseconds(1_500_000)),
        margin_vertical: Some(12),
        ..DraftChange::default()
    });
    c.frame_rate = Some((24000, 1001));
    store.write("doc", &c).expect("write draft");

    let back = RecoveryStore::new(dir.path().to_path_buf(), "second".into(), 3)
        .leftovers(|_| true)
        .remove(0)
        .latest;
    assert_eq!(back.title, "line\nbreak");
    assert_eq!(back.draft_row, Some(3));
    let draft = back.draft.expect("draft restored");
    assert_eq!(
        draft.text.as_deref(),
        Some(b"typed\nnot committed".as_slice())
    );
    assert_eq!(draft.start.map(|t| t.microseconds()), Some(1_500_000));
    assert_eq!(draft.end, None);
    assert_eq!(draft.margin_vertical, Some(12));
    assert_eq!(back.frame_rate, Some((24000, 1001)));
}

#[test]
fn metadata_draft_fields_survive_exactly() {
    let dir = TempDir::new("meta");
    let store = RecoveryStore::new(dir.path().to_path_buf(), "first".into(), 3);
    let details = DetailsChange {
        speaker: Some(Some("Nadja, off".to_owned())),
        status: Some(None),
        forced: Some(true),
        sound: None,
    };
    let mut c = content("[Events]\n", 1_000);
    c.draft_row = Some(0);
    c.draft = Some(DraftChange {
        details: details.clone(),
        comment: Some(true),
        layer: Some(-3),
        style: Some(b"Sign, top".to_vec()),
        actor: Some(b"Ayumu".to_vec()),
        effect: Some(Vec::new()),
        start_frame: Some(Some(42)),
        end_frame: Some(None),
        ..DraftChange::default()
    });
    store.write("doc", &c).expect("write metadata draft");

    let back = RecoveryStore::new(dir.path().to_path_buf(), "second".into(), 3)
        .leftovers(|_| true)
        .remove(0)
        .latest;
    let draft = back.draft.expect("draft restored");
    assert_eq!(draft.comment, Some(true));
    assert_eq!(draft.layer, Some(-3));
    assert_eq!(draft.style.as_deref(), Some(b"Sign, top".as_slice()));
    assert_eq!(draft.actor.as_deref(), Some(b"Ayumu".as_slice()));
    assert_eq!(draft.effect.as_deref(), Some(b"".as_slice()));
    assert_eq!(draft.start_frame, Some(Some(42)));
    assert_eq!(draft.end_frame, Some(None));
    assert_eq!(draft.margin_left, None);
    assert_eq!(draft.details, details);
}

#[test]
fn a_corrupt_generation_falls_back_to_the_previous_one() {
    let dir = TempDir::new("corrupt");
    let store = RecoveryStore::new(dir.path().to_path_buf(), "first".into(), 3);
    store
        .write("doc", &content("good", 1_000))
        .expect("write 1");
    store
        .write("doc", &content("newer", 2_000))
        .expect("write 2");
    std::fs::write(dir.path().join("doc").join("2").join("content"), b"torn")
        .expect("corrupt gen 2");

    let left = RecoveryStore::new(dir.path().to_path_buf(), "second".into(), 3).leftovers(|_| true);
    assert_eq!(left.len(), 1);
    assert_eq!(text_of(&left[0].latest), "good");
}

#[test]
fn only_ended_other_sessions_are_leftovers() {
    let dir = TempDir::new("sessions");
    let crashed = RecoveryStore::new(dir.path().to_path_buf(), "crashed".into(), 3);
    let running = RecoveryStore::new(dir.path().to_path_buf(), "running".into(), 3);
    crashed.write("a", &content("a", 1_000)).expect("write a");
    running.write("b", &content("b", 1_000)).expect("write b");
    let me = RecoveryStore::new(dir.path().to_path_buf(), "me".into(), 3);
    me.write("c", &content("c", 1_000)).expect("write c");

    let left = me.leftovers(|s| s == "crashed");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].key, "a");
    me.discard("a");
    assert!(me.leftovers(|s| s == "crashed").is_empty());
}

#[test]
fn bundles_lists_every_sessions_work_newest_first() {
    let dir = TempDir::new("bundles");
    let me = RecoveryStore::new(dir.path().to_path_buf(), "me".into(), 3);
    RecoveryStore::new(dir.path().to_path_buf(), "other".into(), 3)
        .write("a", &content("a", 1))
        .expect("write a");
    me.write("b", &content("b", 2)).expect("write b");
    std::fs::create_dir_all(dir.path().join("sessions")).expect("create sessions dir");

    let all = me.bundles();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].key, "b");
    assert_eq!(all[1].key, "a");
}

#[test]
fn old_generations_are_pruned() {
    let dir = TempDir::new("prune");
    let store = RecoveryStore::new(dir.path().to_path_buf(), "first".into(), 3);
    let now = SystemTime::now();
    let ms = |t: SystemTime| {
        t.duration_since(UNIX_EPOCH)
            .expect("after epoch")
            .as_millis() as u64
    };
    let day = Duration::from_secs(24 * 3600);
    store
        .write("old", &content("old", ms(now - day * 31)))
        .expect("write old");
    store
        .write("mixed", &content("older", ms(now - day * 40)))
        .expect("write older");
    store
        .write(
            "mixed",
            &content("recent", ms(now - Duration::from_secs(3600))),
        )
        .expect("write recent");

    let later = RecoveryStore::new(dir.path().to_path_buf(), "second".into(), 3);
    later.prune(now, day * 30);
    let left = later.leftovers(|_| true);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].key, "mixed");
    assert_eq!(left[0].generations, vec![2]);
    assert_eq!(left[0].session, "first");
}

#[test]
fn capacity_zero_disables_autosave() {
    let dir = TempDir::new("disabled");
    let store = RecoveryStore::new(dir.path().to_path_buf(), "first".into(), 0);
    assert!(!store.enabled());
    assert!(store.write("doc", &content("x", 1_000)).is_err());
}

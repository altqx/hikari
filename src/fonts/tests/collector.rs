mod common;

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use flate2::read::DeflateDecoder;
use hikari_ass::load_ass;
use hikari_fonts::{
    CollectedFont, CollectorAction, CollectorDocument, CollectorOutput, FixturePlacement,
    FolderCollectorOutput, FontCollection, FontCollector, FontError, FontReport, FontRequest,
    FontServiceEnvironment, FontServicePort, NameMatch, Note, NoteKind, ReimportCheck,
    ResolvedFace, SelectionStage, SystemFace, UsedFaceStatus, ZipCollectorOutput,
    owns_placed_fixture, parse_tags, place_fixture_file, remove_fixture_file, scan, variant_key,
};
use hikari_subtitle::{Document, Record, SectionKind, SharedLine};

use common::{
    FakeFace, FakeFonts, TempDir, build_ass_script, fixture_base_bold_ttf, fixture_base_ttf,
    fixture_collection_ttc, fixture_legacy_ttf, fixture_weighted_ttf, load_ass_doc,
};

struct OwnedTab {
    tab: i32,
    script: Vec<u8>,
    document: Document<SharedLine>,
}

impl OwnedTab {
    fn new(tab: i32, text: String) -> Self {
        let document = load_ass_doc(&text);
        Self {
            tab,
            script: text.into_bytes(),
            document,
        }
    }

    fn as_doc(&self) -> CollectorDocument<'_, SharedLine> {
        CollectorDocument {
            tab: self.tab,
            ass: true,
            script: self.script.clone(),
            document: Some(&self.document),
        }
    }
}

struct MemoryOutput {
    open_ok: bool,
    fail_folder: bool,
    failing: BTreeSet<String>,
    failing_links: BTreeSet<String>,
    written: Vec<String>,
    linked: Vec<(String, String)>,
    label_text: Option<String>,
    committed: bool,
    discarded: bool,
    opened: bool,
    commit_ok: bool,
    cancel_after_put: Option<Arc<AtomicBool>>,
}

impl Default for MemoryOutput {
    fn default() -> Self {
        Self {
            open_ok: true,
            fail_folder: false,
            failing: BTreeSet::new(),
            failing_links: BTreeSet::new(),
            written: Vec::new(),
            linked: Vec::new(),
            label_text: None,
            committed: false,
            discarded: false,
            opened: false,
            commit_ok: true,
            cancel_after_put: None,
        }
    }
}

impl CollectorOutput for MemoryOutput {
    fn open(&mut self) -> bool {
        self.opened = true;
        self.open_ok
    }

    fn folder_failed(&self) -> bool {
        self.fail_folder
    }

    fn put(&mut self, name: &str, _bytes: &[u8]) -> bool {
        if self.failing.contains(name) {
            return false;
        }
        self.written.push(name.to_owned());
        if let Some(flag) = &self.cancel_after_put {
            flag.store(true, Ordering::Relaxed);
        }
        true
    }

    fn link(&mut self, name: &str, target: &str) -> bool {
        if self.failing_links.contains(name) {
            return false;
        }
        self.linked.push((name.to_owned(), target.to_owned()));
        true
    }

    fn label(&mut self, utf8_text: &str) -> bool {
        self.label_text = Some(utf8_text.to_owned());
        true
    }

    fn unlabel(&mut self) -> bool {
        self.label_text = None;
        true
    }

    fn commit(&mut self) -> bool {
        self.committed = true;
        self.commit_ok
    }

    fn discard(&mut self) {
        self.discarded = true;
    }
}

fn kinds(notes: &[Note]) -> Vec<NoteKind> {
    notes.iter().map(|n| n.kind).collect()
}

fn arial_and_times() -> FakeFonts {
    let mut f = FakeFonts::new();
    f.faces = vec![
        FakeFace::simple("Arial", 400, false, "/fonts/arial.ttf"),
        FakeFace::simple("Arial", 700, false, "/fonts/arialbd.ttf"),
        FakeFace::simple("Times", 400, false, "/fonts/times.ttf"),
    ];
    f
}

struct NoBoldFonts<'a> {
    inner: &'a FakeFonts,
}

impl FontServicePort for NoBoldFonts<'_> {
    fn resolve(
        &self,
        e: &FontServiceEnvironment,
        r: &[FontRequest],
    ) -> Result<FontReport, FontError> {
        self.inner.resolve(e, r)
    }

    fn system_faces(&self) -> Vec<SystemFace> {
        self.inner.system_faces()
    }

    fn collect(
        &self,
        script: &[u8],
        e: &FontServiceEnvironment,
        cancel: Option<&AtomicBool>,
    ) -> Result<FontCollection, FontError> {
        let doc = Document::new(load_ass(script).document);
        let mut first_style: Option<(String, String, bool)> = None;
        let mut count = 0usize;
        for section in &doc.parts().sections {
            if matches!(section.kind, SectionKind::Styles | SectionKind::SsaStyles) {
                for record in section.records.iter() {
                    if let Record::Style(st) = record {
                        count += 1;
                        let name = st
                            .fields
                            .first()
                            .map(|b| String::from_utf8_lossy(b).trim().to_owned())
                            .unwrap_or_default();
                        let font = st
                            .fields
                            .get(1)
                            .map(|b| String::from_utf8_lossy(b).trim().to_owned())
                            .unwrap_or_default();
                        let bold = st
                            .fields
                            .get(7)
                            .is_some_and(|b| String::from_utf8_lossy(b).trim() != "0");
                        first_style = Some((name, font, bold));
                    }
                }
            }
        }
        if count == 1
            && let Some((name, font, bold)) = first_style
            && name == "P"
            && bold
        {
            return Ok(FontCollection {
                frame_hashes: vec!["probe".to_owned()],
                missing_families: vec![font],
                ..FontCollection::default()
            });
        }
        self.inner.collect(script, e, cancel)
    }

    fn verify_reimport(
        &self,
        script: &[u8],
        c: &FontCollection,
        d: &str,
    ) -> Result<ReimportCheck, FontError> {
        self.inner.verify_reimport(script, c, d)
    }
}

struct RemovalBlocker {
    #[cfg(unix)]
    dir: std::path::PathBuf,
    #[cfg(windows)]
    file: Option<fs::File>,
    blocking: bool,
}

impl RemovalBlocker {
    fn new(path: &Path) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = path.parent().expect("parent").to_path_buf();
            let ok = fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).is_ok();
            let probe = dir.join(".probe-writable");
            let blocked = ok && fs::File::create(&probe).is_err();
            let _ = fs::remove_file(&probe);
            Self {
                dir,
                blocking: blocked,
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let file = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(path)
                .ok();
            let blocking = file.is_some();
            Self { file, blocking }
        }
    }

    fn blocking(&self) -> bool {
        self.blocking
    }

    fn release(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700));
        }
        #[cfg(windows)]
        {
            self.file.take();
        }
    }
}

impl Drop for RemovalBlocker {
    fn drop(&mut self) {
        self.release();
    }
}

// parity: FontCollectorTags.LegacyParseTagsOrderAndValues
#[test]
fn legacy_parse_tags_order_and_values() {
    let tags = parse_tags("{\\fnArial\\b1\\bord2}Hi {\\i1\\pos(1,2)}there");
    let got: Vec<(&str, &str)> = tags
        .iter()
        .map(|t| (t.name.as_str(), t.value.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("fn", "Arial"),
            ("b", "1"),
            ("plain", "Hi "),
            ("i", "1"),
            ("plain", "there"),
        ]
    );
    let odd = parse_tags("{\\b700x\\i(1)}a");
    assert_eq!(odd.len(), 3);
    assert_eq!(odd[0].value, "700");
    assert_eq!(odd[1].value, "1");
    assert_eq!(odd[2].name, "plain");
    assert_eq!(odd[2].value, "a");

    let drawing = parse_tags("{\\p1}m 0 0{\\p0}hi");
    assert_eq!(drawing[0].name, "p");
    assert_eq!(drawing[1].name, "pvector");
    assert_eq!(drawing[2].name, "p");
    assert_eq!(drawing[3].name, "plain");
    assert_eq!(drawing[3].value, "hi");
}

// parity: FontCollectorScan.StylesLinesAndCharactersAsLegacyGetAssFonts
#[test]
fn styles_lines_and_characters_as_legacy_get_ass_fonts() {
    let t0 = OwnedTab::new(
        0,
        build_ass_script(
            &["Default,Arial,0,0", "Missing,Nowhere,0,0"],
            &[
                "Default,Hello\\Nworld\\h!",
                "Default,{\\fnTimes\\b1}Bold{\\p1}m 0 0",
                "#Default,{\\fnCommented}ignored",
            ],
        ),
    );
    let docs = [t0.as_doc()];
    let s = scan(&docs, &|family| family != "Nowhere");
    assert_eq!(s.families, vec!["Arial", "Nowhere", "Times"]);
    assert!(s.found.contains_key("Arial"));
    assert!(s.found.contains_key("Times"));
    assert!(s.not_found.contains_key("Nowhere"));
    assert!(s.variants.contains_key(&variant_key("Arial", 0, 0)));
    assert!(s.variants.contains_key(&variant_key("Times", 1, 0)));
    assert_eq!(s.variants[&variant_key("Times", 1, 0)].bold, 700);
    let arial_chars = &s.chars["Arial"];
    assert!(arial_chars.contains(&'H'));
    assert!(arial_chars.contains(&' '));
    assert!(!arial_chars.contains(&'\\'));
    assert!(!arial_chars.contains(&'N'));
    assert_eq!(s.found["Times"].lines[&1], vec![0]);
}

// parity: FontCollectorReview.CheckModeCountsFamiliesAndWarnsAsLegacy
#[test]
fn check_mode_counts_families_and_warns_as_legacy() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(
            &[
                "Default,Arial,0,0",
                "Unused,Times,0,0",
                "Fake,Times,-1,0",
                "Missing,Nowhere,0,0",
            ],
            &["Default,Hi", "Fake,Bold", "Missing,Gone"],
        ),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::Check,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert_eq!(review.found_count, 2);
    assert_eq!(review.not_found_count, 1);
    assert!(review.files.is_empty());
    assert!(kinds(&review.found["Times"].warnings).contains(&NoteKind::MissingBold));
    assert!(!review.complete());
}

// parity: FontCollectorReview.EachUsedFaceIsListedWithItsStatusFileAndLines
#[test]
fn each_used_face_is_listed_with_its_status_file_and_lines() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(
            &[
                "Default,Arial,0,0",
                "Fake,Times,-1,0",
                "Missing,Nowhere,0,0",
            ],
            &["Default,a", "Default,b", "Fake,c", "Missing,d"],
        ),
    );
    let mut progress_steps = Vec::new();
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::Check,
            None,
            Vec::new(),
            Some(&mut |face, done, total| {
                progress_steps.push((face.family.clone(), done, total));
            }),
        )
        .expect("prepare");
    assert_eq!(progress_steps.len(), 2);
    assert_eq!(progress_steps[0].1, 1);
    assert_eq!(progress_steps[1].1, 2);
    assert_eq!(progress_steps[1].2, 2);

    let arial = review
        .faces
        .iter()
        .find(|f| f.family == "Arial")
        .expect("Arial");
    assert_eq!(arial.status, UsedFaceStatus::Found);
    assert_eq!(arial.file, "arial.ttf");
    assert_eq!(arial.lines, 2);
    assert_eq!(arial.first_use, (0, 0));

    let times = review
        .faces
        .iter()
        .find(|f| f.family == "Times")
        .expect("Times");
    assert_eq!(times.status, UsedFaceStatus::Simulated);
    assert!(times.simulated_bold);
    assert_eq!(times.lines, 1);

    let nowhere = review
        .faces
        .iter()
        .find(|f| f.family == "Nowhere")
        .expect("Nowhere");
    assert_eq!(nowhere.status, UsedFaceStatus::Missing);
    assert_eq!(nowhere.lines, 1);
    assert_eq!(nowhere.first_use, (0, 3));
}

// parity: FontCollectorReview.FallbackGlyphsAreReportedAndIncomplete
#[test]
fn fallback_glyphs_are_reported_and_incomplete() {
    let mut fonts = FakeFonts::new();
    fonts.faces = vec![FakeFace {
        glyphs: "abc".chars().collect(),
        ..FakeFace::simple("Arial", 400, false, "/fonts/arial.ttf")
    }];
    fonts.fallback = Some(FakeFace {
        glyphs: vec!['中'],
        ..FakeFace::simple("CJK", 400, false, "/fonts/cjk.ttf")
    });
    fonts.document.fallback_glyphs = vec!['中' as u32];
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(&["Default,Arial,0,0"], &["Default,a中"]),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::Check,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert!(!review.all_glyphs);
    assert!(!review.complete());
    assert!(kinds(&review.found["Arial"].warnings).contains(&NoteKind::MissingCharacters));
    assert!(kinds(&review.found["Arial"].warnings).contains(&NoteKind::FallbackCharacters));
}

// parity: FontCollectorApply.CopyCountsFilesAndWritesEachFileOnce
#[test]
fn copy_counts_files_and_writes_each_file_once() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(
            &["Default,Arial,0,0", "Bold,Arial,-1,0", "T,Times,0,0"],
            &["Default,a", "Bold,b", "T,c", "Default,d"],
        ),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert_eq!(review.files.len(), 3);
    assert!(review.complete());

    let mut out = MemoryOutput::default();
    let res = collector.apply(&review, &mut out, false, None);
    assert_eq!(out.written, vec!["arial.ttf", "arialbd.ttf", "times.ttf"]);
    assert_eq!(res.found_count, 3);
    assert_eq!(res.not_copied_count, 0);
    assert!(res.complete);
    assert!(!res.labelled);
    assert!(out.label_text.is_none());
}

// parity: FontCollectorApply.StreamBytesAreNamedByTheFileHoldingThem
#[test]
fn stream_bytes_are_named_by_the_file_holding_them() {
    let mut fonts = FakeFonts::new();
    fonts.faces = vec![
        FakeFace {
            postscript: "ArialMT".to_owned(),
            stream: true,
            ..FakeFace::simple("Arial", 400, false, "C:/Users/me/Fonts/arial-old.ttf")
        },
        FakeFace {
            postscript: "ArialMT".to_owned(),
            stream: true,
            ..FakeFace::simple("Arial", 400, false, "C:/Windows/Fonts/arial.ttf")
        },
    ];
    let reads = Arc::new(Mutex::new(Vec::new()));
    let reads_ref = Arc::clone(&reads);
    let mut collector = FontCollector::new(
        &fonts,
        Some(Arc::new(move |path: &str| {
            reads_ref.lock().expect("lock").push(path.to_owned());
            Some(FakeFonts::font_bytes(path))
        })),
    );
    let t0 = OwnedTab::new(0, build_ass_script(&["Default,Arial,0,0"], &["Default,a"]));
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert_eq!(review.files.len(), 1);
    assert_eq!(
        review.files[0].bytes.as_deref(),
        Some(FakeFonts::font_bytes("C:/Windows/Fonts/arial.ttf").as_ref())
    );
    assert_eq!(review.files[0].shown, "C:/Windows/Fonts/arial.ttf");
    assert_eq!(review.files[0].name, "arial.ttf");

    let mut single = FakeFonts::new();
    single.faces = vec![FakeFace {
        postscript: "ArialMT".to_owned(),
        stream: true,
        ..FakeFace::simple("Arial", 400, false, "C:/Windows/Fonts/arial.ttf")
    }];
    reads.lock().expect("lock").clear();
    let reads_ref2 = Arc::clone(&reads);
    let mut one = FontCollector::new(
        &single,
        Some(Arc::new(move |path: &str| {
            reads_ref2.lock().expect("lock").push(path.to_owned());
            Some(FakeFonts::font_bytes(path))
        })),
    );
    let named = one
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert_eq!(named.files.len(), 1);
    assert_eq!(named.files[0].shown, "C:/Windows/Fonts/arial.ttf");
    assert!(reads.lock().expect("lock").is_empty());
}

// parity: FontCollectorApply.LinkLinksTheFilesOnThisComputerAndCopiesTheRest
#[test]
fn link_links_the_files_on_this_computer_and_copies_the_rest() {
    let mut fonts = FakeFonts::new();
    fonts.faces = vec![
        FakeFace::simple("Arial", 400, false, "/fonts/arial.ttf"),
        FakeFace {
            postscript: "Times-PS".to_owned(),
            stream: true,
            ..FakeFace::simple("Times", 400, false, "C:/Windows/Fonts/times.ttf")
        },
    ];
    let t0 = OwnedTab::new(
        0,
        build_ass_script(&["Default,Arial,0,0", "T,Times,0,0"], &["Default,a", "T,b"]),
    );
    let mut unreadable = FontCollector::new(&fonts, Some(Arc::new(|_| None)));
    let review = unreadable
        .prepare(
            &[t0.as_doc()],
            CollectorAction::LinkToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    let mut out = MemoryOutput::default();
    let r = unreadable.apply(&review, &mut out, false, None);
    assert_eq!(
        out.linked,
        vec![("arial.ttf".to_owned(), "/fonts/arial.ttf".to_owned())]
    );
    assert_eq!(out.written, vec!["times.ttf"]);
    assert_eq!(r.found_count, 2);
    assert_eq!(r.linked_count, 1);
    assert!(r.complete);
    assert_eq!(
        r.found["Arial"].infos.last().map(|n| n.kind),
        Some(NoteKind::Linked)
    );
    assert_eq!(
        r.found["Times"].infos.last().map(|n| n.kind),
        Some(NoteKind::Copied)
    );

    let mut readable =
        FontCollector::new(&fonts, Some(Arc::new(|p| Some(FakeFonts::font_bytes(p)))));
    let verified = readable
        .prepare(
            &[t0.as_doc()],
            CollectorAction::LinkToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    let mut both = MemoryOutput::default();
    assert_eq!(
        readable
            .apply(&verified, &mut both, false, None)
            .linked_count,
        2
    );
    assert!(both.written.is_empty());
    assert_eq!(
        both.linked.last(),
        Some(&(
            "times.ttf".to_owned(),
            "C:/Windows/Fonts/times.ttf".to_owned()
        ))
    );
}

// parity: FontCollectorApply.AFailedLinkIsCountedAndLabelled
#[test]
fn a_failed_link_is_counted_and_labelled() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(&["Default,Arial,0,0", "T,Times,0,0"], &["Default,a", "T,b"]),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::LinkToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    let mut out = MemoryOutput::default();
    out.failing_links.insert("times.ttf".to_owned());
    let r = collector.apply(&review, &mut out, false, None);
    assert_eq!(r.linked_count, 1);
    assert_eq!(r.not_copied_count, 1);
    assert!(!r.complete);
    assert!(out.written.is_empty());
    assert_eq!(
        r.found["Times"].warnings.last().map(|n| n.kind),
        Some(NoteKind::CannotLink)
    );
    assert!(
        out.label_text
            .as_deref()
            .expect("label")
            .contains("Fonts that could not be written:\n  times.ttf\n")
    );
}

// parity: FontCollectorApply.AttachPublishesEveryFontInOneCommitWithoutALabel
#[test]
fn attach_publishes_every_font_in_one_commit_without_a_label() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(
            &["Default,Arial,0,0", "Sign,Nowhere,0,0"],
            &["Default,a", "Sign,b"],
        ),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::Attach,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert!(!review.complete());

    let mut out = MemoryOutput::default();
    let r = collector.apply(&review, &mut out, true, None);
    assert_eq!(out.written, vec!["arial.ttf"]);
    assert!(out.committed);
    assert!(out.label_text.is_none());
    assert!(r.written);
    assert!(!r.labelled);
    assert!(!r.complete);
    assert_eq!(r.found_count, 1);
    assert_eq!(
        r.found["Arial"].infos.last().map(|n| n.kind),
        Some(NoteKind::Attached)
    );
}

// parity: FontCollectorApply.ARefusedAttachReportsEachFontAsNotAttached
#[test]
fn a_refused_attach_reports_each_font_as_not_attached() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(
            &["Default,Arial,0,0", "Fake,Times,1,0"],
            &["Default,a", "Fake,c"],
        ),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::Attach,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert!(review.complete());

    let mut out = MemoryOutput {
        commit_ok: false,
        ..MemoryOutput::default()
    };
    let r = collector.apply(&review, &mut out, false, None);
    assert!(!r.written);
    assert!(!r.complete);
    assert_eq!(r.found_count, 0);
    assert_eq!(r.not_copied_count, 2);
    assert!(kinds(&r.found["Arial"].warnings).contains(&NoteKind::CannotAttach));
    assert!(kinds(&r.found["Times"].warnings).contains(&NoteKind::CannotAttach));
}

// parity: FontCollectorApply.NoProviderFilesCancelsCopying
#[test]
fn no_provider_files_cancels_copying() {
    let fonts = FakeFonts::new();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(0, build_ass_script(&["Default,Arial,0,0"], &["Default,a"]));
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert!(review.retrieve_failed);
    assert!(!review.complete());
    let mut out = MemoryOutput::default();
    let r = collector.apply(&review, &mut out, true, None);
    assert!(!out.opened);
    assert!(!r.written);
}

// parity: FontCollectorApply.IncompleteOutputNeedsAcknowledgmentAndIsLabelled
#[test]
fn incomplete_output_needs_acknowledgment_and_is_labelled() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(
            &["Default,Arial,0,0", "Missing,Nowhere,0,0"],
            &["Default,a", "Missing,b"],
        ),
    );
    let review = collector
        .prepare(&[t0.as_doc()], CollectorAction::Zip, None, Vec::new(), None)
        .expect("prepare");
    assert!(!review.complete());

    let mut refused_out = MemoryOutput::default();
    let refused = collector.apply(&review, &mut refused_out, false, None);
    assert!(refused.refused);
    assert!(!refused_out.opened);

    let mut ack_out = MemoryOutput::default();
    let ack = collector.apply(&review, &mut ack_out, true, None);
    assert!(!ack.refused);
    assert!(ack.written);
    assert!(ack.labelled);
    assert!(ack_out.committed);
    assert!(
        ack_out
            .label_text
            .as_deref()
            .expect("label")
            .contains("Nowhere")
    );
}

// parity: FontCollectorApply.AFailedCopyIsCountedAndLabelled
#[test]
fn a_failed_copy_is_counted_and_labelled() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(&["Default,Arial,0,0", "T,Times,0,0"], &["Default,a", "T,b"]),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    let mut out = MemoryOutput::default();
    out.failing.insert("times.ttf".to_owned());
    let r = collector.apply(&review, &mut out, false, None);
    assert_eq!(r.found_count, 1);
    assert_eq!(r.not_copied_count, 1);
    assert!(!r.complete);
    assert!(r.labelled);
    assert!(
        out.label_text
            .as_deref()
            .expect("label")
            .contains("times.ttf")
    );
}

// parity: FontCollectorApply.CancellationLeavesNothingUnlabelled
#[test]
fn cancellation_leaves_nothing_unlabelled() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(0, build_ass_script(&["Default,Arial,0,0"], &["Default,a"]));
    let cancel = AtomicBool::new(true);
    let err = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            Some(&cancel),
            Vec::new(),
            None,
        )
        .expect_err("cancelled");
    assert_eq!(err, FontError::Cancelled);

    let review = collector
        .prepare(&[t0.as_doc()], CollectorAction::Zip, None, Vec::new(), None)
        .expect("prepare");
    let mut out = MemoryOutput::default();
    let r = collector.apply(&review, &mut out, false, Some(&cancel));
    assert!(r.cancelled);
    assert!(!r.complete);
    assert!(out.discarded);
    assert!(!out.committed);
}

// parity: FontCollectorApply.CancellationMidWriteLeavesNothingUnlabelled
#[test]
fn cancellation_mid_write_leaves_nothing_unlabelled() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(&["Default,Arial,0,0", "T,Times,0,0"], &["Default,a", "T,b"]),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    let cancel = Arc::new(AtomicBool::new(false));
    let mut out = MemoryOutput {
        cancel_after_put: Some(Arc::clone(&cancel)),
        ..MemoryOutput::default()
    };
    let r = collector.apply(&review, &mut out, false, Some(&cancel));
    assert!(r.cancelled);
    assert!(!r.complete);
    assert!(r.labelled);
    assert_eq!(out.written, vec!["arial.ttf"]);
    assert!(
        out.label_text
            .as_deref()
            .expect("label")
            .contains("Writing was cancelled.")
    );
}

// parity: FontCollectorReview.RendererOnlyFilesAreReportedNotCollected
#[test]
fn renderer_only_files_are_reported_not_collected() {
    let mut fonts = arial_and_times();
    fonts.document.fonts.push(CollectedFont {
        sha256: "sha-sub".to_owned(),
        bytes: Some(FakeFonts::font_bytes("/fonts/sub.ttf")),
        name: "sub.ttf".to_owned(),
        path: "/fonts/sub.ttf".to_owned(),
        roles: vec!["requested Ghost".to_owned()],
        faces: vec![0],
        ..CollectedFont::default()
    });
    fonts.document.selections.push(ResolvedFace {
        stage: SelectionStage::Requested,
        requested_family: "Ghost".to_owned(),
        code: 0,
        sha256: "sha-sub".to_owned(),
        name_match: NameMatch::None,
        path: "/fonts/sub.ttf".to_owned(),
        ..ResolvedFace::default()
    });
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(0, build_ass_script(&["Default,Arial,0,0"], &["Default,a"]));
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert_eq!(review.renderer_files.len(), 1);
    assert_eq!(review.renderer_files[0].shown, "/fonts/sub.ttf");
    assert!(!review.complete());
    assert!(
        FontCollector::label_text(&review, None)
            .contains("/fonts/sub.ttf (substitute for Ghost), not collected")
    );
}

// parity: FontCollectorReview.AnUnreadableDocumentIsIncomplete
#[test]
fn an_unreadable_document_is_incomplete() {
    let mut fonts = arial_and_times();
    fonts.document_unreadable = true;
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(0, build_ass_script(&["Default,Arial,0,0"], &["Default,a"]));
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert_eq!(review.unrendered, vec![0]);
    assert!(!review.renderer_complete());
    assert!(!review.complete());
    assert!(FontCollector::label_text(&review, None).contains("tab 1"));
}

// parity: FontCollectorApply.TwoFontsWithOneFileNameAreIncomplete
#[test]
fn two_fonts_with_one_file_name_are_incomplete() {
    let mut fonts = FakeFonts::new();
    fonts.faces = vec![
        FakeFace::simple("Arial", 400, false, "/a/arial.ttf"),
        FakeFace::simple("Sans", 400, false, "/b/arial.ttf"),
    ];
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(&["Default,Arial,0,0", "S,Sans,0,0"], &["Default,a", "S,b"]),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert_eq!(review.name_clashes, vec!["arial.ttf"]);
    assert!(!review.complete());
    assert!(
        FontCollector::label_text(&review, None)
            .contains("Different fonts with the same file name")
    );

    let mut same = FakeFonts::new();
    same.faces = vec![
        FakeFace::simple("Arial", 400, false, "/a/arial.ttf"),
        FakeFace::simple("Sans", 400, false, "/a/arial.ttf"),
    ];
    let mut again = FontCollector::new(&same, None);
    let one = again
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert_eq!(one.files.len(), 1);
    assert!(one.name_clashes.is_empty());
    assert!(one.complete());
}

// parity: FontCollectorApply.PathNotAvailable
#[test]
fn path_not_available() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(0, build_ass_script(&["Default,Arial,0,0"], &["Default,a"]));
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    let mut out = MemoryOutput {
        open_ok: false,
        fail_folder: true,
        ..MemoryOutput::default()
    };
    let r = collector.apply(&review, &mut out, false, None);
    assert!(r.path_not_available);
    assert!(r.cannot_create_folder);
    assert!(out.written.is_empty());
    assert!(!r.complete);
}

// parity: FontCollectorApply.Type1PairIsCopied
#[test]
fn type1_pair_is_copied() {
    let mut fonts = FakeFonts::new();
    fonts.faces = vec![FakeFace::simple(
        "Courier",
        400,
        false,
        "/fonts/COURIER.PFB",
    )];
    let read_paths = Arc::new(Mutex::new(Vec::new()));
    let read_ref = Arc::clone(&read_paths);
    let mut collector = FontCollector::new(
        &fonts,
        Some(Arc::new(move |path: &str| {
            read_ref.lock().expect("lock").push(path.to_owned());
            if path == "/fonts/COURIER.PFM" {
                Some(Arc::from(&b"pfm"[..]))
            } else {
                None
            }
        })),
    );
    let t0 = OwnedTab::new(
        0,
        build_ass_script(&["Default,Courier,0,0"], &["Default,a"]),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert_eq!(review.files.len(), 2);
    assert_eq!(
        *read_paths.lock().expect("lock"),
        vec!["/fonts/COURIER.PFM"]
    );
    assert_eq!(review.found["Courier"].infos[1].a, "/fonts/COURIER.PFM");
    let mut out = MemoryOutput::default();
    let r = collector.apply(&review, &mut out, false, None);
    assert_eq!(out.written, vec!["COURIER.PFB", "COURIER.PFM"]);
    assert_eq!(r.found_count, 2);
    assert_eq!(r.not_copied_count, 0);
    assert!(r.complete);

    let mut unread = FontCollector::new(&fonts, Some(Arc::new(|_| None)));
    let again = unread
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    let mut out2 = MemoryOutput::default();
    let r2 = unread.apply(&again, &mut out2, false, None);
    assert_eq!(out2.written, vec!["COURIER.PFB"]);
    assert_eq!(r2.not_copied_count, 1);
    assert!(!r2.complete);
    assert_eq!(
        r2.found["Courier"].warnings.last().map(|w| w.a.as_str()),
        Some("COURIER.PFM")
    );
}

// parity: FontCollectorApply.AFontNotInTheFolderLeavesTheFoundCount
#[test]
fn a_font_not_in_the_folder_leaves_the_found_count() {
    let inner = arial_and_times();
    let fonts = NoBoldFonts { inner: &inner };
    let mut collector = FontCollector::new(&fonts, None);
    let t0 = OwnedTab::new(
        0,
        build_ass_script(
            &["Default,Arial,0,0", "T,Times,-1,0"],
            &["Default,a", "T,b"],
        ),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert!(review.found.contains_key("Times"));
    assert_eq!(
        kinds(&review.found["Times"].warnings).last().copied(),
        Some(NoteKind::CannotFindInFolder)
    );
    assert_eq!(review.found_count, 0);
    assert_eq!(review.not_found_count, 1);
    let mut out = MemoryOutput::default();
    let r = collector.apply(&review, &mut out, true, None);
    assert_eq!(out.written, vec!["arial.ttf"]);
    assert_eq!(r.found_count, 1);
    assert_eq!(r.not_found_count, 1);
}

// parity: FolderCollectorOutputTest.ALinkIsReplacedWithoutWritingThroughIt
#[test]
fn a_link_is_replaced_without_writing_through_it() {
    let dir = TempDir::new("folder-replace-link");
    let source = dir.path().join("source.ttf");
    fs::write(&source, b"original").expect("write source");
    let out_dir = dir.path().join("out");
    let mut out = FolderCollectorOutput::new(&out_dir);
    assert!(out.open());
    assert!(out.link("a.ttf", &source.to_string_lossy()));
    assert!(out.put("a.ttf", b"replacement"));
    assert_eq!(fs::read(&source).expect("read source"), b"original");
    assert_eq!(
        fs::read(out_dir.join("a.ttf")).expect("read out"),
        b"replacement"
    );
    assert!(
        !fs::symlink_metadata(out_dir.join("a.ttf"))
            .expect("meta")
            .file_type()
            .is_symlink()
    );
}

// parity: FolderCollectorOutputTest.LinkingAFileToItselfKeepsIt
#[test]
fn linking_a_file_to_itself_keeps_it() {
    let dir = TempDir::new("folder-self-link");
    let source = dir.path().join("a.ttf");
    fs::write(&source, b"font").expect("write");
    let mut out = FolderCollectorOutput::new(dir.path());
    assert!(out.open());
    assert!(out.link("a.ttf", &source.to_string_lossy()));
    assert_eq!(fs::read(&source).expect("read"), b"font");
    assert!(
        !fs::symlink_metadata(&source)
            .expect("meta")
            .file_type()
            .is_symlink()
    );
}

#[test]
fn zip_collector_output_writes_valid_deflated_entries_atomically() {
    let dir = TempDir::new("zip-roundtrip");
    let archive = dir.path().join("fonts.zip");
    let payload = fixture_base_ttf();
    {
        let mut zip = ZipCollectorOutput::new(&archive);
        assert!(zip.open());
        assert!(zip.put("base.ttf", &payload));
        assert!(zip.commit());
    }
    let bytes = fs::read(&archive).expect("read zip");
    assert_eq!(&bytes[0..4], b"PK\x03\x04");
    let compressed_len = u32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]) as usize;
    let name_len = u16::from_le_bytes([bytes[26], bytes[27]]) as usize;
    let extra_len = u16::from_le_bytes([bytes[28], bytes[29]]) as usize;
    let name = std::str::from_utf8(&bytes[30..30 + name_len]).expect("utf8");
    assert_eq!(name, "base.ttf");
    let data_start = 30 + name_len + extra_len;
    let mut decoder = DeflateDecoder::new(&bytes[data_start..data_start + compressed_len]);
    let mut decoded = Vec::new();
    decoder.read_to_end(&mut decoded).expect("inflate");
    assert_eq!(decoded, payload);
}

// parity: FontFixtureFiles.ACopiedFixtureIsOwnedAndRemoved
#[test]
fn a_copied_fixture_is_owned_and_removed() {
    let dir = TempDir::new("fixture-copy");
    let source = dir.path().join("src-base.ttf");
    let target = dir.path().join("base.ttf");
    fs::write(&source, fixture_base_ttf()).expect("write src");

    let (placed, err) = place_fixture_file(&source, &target);
    assert_eq!(placed, FixturePlacement::Copied);
    assert!(err.is_none());
    assert!(owns_placed_fixture(placed));
    assert_eq!(
        fs::read(&target).expect("read target"),
        fs::read(&source).expect("read source")
    );
    remove_fixture_file(&target, Duration::from_secs(5)).expect("remove");
    assert!(!target.exists());
}

// parity: FontFixtureFiles.TheFixtureLeftByAnEarlierRunIsOwnedAndRemoved
#[test]
fn the_fixture_left_by_an_earlier_run_is_owned_and_removed() {
    let dir = TempDir::new("fixture-reuse");
    let source = dir.path().join("src-bold.ttf");
    let target = dir.path().join("base-bold.ttf");
    let data = fixture_base_bold_ttf();
    fs::write(&source, &data).expect("write src");
    fs::write(&target, &data).expect("write target");

    let (placed, err) = place_fixture_file(&source, &target);
    assert_eq!(placed, FixturePlacement::Reused);
    assert!(err.is_none());
    assert!(owns_placed_fixture(placed));
    remove_fixture_file(&target, Duration::from_secs(5)).expect("remove");
    assert!(!target.exists());
}

// parity: FontFixtureFiles.AnotherFileOfThatNameIsLeftAlone
#[test]
fn another_file_of_that_name_is_left_alone() {
    let dir = TempDir::new("fixture-foreign");
    let source = dir.path().join("src-weighted.ttf");
    let target = dir.path().join("weighted.ttf");
    fs::write(&source, fixture_weighted_ttf()).expect("write src");
    fs::write(&target, b"someone else's font").expect("write foreign");

    let (placed, err) = place_fixture_file(&source, &target);
    assert_eq!(placed, FixturePlacement::Foreign);
    assert!(err.is_none());
    assert!(!owns_placed_fixture(placed));
    assert_eq!(
        fs::read(&target).expect("read foreign"),
        b"someone else's font"
    );
}

// parity: FontFixtureFiles.AFailedCopyIsNotOwned
#[test]
fn a_failed_copy_is_not_owned() {
    let dir = TempDir::new("fixture-failed");
    let target = dir.path().join("missing.ttf");
    let (placed, err) = place_fixture_file(&dir.path().join("no-such-source.ttf"), &target);
    assert_eq!(placed, FixturePlacement::Failed);
    assert!(err.is_some());
    assert!(!owns_placed_fixture(placed));
    assert!(!target.exists());
}

// parity: FontFixtureFiles.RemovalWaitsForTheHolderToLetGo
#[test]
fn removal_waits_for_the_holder_to_let_go() {
    let dir = TempDir::new("fixture-wait");
    let folder = dir.path().join("fonts");
    fs::create_dir_all(&folder).expect("mkdir");
    let target = folder.join("legacy.ttf");
    fs::write(&target, fixture_legacy_ttf()).expect("write");

    let blocker = Arc::new(Mutex::new(RemovalBlocker::new(&target)));
    if !blocker.lock().expect("lock").blocking() {
        return;
    }
    let blocker_bg = Arc::clone(&blocker);
    let handle = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        blocker_bg.lock().expect("lock").release();
    });
    let start = Instant::now();
    let res = remove_fixture_file(&target, Duration::from_secs(10));
    let waited = start.elapsed();
    handle.join().expect("join");
    res.expect("removed after holder released");
    assert!(!target.exists());
    assert!(waited >= Duration::from_millis(250));
}

// parity: FontFixtureFiles.AFileThatStaysHeldIsReported
#[test]
fn a_file_that_stays_held_is_reported() {
    let dir = TempDir::new("fixture-held");
    let folder = dir.path().join("fonts");
    fs::create_dir_all(&folder).expect("mkdir");
    let target = folder.join("collection.ttc");
    fs::write(&target, fixture_collection_ttc()).expect("write");

    let mut blocker = RemovalBlocker::new(&target);
    if !blocker.blocking() {
        return;
    }
    let res = remove_fixture_file(&target, Duration::from_millis(200));
    assert!(res.is_err());
    blocker.release();
    assert!(target.exists());
}

#[test]
fn multibyte_utf8_font_names_do_not_panic_and_pair_type1() {
    let mut fonts = FakeFonts::new();
    fonts.faces = vec![
        FakeFace::simple("CjkFont", 400, false, "日本語"),
        FakeFace::simple("AccentFont", 400, false, "font.é"),
        FakeFace::simple("Type1Cjk", 400, false, "/fonts/日本語.pfm"),
    ];
    let mut collector = FontCollector::new(
        &fonts,
        Some(Arc::new(|path: &str| {
            if path == "/fonts/日本語.pfb" {
                Some(Arc::from(&b"pfb"[..]))
            } else {
                None
            }
        })),
    );
    let t0 = OwnedTab::new(
        0,
        build_ass_script(
            &["S1,CjkFont,0,0", "S2,AccentFont,0,0", "S3,Type1Cjk,0,0"],
            &["S1,a", "S2,b", "S3,c"],
        ),
    );
    let review = collector
        .prepare(
            &[t0.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    assert_eq!(review.files.len(), 4);
    assert!(
        review
            .files
            .iter()
            .any(|f| f.shown == "/fonts/日本語.pfb" && f.name == "日本語.pfb")
    );
}

#[test]
fn folder_and_zip_outputs_reject_path_traversal_names() {
    let dir = TempDir::new("output-traversal");
    let folder = dir.path().join("collected");
    let target = dir.path().join("source.ttf");
    fs::write(&target, b"ttf-bytes").expect("write source");
    let target_str = target.to_string_lossy().into_owned();

    let bad_names = [
        "",
        ".",
        "..",
        "../escape.ttf",
        "..\\escape.ttf",
        "sub/font.ttf",
        "sub\\font.ttf",
        "/abs/font.ttf",
        "bad\0name.ttf",
    ];

    let mut folder_out = FolderCollectorOutput::new(&folder);
    assert!(folder_out.open());
    for bad in bad_names {
        assert!(!folder_out.put(bad, b"evil"), "folder put accepted {bad:?}");
        assert!(
            !folder_out.link(bad, &target_str),
            "folder link accepted {bad:?}"
        );
    }
    assert!(!dir.path().join("escape.ttf").exists());
    assert!(folder_out.put("valid.ttf", b"ok"));
    assert!(folder.join("valid.ttf").is_file());

    let archive = dir.path().join("out.zip");
    let mut zip_out = ZipCollectorOutput::new(&archive);
    assert!(zip_out.open());
    for bad in bad_names {
        assert!(!zip_out.put(bad, b"evil"), "zip put accepted {bad:?}");
    }
    assert!(zip_out.put("valid.ttf", b"ok"));
    assert!(zip_out.commit());
    assert!(archive.is_file());
}

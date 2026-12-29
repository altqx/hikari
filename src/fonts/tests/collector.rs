mod common;

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::read::DeflateDecoder;
use hikari_fonts::{
    CollectorAction, CollectorDocument, CollectorOutput, FolderCollectorOutput, FontAttachment,
    FontCollector, FontError, MatroskaFont, MatroskaFontTab, MatroskaFontTabStatus, Note, NoteKind,
    UsedFaceStatus, ZipCollectorOutput, existing_files, parse_tags, save_matroska_fonts, scan,
    variant_key,
};
use hikari_subtitle::{Document, SharedLine};

use common::{
    FakeFace, FakeFonts, TempDir, build_ass_script, fixture_base_bold_ttf, fixture_base_ttf,
    load_ass_doc,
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

#[test]
fn text_belongs_to_the_font_in_effect_after_other_overrides_and_resets() {
    let tab = OwnedTab::new(
        0,
        build_ass_script(
            &["Default,Arial,0,0", "Sign,Times,-1,0"],
            &["Default,{\\fnA}abc{\\c&HFF&}def{\\fnB}ghi{\\rSign}jk{\\r}lm{\\r(Sign)}n"],
        ),
    );
    let s = scan(&[tab.as_doc()], &|_| true);
    let chars = |family: &str| s.chars[family].iter().collect::<String>();
    assert_eq!(chars("A"), "abcdef");
    assert_eq!(chars("B"), "ghi");
    assert_eq!(chars("Times"), "jkn");
    assert_eq!(chars("Arial"), "lm");
    assert!(s.uses.contains_key(&variant_key("Times", 1, 0)));
    assert!(s.found["Times"].lines.is_empty());
}

#[test]
fn real_faces_are_not_called_simulated() {
    let given_name = "/videos/ep.mkv/weighted.ttf";
    let mut fonts = arial_and_times();
    fonts.faces.extend([
        FakeFace::simple("Trio", 400, false, "/fonts/trio.ttf"),
        FakeFace::simple("Trio", 700, false, "/fonts/triobd.ttf"),
        FakeFace::simple("Trio", 700, true, "/fonts/triobi.ttf"),
    ]);
    fonts.given = vec![FakeFace::simple(
        "HikariProbeWeighted",
        700,
        false,
        given_name,
    )];
    let given = FontAttachment {
        name: given_name.to_owned(),
        bytes: Arc::from(fixture_base_bold_ttf()),
    };
    let tab = OwnedTab::new(
        0,
        build_ass_script(
            &["Slanted,Trio,-1,-1", "Given,HikariProbeWeighted,-1,0"],
            &["Slanted,a", "Given,b"],
        ),
    );
    let review = FontCollector::new(&fonts, None)
        .prepare(
            &[tab.as_doc()],
            CollectorAction::Check,
            None,
            vec![given],
            None,
        )
        .expect("prepare");
    assert_eq!(review.faces.len(), 2);
    for face in &review.faces {
        assert_eq!(face.status, UsedFaceStatus::Found, "{}", face.family);
        assert!(review.found[&face.family].warnings.is_empty());
    }
}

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
    assert_eq!(nowhere.bold, 400);
    assert_eq!(nowhere.lines, 1);
    assert_eq!(nowhere.first_use, (0, 3));
}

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

#[test]
fn a_font_inside_a_video_is_named_after_it_and_copied_where_others_are_linked() {
    let name = "/videos/ep.mkv/sign.ttf";
    let mut fonts = arial_and_times();
    fonts.faces.push(FakeFace::simple("Sign", 400, false, name));
    let given = FontAttachment {
        name: name.to_owned(),
        bytes: FakeFonts::font_bytes(name),
    };
    let tab = OwnedTab::new(
        0,
        build_ass_script(&["Default,Arial,0,0", "S,Sign,0,0"], &["Default,a", "S,b"]),
    );
    let mut collector = FontCollector::new(&fonts, None);
    let link = CollectorAction::LinkToFolder;
    let review = collector
        .prepare(&[tab.as_doc()], link, None, vec![given], None)
        .expect("prepare");
    let of_sign = review.faces.iter().find(|face| face.family == "Sign");
    assert_eq!(of_sign.expect("Sign").attachment, name);

    let mut out = MemoryOutput::default();
    let result = collector.apply(&review, &mut out, false, None);
    assert_eq!(
        (result.linked_count, out.written),
        (1, vec!["sign.ttf".to_owned()])
    );
}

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

fn names_in(folder: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .expect("read folder")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[cfg(unix)]
#[test]
fn a_font_that_cannot_be_written_leaves_what_was_there() {
    let dir = TempDir::new("folder-failed-write");
    let source = dir.path().join("source.ttf");
    fs::write(&source, b"source").expect("write source");
    let folder = dir.path().join("out");
    let mut out = FolderCollectorOutput::new(&folder);
    assert!(out.open());

    let too_long_for_a_temporary_name = format!("{}.ttf", "a".repeat(250));
    fs::write(folder.join(&too_long_for_a_temporary_name), b"old").expect("write old");
    fs::create_dir(folder.join("taken.ttf")).expect("make folder");

    assert!(!out.put(&too_long_for_a_temporary_name, b"new"));
    assert!(!out.put("taken.ttf", b"new"));
    assert!(!out.link("taken.ttf", &source.to_string_lossy()));

    assert_eq!(
        fs::read(folder.join(&too_long_for_a_temporary_name)).expect("read old"),
        b"old"
    );
    assert_eq!(
        names_in(&folder),
        [too_long_for_a_temporary_name.as_str(), "taken.ttf"]
    );
}

#[test]
fn keeping_existing_files_writes_only_the_missing_ones() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let tab = OwnedTab::new(
        0,
        build_ass_script(&["Default,Arial,0,0", "T,Times,0,0"], &["Default,a", "T,b"]),
    );
    let mut review = collector
        .prepare(
            &[tab.as_doc()],
            CollectorAction::CopyToFolder,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    let dir = TempDir::new("keep-existing");
    fs::write(dir.path().join("arial.ttf"), b"mine").expect("write mine");

    let existing = existing_files(dir.path(), review.files.iter().map(|f| f.name.as_str()));
    assert_eq!(existing, ["arial.ttf"]);
    review.files.retain(|f| !existing.contains(&f.name));
    let mut out = FolderCollectorOutput::new(dir.path());
    let r = collector.apply(&review, &mut out, false, None);

    assert_eq!((r.found_count, r.complete), (1, true));
    assert_eq!(names_in(dir.path()), ["arial.ttf", "times.ttf"]);
    assert_eq!(
        fs::read(dir.path().join("arial.ttf")).expect("read mine"),
        b"mine"
    );

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/unplugged/a.ttf", dir.path().join("a.ttf")).expect("link");
        assert_eq!(existing_files(dir.path(), ["a.ttf"]), ["a.ttf"]);
    }
}

#[test]
fn an_archive_is_replaced_only_once_the_new_one_is_whole() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let tab = OwnedTab::new(0, build_ass_script(&["Default,Arial,0,0"], &["Default,a"]));
    let review = collector
        .prepare(
            &[tab.as_doc()],
            CollectorAction::Zip,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    let dir = TempDir::new("zip-replace");
    let archive = dir.path().join("fonts.zip");
    fs::write(&archive, b"old").expect("write old");

    let stopped = AtomicBool::new(true);
    let mut out = ZipCollectorOutput::new(&archive);
    assert!(
        collector
            .apply(&review, &mut out, false, Some(&stopped))
            .cancelled
    );
    drop(out);
    assert_eq!(fs::read(&archive).expect("read old"), b"old");

    let mut out = ZipCollectorOutput::new(&archive);
    assert!(collector.apply(&review, &mut out, false, None).written);
    assert!(
        fs::read(&archive)
            .expect("read new")
            .starts_with(b"PK\x03\x04")
    );
    assert_eq!(names_in(dir.path()), ["fonts.zip"]);
}

#[test]
fn an_archive_that_cannot_be_written_is_not_reported_as_written() {
    let fonts = arial_and_times();
    let mut collector = FontCollector::new(&fonts, None);
    let tab = OwnedTab::new(0, build_ass_script(&["Default,Arial,0,0"], &["Default,a"]));
    let review = collector
        .prepare(
            &[tab.as_doc()],
            CollectorAction::Zip,
            None,
            Vec::new(),
            None,
        )
        .expect("prepare");
    let dir = TempDir::new("zip-unwritable");
    let taken = dir.path().join("fonts.zip");
    fs::create_dir(&taken).expect("make folder");

    let r = collector.apply(&review, &mut ZipCollectorOutput::new(&taken), false, None);
    assert!(!r.written && !r.complete);
    assert_eq!((r.found_count, r.not_copied_count), (0, 1));
    assert_eq!(
        r.found["Arial"].warnings.last().map(|n| n.kind),
        Some(NoteKind::CannotZip)
    );

    let mkv = MatroskaFontTab {
        video_path: "a.mkv".to_owned(),
        status: MatroskaFontTabStatus::Fonts,
        fonts: vec![MatroskaFont {
            track: 1,
            name: "a.ttf".to_owned(),
            data: Arc::from(b"font".as_slice()),
        }],
    };
    let saved = save_matroska_fonts(&[mkv], &mut ZipCollectorOutput::new(&taken), None);
    assert_eq!(saved[0].saved, [false]);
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

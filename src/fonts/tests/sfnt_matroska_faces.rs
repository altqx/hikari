mod common;

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Instant;

use hikari_fonts::{
    CachedTextMeasurePort, CollectorOutput, FontAttachment, FontCollection, FontError, FontFaces,
    FontPreviewSource, FontReport, FontRequest, FontServiceEnvironment, FontServicePort,
    MatroskaAttachmentInput, MatroskaFont, MatroskaFontTab, MatroskaFontTabStatus, ReimportCheck,
    SessionFonts, SystemFace, font_names, fonts_from_mkv_enabled, is_font_mimetype,
    is_mkv_extension, matroska_fonts, reload_subtitle_fonts, save_matroska_fonts, sha256_bytes,
};
use hikari_seams::{MemoryFontSource, TextMeasurePort, TextMeasureStyle};

use common::{
    fixture_base_ttf, fixture_collection_ttc, fixture_fallback_ttf, fixture_refresh_ttf, repo_root,
};

struct PureBytesService;

impl FontServicePort for PureBytesService {
    fn resolve(
        &self,
        _environment: &FontServiceEnvironment,
        _requests: &[FontRequest],
    ) -> Result<FontReport, FontError> {
        Err(FontError::RendererUnavailable)
    }

    fn system_faces(&self) -> Vec<SystemFace> {
        Vec::new()
    }

    fn collect(
        &self,
        _script: &[u8],
        _env: &FontServiceEnvironment,
        _cancel: Option<&AtomicBool>,
    ) -> Result<FontCollection, FontError> {
        Err(FontError::RendererUnavailable)
    }

    fn verify_reimport(
        &self,
        _script: &[u8],
        _collection: &FontCollection,
        _default_family: &str,
    ) -> Result<ReimportCheck, FontError> {
        Err(FontError::RendererUnavailable)
    }
}

fn name_table(records: u32, text: impl Fn(u32) -> String, shared: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut strings = Vec::new();
    let put16 = |buf: &mut Vec<u8>, v: u16| buf.extend_from_slice(&v.to_be_bytes());
    put16(&mut out, 0);
    put16(&mut out, records as u16);
    put16(&mut out, (6 + 12 * records) as u16);
    for i in 0..records {
        let start = if shared { 0 } else { strings.len() };
        if !shared || i == 0 {
            for ch in text(i).chars() {
                strings.push(0);
                strings.push(ch as u8);
            }
        }
        put16(&mut out, 3);
        put16(&mut out, 1);
        put16(&mut out, 0x409);
        put16(&mut out, 1);
        let len = if shared {
            strings.len() as u16
        } else {
            (strings.len() - start) as u16
        };
        put16(&mut out, len);
        put16(&mut out, start as u16);
    }
    out.extend_from_slice(&strings);
    out
}

fn collection_of(faces: u32, names: &[u8]) -> Vec<u8> {
    let base = fixture_base_ttf();
    let be16 = |i: usize| u16::from_be_bytes([base[i], base[i + 1]]) as u32;
    let be32 = |i: usize| u32::from_be_bytes([base[i], base[i + 1], base[i + 2], base[i + 3]]);
    let mut out = Vec::new();
    let tables = be16(4);
    let header = 12 + 4 * faces;
    out.extend_from_slice(&0x74746366u32.to_be_bytes());
    out.extend_from_slice(&0x00010000u32.to_be_bytes());
    out.extend_from_slice(&faces.to_be_bytes());
    for _ in 0..faces {
        out.extend_from_slice(&header.to_be_bytes());
    }
    out.extend_from_slice(&base[..12]);
    let offset = header + 12 + 16 * tables;
    let mut data = Vec::new();
    for t in 0..tables {
        let record = 12 + 16 * (t as usize);
        let tag = be32(record);
        let is_name = tag == 0x6E616D65;
        let from = be32(record + 8) as usize;
        let length = if is_name {
            names.len() as u32
        } else {
            be32(record + 12)
        };
        out.extend_from_slice(&tag.to_be_bytes());
        out.extend_from_slice(&be32(record + 4).to_be_bytes());
        out.extend_from_slice(&(offset + data.len() as u32).to_be_bytes());
        out.extend_from_slice(&length.to_be_bytes());
        if is_name {
            data.extend_from_slice(names);
        } else {
            data.extend_from_slice(&base[from..from + length as usize]);
        }
        while !data.len().is_multiple_of(4) {
            data.push(0);
        }
    }
    out.extend_from_slice(&data);
    out
}

// parity: FontPickerFaces.ExternalFontsAreListedFromTheirBytes
#[test]
fn external_fonts_are_listed_from_their_bytes() {
    let service = PureBytesService;
    let mut env = FontServiceEnvironment {
        system_fonts: false,
        external_fonts: vec![
            FontAttachment {
                name: "/refresh/refresh.ttf".to_owned(),
                bytes: Arc::from(fixture_refresh_ttf()),
            },
            FontAttachment {
                name: "/fixtures/collection.ttc".to_owned(),
                bytes: Arc::from(fixture_collection_ttc()),
            },
        ],
        ..FontServiceEnvironment::default()
    };
    let faces = service.picker_faces(&env);
    assert_eq!(faces.len(), 3);
    assert_eq!(faces[0].families[0], "HikariProbeRefresh");
    assert_eq!(faces[0].external_file, "/refresh/refresh.ttf");
    assert_eq!(faces[1].families[0], "HikariProbeCollectionA");
    assert_eq!(faces[2].families[0], "HikariProbeCollectionB");
    assert_eq!(faces[2].index, 1);
    assert_eq!(faces[2].external_file, "/fixtures/collection.ttc");

    env.external_fonts = vec![FontAttachment {
        name: "/x/broken.ttf".to_owned(),
        bytes: Arc::from(vec![1u8; 16]),
    }];
    assert!(service.picker_faces(&env).is_empty());
}

// parity: FontPickerFaces.ALeasesNamesAreReadFromItsBytes
#[test]
fn a_leases_names_are_read_from_its_bytes() {
    let names = font_names(&fixture_collection_ttc());
    for want in ["HikariProbeCollectionA", "HikariProbeCollectionB"] {
        assert!(names.iter().any(|n| n == want), "missing {want}");
    }
    assert!(font_names(&[1u8; 16]).is_empty());
}

// parity: FontPickerFaces.AHostileCollectionsNamesAreBounded
#[test]
fn a_hostile_collections_names_are_bounded() {
    let out = collection_of(32, &name_table(5000, |i| format!("Name{i:05}"), false));
    assert!(!out.is_empty());
    let started = Instant::now();
    let read = font_names(&out);
    assert!(read.iter().any(|n| n == "Name00000"));
    assert!(read.len() <= 4096);
    assert!(started.elapsed().as_millis() < 3000);
}

// parity: FontPickerFaces.AHostileCollectionsRepeatedLongNamesAreBounded
#[test]
fn a_hostile_collections_repeated_long_names_are_bounded() {
    let long_name = "A".repeat(16380);
    let out = collection_of(256, &name_table(2730, |_| long_name.clone(), true));
    assert!(!out.is_empty());
    let started = Instant::now();
    let read = font_names(&out);
    assert!(read.iter().any(|n| n == &long_name));
    assert!(started.elapsed().as_millis() < 3000);
}

// parity: FontPickerFaces.CoverageIsEveryCharacter
#[test]
fn coverage_is_every_character() {
    let service = PureBytesService;
    let env = FontServiceEnvironment {
        system_fonts: false,
        external_fonts: vec![
            FontAttachment {
                name: "base.ttf".to_owned(),
                bytes: Arc::from(fixture_base_ttf()),
            },
            FontAttachment {
                name: "fallback.ttf".to_owned(),
                bytes: Arc::from(fixture_fallback_ttf()),
            },
        ],
        ..FontServiceEnvironment::default()
    };
    let faces = service.picker_faces(&env);
    assert_eq!(faces.len(), 2);
    assert_eq!(
        service.faces_cover(&faces, &env, &['A', 'B']),
        vec![true, false]
    );
    assert_eq!(
        service.faces_cover(&faces, &env, &['中']),
        vec![false, true]
    );
    assert_eq!(
        service.faces_cover(&faces, &env, &['A', '中']),
        vec![false, false]
    );
    assert_eq!(
        service.faces_cover(&faces, &env, &['\0']),
        vec![false, false]
    );
}

struct MatroskaMemoryOutput {
    open_ok: bool,
    fail_folder: bool,
    opens: usize,
    failing: BTreeSet<String>,
    written: Vec<(String, Vec<u8>)>,
    committed: bool,
    discarded: bool,
    cancel_after_put: Option<Arc<AtomicBool>>,
}

impl Default for MatroskaMemoryOutput {
    fn default() -> Self {
        Self {
            open_ok: true,
            fail_folder: false,
            opens: 0,
            failing: BTreeSet::new(),
            written: Vec::new(),
            committed: false,
            discarded: false,
            cancel_after_put: None,
        }
    }
}

impl CollectorOutput for MatroskaMemoryOutput {
    fn open(&mut self) -> bool {
        self.opens += 1;
        self.open_ok
    }

    fn folder_failed(&self) -> bool {
        self.fail_folder
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> bool {
        if self.failing.contains(name) {
            return false;
        }
        self.written.push((name.to_owned(), bytes.to_vec()));
        if let Some(flag) = &self.cancel_after_put {
            flag.store(true, Ordering::Relaxed);
        }
        true
    }

    fn link(&mut self, _name: &str, _target: &str) -> bool {
        false
    }

    fn label(&mut self, _utf8_text: &str) -> bool {
        false
    }

    fn unlabel(&mut self) -> bool {
        false
    }

    fn commit(&mut self) -> bool {
        self.committed = true;
        true
    }

    fn discard(&mut self) {
        self.discarded = true;
    }
}

// parity: MatroskaFonts.FontAttachmentsAndTheirNames
#[test]
fn font_attachments_and_their_names() {
    let att = |track: i32, has_filename: bool, filename: &[u8], mime: &[u8], data: &[u8]| {
        MatroskaAttachmentInput {
            track,
            has_filename,
            filename: filename.to_vec(),
            mimetype: mime.to_vec(),
            data: Arc::from(data),
        }
    };
    let attachments = vec![
        att(6, true, b"Fixture Sans.ttf", b"font/ttf", b"a"),
        att(
            7,
            true,
            b"dir/sub\\Nested.otf",
            b"application/vnd.ms-opentype",
            b"b",
        ),
        att(8, true, b"", b"font/otf", b"c"),
        att(9, true, b"..", b"application/x-truetype-font", b"d"),
        att(10, true, "Zażółć.ttf".as_bytes(), b"font/ttf", b"e"),
        att(11, true, b"Caf\xe9.ttf", b"font/ttf", b"f"),
        att(12, true, b"cover.png", b"image/png", b"g"),
        att(13, true, b"dup.ttf", b"font/ttf", b"h"),
        att(14, true, b"dup.ttf", b"application/x-truetype-font", b"i"),
        att(15, false, b"", b"application/vnd.ms-opentype", b"j"),
        att(16, true, b"dir/", b"font/ttf", b"k"),
        att(17, true, b".", b"FONT/TTF", b"l"),
    ];
    let fonts = matroska_fonts(&attachments);
    let names: Vec<&str> = fonts.iter().map(|f| f.name.as_str()).collect();
    let tracks: Vec<i32> = fonts.iter().map(|f| f.track).collect();
    assert_eq!(
        names,
        vec![
            "Fixture Sans.ttf",
            "Nested.otf",
            "attachment_8.otf",
            "attachment_9.ttf",
            "Zażółć.ttf",
            "Café.ttf",
            "dup.ttf",
            "dup.ttf",
            "attachment_15.otf",
            "attachment_16.ttf",
        ]
    );
    assert_eq!(tracks, vec![6, 7, 8, 9, 10, 11, 13, 14, 15, 16]);
    assert_eq!(fonts[1].data, attachments[1].data);
}

#[test]
fn mkv_sfnt_and_collection_mimetypes_and_session_fonts_dedup() {
    assert!(is_font_mimetype(b"font/sfnt"));
    assert!(is_font_mimetype(b"font/collection"));
    assert!(fonts_from_mkv_enabled("/video/ep01.MKV"));
    assert!(!fonts_from_mkv_enabled("/video/ep01.mp4"));
    assert!(is_mkv_extension("movie.mkv"));

    let ttf = Arc::<[u8]>::from(fixture_base_ttf());
    let ttc = Arc::<[u8]>::from(fixture_collection_ttc());
    let attachments = vec![
        MatroskaAttachmentInput {
            track: 1,
            has_filename: true,
            filename: b"embedded.ttf".to_vec(),
            mimetype: b"font/sfnt".to_vec(),
            data: Arc::clone(&ttf),
        },
        MatroskaAttachmentInput {
            track: 2,
            has_filename: false,
            filename: Vec::new(),
            mimetype: b"font/collection".to_vec(),
            data: Arc::clone(&ttc),
        },
    ];
    let extracted = matroska_fonts(&attachments);
    assert_eq!(extracted.len(), 2);
    assert_eq!(extracted[1].name, "attachment_2.ttc");

    let mut session = SessionFonts::new();
    assert_eq!(session.generation(), 0);
    assert!(session.set_mkv_fonts(&extracted));
    assert_eq!(session.generation(), 1);
    assert!(!session.set_mkv_fonts(&extracted));
    assert_eq!(session.generation(), 1);

    // Duplicate bytes in external folder are SHA-256 deduplicated without adding a second MemoryFont.
    assert!(!session.set_external_fonts(vec![FontAttachment {
        name: "/ext/dup.ttf".to_owned(),
        bytes: Arc::clone(&ttf),
    }]));
    assert_eq!(session.generation(), 1);
    let snap = session.snapshot();
    assert_eq!(snap.memory_fonts.len(), 2);
    assert_eq!(snap.memory_fonts[0].sha256, sha256_bytes(&ttf));
    assert_eq!(snap.memory_fonts[0].source, MemoryFontSource::MkvAttachment);

    assert!(session.clear_mkv_fonts());
    assert_eq!(session.generation(), 2);
    assert_eq!(session.snapshot().memory_fonts.len(), 1);
    assert_eq!(
        session.snapshot().memory_fonts[0].source,
        MemoryFontSource::ExternalDirectory
    );
}

// parity: MatroskaFontsSave.EveryTabIntoOneOutput
#[test]
fn every_tab_into_one_output() {
    let mut output = MatroskaMemoryOutput::default();
    output.failing.insert("bad.ttf".to_owned());
    let tabs = vec![
        MatroskaFontTab {
            video_path: "/v/a.mp4".to_owned(),
            status: MatroskaFontTabStatus::NotMkv,
            fonts: Vec::new(),
        },
        MatroskaFontTab {
            video_path: "/v/b.mkv".to_owned(),
            status: MatroskaFontTabStatus::NoFonts,
            fonts: Vec::new(),
        },
        MatroskaFontTab {
            video_path: "/v/c.mkv".to_owned(),
            status: MatroskaFontTabStatus::Fonts,
            fonts: vec![
                MatroskaFont {
                    track: 6,
                    name: "one.ttf".to_owned(),
                    data: Arc::from(&b"1"[..]),
                },
                MatroskaFont {
                    track: 7,
                    name: "bad.ttf".to_owned(),
                    data: Arc::from(&b"2"[..]),
                },
            ],
        },
        MatroskaFontTab {
            video_path: "/v/d.mkv".to_owned(),
            status: MatroskaFontTabStatus::CannotOpen,
            fonts: Vec::new(),
        },
        MatroskaFontTab {
            video_path: "/v/e.mkv".to_owned(),
            status: MatroskaFontTabStatus::Fonts,
            fonts: vec![MatroskaFont {
                track: 3,
                name: "one.ttf".to_owned(),
                data: Arc::from(&b"3"[..]),
            }],
        },
    ];
    let saved = save_matroska_fonts(&tabs, &mut output, None);
    assert_eq!(saved.len(), 5);
    assert!(saved[0].saved.is_empty());
    assert_eq!(saved[2].saved, vec![true, false]);
    assert_eq!(saved[4].saved, vec![true]);
    assert_eq!(output.opens, 1);
    assert!(output.committed);
    assert_eq!(
        output.written,
        vec![
            ("one.ttf".to_owned(), b"1".to_vec()),
            ("one.ttf".to_owned(), b"3".to_vec()),
        ]
    );
}

// parity: MatroskaFontsSave.NothingToWriteOpensNothing
#[test]
fn nothing_to_write_opens_nothing() {
    let mut output = MatroskaMemoryOutput::default();
    let saved = save_matroska_fonts(
        &[MatroskaFontTab {
            video_path: "/v/b.mkv".to_owned(),
            status: MatroskaFontTabStatus::NoFonts,
            fonts: Vec::new(),
        }],
        &mut output,
        None,
    );
    assert_eq!(output.opens, 0);
    assert!(!output.committed);
    assert!(!saved[0].output_failed);
}

// parity: MatroskaFontsSave.AnOutputThatCannotBeOpenedSkipsTheTab
#[test]
fn an_output_that_cannot_be_opened_skips_the_tab() {
    let mut output = MatroskaMemoryOutput {
        open_ok: false,
        fail_folder: true,
        ..MatroskaMemoryOutput::default()
    };
    let tabs = vec![
        MatroskaFontTab {
            video_path: "/v/c.mkv".to_owned(),
            status: MatroskaFontTabStatus::Fonts,
            fonts: vec![MatroskaFont {
                track: 6,
                name: "one.ttf".to_owned(),
                data: Arc::from(&b"1"[..]),
            }],
        },
        MatroskaFontTab {
            video_path: "/v/e.mkv".to_owned(),
            status: MatroskaFontTabStatus::Fonts,
            fonts: vec![MatroskaFont {
                track: 3,
                name: "two.ttf".to_owned(),
                data: Arc::from(&b"3"[..]),
            }],
        },
    ];
    let saved = save_matroska_fonts(&tabs, &mut output, None);
    assert_eq!(output.opens, 2);
    assert!(saved[0].output_failed);
    assert!(saved[0].cannot_create_folder);
    assert!(saved[1].output_failed);
    assert!(output.written.is_empty());
    assert!(!output.committed);
}

// parity: MatroskaFontsSave.CancelDiscardsTheOutput
#[test]
fn cancel_discards_the_output() {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut output = MatroskaMemoryOutput {
        cancel_after_put: Some(Arc::clone(&cancel)),
        ..MatroskaMemoryOutput::default()
    };
    let tabs = vec![MatroskaFontTab {
        video_path: "/v/c.mkv".to_owned(),
        status: MatroskaFontTabStatus::Fonts,
        fonts: vec![
            MatroskaFont {
                track: 6,
                name: "one.ttf".to_owned(),
                data: Arc::from(&b"1"[..]),
            },
            MatroskaFont {
                track: 7,
                name: "two.ttf".to_owned(),
                data: Arc::from(&b"2"[..]),
            },
        ],
    }];
    let saved = save_matroska_fonts(&tabs, &mut output, Some(&cancel));
    assert!(saved[0].cancelled);
    assert_eq!(saved[0].saved, vec![true]);
    assert!(output.discarded);
    assert!(!output.committed);
}

struct MapPreviewSource {
    faces: HashMap<String, (Arc<[u8]>, u32)>,
}

impl FontPreviewSource for MapPreviewSource {
    fn lookup_face(&self, family: &str) -> Option<(Arc<[u8]>, u32)> {
        self.faces.get(family).cloned()
    }
}

// parity: FontFacesTest::eachFamilyInItsOwnFace
#[test]
fn each_family_in_its_own_face() {
    let fixtures = repo_root().join("tests/fixtures/libass-fork");
    let sym_bytes: Arc<[u8]> =
        Arc::from(fs::read(fixtures.join("forktest-symf020.ttf")).expect("read sym font"));
    let arabic_bytes: Arc<[u8]> =
        Arc::from(fs::read(fixtures.join("forktest-arabic.ttf")).expect("read arabic font"));
    let base_bytes: Arc<[u8]> = Arc::from(fixture_base_ttf());

    let mut source = MapPreviewSource {
        faces: HashMap::new(),
    };
    source
        .faces
        .insert("HikariProbeBase".to_owned(), (base_bytes, 0));
    source
        .faces
        .insert("ForkTestSymF020".to_owned(), (sym_bytes, 0));
    source
        .faces
        .insert("ForkTestArabic".to_owned(), (arabic_bytes, 0));

    let mut faces = FontFaces::new();
    assert_eq!(faces.lookups(), 0);

    let own = faces.face("HikariProbeBase", &source);
    assert_eq!(own.family, "HikariProbeBase");
    assert_eq!(own.sample, "");

    let pictures = faces.face("ForkTestSymF020", &source);
    assert_eq!(pictures.family, "ForkTestSymF020");
    assert_eq!(pictures.sample, "AaBbYyZz");

    let neither = faces.face("ForkTestArabic", &source);
    assert_eq!(neither.family, "");
    assert_eq!(neither.sample, "");

    let missing = faces.face("External extra.ttf", &source);
    assert_eq!(missing.family, "");
    assert_eq!(missing.sample, "");

    assert_eq!(faces.face("", &source).family, "");
    assert_eq!(faces.lookups(), 5);
    assert_eq!(faces.face("HikariProbeBase", &source), own);
    assert_eq!(faces.lookups(), 5);

    let before = faces.revision();
    faces.forget();
    assert_eq!(faces.lookups(), 0);
    assert_eq!(faces.revision(), before + 1);
    assert_eq!(faces.face("HikariProbeBase", &source), own);
    assert_eq!(faces.lookups(), 1);
}

// parity: FontFacesTest::textMeasureCachesAcrossPortsAndInvalidatesOnReload
#[test]
fn text_measure_caches_across_ports_and_invalidates_on_reload() {
    CachedTextMeasurePort::clear_shared_cache();
    let base_bytes: Arc<[u8]> = Arc::from(fixture_base_ttf());
    let b1 = Arc::clone(&base_bytes);
    let b2 = Arc::clone(&base_bytes);

    let first = Arc::new(CachedTextMeasurePort::shared_with_faces(move |_| {
        Some((Arc::clone(&b1), 0))
    }));
    let second = CachedTextMeasurePort::shared_with_faces(move |_| Some((Arc::clone(&b2), 0)));

    let style = TextMeasureStyle {
        font_family: "HikariProbeBase".to_owned(),
        font_size: 40.0,
        ..TextMeasureStyle::default()
    };
    let scaled = TextMeasureStyle {
        scale_x: 150.0,
        scale_y: 80.0,
        ..style.clone()
    };
    let spaced = TextMeasureStyle {
        spacing: 2.5,
        ..style.clone()
    };

    let empty = first.measure(&style, "").expect("empty");
    assert_eq!(empty.width, 0.0);

    let before_first = first.shaped_calls();
    let cold = first.measure(&style, "Karaoke syllable").expect("cold");
    assert!(cold.width > 0.0);
    assert_eq!(first.shaped_calls(), before_first + 1);

    let cached_same = first.measure(&style, "Karaoke syllable").expect("same");
    assert_eq!(cached_same, cold);
    assert_eq!(first.shaped_calls(), before_first + 1);

    let cached_other = second.measure(&style, "Karaoke syllable").expect("other");
    assert_eq!(cached_other.width, cold.width);
    assert_eq!(first.shaped_calls(), before_first + 1);

    let cached_scaled = second.measure(&scaled, "Karaoke syllable").expect("scaled");
    assert_eq!(cached_scaled.width, (1.5f32 * cold.width as f32) as f64);
    assert_eq!(cached_scaled.height, (0.8f32 * cold.height as f32) as f64);
    assert_eq!(first.shaped_calls(), before_first + 1);

    let spaced_cold = first.measure(&spaced, "Spacing").expect("spaced cold");
    let spaced_hot = second.measure(&spaced, "Spacing").expect("spaced hot");
    assert_eq!(spaced_hot.width, spaced_cold.width);

    let batch = [
        "Karaoke syllable",
        "",
        "Batch one",
        "Batch two",
        "Batch one",
    ];
    let before_batch = first.shaped_calls();
    let mut many = Vec::new();
    first.measure_many(&style, &batch, &mut many);
    assert_eq!(many.len(), batch.len());
    assert_eq!(many[0].expect("0").width, cold.width);
    assert_eq!(many[1].expect("1").width, 0.0);
    assert!(many[2].is_some() && many[3].is_some());
    assert_eq!(many[4].expect("4").width, many[2].expect("2").width);
    assert_eq!(first.shaped_calls(), before_batch + 2);

    let before_second_batch = first.shaped_calls();
    let mut many_cached = Vec::new();
    second.measure_many(&style, &batch, &mut many_cached);
    assert_eq!(first.shaped_calls(), before_second_batch);
    for i in 0..batch.len() {
        assert_eq!(many_cached[i].expect("c").width, many[i].expect("m").width);
    }

    reload_subtitle_fonts();
    let before_reload = first.shaped_calls();
    let after_reload = first
        .measure(&style, "Karaoke syllable")
        .expect("after reload");
    assert_eq!(after_reload.width, cold.width);
    assert_eq!(first.shaped_calls(), before_reload + 1);

    let mut handles = Vec::new();
    for _ in 0..4 {
        let port = Arc::clone(&first);
        let st = style.clone();
        handles.push(thread::spawn(move || {
            let mut sum = 0.0f64;
            for i in 0..50 {
                let txt = format!("Concurrent {}", i % 8);
                if let Some(e) = port.measure(&st, &txt) {
                    sum += e.width;
                }
            }
            sum
        }));
    }
    let widths: Vec<f64> = handles
        .into_iter()
        .map(|h| h.join().expect("join"))
        .collect();
    for &w in &widths[1..] {
        assert_eq!(w, widths[0]);
    }
}

#[test]
fn matroska_attachment_reader_skips_non_fonts_before_reading() {
    use hikari_fonts::read_matroska_fonts;
    use hikari_matroska::{
        AttachmentBlob, AttachmentMeta, AttachmentReadLimits, AttachmentReader, MatroskaError,
        MatroskaFailure,
    };
    use std::path::Path;
    use std::sync::Mutex;

    struct FakeReader {
        metas: Vec<AttachmentMeta>,
        read_uids: Mutex<Vec<u64>>,
    }

    impl AttachmentReader for FakeReader {
        fn list(&self, _path: &Path) -> Result<Vec<AttachmentMeta>, MatroskaError> {
            Ok(self.metas.clone())
        }

        fn read_attachment(
            &self,
            _path: &Path,
            uid: u64,
            _limits: AttachmentReadLimits,
        ) -> Result<AttachmentBlob, MatroskaError> {
            self.read_uids.lock().unwrap().push(uid);
            let meta = self
                .metas
                .iter()
                .find(|m| m.uid == Some(uid))
                .cloned()
                .ok_or_else(|| MatroskaError::new(MatroskaFailure::NotFound, "missing"))?;
            Ok(AttachmentBlob {
                meta,
                data: Arc::from(b"OTTOfont".as_slice()),
            })
        }
    }

    let reader = FakeReader {
        metas: vec![
            AttachmentMeta {
                track: 1,
                uid: Some(10),
                has_filename: true,
                filename: b"cover.jpg".to_vec(),
                mimetype: b"image/jpeg".to_vec(),
                size: 1024,
                description: None,
            },
            AttachmentMeta {
                track: 2,
                uid: Some(20),
                has_filename: true,
                filename: b"nested\\Sub/Sample.ttf".to_vec(),
                mimetype: b"font/sfnt".to_vec(),
                size: 8,
                description: None,
            },
        ],
        read_uids: Mutex::new(Vec::new()),
    };

    let fonts = read_matroska_fonts(
        &reader,
        Path::new("movie.mkv"),
        AttachmentReadLimits::default(),
    )
    .expect("read fonts");
    assert_eq!(fonts.len(), 1);
    assert_eq!(fonts[0].name, "Sample.ttf");
    assert_eq!(*reader.read_uids.lock().unwrap(), vec![20]);
}

#[test]
fn glyph_outline_port_traces_ass_drawing_commands() {
    use hikari_fonts::SfntGlyphOutlinePort;
    use hikari_seams::{GlyphOutlinePort, GlyphStyle};

    let bytes: Arc<[u8]> = Arc::from(fixture_base_ttf());
    let port = SfntGlyphOutlinePort::new(move |_| Some((Arc::clone(&bytes), 0)));
    let style = GlyphStyle {
        family: "HikariProbeBase".to_owned(),
        size: 40.0,
        ..GlyphStyle::default()
    };
    let outline = port.outline(&style, "AB").expect("outline");
    assert!(outline.width > 0.0);
    assert!(outline.height > 0.0);
    assert!(outline.ascent > 0.0);
    assert!(outline.drawing.contains("m "));
    assert!(outline.drawing.contains("l "));
}

// parity: TextOutlines.OpenFacesStayBoundedAcrossManyFamilies
#[test]
fn open_faces_stay_bounded_across_many_families() {
    use hikari_fonts::SfntGlyphOutlinePort;
    use hikari_seams::{GlyphOutlinePort, GlyphStyle};

    let bytes: Arc<[u8]> = Arc::from(fixture_base_ttf());
    let port = SfntGlyphOutlinePort::new(move |style| {
        style
            .family
            .starts_with("Family ")
            .then(|| (Arc::clone(&bytes), 0))
    });
    let mut most = 0usize;
    for i in 0..100 {
        let style = GlyphStyle {
            family: format!("Family {i}"),
            size: 40.0,
            ..GlyphStyle::default()
        };
        assert!(port.outline(&style, "A").is_some());
        most = most.max(port.open_faces());
    }
    assert!(most <= 32, "open faces peaked at {most}");
    assert!(
        port.outline(
            &GlyphStyle {
                family: "Family 0".to_owned(),
                size: 40.0,
                ..GlyphStyle::default()
            },
            "A",
        )
        .is_some()
    );
    port.fonts_changed();
    assert_eq!(port.open_faces(), 0);
}

#[test]
fn outline_cache_skips_stale_entry_after_concurrent_reload() {
    use hikari_fonts::{SfntGlyphOutlinePort, reload_subtitle_fonts};
    use hikari_seams::{GlyphOutlinePort, GlyphStyle};

    let bytes: Arc<[u8]> = Arc::from(fixture_base_ttf());
    let port = SfntGlyphOutlinePort::new(move |_| {
        reload_subtitle_fonts();
        Some((Arc::clone(&bytes), 0))
    });
    let style = GlyphStyle {
        family: "Reloaded".to_owned(),
        size: 40.0,
        ..GlyphStyle::default()
    };
    assert!(port.outline(&style, "A").is_some());
    assert_eq!(port.open_faces(), 0);
}

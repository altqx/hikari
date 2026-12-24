mod common;

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use hikari_fonts::{
    CachedTextMeasurePort, CollectorOutput, FontAttachment, FontCollection, FontError, FontFaces,
    FontPreviewSource, FontReport, FontRequest, FontServiceEnvironment, FontServicePort,
    MatroskaAttachmentInput, MatroskaFont, MatroskaFontTab, MatroskaFontTabStatus, ReimportCheck,
    SessionFonts, SystemFace, fonts_from_mkv_enabled, is_font_mimetype, is_mkv_extension,
    matroska_fonts, memory_fonts, outline_face_text, read_matroska_font_tabs,
    reload_subtitle_fonts, save_matroska_fonts, sha256_bytes, usable_matroska_fonts,
};
use hikari_matroska::{
    AttachmentBlob, AttachmentMeta, AttachmentReadLimits, AttachmentReader, MatroskaError,
    MatroskaFailure,
};
use hikari_seams::{GlyphStyle, MemoryFont, MemoryFontSource, TextMeasurePort, TextMeasureStyle};

use common::{fixture_base_ttf, fixture_collection_ttc, fixture_refresh_ttf, repo_root};

/// Videos that each hold fonts with the given names and bytes.
struct Videos(HashMap<PathBuf, Vec<(&'static str, &'static [u8])>>);

impl AttachmentReader for Videos {
    fn list(&self, path: &Path) -> Result<Vec<AttachmentMeta>, MatroskaError> {
        let fonts = self
            .0
            .get(path)
            .ok_or_else(|| MatroskaError::new(MatroskaFailure::CannotOpen, ""))?;
        let metas = (0..).zip(fonts).map(|(uid, (name, bytes))| AttachmentMeta {
            track: 1,
            uid: Some(uid),
            has_filename: true,
            filename: name.as_bytes().to_vec(),
            mimetype: b"font/ttf".to_vec(),
            size: bytes.len() as u64,
            description: None,
        });
        Ok(metas.collect())
    }

    fn read_attachment(
        &self,
        path: &Path,
        uid: u64,
        limits: AttachmentReadLimits,
    ) -> Result<AttachmentBlob, MatroskaError> {
        let meta = self.list(path)?.swap_remove(uid as usize);
        let data = self.0[path][uid as usize].1;
        if data.len() > limits.max_attachment_bytes {
            return Err(MatroskaError::new(MatroskaFailure::LimitExceeded, ""));
        }
        let data = data.into();
        Ok(AttachmentBlob { meta, data })
    }
}

#[test]
fn fonts_of_several_videos_never_share_a_name_and_repeats_are_left_out() {
    let [first, second, lost, other] =
        ["1.mkv", "2.mkv", "lost.mkv", "other.mp4"].map(PathBuf::from);
    let videos = Videos(HashMap::from([
        (
            first.clone(),
            vec![("a.ttf", &b"one"[..]), ("b.ttf", &b"both"[..])],
        ),
        (
            second.clone(),
            vec![("A.ttf", &b"two"[..]), ("b.ttf", &b"both"[..])],
        ),
    ]));
    let limits = AttachmentReadLimits::default();
    let paths = [first.clone(), second, lost, other];
    let go_on = AtomicBool::new(false);
    let tabs = read_matroska_font_tabs(&videos, &paths, limits, &go_on).expect("not cancelled");
    let names = |tab: &MatroskaFontTab| -> Vec<String> {
        tab.fonts.iter().map(|font| font.name.clone()).collect()
    };
    assert_eq!(names(&tabs[0]), ["a.ttf", "b.ttf"]);
    assert_eq!(names(&tabs[1]), ["A (2).ttf"]);
    assert_eq!(&tabs[1].fonts[0].data[..], b"two");
    assert_eq!(tabs[2].status, MatroskaFontTabStatus::CannotOpen);
    assert_eq!(tabs[3].status, MatroskaFontTabStatus::NotMkv);

    let small = AttachmentReadLimits {
        max_attachment_bytes: 3,
        ..limits
    };
    let usable = usable_matroska_fonts(&videos, &first, small).expect("readable");
    assert_eq!(usable.len(), 1);
    assert_eq!(usable[0].name, "a.ttf");
}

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
        att(18, true, b"DUP.ttf", b"font/ttf", b"h"),
        att(19, true, b"DUP.ttf", b"font/ttf", b"m"),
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
            "dup (2).ttf",
            "attachment_15.otf",
            "attachment_16.ttf",
            "DUP (3).ttf",
        ]
    );
    assert_eq!(tracks, vec![6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 19]);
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
    let video = || -> Arc<[MemoryFont]> {
        let fonts = extracted.iter().map(|font| FontAttachment {
            name: font.name.clone(),
            bytes: Arc::clone(&font.data),
        });
        memory_fonts(fonts, MemoryFontSource::MkvAttachment).into()
    };
    assert!(session.set_video_fonts(video()));
    assert_eq!(session.generation(), 1);
    assert!(!session.set_video_fonts(video()));
    assert_eq!(session.generation(), 1);

    // Duplicate bytes in external folder are SHA-256 deduplicated without adding a second MemoryFont.
    let external = |bytes: Arc<[u8]>| {
        let font = FontAttachment {
            name: "/ext/dup.ttf".to_owned(),
            bytes,
        };
        memory_fonts([font], MemoryFontSource::ExternalDirectory)
    };
    assert!(!session.set_external_fonts(external(Arc::clone(&ttf))));
    assert!(!session.set_external_fonts(external(Arc::from(&ttf[..]))));
    assert!(Arc::ptr_eq(&session.external_fonts()[0].bytes, &ttf));
    assert_eq!(session.generation(), 1);
    let snap = session.snapshot();
    assert_eq!(snap.memory_fonts.len(), 2);
    assert_eq!(snap.memory_fonts[0].sha256, sha256_bytes(&ttf));
    assert_eq!(snap.memory_fonts[0].source, MemoryFontSource::MkvAttachment);

    assert!(session.set_video_fonts(Arc::from([])));
    assert_eq!(session.generation(), 2);
    assert_eq!(session.snapshot().memory_fonts.len(), 1);
    assert_eq!(
        session.snapshot().memory_fonts[0].source,
        MemoryFontSource::ExternalDirectory
    );
}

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

struct MapPreviewSource {
    faces: HashMap<String, (Arc<[u8]>, u32)>,
}

impl FontPreviewSource for MapPreviewSource {
    fn lookup_face(&self, family: &str) -> Option<(Arc<[u8]>, u32)> {
        self.faces.get(family).cloned()
    }
}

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

    assert!(second.covers(&style, "Karaoke"));
    assert!(!second.covers(&style, "Karaoke \u{6f22}"));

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
    let unspaced = first.measure(&style, "Spacing").expect("unspaced");
    assert!((spaced_cold.width - unspaced.width - 7.0 * 2.5).abs() < 1e-3);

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
fn text_outlines_have_the_size_kerning_and_synthetic_styles_of_freetype() {
    let font = repo_root().join("assets/fonts/dejavu/DejaVuSans.ttf");
    let face = (std::fs::read(font).expect("font").into(), 0);
    let plain = GlyphStyle {
        size: 40.0,
        ..GlyphStyle::default()
    };
    let styled = GlyphStyle {
        bold: true,
        italic: true,
        underline: true,
        strike_out: true,
        scale_x: 120.0,
        scale_y: 80.0,
        spacing: 2.5,
        ..plain.clone()
    };
    let words = |drawing: &str| drawing.split(' ').map(str::to_owned).collect::<Vec<_>>();
    for (style, width, height, wanted) in [
        (
            plain,
            44.815186,
            40.0,
            "m 11.745 10.185 l 7.148 22.651 l 16.359 22.651 l 11.745 10.185 m 9.832 6.846 l \
             13.675 6.846 l 23.221 31.896 l 19.698 31.896 l 17.416 25.47 l 6.124 25.47 l 3.842 \
             31.896 l 0.269 31.896 l 9.832 6.846 m 31.141 31.896 l 21.577 6.846 l 25.117 6.846 l \
             33.053 27.936 l 41.007 6.846 l 44.53 6.846 l 34.983 31.896 l 31.141 31.896",
        ),
        (
            styled,
            59.778223,
            32.0,
            "m 23.064 8.552 l 13.35 17.692 l 23.479 17.692 l 23.064 8.552 m 22.334 5.047 l 27.388 \
             5.047 l 28.655 25.517 l 23.732 25.517 l 23.614 20.376 l 10.519 20.376 l 5.16 25.517 \
             l 0.177 25.517 l 22.334 5.047 m 40.469 25.517 l 39.182 5.047 l 44.121 5.047 l 45.021 \
             21.525 l 62.742 5.047 l 67.66 5.047 l 45.524 25.517 l 40.469 25.517 m 0 26.658 l \
             59.778 26.658 59.778 27.866 0 27.866 m 0 17.718 l 59.778 17.718 59.778 19.087 0 \
             19.087",
        ),
    ] {
        let outline = outline_face_text(&face, &HashMap::new(), &style, "AV").expect("outline");
        assert!((outline.width - width).abs() < 0.01, "{}", outline.width);
        assert!((outline.height - height).abs() < 0.01, "{}", outline.height);
        let (drawn, wanted) = (words(&outline.drawing), words(wanted));
        assert_eq!(drawn.len(), wanted.len(), "{}", outline.drawing);
        for (drawn, wanted) in drawn.iter().zip(&wanted) {
            match (drawn.parse::<f64>(), wanted.parse::<f64>()) {
                (Ok(drawn), Ok(wanted)) => assert!((drawn - wanted).abs() < 0.01),
                _ => assert_eq!(drawn, wanted),
            }
        }
    }
}

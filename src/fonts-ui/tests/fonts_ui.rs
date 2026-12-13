use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{AppContext as _, Entity, TestAppContext};
use hikari_ass::{Loaded, load_ass};
use hikari_document::DocumentId;
use hikari_fonts::{
    CollectedFont, CollectorAction, FaceListProgress, FontCollection, FontError, FontReport,
    FontRequest, FontServiceEnvironment, FontServicePort, LoadAction, LoadChoice, NameMatch,
    PickerResolutionKind, ReimportCheck, RenameClash, RequestReport, ResolvedFace, SelectionStage,
    SystemFace, font_catalogs_autosave_file,
};
use hikari_fonts_ui::{
    CollectorStage, FontCatalogWindowState, FontCatalogsEntity, FontCatalogsEvent,
    FontCollectorEntity, FontFamilyBoxState, FontPickerSampleSource, FontPickerState,
    FontsFromSubtitlesState, collector::attached_font_bytes, decode_document_font_attachments,
    document_font_attachment_names,
};
use hikari_settings::{Defaults, SettingValue, ids};
use hikari_shell::{
    DocumentSessionEntity, I18nEntity, MediaSessionEntity, SettingsEntity, WorkspaceEntity,
    install_shell_globals,
};
use hikari_subtitle::{AttachmentKind, Document, SubtitleFormat};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "hikari-fonts-ui-{tag}-{}-{n}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

type ResolveHook = Arc<dyn Fn() + Send + Sync>;
type ScanStepHook = Arc<dyn Fn() + Send + Sync>;

struct FakeFontService {
    families: Mutex<Vec<(String, String, Option<String>)>>,
    refreshes: AtomicUsize,
    on_resolve: Mutex<Option<ResolveHook>>,
    on_scan_step: Mutex<Option<ScanStepHook>>,
}

impl FakeFontService {
    fn new(families: Vec<(&str, &str, Option<&str>)>) -> Self {
        Self {
            families: Mutex::new(
                families
                    .into_iter()
                    .map(|(f, chars, path)| {
                        (f.to_owned(), chars.to_owned(), path.map(str::to_owned))
                    })
                    .collect(),
            ),
            refreshes: AtomicUsize::new(0),
            on_resolve: Mutex::new(None),
            on_scan_step: Mutex::new(None),
        }
    }

    fn set_on_resolve(&self, hook: Option<ResolveHook>) {
        *self.on_resolve.lock().unwrap() = hook;
    }

    fn set_on_scan_step(&self, hook: Option<ScanStepHook>) {
        *self.on_scan_step.lock().unwrap() = hook;
    }

    fn refreshes(&self) -> usize {
        self.refreshes.load(Ordering::Relaxed)
    }
}

impl FontServicePort for FakeFontService {
    fn resolve(
        &self,
        environment: &FontServiceEnvironment,
        requests: &[FontRequest],
    ) -> Result<FontReport, FontError> {
        let hook = self.on_resolve.lock().unwrap().clone();
        if let Some(h) = hook {
            h();
        }
        let families = self.families.lock().unwrap().clone();
        let mut faces = Vec::new();
        let mut out = Vec::with_capacity(requests.len());
        for req in requests {
            if let Some((fam, _, path)) = families
                .iter()
                .find(|(f, _, _)| f.eq_ignore_ascii_case(&req.family))
            {
                let idx = faces.len();
                faces.push(ResolvedFace {
                    stage: SelectionStage::Requested,
                    requested_family: req.family.clone(),
                    bold: if req.bold { 700 } else { 400 },
                    italic: i32::from(req.italic),
                    family_names: vec![fam.clone()],
                    name_match: NameMatch::Family,
                    path: path.clone().unwrap_or_default(),
                    ..ResolvedFace::default()
                });
                out.push(RequestReport {
                    request: req.clone(),
                    faces: vec![idx],
                    requested_family_found: true,
                    substituted: false,
                    fallback_used: false,
                    missing_glyphs: Vec::new(),
                });
            } else if let Some(att) = environment
                .attachments
                .iter()
                .chain(environment.external_fonts.iter())
                .find(|a| a.name.to_lowercase().contains(&req.family.to_lowercase()))
            {
                let idx = faces.len();
                faces.push(ResolvedFace {
                    stage: SelectionStage::Requested,
                    requested_family: req.family.clone(),
                    bold: 400,
                    italic: 0,
                    embedded: true,
                    family_names: vec![req.family.clone()],
                    name_match: NameMatch::Family,
                    path: att.name.clone(),
                    attachment: att.name.clone(),
                    ..ResolvedFace::default()
                });
                out.push(RequestReport {
                    request: req.clone(),
                    faces: vec![idx],
                    requested_family_found: true,
                    substituted: false,
                    fallback_used: false,
                    missing_glyphs: Vec::new(),
                });
            } else {
                let idx = faces.len();
                faces.push(ResolvedFace {
                    stage: SelectionStage::Requested,
                    requested_family: req.family.clone(),
                    bold: 400,
                    italic: 0,
                    family_names: vec!["DejaVu Sans".to_owned()],
                    name_match: NameMatch::None,
                    ..ResolvedFace::default()
                });
                out.push(RequestReport {
                    request: req.clone(),
                    faces: vec![idx],
                    requested_family_found: false,
                    substituted: true,
                    fallback_used: false,
                    missing_glyphs: Vec::new(),
                });
            }
        }
        Ok(FontReport {
            faces,
            requests: out,
            ..FontReport::default()
        })
    }

    fn system_faces(&self) -> Vec<SystemFace> {
        let families = self.families.lock().unwrap().clone();
        families
            .into_iter()
            .map(|(fam, _, path)| SystemFace {
                families: vec![fam.clone()],
                listed_family: fam,
                path: path.unwrap_or_default(),
                weight: 400,
                ..SystemFace::default()
            })
            .collect()
    }

    fn list_system_faces(&self, mut progress: Option<FaceListProgress<'_>>) -> Vec<SystemFace> {
        let families = self.families.lock().unwrap().clone();
        let total = families.len() as i32;
        let mut out = Vec::with_capacity(families.len());
        for (idx, (fam, _, path)) in families.into_iter().enumerate() {
            let hook = self.on_scan_step.lock().unwrap().clone();
            if let Some(h) = hook {
                h();
            }
            out.push(SystemFace {
                families: vec![fam.clone()],
                listed_family: fam,
                path: path.unwrap_or_default(),
                weight: 400,
                ..SystemFace::default()
            });
            if let Some(cb) = progress.as_mut()
                && !cb(idx + 1, total)
            {
                return out;
            }
        }
        out
    }

    fn faces_cover(
        &self,
        faces: &[SystemFace],
        _environment: &FontServiceEnvironment,
        characters: &[char],
    ) -> Vec<bool> {
        let families = self.families.lock().unwrap().clone();
        faces
            .iter()
            .map(|face| {
                if let Some((_, chars, _)) = families
                    .iter()
                    .find(|(f, _, _)| f.eq_ignore_ascii_case(&face.listed_family))
                {
                    characters.iter().all(|c| chars.contains(*c))
                } else {
                    true
                }
            })
            .collect()
    }

    fn collect(
        &self,
        script: &[u8],
        _environment: &FontServiceEnvironment,
        _cancel: Option<&AtomicBool>,
    ) -> Result<FontCollection, FontError> {
        let doc = Document::new(load_ass(script).document);
        let styles = hikari_editor_core::decode_styles(&doc);
        let families = self.families.lock().unwrap().clone();
        if styles.len() != 1 || styles[0].name != "P" {
            return Ok(FontCollection {
                provider: "fake".to_owned(),
                frame_hashes: vec!["frame".to_owned()],
                ..FontCollection::default()
            });
        }
        let requested = &styles[0].fontname;
        let mut out = FontCollection {
            provider: "fake".to_owned(),
            frame_hashes: vec!["probe".to_owned()],
            ..FontCollection::default()
        };
        let Some((fam, _, path_opt)) = families
            .iter()
            .find(|(f, _, _)| f.eq_ignore_ascii_case(requested))
        else {
            out.missing_families.push(requested.clone());
            return Ok(out);
        };
        let path = path_opt.clone().unwrap_or_default();
        let bytes = if !path.is_empty() {
            fs::read(&path).ok().map(Arc::<[u8]>::from)
        } else {
            None
        };
        let sha256 = bytes
            .as_deref()
            .map(hikari_fonts::sha256_hex)
            .unwrap_or_else(|| format!("fake-sha-{}", fam.to_lowercase()));
        let name = Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(fam)
            .to_owned();
        out.selections.push(ResolvedFace {
            stage: SelectionStage::Requested,
            requested_family: requested.clone(),
            bold: 400,
            italic: 0,
            sha256: sha256.clone(),
            family_names: vec![fam.clone()],
            name_match: NameMatch::Family,
            path: path.clone(),
            ..ResolvedFace::default()
        });
        out.fonts.push(CollectedFont {
            sha256,
            bytes,
            name,
            path,
            faces: vec![0],
            ..CollectedFont::default()
        });
        Ok(out)
    }

    fn verify_reimport(
        &self,
        _script: &[u8],
        _collection: &FontCollection,
        _default_family: &str,
    ) -> Result<ReimportCheck, FontError> {
        Ok(ReimportCheck {
            identical: true,
            differing_frames: Vec::new(),
        })
    }

    fn refresh(&self) {
        self.refreshes.fetch_add(1, Ordering::Relaxed);
    }
}

struct TestHarness {
    _dir: TempDir,
    catalog_dir: PathBuf,
    service: Arc<FakeFontService>,
    settings: Entity<SettingsEntity>,
    i18n: Entity<I18nEntity>,
    workspace: Entity<WorkspaceEntity>,
    media: Entity<MediaSessionEntity>,
    catalogs: Entity<FontCatalogsEntity>,
    collector: Entity<FontCollectorEntity>,
}

fn setup_harness(
    cx: &mut TestAppContext,
    families: Vec<(&str, &str, Option<&str>)>,
    initial_toml: Option<&str>,
) -> TestHarness {
    let dir = TempDir::new("harness");
    let catalog_dir = dir.path().join("catalogs");
    fs::create_dir_all(&catalog_dir).expect("catalog dir");
    if let Some(toml) = initial_toml {
        fs::write(catalog_dir.join("fonts.toml"), toml).expect("write fonts.toml");
    }
    let service = Arc::new(FakeFontService::new(families));
    let (settings, i18n, workspace, media, catalogs, collector) = cx.update(|cx| {
        install_shell_globals(cx);
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let media = cx.new(|_| MediaSessionEntity::new());
        let catalogs = cx.new(|cx| {
            FontCatalogsEntity::new(
                catalog_dir.clone(),
                Arc::clone(&service) as Arc<dyn FontServicePort>,
                Some(settings.clone()),
                Some(i18n.clone()),
                Some(workspace.clone()),
                Some(media.clone()),
                cx,
            )
        });
        let collector = cx.new(|cx| {
            FontCollectorEntity::new(
                Arc::clone(&service) as Arc<dyn FontServicePort>,
                catalogs.clone(),
                Some(settings.clone()),
                Some(i18n.clone()),
                Some(workspace.clone()),
                Some(media.clone()),
                cx,
            )
        });
        (settings, i18n, workspace, media, catalogs, collector)
    });
    cx.update(|cx| {
        catalogs.update(cx, |c, cx| {
            c.refresh_fonts(cx);
            assert!(c.wait_scanned(Duration::from_secs(5), cx));
        });
    });
    TestHarness {
        _dir: dir,
        catalog_dir,
        service,
        settings,
        i18n,
        workspace,
        media,
        catalogs,
        collector,
    }
}

fn open_ass_doc(
    cx: &mut TestAppContext,
    workspace: &Entity<WorkspaceEntity>,
    content: &str,
) -> (DocumentId, Entity<DocumentSessionEntity>) {
    let loaded: Loaded = load_ass(content.as_bytes());
    let doc = Document::new(loaded.document);
    cx.update(|cx| {
        let doc_id = workspace.update(cx, |ws, cx| ws.create_unsaved(doc, cx));
        let sess = workspace
            .read(cx)
            .session_entity(doc_id)
            .expect("session entity");
        (doc_id, sess)
    })
}

fn open_srt_doc(
    cx: &mut TestAppContext,
    workspace: &Entity<WorkspaceEntity>,
    content: &str,
) -> (DocumentId, Entity<DocumentSessionEntity>) {
    let mut loaded: Loaded = load_ass(content.as_bytes());
    loaded.document.format = SubtitleFormat::Srt;
    let doc = Document::new(loaded.document);
    cx.update(|cx| {
        let doc_id = workspace.update(cx, |ws, cx| ws.create_unsaved(doc, cx));
        let sess = workspace
            .read(cx)
            .session_entity(doc_id)
            .expect("session entity");
        (doc_id, sess)
    })
}

fn standard_ass(dialogue: &str) -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
Style: Sign,Nowhere,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{dialogue}"
    )
}

fn picker_toml() -> &'static str {
    "version = 1\n\n\
[[catalog]]\nname = \"A\"\nfonts = [\"Verdana\", \"Arial\", \"Not Installed\"]\n\n\
[[catalog]]\nname = \"B\"\nfonts = [\"Impact\"]\n"
}

fn picker_families() -> Vec<(&'static str, &'static str, Option<&'static str>)> {
    vec![
        ("Arial", "aą", None),
        ("Comic Sans MS", "a", None),
        ("Impact", "a", None),
        ("Tahoma", "aą", None),
        ("Verdana", "a", None),
    ]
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

fn build_mkv_with_fonts(fonts: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut attached_files = Vec::new();
    for (idx, (name, mime, bytes)) in fonts.iter().enumerate() {
        let mut file_body = Vec::new();
        file_body.extend_from_slice(&ebml_elem(&[0x46, 0x6E], name.as_bytes()));
        file_body.extend_from_slice(&ebml_elem(&[0x46, 0x60], mime.as_bytes()));
        file_body.extend_from_slice(&ebml_elem(&[0x46, 0x5C], bytes));
        let uid = (idx as u8) + 1;
        file_body.extend_from_slice(&ebml_elem(&[0x46, 0xAE], &[uid]));
        attached_files.extend_from_slice(&ebml_elem(&[0x61, 0xA7], &file_body));
    }
    let attachments = ebml_elem(&[0x19, 0x41, 0xA4, 0x69], &attached_files);
    let ebml_header = ebml_elem(
        &[0x1A, 0x45, 0xDF, 0xA3],
        &ebml_elem(&[0x42, 0x82], b"matroska"),
    );
    let segment = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &attachments);
    let mut out = ebml_header;
    out.extend_from_slice(&segment);
    out
}

// parity: ShellTest::fontPickerTagsTheSelectionAndCancelTakesItBack
#[gpui::test]
fn font_picker_tags_the_selection_and_cancel_takes_it_back(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let (_, sess) = open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,abc\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,def\n",
        ),
    );
    let picker = cx.update(|cx| {
        cx.new(|cx| {
            FontPickerState::new(
                h.catalogs.clone(),
                Some(h.workspace.clone()),
                Some(h.i18n.clone()),
                cx,
            )
        })
    });

    cx.update(|cx| {
        assert!(picker.update(cx, |p, cx| p.open_for_active(0, 3, true, cx)));
        let st = picker.read(cx);
        assert!(st.is_visible());
        assert_eq!(st.title(cx), "Choose font");
        assert_eq!(st.family(), "Arial");
        assert_eq!(st.size_text(), "20");
        assert_eq!(st.sample_text(), "abc");
        assert_eq!(st.sample_source(), FontPickerSampleSource::SelectedText);
        assert_eq!(st.sample_source_label(cx), "Selected text");

        picker.update(cx, |p, cx| p.set_bold(true, cx));
        assert_eq!(
            sess.read(cx)
                .draft_text()
                .map(String::from_utf8_lossy)
                .as_deref(),
            Some("{\\b1}abc{\\b0}")
        );

        picker.update(cx, |p, cx| p.set_size("30", cx));
        assert_eq!(
            sess.read(cx)
                .draft_text()
                .map(String::from_utf8_lossy)
                .as_deref(),
            Some("{\\b1\\fs30}abc{\\b0\\fs20}")
        );

        picker.update(cx, |p, cx| p.accept(cx));
        assert!(!picker.read(cx).is_visible());
        assert!(sess.update(cx, |s, cx| s.commit_draft(cx)));
        let steps = sess.read(cx).history_steps().len();

        assert!(picker.update(cx, |p, cx| p.open_for_active(0, 0, false, cx)));
        assert_eq!(picker.read(cx).size_text(), "30");
        assert_eq!(picker.read(cx).sample_source_label(cx), "Line text");
        picker.update(cx, |p, cx| p.set_italic(true, cx));
        assert!(
            sess.read(cx)
                .draft_text()
                .map(|b| String::from_utf8_lossy(b).contains("\\i1"))
                .unwrap_or(false)
        );
        picker.update(cx, |p, cx| p.cancel(cx));
        assert!(sess.read(cx).draft_line().is_none());
        assert_eq!(sess.read(cx).history_steps().len(), steps);
        let committed = String::from_utf8_lossy(
            &sess
                .read(cx)
                .document()
                .lines()
                .next()
                .expect("first line")
                .text,
        );
        assert_eq!(committed, "{\\b1\\fs30}abc{\\b0\\fs20}");
    });
}

// parity: ShellTest::fontPickerSearchesAndFiltersTheFamilies
#[gpui::test]
fn font_picker_searches_and_filters_the_families(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let picker = cx.update(|cx| {
        cx.new(|cx| {
            FontPickerState::new(
                h.catalogs.clone(),
                Some(h.workspace.clone()),
                Some(h.i18n.clone()),
                cx,
            )
        })
    });
    cx.update(|cx| {
        assert_eq!(
            picker.read(cx).choices(cx),
            vec!["All fonts", "Without catalogue", "A", "B"]
        );
        assert_eq!(
            picker.read(cx).shown_families(cx),
            vec!["Arial", "Comic Sans MS", "Impact", "Tahoma", "Verdana"]
        );

        picker.update(cx, |p, cx| p.set_search("an", cx));
        assert_eq!(
            picker.read(cx).shown_families(cx),
            vec!["Comic Sans MS", "Verdana"]
        );

        picker.update(cx, |p, cx| {
            p.set_search("", cx);
            p.set_character_filter("ą", cx);
        });
        assert_eq!(picker.read(cx).shown_families(cx), vec!["Arial", "Tahoma"]);

        picker.update(cx, |p, cx| {
            p.set_character_filter("", cx);
            p.choose_catalog(2, cx);
        });
        assert_eq!(picker.read(cx).shown_families(cx), vec!["Arial", "Verdana"]);

        picker.update(cx, |p, cx| p.choose_catalog(1, cx));
        assert_eq!(
            picker.read(cx).shown_families(cx),
            vec!["Comic Sans MS", "Tahoma"]
        );
    });
}

// parity: ShellTest::fontPickerUsesTheDocumentsAttachedFonts
#[gpui::test]
fn font_picker_uses_the_documents_attached_fonts(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let (_, sess) = open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,abc\n"),
    );
    cx.run_until_parked();
    cx.update(|cx| {
        sess.update(cx, |s, cx| {
            let rev = s.session().revision();
            let _ = s.run(
                hikari_document::Command::new(
                    b"Attach".to_vec(),
                    rev,
                    BTreeSet::new(),
                    true,
                    |doc| {
                        doc.add_attachment(AttachmentKind::Font, b"custom_0.ttf", b"font payload")
                    },
                ),
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        h.catalogs.update(cx, |c, cx| {
            assert!(c.wait_scanned(Duration::from_secs(5), cx));
            assert!(c.all_fonts().iter().any(|f| f.contains("custom_0.ttf")));
        });
    });
}

// parity: ShellTest::fontPickerPreviewFollowsTheRawLine
#[gpui::test]
fn font_picker_preview_follows_the_raw_line(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\b1}ab{\\b0}c\n"),
    );
    let picker = cx.update(|cx| {
        cx.new(|cx| {
            FontPickerState::new(
                h.catalogs.clone(),
                Some(h.workspace.clone()),
                Some(h.i18n.clone()),
                cx,
            )
        })
    });
    cx.update(|cx| {
        assert!(picker.update(cx, |p, cx| p.open_for_active(0, 7, false, cx)));
        assert_eq!(picker.read(cx).sample_text(), "ab");
        assert_eq!(picker.read(cx).sample_source_label(cx), "Selected text");
        h.catalogs.update(cx, |c, cx| {
            assert!(c.wait_resolved(Duration::from_secs(5), cx));
        });
    });
    cx.run_until_parked();
    let first_req = cx.update(|cx| {
        assert!(picker.read(cx).resolution().is_some());
        let first_req = picker.read(cx).resolve_request();

        let sample_before = h.catalogs.read(cx).sample_key();
        h.catalogs.update(cx, |c, cx| c.refresh_fonts(cx));
        assert!(h.catalogs.read(cx).sample_key() > sample_before);
        first_req
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_ne!(picker.read(cx).resolve_request(), first_req);
        assert!(picker.read(cx).resolution().is_none());
        h.catalogs.update(cx, |c, cx| {
            assert!(c.wait_resolved(Duration::from_secs(5), cx));
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(picker.read(cx).resolution().is_some());

        picker.update(cx, |p, cx| p.cancel(cx));
        assert!(picker.update(cx, |p, cx| p.open_for_active(0, 5, false, cx)));
        assert_eq!(picker.read(cx).sample_text(), "abc");
        assert_eq!(picker.read(cx).sample_source_label(cx), "Line text");
    });
}

// parity: ShellTest::fontChecksAndThePickerAreBothAnswered
#[gpui::test]
fn font_checks_and_the_picker_are_both_answered(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let gate = Arc::new((Mutex::new((0usize, false)), Condvar::new()));
    let gate_hook = Arc::clone(&gate);
    h.service.set_on_resolve(Some(Arc::new(move || {
        let (lock, cvar) = &*gate_hook;
        let mut g = lock.lock().unwrap();
        g.0 += 1;
        cvar.notify_all();
        while !g.1 {
            g = cvar.wait(g).unwrap();
        }
    })));

    let resolved = Arc::new(Mutex::new(Vec::<u64>::new()));
    let checked = Arc::new(Mutex::new(Vec::<(
        u64,
        BTreeMap<String, hikari_fonts::FamilyCheck>,
    )>::new()));
    let res_clone = Arc::clone(&resolved);
    let chk_clone = Arc::clone(&checked);
    let _sub = cx.update(|cx| {
        cx.subscribe(
            &h.catalogs,
            move |_, event: &FontCatalogsEvent, _| match event {
                FontCatalogsEvent::ResolutionReady { request_id, .. } => {
                    res_clone.lock().unwrap().push(*request_id);
                }
                FontCatalogsEvent::FamiliesChecked {
                    request_id,
                    results,
                } => {
                    chk_clone
                        .lock()
                        .unwrap()
                        .push((*request_id, results.clone()));
                }
                _ => {}
            },
        )
    });

    let first = cx.update(|cx| {
        h.catalogs
            .update(cx, |c, _| c.resolve_family("Arial", false, false, ""))
    });
    {
        let (lock, cvar) = &*gate;
        let mut g = lock.lock().unwrap();
        while g.0 < 1 {
            g = cvar.wait(g).unwrap();
        }
    }
    let (check, second) = cx.update(|cx| {
        h.catalogs.update(cx, |c, _| {
            let check = c.check_families(vec!["Arial".to_owned(), "Not Installed".to_owned()]);
            let second = c.resolve_family("Impact", false, false, "");
            (check, second)
        })
    });
    {
        let (lock, cvar) = &*gate;
        let mut g = lock.lock().unwrap();
        g.1 = true;
        cvar.notify_all();
    }
    cx.update(|cx| {
        h.catalogs.update(cx, |c, cx| {
            assert!(c.wait_resolved(Duration::from_secs(5), cx));
        });
    });
    h.service.set_on_resolve(None);

    let res_ids = resolved.lock().unwrap().clone();
    assert_eq!(res_ids, vec![first, second]);
    let chk = checked.lock().unwrap();
    let (_, map) = chk
        .iter()
        .find(|(id, _)| *id == check)
        .expect("check answer");
    assert!(map["Arial"].installed);
    assert!(!map["Not Installed"].installed);
    assert_eq!(map["Not Installed"].shown_in, "DejaVu Sans");
}

// parity: ShellTest::findingFontsShowsWhileTheFontsAreRead
#[gpui::test]
fn finding_fonts_shows_while_the_fonts_are_read(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let gate = Arc::new((Mutex::new((0usize, 0usize)), Condvar::new()));
    let gate_hook = Arc::clone(&gate);
    h.service.set_on_scan_step(Some(Arc::new(move || {
        let (lock, cvar) = &*gate_hook;
        let mut g = lock.lock().unwrap();
        g.0 += 1;
        let step = g.0;
        cvar.notify_all();
        while step > g.1 {
            g = cvar.wait(g).unwrap();
        }
    })));

    cx.update(|cx| {
        h.catalogs.update(cx, |c, cx| c.refresh_fonts(cx));
    });
    {
        let (lock, cvar) = &*gate;
        let mut g = lock.lock().unwrap();
        while g.0 < 1 {
            g = cvar.wait(g).unwrap();
        }
    }
    cx.update(|cx| {
        assert!(h.catalogs.read(cx).is_scanning());
    });
    {
        let (lock, cvar) = &*gate;
        let mut g = lock.lock().unwrap();
        g.1 = 100;
        cvar.notify_all();
    }
    cx.update(|cx| {
        h.catalogs.update(cx, |c, cx| {
            assert!(c.wait_scanned(Duration::from_secs(5), cx));
            assert!(!c.is_scanning());
            assert_eq!(c.scan_progress().done, 5);
            assert_eq!(c.scan_progress().total, 5);
        });
    });
    h.service.set_on_scan_step(None);
}

// parity: ShellTest::fontPopupsResolveThePreviewTextsCharacters
#[gpui::test]
fn font_popups_resolve_the_preview_texts_characters(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), None);
    open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\p1}m 0 0 l 10 10\n"),
    );
    let picker = cx.update(|cx| {
        cx.new(|cx| {
            FontPickerState::new(
                h.catalogs.clone(),
                Some(h.workspace.clone()),
                Some(h.i18n.clone()),
                cx,
            )
        })
    });
    let window = cx.update(|cx| {
        cx.new(|cx| FontCatalogWindowState::new(h.catalogs.clone(), Some(h.i18n.clone()), cx))
    });

    cx.update(|cx| {
        h.settings.update(cx, |s, cx| {
            let _ = s.set(
                ids::STYLES_PREVIEW_TEXT,
                SettingValue::Text("{\\b1}日本".to_owned()),
                cx,
            );
        });
    });
    cx.run_until_parked();
    let sharp_key = cx.update(|cx| {
        assert!(picker.update(cx, |p, cx| p.open_for_active(0, 0, false, cx)));
        assert_eq!(picker.read(cx).sample_text(), "");
        assert_eq!(
            picker.read(cx).sample_source(),
            FontPickerSampleSource::Sample
        );
        assert_eq!(picker.read(cx).resolved_for(cx), "日本");
        assert_eq!(
            picker.read(cx).choices(cx),
            vec!["All fonts", "Without catalogue"]
        );
        assert_eq!(picker.read(cx).catalog_choice(), 0);
        assert_eq!(
            picker.read(cx).listed_families(cx).len(),
            picker.read(cx).total_fonts(cx)
        );
        picker.update(cx, |p, cx| p.cancel(cx));

        window.update(cx, |w, cx| w.open_for("Arial", None, cx));
        assert!(window.read(cx).is_visible());
        assert_eq!(window.read(cx).current_font(), "Arial");
        assert_eq!(window.read(cx).resolved_for(cx), "日本");

        let prev_key = h.catalogs.read(cx).preview_key();
        h.catalogs.update(cx, |c, cx| c.set_preview_text("Zz", cx));
        assert_eq!(window.read(cx).resolved_for(cx), "Zz");
        assert!(h.catalogs.read(cx).preview_key() > prev_key);

        let sharp_key = h.catalogs.read(cx).preview_key();
        h.settings.update(cx, |s, cx| {
            let _ = s.set(ids::VIDEO_PREVIEW_SUBTITLES_AT, SettingValue::Int(1), cx);
        });
        sharp_key
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(h.catalogs.read(cx).preview_at_screen_size());
        assert!(h.catalogs.read(cx).preview_key() > sharp_key);
    });
}

// parity: ShellTest::fontCatalogsWithNoNameAreNotLoaded
#[gpui::test]
fn font_catalogs_with_no_name_are_not_loaded(cx: &mut TestAppContext) {
    let toml = "version = 1\n\n\
[[catalog]]\nname = \"\"\nfonts = [\"Arial\"]\n\n\
[[catalog]]\nname = \"   \"\nfonts = [\"Impact\"]\n\n\
[[catalog]]\nname = \"Named\"\nfonts = [\"Tahoma\"]\n";
    let h = setup_harness(cx, picker_families(), Some(toml));
    cx.update(|cx| {
        assert_eq!(h.catalogs.read(cx).catalog_names(), vec!["Named"]);
    });
}

// parity: ShellTest::fontPopupsShowNamesAsPlainText
#[gpui::test]
fn font_popups_show_names_as_plain_text(cx: &mut TestAppContext) {
    let tricky = "<b>Foo & Bar</b>";
    let h = setup_harness(cx, vec![(tricky, "a", None), ("Arial", "a", None)], None);
    let picker = cx.update(|cx| {
        cx.new(|cx| {
            FontPickerState::new(
                h.catalogs.clone(),
                Some(h.workspace.clone()),
                Some(h.i18n.clone()),
                cx,
            )
        })
    });
    cx.update(|cx| {
        assert!(
            picker
                .read(cx)
                .shown_families(cx)
                .contains(&tricky.to_owned())
        );
        picker.update(cx, |p, cx| p.set_family(tricky, cx));
        assert_eq!(picker.read(cx).family(), tricky);
    });
}

// parity: ShellTest::fontPickerAddsTheFamilyToACatalog
#[gpui::test]
fn font_picker_adds_the_family_to_a_catalog(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let picker = cx.update(|cx| {
        cx.new(|cx| {
            FontPickerState::new(
                h.catalogs.clone(),
                Some(h.workspace.clone()),
                Some(h.i18n.clone()),
                cx,
            )
        })
    });
    cx.update(|cx| {
        picker.update(cx, |p, cx| {
            p.set_family("Tahoma", cx);
            assert!(p.add_current_family_to_catalog("B", cx));
        });
        assert!(h.catalogs.read(cx).is_font_in_catalog("B", "Tahoma"));
    });
}

// parity: ShellTest::fontCatalogWindowIsOneWindowOfItsOwn
#[gpui::test]
fn font_catalog_window_is_one_window_of_its_own(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let window = cx.update(|cx| {
        cx.new(|cx| FontCatalogWindowState::new(h.catalogs.clone(), Some(h.i18n.clone()), cx))
    });
    cx.update(|cx| {
        window.update(cx, |w, cx| w.open_for("Arial", Some("A".to_owned()), cx));
        assert!(window.read(cx).is_visible());
        assert_eq!(window.read(cx).window_instance_count(), 1);
        window.update(cx, |w, cx| w.open_for("Impact", Some("B".to_owned()), cx));
        assert_eq!(window.read(cx).window_instance_count(), 1);
        assert_eq!(window.read(cx).current_font(), "Impact");
        assert_eq!(window.read(cx).selected_catalog(), Some("B"));
    });
}

// parity: ShellTest::fontCatalogWindowManagesTheCatalogs
#[gpui::test]
fn font_catalog_window_manages_the_catalogs(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let window = cx.update(|cx| {
        cx.new(|cx| FontCatalogWindowState::new(h.catalogs.clone(), Some(h.i18n.clone()), cx))
    });
    cx.update(|cx| {
        window.update(cx, |w, cx| {
            w.open_for("Arial", None, cx);
            assert!(w.create_catalog("Display", cx));
            assert!(w.add_font("Display", "Impact", cx));
            assert!(w.rename_catalog("Display", "Titles", cx));
            assert!(w.remove_font("Titles", "Impact", cx));
            assert!(w.add_font("Titles", "Tahoma", cx));
            assert!(w.rename_catalog_with_clash("Titles", "B", RenameClash::Merge, cx));
            assert!(w.delete_catalog("A", cx));
        });
        assert_eq!(h.catalogs.read(cx).catalog_names(), vec!["B"]);
        assert!(h.catalogs.read(cx).is_font_in_catalog("B", "Impact"));
        assert!(h.catalogs.read(cx).is_font_in_catalog("B", "Tahoma"));
    });
}

// parity: ShellTest::fontCatalogLoadReviewsTheClashes
#[gpui::test]
fn font_catalog_load_reviews_the_clashes(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let import_file = h._dir.path().join("import.txt");
    fs::write(
        &import_file,
        "A={\r\n\tArial\r\n\tTahoma\r\n}\r\nB={\r\n\tImpact\r\n}\r\nFresh={\r\n\tVerdana\r\n}\r\n",
    )
    .expect("write import file");

    let window = cx.update(|cx| {
        cx.new(|cx| FontCatalogWindowState::new(h.catalogs.clone(), Some(h.i18n.clone()), cx))
    });
    cx.update(|cx| {
        let preview = window
            .update(cx, |w, cx| w.begin_load_file(&import_file, cx))
            .expect("load preview");
        assert_eq!(preview.new_catalogs, vec!["Fresh"]);
        assert_eq!(preview.identical_catalogs, vec!["B"]);
        assert_eq!(preview.clashes.len(), 1);
        assert_eq!(preview.clashes[0].name, "A");
        assert_eq!(preview.clashes[0].new_in_file_count, 1);

        let mut choices = HashMap::new();
        choices.insert(
            "Fresh".to_owned(),
            LoadChoice {
                action: LoadAction::Replace,
                new_name: String::new(),
            },
        );
        choices.insert(
            "A".to_owned(),
            LoadChoice {
                action: LoadAction::Merge,
                new_name: String::new(),
            },
        );
        let applied = window.update(cx, |w, cx| w.apply_pending_load(&choices, cx));
        assert!(applied > 0);
        assert!(h.catalogs.read(cx).is_font_in_catalog("A", "Tahoma"));
        assert!(h.catalogs.read(cx).is_font_in_catalog("A", "Verdana"));
        assert!(h.catalogs.read(cx).is_font_in_catalog("Fresh", "Verdana"));
    });
}

// parity: ShellTest::fontCatalogAutosaveRotatesThreeCopies
#[gpui::test]
fn font_catalog_autosave_rotates_three_copies(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let auto_dir = h._dir.path().join("autosave");
    cx.update(|cx| {
        h.catalogs.update(cx, |c, cx| {
            c.set_autosave_dir(Some(auto_dir.clone()));
            assert!(c.add_catalog("One", cx));
            assert!(c.add_catalog("Two", cx));
            assert!(c.add_catalog("Three", cx));
            assert!(c.add_catalog("Four", cx));
        });
    });
    for slot in 0..3 {
        let path = auto_dir.join(font_catalogs_autosave_file(slot));
        assert!(path.is_file(), "missing autosave slot {slot}");
    }
    let slot0 = fs::read_to_string(auto_dir.join(font_catalogs_autosave_file(0))).unwrap();
    assert!(slot0.contains("Four"));
}

// parity: ShellTest::fontCatalogAutosaveFailureIsSaid
#[gpui::test]
fn font_catalog_autosave_failure_is_said(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let blocking_file = h._dir.path().join("not-a-dir");
    fs::write(&blocking_file, "x").expect("blocking file");
    let window = cx.update(|cx| {
        cx.new(|cx| FontCatalogWindowState::new(h.catalogs.clone(), Some(h.i18n.clone()), cx))
    });
    cx.update(|cx| {
        h.catalogs
            .update(cx, |c, _| c.set_autosave_dir(Some(blocking_file.clone())));
        window.update(cx, |w, cx| w.open_for("Arial", None, cx));
        assert!(h.catalogs.update(cx, |c, cx| c.add_catalog("W", cx)));
        assert!(h.catalogs.read(cx).autosave_state().failed);
        assert_eq!(h.catalogs.read(cx).autosave_state().status, "");
        assert!(window.read(cx).is_status_visible(cx));
        assert_eq!(
            window.read(cx).status_text(cx),
            "Not saved: the safety copy could not be written"
        );
    });
}

// parity: ShellTest::fontCatalogsAreSavedAtTheEndOnceAWindowWasMade
#[gpui::test]
fn font_catalogs_are_saved_at_the_end_once_a_window_was_made(cx: &mut TestAppContext) {
    let plain = "version = 1\n[[catalog]]\nname = \"A\"\nfonts = [\"Arial\"] # as typed\n";
    let h = setup_harness(cx, picker_families(), Some(plain));
    let toml_path = h.catalog_dir.join("fonts.toml");
    cx.update(|cx| {
        assert!(!h.catalogs.read(cx).is_dirty());
        assert!(h.catalogs.update(cx, |c, _| c.save_if_dirty()));
    });
    assert_eq!(fs::read_to_string(&toml_path).unwrap(), plain);

    let window = cx.update(|cx| {
        cx.new(|cx| FontCatalogWindowState::new(h.catalogs.clone(), Some(h.i18n.clone()), cx))
    });
    cx.update(|cx| {
        window.update(cx, |w, cx| {
            w.open_for("Arial", None, cx);
            assert!(w.create_catalog("C", cx));
        });
        assert!(h.catalogs.read(cx).is_dirty());
        assert!(h.catalogs.update(cx, |c, _| c.save_if_dirty()));
    });
    let saved = fs::read_to_string(&toml_path).unwrap();
    assert!(saved.starts_with("version = 1\n"));
    assert!(saved.contains("name = \"C\""));
}

// parity: ShellTest::fontResolutionDoesNotBlockAndAnswersTheLatest
#[gpui::test]
fn font_resolution_does_not_block_and_answers_the_latest(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let gate = Arc::new((Mutex::new((0usize, false)), Condvar::new()));
    let gate_hook = Arc::clone(&gate);
    h.service.set_on_resolve(Some(Arc::new(move || {
        let (lock, cvar) = &*gate_hook;
        let mut g = lock.lock().unwrap();
        let seen = g.0;
        g.0 += 1;
        cvar.notify_all();
        if seen == 0 {
            while !g.1 {
                g = cvar.wait(g).unwrap();
            }
        }
    })));

    let answers = Arc::new(Mutex::new(Vec::<(u64, PickerResolutionKind)>::new()));
    let answers_sub = Arc::clone(&answers);
    let _sub = cx.update(|cx| {
        cx.subscribe(&h.catalogs, move |_, event: &FontCatalogsEvent, _| {
            if let FontCatalogsEvent::ResolutionReady {
                request_id,
                resolution,
            } = event
            {
                answers_sub
                    .lock()
                    .unwrap()
                    .push((*request_id, resolution.kind));
            }
        })
    });

    let first = cx.update(|cx| {
        h.catalogs
            .update(cx, |c, _| c.resolve_family("Arial", false, false, ""))
    });
    {
        let (lock, cvar) = &*gate;
        let mut g = lock.lock().unwrap();
        while g.0 < 1 {
            g = cvar.wait(g).unwrap();
        }
    }
    let (second, third) = cx.update(|cx| {
        h.catalogs.update(cx, |c, _| {
            let s = c.resolve_family("Tahoma", false, false, "");
            let t = c.resolve_family("Nowhere", true, false, "");
            (s, t)
        })
    });
    assert_eq!(second, first + 1);
    assert_eq!(third, first + 2);
    cx.update(|cx| {
        assert!(
            !h.catalogs
                .update(cx, |c, cx| c.wait_resolved(Duration::from_millis(30), cx))
        );
    });
    {
        let (lock, cvar) = &*gate;
        let mut g = lock.lock().unwrap();
        g.1 = true;
        cvar.notify_all();
    }
    cx.update(|cx| {
        assert!(
            h.catalogs
                .update(cx, |c, cx| c.wait_resolved(Duration::from_secs(5), cx))
        );
    });
    h.service.set_on_resolve(None);

    let got = answers.lock().unwrap().clone();
    assert_eq!(
        got,
        vec![
            (first, PickerResolutionKind::Requested),
            (third, PickerResolutionKind::Substituted)
        ]
    );
    assert_eq!(gate.0.lock().unwrap().0, 2);
}

// parity: ShellTest::fontsFromSubtitlesFillTheChosenCatalog
#[gpui::test]
fn fonts_from_subtitles_fill_the_chosen_catalog(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let ass = standard_ass(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\fnImpact}abc\n\
         Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\fnSkipped}x\n",
    )
    .replace("Style: Default,Arial,", "Style: Default,Tahoma,");
    open_ass_doc(cx, &h.workspace, &ass);

    let dialog = cx.update(|cx| {
        cx.new(|_| FontsFromSubtitlesState::new(h.catalogs.clone(), Some(h.i18n.clone())))
    });

    cx.update(|cx| {
        dialog.update(cx, |d, cx| d.open("A", "collect.ass", 1, cx));
        assert!(
            dialog
                .read(cx)
                .hint_text(cx)
                .starts_with("The fonts of every style and every \\fn tag in collect.ass")
        );
        let res = dialog.update(cx, |d, cx| d.accept(cx)).expect("add to A");
        assert!(res.saved);
        assert!(h.catalogs.read(cx).is_font_in_catalog("A", "Tahoma"));
        assert!(h.catalogs.read(cx).is_font_in_catalog("A", "Impact"));
        assert!(!h.catalogs.read(cx).is_font_in_catalog("A", "Skipped"));

        dialog.update(cx, |d, cx| {
            d.open("A", "collect.ass", 1, cx);
            d.set_catalog_text("Mine", cx);
            d.accept(cx);
        });
        assert_eq!(h.catalogs.read(cx).catalog_names(), vec!["A", "B", "Mine"]);
        assert_eq!(
            h.catalogs.read(cx).catalogs_of("Impact"),
            vec!["A", "B", "Mine"]
        );

        dialog.update(cx, |d, cx| {
            d.open("A", "collect.ass", 1, cx);
            d.set_catalog_text("b", cx);
            d.set_replace(true, cx);
        });
        assert!(
            dialog
                .read(cx)
                .hint_text(cx)
                .ends_with("The fonts “B” holds now are removed first.")
        );
        dialog.update(cx, |d, cx| {
            d.accept(cx);
        });
        assert!(h.catalogs.read(cx).is_font_in_catalog("B", "Tahoma"));

        let toml_path = h.catalog_dir.join("fonts.toml");
        let _ = fs::remove_file(&toml_path);
        fs::create_dir(&toml_path).expect("dir blocking fonts.toml");
        dialog.update(cx, |d, cx| {
            d.open("B", "collect.ass", 1, cx);
            let out = d.accept(cx).expect("save failure outcome");
            assert!(!out.saved);
            assert!(out.notice.contains("could not be saved"));
        });
        let _ = fs::remove_dir(&toml_path);
    });
}

// parity: ShellTest::fontsFromSubtitlesCatalogBoxTakesTypingAfterAClick
#[gpui::test]
fn fonts_from_subtitles_catalog_box_takes_typing_after_a_click(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let dialog = cx.update(|cx| {
        cx.new(|_| FontsFromSubtitlesState::new(h.catalogs.clone(), Some(h.i18n.clone())))
    });
    cx.update(|cx| {
        dialog.update(cx, |d, cx| d.open("A", "sub.ass", 1, cx));
        assert!(!dialog.read(cx).is_catalog_input_focused());
        assert!(!dialog.update(cx, |d, cx| d.type_into_catalog_box("x", cx)));
        dialog.update(cx, |d, cx| d.click_catalog_box(cx));
        assert!(dialog.read(cx).is_catalog_input_focused());
        assert!(dialog.update(cx, |d, cx| d.type_into_catalog_box("Custom", cx)));
        assert_eq!(dialog.read(cx).catalog_text(), "ACustom");
    });
}

// parity: ShellTest::externalFontsFolderListsAndRefreshes
#[gpui::test]
fn external_fonts_folder_lists_and_refreshes(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), Some(picker_toml()));
    let ext_dir = TempDir::new("ext-fonts");
    fs::write(ext_dir.path().join("extra.ttf"), b"font bytes").unwrap();
    fs::write(ext_dir.path().join("notes.txt"), b"text").unwrap();

    let before_gen = cx.update(|cx| h.catalogs.read(cx).generation());
    let before_refreshes = h.service.refreshes();

    cx.update(|cx| {
        h.settings.update(cx, |s, cx| {
            let _ = s.set(
                ids::FONTS_EXTERNAL_DIRECTORY,
                SettingValue::Text(ext_dir.path().to_string_lossy().into_owned()),
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        h.catalogs.update(cx, |c, cx| {
            assert!(c.wait_scanned(Duration::from_secs(5), cx));
            assert_eq!(c.environment().external_fonts.len(), 1);
            assert!(c.all_fonts().iter().any(|f| f == "External extra.ttf"));
            assert_eq!(c.generation(), before_gen + 1);
            assert_eq!(c.external_font_leases().len(), 1);
        });
        assert_eq!(h.service.refreshes(), before_refreshes + 1);

        h.catalogs.update(cx, |c, cx| {
            c.refresh_fonts(cx);
            assert!(c.wait_scanned(Duration::from_secs(5), cx));
            assert_eq!(c.generation(), before_gen + 2);
        });
        assert_eq!(h.service.refreshes(), before_refreshes + 2);
    });

    fs::write(ext_dir.path().join("more.otf"), b"more bytes").unwrap();
    cx.update(|cx| {
        h.catalogs.update(cx, |c, cx| {
            assert!(c.poll_external_directory(cx));
            assert!(c.wait_scanned(Duration::from_secs(5), cx));
            assert_eq!(c.environment().external_fonts.len(), 2);
            assert!(c.all_fonts().iter().any(|f| f == "External more.otf"));
        });

        let missing = ext_dir.path().join("missing");
        h.settings.update(cx, |s, cx| {
            let _ = s.set(
                ids::FONTS_EXTERNAL_DIRECTORY,
                SettingValue::Text(missing.to_string_lossy().into_owned()),
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(h.catalogs.read(cx).environment().external_fonts.is_empty());
        assert!(
            h.catalogs
                .read(cx)
                .log_history()
                .iter()
                .any(|m| m.contains("Cannot load external font folder"))
        );
    });
}

// parity: ShellTest::externalFontsReachTheLoadedVideo
#[gpui::test]
fn external_fonts_reach_the_loaded_video(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), None);
    let ext_dir = TempDir::new("ext-video");
    fs::write(
        ext_dir.path().join("TitilliumWeb-Regular.ttf"),
        b"titillium bytes",
    )
    .unwrap();

    let gen_before = cx.update(|cx| h.media.read(cx).font_environment().generation);
    cx.update(|cx| {
        h.settings.update(cx, |s, cx| {
            let _ = s.set(
                ids::FONTS_EXTERNAL_DIRECTORY,
                SettingValue::Text(ext_dir.path().to_string_lossy().into_owned()),
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let env = h.media.read(cx).font_environment();
        assert!(env.generation > gen_before);
        assert_eq!(env.memory_fonts.len(), 1);
        assert!(
            env.memory_fonts[0]
                .name
                .ends_with("TitilliumWeb-Regular.ttf")
        );

        h.settings.update(cx, |s, cx| {
            let _ = s.set(
                ids::FONTS_EXTERNAL_DIRECTORY,
                SettingValue::Text(String::new()),
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(h.media.read(cx).font_environment().memory_fonts.is_empty());
    });
}

// parity: ShellTest::attachedFontsReachTheLoadedVideo
#[gpui::test]
fn attached_fonts_reach_the_loaded_video(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), None);
    let (_, sess) = open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello\n"),
    );
    cx.run_until_parked();
    let gen_before = cx.update(|cx| h.media.read(cx).font_environment().generation);
    cx.update(|cx| {
        sess.update(cx, |s, cx| {
            let rev = s.session().revision();
            let _ = s.run(
                hikari_document::Command::new(
                    b"Attach".to_vec(),
                    rev,
                    BTreeSet::new(),
                    true,
                    |doc| {
                        doc.add_attachment(
                            AttachmentKind::Font,
                            b"attached_0.ttf",
                            b"attached font bytes",
                        )
                    },
                ),
                cx,
            );
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let env = h.media.read(cx).font_environment();
        assert!(env.generation > gen_before);
        assert_eq!(env.memory_fonts.len(), 1);
        assert_eq!(env.memory_fonts[0].name, "attached_0.ttf");
        assert_eq!(env.memory_fonts[0].bytes.as_ref(), b"attached font bytes");
    });
}

// parity: ShellTest::fontCollectorDemuxesMkvFonts
#[gpui::test]
fn font_collector_demuxes_mkv_fonts(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), None);
    open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n"),
    );
    let mkv_path = h._dir.path().join("mkvextract.mkv");
    let sans_bytes = b"EXTRACT SANS PAYLOAD 0123456789";
    let serif_bytes = b"EXTRACT SERIF PAYLOAD ABCDEF";
    fs::write(
        &mkv_path,
        build_mkv_with_fonts(&[
            ("Extract Sans.ttf", "font/ttf", sans_bytes),
            ("Extract Serif.otf", "font/otf", serif_bytes),
        ]),
    )
    .expect("write mkv");

    cx.update(|cx| {
        h.collector
            .update(cx, |c, cx| c.set_video_path(Some(mkv_path.clone()), cx));
        h.collector.update(cx, |c, cx| c.open(cx));
        assert!(h.collector.read(cx).from_mkv_enabled(cx));
        assert_eq!(
            h.collector.read(cx).from_mkv_label(cx),
            "Take the fonts from the loaded MKV file"
        );
        assert!(!h.collector.read(cx).from_mkv());

        h.collector.update(cx, |c, cx| c.set_from_mkv(true, cx));
        assert!(h.collector.read(cx).from_mkv());
        assert!(h.settings.read(cx).boolean(ids::FONT_COLLECTOR_FROM_MKV, hikari_settings::WindowId(0)));

        assert!(h.collector.update(cx, |c, cx| c.start(None, false, cx)).is_ok());
        assert_eq!(h.collector.read(cx).stage(), CollectorStage::Done);
        let checked = h.collector.read(cx).log_text().to_owned();
        assert!(checked.starts_with(
            "Font named “Extract Sans.ttf”.\nFont named “Extract Serif.otf”.\n\nFinished in 00:00:"
        ));
        assert!(!checked.contains("Ready to"));
        assert!(h.collector.read(cx).copy_path().is_empty());
        assert!(!h.collector.update(cx, |c, cx| c.apply(true, false, cx)));
        assert_eq!(h.collector.read(cx).log_text(), checked);

        h.collector.update(cx, |c, cx| {
            c.close(cx);
            c.open(cx);
        });
        assert!(h.collector.read(cx).from_mkv());

        let dest = h._dir.path().join("mkvfonts");
        h.collector.update(cx, |c, cx| {
            c.set_action(CollectorAction::CopyToFolder, cx);
            c.set_path_text(dest.to_string_lossy().into_owned(), cx);
            assert!(c.start(None, false, cx).is_ok());
        });
        assert_eq!(h.collector.read(cx).stage(), CollectorStage::Review);
        assert!(!dest.exists());
        assert!(h.collector.read(cx).log_text().contains("Ready to copy 2 fonts to"));

        assert!(h.collector.update(cx, |c, cx| c.apply(false, false, cx)));
        assert_eq!(h.collector.read(cx).stage(), CollectorStage::Done);
        let log = h.collector.read(cx).log_text().to_owned();
        assert!(log.starts_with(
            "Saved a font named “Extract Sans.ttf”.\n \nSaved a font named “Extract Serif.otf”.\n \nCompleted successfully and copied 2 fonts.\nFinished in 00:00:"
        ));
        assert_eq!(fs::read(dest.join("Extract Sans.ttf")).unwrap(), sans_bytes);
        assert_eq!(fs::read(dest.join("Extract Serif.otf")).unwrap(), serif_bytes);
    });
}

// parity: ShellTest::fontCollectorLinksIntoAFolder
#[gpui::test]
fn font_collector_links_into_a_folder(cx: &mut TestAppContext) {
    let dir = TempDir::new("link-source");
    let source = dir.path().join("arial.ttf");
    fs::write(&source, b"arial bytes").unwrap();
    let src_str = source.to_string_lossy().into_owned();
    let h = setup_harness(cx, vec![("Arial", "a", Some(src_str.as_str()))], None);
    open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n"),
    );

    cx.update(|cx| {
        h.collector.update(cx, |c, cx| c.open(cx));
        assert_eq!(
            h.collector.read(cx).action_choices(cx),
            vec![
                "Check fonts",
                "Copy to a folder",
                "Link to a folder",
                "Zip archive",
                "Attach to subtitles"
            ]
        );
        h.collector
            .update(cx, |c, cx| c.set_action(CollectorAction::LinkToFolder, cx));
        assert_eq!(
            h.settings
                .read(cx)
                .integer(ids::FONT_COLLECTOR_ACTION, hikari_settings::WindowId(0)),
            3
        );
        let err = h
            .collector
            .update(cx, |c, cx| c.start(None, false, cx))
            .expect_err("empty folder refused");
        assert_eq!(
            err.message,
            "Select the folder where you want to link fonts"
        );

        let dest = h._dir.path().join("linked");
        h.collector.update(cx, |c, cx| {
            c.set_path_text(dest.to_string_lossy().into_owned(), cx);
            assert!(c.start(None, false, cx).is_ok());
        });
        assert_eq!(h.collector.read(cx).stage(), CollectorStage::Review);
        assert_eq!(h.collector.read(cx).apply_button_label(cx), "Link fonts");
        assert!(h.collector.update(cx, |c, cx| c.apply(false, false, cx)));
        assert_eq!(h.collector.read(cx).stage(), CollectorStage::Done);
        assert!(
            h.collector
                .read(cx)
                .log_text()
                .contains("Linked font “arial.ttf”.")
        );
        assert_eq!(fs::read(dest.join("arial.ttf")).unwrap(), b"arial bytes");
    });
}

// parity: ShellTest::fontCollectorAttachesToTheSubtitles
#[gpui::test]
fn font_collector_attaches_to_the_subtitles(cx: &mut TestAppContext) {
    let dir = TempDir::new("attach-source");
    let source = dir.path().join("arial.ttf");
    fs::write(&source, b"arial bytes").unwrap();
    let src_str = source.to_string_lossy().into_owned();
    let h = setup_harness(cx, vec![("Arial", "a", Some(src_str.as_str()))], None);
    let (_, sess) = open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n"),
    );

    cx.update(|cx| {
        h.collector.update(cx, |c, cx| {
            c.open(cx);
            c.set_action(CollectorAction::Attach, cx);
            assert!(c.start(None, false, cx).is_ok());
        });
        assert_eq!(h.collector.read(cx).stage(), CollectorStage::Review);
        assert!(h.collector.update(cx, |c, cx| c.apply(false, false, cx)));
        let names = document_font_attachment_names(sess.read(cx).parts());
        assert_eq!(names, vec!["arial_0.ttf"]);
        assert_eq!(
            attached_font_bytes(sess.read(cx).parts(), 0).as_deref(),
            Some(b"arial bytes".as_slice())
        );
    });
}

// parity: ShellTest::fontCollectorChecksStagesAndWrites
#[gpui::test]
fn font_collector_checks_stages_and_writes(cx: &mut TestAppContext) {
    let dir = TempDir::new("check-source");
    let arial = dir.path().join("arial.ttf");
    let times = dir.path().join("times.ttf");
    fs::write(&arial, b"arial bytes").unwrap();
    fs::write(&times, b"times bytes").unwrap();
    let a_str = arial.to_string_lossy().into_owned();
    let t_str = times.to_string_lossy().into_owned();
    let h = setup_harness(
        cx,
        vec![
            ("Arial", "a", Some(a_str.as_str())),
            ("Times", "a", Some(t_str.as_str())),
        ],
        None,
    );
    open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Sign,,0,0,0,,a{\\fnTimes}b\n",
        ),
    );

    cx.update(|cx| {
        h.collector.update(cx, |c, cx| {
            c.open(cx);
            assert!(!c.is_path_enabled());
            assert!(c.start(None, false, cx).is_ok());
        });
        assert_eq!(h.collector.read(cx).stage(), CollectorStage::Done);
        let log = h.collector.read(cx).log_text().to_owned();
        assert!(log.contains("Found font “Arial”"));
        assert!(log.contains("Found font “Times”"));
        assert!(log.contains("Font not found “Nowhere”."));
        assert!(log.contains("Finished, found 2 fonts.\nNot found 1 font.\n"));
        assert!(log.contains("Finished in 00:00:"));
        assert_eq!(h.collector.read(cx).rows().len(), 3);
        assert_eq!(h.collector.read(cx).summary_text(), "3 fonts · 1 missing.");
    });
}

#[gpui::test]
fn collect_fonts_checks_the_active_windows_tab_and_goes_to_its_line_in_its_window(
    cx: &mut TestAppContext,
) {
    let h = setup_harness(
        cx,
        vec![
            ("Arial", "a", None),
            ("FirstOnly", "a", None),
            ("SecondOnly", "a", None),
        ],
        None,
    );
    let (doc1, _) = open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\fnFirstOnly}b\n",
        ),
    );
    let (doc2, sess2) = open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\fnSecondOnly}b\n",
        ),
    );
    cx.update(|cx| {
        h.collector.update(cx, |c, cx| {
            c.register_window_document(0, doc1);
            c.set_active_window(1, Some(doc2));
            c.open(cx);
            c.change_options(CollectorAction::Check, false, cx);
            assert!(c.start(None, false, cx).is_ok());
        });
        let rows = h.collector.read(cx).rows().to_vec();
        let second_idx = rows
            .iter()
            .position(|r| r.family == "SecondOnly")
            .expect("SecondOnly row");
        assert_eq!(rows.len(), 2);

        h.collector
            .update(cx, |c, _| c.set_active_window(0, Some(doc1)));
        assert!(h.collector.update(cx, |c, cx| c.choose_row(second_idx, cx)));
        assert_eq!(h.collector.read(cx).active_window(), 1);
        assert_eq!(h.workspace.read(cx).active_document(), Some(doc2));
        let expected_line = sess2
            .read(cx)
            .document()
            .lines()
            .nth(1)
            .expect("second line")
            .as_arc()
            .id;
        assert_eq!(sess2.read(cx).selection().active, Some(expected_line));
    });
}

// parity: AttachmentsTests::theFontCollectorAttachesToTheActiveTabInOneStep
#[gpui::test]
fn the_font_collector_attaches_to_the_active_tab_in_one_step(cx: &mut TestAppContext) {
    let dir = TempDir::new("attach-one-step");
    let arial = dir.path().join("arial.ttf");
    let locked = dir.path().join("locked.ttf");
    fs::write(&arial, b"arial bytes").unwrap();
    fs::write(&locked, b"locked bytes").unwrap();
    let a_str = arial.to_string_lossy().into_owned();
    let l_str = locked.to_string_lossy().into_owned();
    let h = setup_harness(
        cx,
        vec![
            ("Arial", "a", Some(a_str.as_str())),
            ("Locked", "a", Some(l_str.as_str())),
        ],
        None,
    );
    let (_, sess) = open_ass_doc(
        cx,
        &h.workspace,
        &standard_ass(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\fnLocked}b\n",
        ),
    );
    let steps_before = cx.update(|cx| sess.read(cx).history_steps().len());

    cx.update(|cx| {
        h.collector.update(cx, |c, cx| {
            c.open(cx);
            c.set_action(CollectorAction::Attach, cx);
            assert!(c.start(None, false, cx).is_ok());
            assert!(c.apply(false, false, cx));
        });
        assert_eq!(
            document_font_attachment_names(sess.read(cx).parts()),
            vec!["arial_0.ttf", "locked_0.ttf"]
        );
        assert_eq!(sess.read(cx).history_steps().len(), steps_before + 1);
    });

    fs::write(&arial, b"arial bytes 2").unwrap();
    cx.update(|cx| {
        h.collector.update(cx, |c, cx| {
            c.open(cx);
            c.set_action(CollectorAction::Attach, cx);
            assert!(c.start(None, false, cx).is_ok());
            assert!(c.apply(false, false, cx));
        });
        assert_eq!(sess.read(cx).history_steps().len(), steps_before + 2);
        let decoded = decode_document_font_attachments(sess.read(cx).parts());
        assert!(
            decoded
                .iter()
                .any(|a| a.name == "arial_0.ttf" && a.bytes.as_ref() == b"arial bytes 2")
        );

        assert!(sess.update(cx, |s, cx| s.undo(cx)));
        let decoded_after_undo = decode_document_font_attachments(sess.read(cx).parts());
        assert!(
            decoded_after_undo
                .iter()
                .any(|a| a.name == "arial_0.ttf" && a.bytes.as_ref() == b"arial bytes")
        );

        assert!(sess.update(cx, |s, cx| s.undo(cx)));
        assert!(decode_document_font_attachments(sess.read(cx).parts()).is_empty());
    });
}

// parity: AttachmentsTests::theFontCollectorAttachesOnlyToAss
#[gpui::test]
fn the_font_collector_attaches_only_to_ass(cx: &mut TestAppContext) {
    let h = setup_harness(cx, picker_families(), None);
    open_srt_doc(cx, &h.workspace, "1\n00:00:00,000 --> 00:00:01,000\nx\n");
    cx.update(|cx| {
        h.collector.update(cx, |c, cx| {
            c.open(cx);
            c.set_action(CollectorAction::Attach, cx);
        });
        let refused = h
            .collector
            .update(cx, |c, cx| c.start(None, false, cx))
            .expect_err("non-ASS refused");
        assert_eq!(refused.message, "Attachments need ASS subtitles.");
        assert_eq!(h.collector.read(cx).stage(), CollectorStage::Options);
    });
}

#[gpui::test]
fn font_family_box_filters_steps_escapes_and_picks(cx: &mut TestAppContext) {
    let families = vec![
        "Arial".to_owned(),
        "Comic Sans MS".to_owned(),
        "Impact".to_owned(),
        "Tahoma".to_owned(),
        "Verdana".to_owned(),
    ];
    let box_entity = cx.update(|cx| cx.new(|_| FontFamilyBoxState::new(families, None)));
    cx.update(|cx| {
        box_entity.update(cx, |b, cx| {
            b.set_text("Tahoma", cx);
            b.open_all(cx);
        });
        assert_eq!(box_entity.read(cx).browsed_family(), "Tahoma");
        box_entity.update(cx, |b, cx| b.step(1, cx));
        assert_eq!(box_entity.read(cx).browsed_family(), "Verdana");

        box_entity.update(cx, |b, cx| {
            b.clear_text(cx);
            b.type_text("t", cx);
        });
        assert_eq!(box_entity.read(cx).shown(), &["Tahoma", "Impact"]);
        box_entity.update(cx, |b, cx| b.press_escape(cx));
        assert!(!box_entity.read(cx).popup_open());
        assert_eq!(box_entity.read(cx).text(), "t");

        box_entity.update(cx, |b, cx| b.type_text("zz", cx));
        assert!(box_entity.read(cx).shows_no_match());
        let picked = box_entity.update(cx, |b, cx| b.press_return(cx));
        assert_eq!(picked, "tzz");

        box_entity.update(cx, |b, cx| {
            b.clear_text(cx);
            b.type_text("er", cx);
        });
        assert_eq!(box_entity.read(cx).shown(), &["Verdana"]);
        assert_eq!(box_entity.update(cx, |b, cx| b.press_return(cx)), "Verdana");
    });
}

#[gpui::test]
fn font_catalogs_escape_control_chars_and_refuse_symlink_targets(cx: &mut TestAppContext) {
    let dir = TempDir::new("catalogs-toml-safety");
    let catalog_dir = dir.path().join("catalogs");
    let catalogs = cx.update(|cx| {
        let svc: Arc<dyn FontServicePort> =
            Arc::new(FakeFontService::new(vec![("Arial", "a", None)]));
        cx.new(|cx| FontCatalogsEntity::new(catalog_dir.clone(), svc, None, None, None, None, cx))
    });

    let name_with_ctrl = "Signs\u{0007}\u{001f}Alt";
    cx.update(|cx| {
        catalogs.update(cx, |c, cx| {
            assert!(c.add_catalog(name_with_ctrl, cx));
            assert!(c.add_font_to_catalog(name_with_ctrl, "Arial", cx));
            assert!(c.save_to_disk());
        });
    });

    let reloaded = cx.update(|cx| {
        let svc: Arc<dyn FontServicePort> = Arc::new(FakeFontService::new(vec![]));
        cx.new(|cx| FontCatalogsEntity::new(catalog_dir.clone(), svc, None, None, None, None, cx))
    });
    cx.update(|cx| {
        assert_eq!(
            reloaded.read(cx).catalog_names(),
            vec![name_with_ctrl.to_owned()]
        );
    });

    #[cfg(unix)]
    {
        let target = dir.path().join("outside.txt");
        fs::write(&target, "untouched").unwrap();
        let link_dir = dir.path().join("symlink-catalogs");
        fs::create_dir_all(&link_dir).unwrap();
        std::os::unix::fs::symlink(&target, link_dir.join("fonts.toml")).unwrap();
        let sym_catalogs = cx.update(|cx| {
            let svc: Arc<dyn FontServicePort> = Arc::new(FakeFontService::new(vec![]));
            cx.new(|cx| FontCatalogsEntity::new(link_dir.clone(), svc, None, None, None, None, cx))
        });
        cx.update(|cx| {
            assert!(sym_catalogs.read(cx).catalog_names().is_empty());
            let saved = sym_catalogs.update(cx, |c, cx| {
                c.add_catalog("Safe", cx);
                c.save_to_disk()
            });
            assert!(!saved);
        });
        assert_eq!(fs::read_to_string(&target).unwrap(), "untouched");
    }
}

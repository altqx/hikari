use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hikari_api::{
    AiReviewHost, Api, ApiHost, AppPlaces, Caller, DocumentHost, FileHost, FontHost, ProjectHost,
    ProjectList, ProjectState, SettingInfo, SettingRefusal, SettingsHost, StagedFile,
    WorkspaceDocument, errors, validate,
};
use hikari_ass::load_ass;
use hikari_document::{ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_fonts::{
    FontAttachment, FontCollection, FontError, FontReport, FontRequest, FontServiceEnvironment,
    FontServicePort, ReimportCheck, SystemFace, try_external_faces,
};
use hikari_subtitle::{AttachmentKind, attachment_name, attachments};
use serde_json::{Value, json};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-font-ops-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn copy_file(&self, rel: &str, src: &Path) -> PathBuf {
        let dst = self.path.join(rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::copy(src, &dst).unwrap();
        dst
    }

    fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let dst = self.path.join(rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&dst, bytes).unwrap();
        dst
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn assert_result_matches_schema(op_name: &str, result: &Value) {
    let registry = Api::registry();
    let spec = registry.find(op_name).expect("operation registered");
    assert_eq!(
        validate(&spec.result, result, registry.defs()),
        None,
        "{op_name} result failed schema validation: {result}"
    );
}

fn fixture_path(rel: &str) -> PathBuf {
    repo_root().join(rel)
}

fn system_faces_from_files(paths: &[PathBuf]) -> Vec<SystemFace> {
    let mut out = Vec::new();
    for path in paths {
        let bytes: Arc<[u8]> = fs::read(path).expect("read fixture font").into();
        let name = path.to_string_lossy().into_owned();
        let att = FontAttachment {
            name: name.clone(),
            bytes,
        };
        for mut face in try_external_faces(&att).expect("parse fixture font") {
            face.path = name.clone();
            face.external_file.clear();
            out.push(face);
        }
    }
    out
}

struct FixtureFontService {
    faces: Vec<SystemFace>,
    dirs: Vec<String>,
}

impl FixtureFontService {
    fn from_paths(paths: &[PathBuf]) -> Self {
        let mut dirs: Vec<String> = paths
            .iter()
            .filter_map(|p| p.parent().map(|d| d.to_string_lossy().into_owned()))
            .collect();
        dirs.sort();
        dirs.dedup();
        Self {
            faces: system_faces_from_files(paths),
            dirs,
        }
    }
}

impl FontServicePort for FixtureFontService {
    fn resolve(
        &self,
        _environment: &FontServiceEnvironment,
        _requests: &[FontRequest],
    ) -> Result<FontReport, FontError> {
        Err(FontError::RendererUnavailable)
    }

    fn system_faces(&self) -> Vec<SystemFace> {
        self.faces.clone()
    }

    fn collect(
        &self,
        _script: &[u8],
        _environment: &FontServiceEnvironment,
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

    fn font_directories(&self) -> Vec<String> {
        self.dirs.clone()
    }
}

struct TestFontHost {
    service: FixtureFontService,
    project_dirs: Vec<PathBuf>,
}

impl FontHost for TestFontHost {
    fn service(&self) -> Option<&dyn FontServicePort> {
        Some(&self.service)
    }

    fn project_font_folders(&self, _document: Option<DocumentId>) -> Vec<PathBuf> {
        self.project_dirs.clone()
    }
}

struct TestDocs {
    id: DocumentId,
    title: String,
    session: DocumentSession,
}

impl TestDocs {
    fn from_ass(ass: &str) -> Self {
        let doc = SubtitleDocument::new(load_ass(ass.as_bytes()).document);
        Self {
            id: DocumentId(1),
            title: "episode.ass".to_owned(),
            session: DocumentSession::new(doc, false),
        }
    }

    fn attach_font(&mut self, name: &str, bytes: &[u8]) {
        let encoded = attachment_name(AttachmentKind::Font, name.as_bytes());
        let ok = self.session.run(hikari_document::Command::new(
            b"Seed attachment",
            self.session.revision(),
            std::collections::BTreeSet::new(),
            false,
            move |doc| doc.add_attachment(AttachmentKind::Font, &encoded, bytes),
        ));
        assert!(ok.is_ok());
    }
}

impl DocumentHost for TestDocs {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        vec![WorkspaceDocument {
            id: self.id,
            title: self.title.clone(),
            path: None,
            plugin_format: None,
        }]
    }

    fn editing_target(&self) -> Option<DocumentId> {
        Some(self.id)
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        (document == self.id).then_some(&self.session)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        (document == self.id).then_some(&mut self.session)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        if document != self.id {
            return false;
        }
        self.session.set_selection(selection);
        true
    }

    fn committed(&mut self, _document: DocumentId) {}
}

struct DiskFiles {
    app_places: AppPlaces,
}

impl FileHost for DiskFiles {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        let mut bytes = fs::read(path).ok()?;
        bytes.truncate(at_most);
        Some(bytes)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        if let Some(parent) = Path::new(path).parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(path, bytes).is_ok()
    }

    fn app_places(&self) -> AppPlaces {
        self.app_places.clone()
    }
}

#[derive(Default)]
struct RecordingReview {
    staged: HashMap<String, Vec<u8>>,
    doc_edits: Vec<(DocumentId, String, u64)>,
}

impl AiReviewHost for RecordingReview {
    fn stage_file(&mut self, file: StagedFile<'_>) {
        self.staged
            .insert(file.path.to_owned(), file.after.to_vec());
    }

    fn staged(&self, path: &str) -> Option<Vec<u8>> {
        self.staged.get(path).cloned()
    }

    fn record_document_edit(
        &mut self,
        document: DocumentId,
        _caller_id: &str,
        _caller_label: &str,
        name: &str,
        _before: &SubtitleDocument,
        _previous: ContentId,
        session: &DocumentSession,
    ) {
        self.doc_edits
            .push((document, name.to_owned(), session.revision()));
    }
}

fn ass_script(styles: &[&str], events: &[&str]) -> String {
    let mut out = String::from(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
    );
    for s in styles {
        out.push_str(s);
        out.push('\n');
    }
    out.push_str(
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for e in events {
        out.push_str(e);
        out.push('\n');
    }
    out
}

fn ai_caller(project: &Path) -> Caller {
    Caller {
        id: "ai:test".to_owned(),
        label: "AI Test".to_owned(),
        reviewed: true,
        project: project.to_string_lossy().into_owned(),
        ..Caller::default()
    }
}

#[test]
fn fonts_list_and_search_cover_all_tiers_traits_and_ranking() {
    let workspace = TempDir::new("list-search");
    workspace.copy_file(
        "fonts/NotoSansThaiLooped-Regular.ttf",
        &fixture_path("assets/fonts/noto/NotoSansThaiLooped-Regular.ttf"),
    );

    let script = ass_script(
        &[
            "Style: Default,Noto Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &["Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Hello"],
    );
    let mut docs = TestDocs::from_ass(&script);
    let attached_bytes = fs::read(fixture_path(
        "tests/fixtures/attachments/HikariAttachedTest.ttf",
    ))
    .unwrap();
    docs.attach_font("HikariAttachedTest.ttf", &attached_bytes);

    let font_host = TestFontHost {
        service: FixtureFontService::from_paths(&[
            fixture_path("assets/fonts/noto/NotoSans-Regular.ttf"),
            fixture_path("assets/fonts/noto/NotoSans-Bold.ttf"),
            fixture_path("assets/fonts/noto/NotoSansMono-Regular.ttf"),
        ]),
        project_dirs: vec![workspace.path.join("fonts")],
    };

    let mut api = Api::new();
    let caller = ai_caller(&workspace.path);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        fonts: Some(&font_host),
        ..ApiHost::default()
    };

    let listed = api
        .call(&mut host, &caller, "fonts.list", &json!({}))
        .unwrap();
    let faces = listed["faces"].as_array().unwrap();
    let tiers: Vec<&str> = faces
        .iter()
        .map(|f| f["source"].as_str().unwrap())
        .collect();
    assert!(tiers.contains(&"attached"));
    assert!(tiers.contains(&"project"));
    assert!(tiers.contains(&"system"));
    assert_eq!(listed["projectFolders"], json!(["fonts"]));

    let mono_list = api
        .call(
            &mut host,
            &caller,
            "fonts.list",
            &json!({ "sources": ["system"], "family": "Mono" }),
        )
        .unwrap();
    assert_eq!(mono_list["total"], json!(1));
    assert_eq!(mono_list["faces"][0]["monospace"], json!(true));
    assert_eq!(mono_list["faces"][0]["category"], json!("monospace"));

    let ranked = api
        .call(
            &mut host,
            &caller,
            "fonts.search",
            &json!({ "query": "Noto Sans", "limit": 2 }),
        )
        .unwrap();
    assert_eq!(ranked["truncated"], json!(true));
    let matches = ranked["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0]["family"], json!("Noto Sans"));
    assert_eq!(matches[0]["weight"], json!(400));

    let thai_only = api
        .call(
            &mut host,
            &caller,
            "fonts.search",
            &json!({ "scripts": ["thai"] }),
        )
        .unwrap();
    let thai_matches = thai_only["matches"].as_array().unwrap();
    assert_eq!(thai_matches.len(), 1);
    assert_eq!(thai_matches[0]["source"], json!("project"));
    assert_eq!(thai_matches[0]["coverageRatio"], json!(1.0));
    assert_eq!(thai_matches[0]["missingCount"], json!(0));

    let bold_only = api
        .call(
            &mut host,
            &caller,
            "fonts.search",
            &json!({ "minWeight": 700 }),
        )
        .unwrap();
    let bold_matches = bold_only["matches"].as_array().unwrap();
    assert_eq!(bold_matches.len(), 1);
    assert_eq!(bold_matches[0]["weight"], json!(700));
}

#[test]
fn fonts_audit_detects_missing_families_glyphs_faux_styles_and_unused_attachments() {
    let workspace = TempDir::new("audit");
    let script = ass_script(
        &[
            "Style: Main,Noto Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: MissingStyle,NonExistentFontFamily,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &[
            "Dialogue: 0,0:00:00.00,0:00:01.00,Main,,0,0,0,,Hello こ ก",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Main,,0,0,0,,{\\i1}Slanted",
            "Dialogue: 0,0:00:02.00,0:00:03.00,MissingStyle,,0,0,0,,Uninstalled",
        ],
    );
    let mut docs = TestDocs::from_ass(&script);
    let line_ids: Vec<u64> = docs.session.document().lines().map(|l| l.id.0).collect();
    assert_eq!(line_ids.len(), 3);

    let unused_bytes = fs::read(fixture_path(
        "tests/fixtures/attachments/HikariAttachedTest.ttf",
    ))
    .unwrap();
    docs.attach_font("HikariAttachedTest.ttf", &unused_bytes);

    let font_host = TestFontHost {
        service: FixtureFontService::from_paths(&[
            fixture_path("assets/fonts/noto/NotoSans-Regular.ttf"),
            fixture_path("assets/fonts/noto/NotoSans-Bold.ttf"),
        ]),
        project_dirs: Vec::new(),
    };

    let mut api = Api::new();
    let caller = ai_caller(&workspace.path);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        fonts: Some(&font_host),
        ..ApiHost::default()
    };

    let audit = api
        .call(&mut host, &caller, "fonts.audit", &json!({}))
        .unwrap();
    assert_result_matches_schema("fonts.audit", &audit);
    assert_eq!(audit["ok"], json!(false));
    assert_eq!(audit["summary"]["missingFamiliesCount"], json!(1));
    assert_eq!(audit["summary"]["missingGlyphsCount"], json!(2));
    assert_eq!(audit["summary"]["fauxStylesCount"], json!(1));
    assert_eq!(audit["summary"]["unusedAttachmentsCount"], json!(1));

    let missing_families = audit["missingFamilies"].as_array().unwrap();
    assert_eq!(
        missing_families[0]["family"],
        json!("NonExistentFontFamily")
    );
    assert_eq!(missing_families[0]["lineIds"], json!([line_ids[2]]));

    let missing_glyphs = audit["missingGlyphs"].as_array().unwrap();
    let codepoints: Vec<&str> = missing_glyphs
        .iter()
        .map(|g| g["codepoint"].as_str().unwrap())
        .collect();
    assert_eq!(codepoints, vec!["U+0E01", "U+3053"]);
    for glyph in missing_glyphs {
        assert_eq!(glyph["family"], json!("Noto Sans"));
        assert_eq!(glyph["lineIds"], json!([line_ids[0]]));
    }

    let faux = audit["fauxStyles"].as_array().unwrap();
    assert_eq!(faux[0]["family"], json!("Noto Sans"));
    assert_eq!(faux[0]["fauxItalic"], json!(true));
    assert_eq!(faux[0]["fauxBold"], json!(false));
    assert_eq!(faux[0]["lineIds"], json!([line_ids[1]]));

    let unused = audit["unusedAttachments"].as_array().unwrap();
    assert_eq!(unused[0]["name"], json!("HikariAttachedTest_0.ttf"));

    let capped = api
        .call(
            &mut host,
            &caller,
            "fonts.audit",
            &json!({ "maxMissingGlyphs": 1 }),
        )
        .unwrap();
    assert_eq!(capped["missingGlyphs"].as_array().unwrap().len(), 1);
    assert_eq!(capped["summary"]["missingGlyphsCount"], json!(2));
}

#[test]
fn fonts_attach_keeps_every_used_font_when_file_names_collide() {
    let workspace = TempDir::new("attach-collide");
    let sources = ["NotoSans-Regular.ttf", "NotoSansMono-Regular.ttf"]
        .map(|file| fixture_path(&format!("assets/fonts/noto/{file}")));
    workspace.copy_file("fonts/FamilyA/Regular.ttf", &sources[0]);
    workspace.copy_file("fonts/FamilyB/Regular.ttf", &sources[1]);
    let script = ass_script(
        &[
            "Style: Main,Noto Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: Code,Noto Sans Mono,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &[
            "Dialogue: 0,0:00:00.00,0:00:01.00,Main,,0,0,0,,Hello",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Code,,0,0,0,,World",
        ],
    );
    let mut docs = TestDocs::from_ass(&script);
    let font_host = TestFontHost {
        service: FixtureFontService::from_paths(&[]),
        project_dirs: vec![workspace.path.join("fonts")],
    };
    let mut files = DiskFiles {
        app_places: AppPlaces {
            projects: vec![workspace.path.clone()],
            ..AppPlaces::default()
        },
    };
    let mut review = RecordingReview::default();
    let mut api = Api::new();
    let caller = ai_caller(&workspace.path);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        fonts: Some(&font_host),
        files: Some(&mut files),
        review: Some(&mut review),
        ..ApiHost::default()
    };
    let result = api
        .call(
            &mut host,
            &caller,
            "fonts.attach",
            &json!({ "attachUsed": true }),
        )
        .unwrap();
    assert_eq!(result["missingFamilies"], json!([]));
    let mut attached: Vec<(&str, u64)> = result["attached"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["name"].as_str().unwrap(), a["size"].as_u64().unwrap()))
        .collect();
    attached.sort_unstable();
    assert_eq!(
        attached.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        ["Regular-2_0.ttf", "Regular_0.ttf"]
    );
    let mut sizes: Vec<u64> = attached.iter().map(|(_, size)| *size).collect();
    let mut source_sizes = sources.map(|path| fs::metadata(path).unwrap().len());
    sizes.sort_unstable();
    source_sizes.sort_unstable();
    assert_eq!(sizes, source_sizes);
    assert_eq!(attachments(docs.session.parts()).len(), 2);
}

#[test]
fn fonts_check_coverage_reports_exact_covered_and_missing_codepoints() {
    let workspace = TempDir::new("coverage");
    workspace.copy_file(
        "fonts/NotoSansThaiLooped-Regular.ttf",
        &fixture_path("assets/fonts/noto/NotoSansThaiLooped-Regular.ttf"),
    );
    let font_host = TestFontHost {
        service: FixtureFontService::from_paths(&[fixture_path(
            "assets/fonts/noto/NotoSans-Regular.ttf",
        )]),
        project_dirs: vec![workspace.path.join("fonts")],
    };

    let mut api = Api::new();
    let caller = ai_caller(&workspace.path);
    let mut host = ApiHost {
        fonts: Some(&font_host),
        ..ApiHost::default()
    };

    let res = api
        .call(
            &mut host,
            &caller,
            "fonts.check_coverage",
            &json!({
                "families": ["Noto Sans", "Noto Sans Thai Looped", "NoSuchFont"],
                "text": "Aกあ",
                "scripts": ["thai"],
            }),
        )
        .unwrap();

    let results = res["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);

    let noto = &results[0];
    assert_eq!(noto["available"], json!(true));
    assert_eq!(noto["coversAll"], json!(false));
    assert_eq!(noto["scriptsMissing"], json!(["thai"]));
    let noto_missing: Vec<&str> = noto["missingCodepoints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["codepoint"].as_str().unwrap())
        .collect();
    assert!(noto_missing.contains(&"U+0E01"));
    assert!(noto_missing.contains(&"U+3042"));

    let thai = &results[1];
    assert_eq!(thai["available"], json!(true));
    assert_eq!(thai["source"], json!("project"));
    assert_eq!(thai["scriptsCovered"], json!(["thai"]));
    assert_eq!(thai["scriptsMissing"], json!([]));

    let missing_fam = &results[2];
    assert_eq!(missing_fam["available"], json!(false));
    assert_eq!(missing_fam["coveredCount"], json!(0));
    assert_eq!(missing_fam["coverageRatio"], json!(0.0));

    let latin_ok = api
        .call(
            &mut host,
            &caller,
            "fonts.check_coverage",
            &json!({
                "families": ["Noto Sans"],
                "text": "Hello 123",
                "scripts": ["latin"],
            }),
        )
        .unwrap();
    assert_eq!(latin_ok["results"][0]["coversAll"], json!(true));
    assert_eq!(latin_ok["results"][0]["missingCount"], json!(0));
}

#[test]
fn fonts_attach_and_prune_is_atomic_undo_with_ai_review() {
    let workspace = TempDir::new("attach-undo");
    workspace.copy_file(
        "fonts/NotoSansThaiLooped-Regular.ttf",
        &fixture_path("assets/fonts/noto/NotoSansThaiLooped-Regular.ttf"),
    );

    let script = ass_script(
        &[
            "Style: Main,Noto Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &["Dialogue: 0,0:00:00.00,0:00:01.00,Main,,0,0,0,,Hello"],
    );
    let mut docs = TestDocs::from_ass(&script);
    let unused_bytes = fs::read(fixture_path(
        "tests/fixtures/attachments/HikariAttachedTest.ttf",
    ))
    .unwrap();
    docs.attach_font("HikariAttachedTest.ttf", &unused_bytes);
    let rev_before = docs.session.revision();

    let font_host = TestFontHost {
        service: FixtureFontService::from_paths(&[fixture_path(
            "assets/fonts/noto/NotoSans-Regular.ttf",
        )]),
        project_dirs: vec![workspace.path.join("fonts")],
    };
    let mut review = RecordingReview::default();

    let mut api = Api::new();
    let caller = ai_caller(&workspace.path);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        fonts: Some(&font_host),
        review: Some(&mut review),
        ..ApiHost::default()
    };

    let stale = api
        .call(
            &mut host,
            &caller,
            "fonts.attach",
            &json!({ "revision": rev_before + 99, "pruneUnused": true }),
        )
        .unwrap_err();
    assert_eq!(stale.code, errors::STALE_REVISION);

    let res = api
        .call(
            &mut host,
            &caller,
            "fonts.attach",
            &json!({
                "revision": rev_before,
                "name": "Sync document fonts",
                "families": ["Noto Sans"],
                "files": ["fonts/NotoSansThaiLooped-Regular.ttf"],
                "pruneUnused": true,
            }),
        )
        .unwrap();

    assert_eq!(res["changed"], json!(true));
    assert_eq!(res["revision"], json!(rev_before + 1));
    assert_eq!(res["removed"], json!(["HikariAttachedTest_0.ttf"]));
    let attached_names: Vec<&str> = res["attached"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(attached_names.len(), 2);

    let repeat = api
        .call(
            &mut host,
            &caller,
            "fonts.attach",
            &json!({
                "families": ["Noto Sans"],
                "files": ["fonts/NotoSansThaiLooped-Regular.ttf"],
                "replaceExisting": false,
            }),
        )
        .unwrap();
    assert_eq!(repeat["changed"], json!(false));
    assert_eq!(repeat["revision"], json!(rev_before + 1));
    assert_eq!(repeat["attached"], json!([]));
    let skipped = repeat["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 2);
    assert!(
        skipped
            .iter()
            .all(|s| s["reason"] == json!("already_attached"))
    );

    assert_eq!(review.doc_edits.len(), 1);
    assert_eq!(review.doc_edits[0].1, "Sync document fonts");

    let names_after: Vec<String> = attachments(docs.session.parts())
        .into_iter()
        .map(|a| String::from_utf8_lossy(&a.name).into_owned())
        .collect();
    assert_eq!(names_after.len(), 2);
    assert!(!names_after.iter().any(|n| n == "HikariAttachedTest_0.ttf"));

    assert!(docs.session.undo());
    let names_undone: Vec<String> = attachments(docs.session.parts())
        .into_iter()
        .map(|a| String::from_utf8_lossy(&a.name).into_owned())
        .collect();
    assert_eq!(names_undone, vec!["HikariAttachedTest_0.ttf"]);
}

struct FakeProjectHost(PathBuf);

impl ProjectHost for FakeProjectHost {
    fn project(&self) -> Option<ProjectState> {
        Some(ProjectState {
            name: "test".to_owned(),
            root: self.0.to_string_lossy().into_owned(),
            trusted: true,
        })
    }

    fn project_of(&self, _document: DocumentId) -> Option<ProjectState> {
        self.project()
    }

    fn kept_from_ai(&self, _folder: &Path) -> ProjectList {
        ProjectList::NoProject
    }

    fn unreadable_settings(&self, _settings_file: &Path) -> String {
        String::new()
    }
}

struct ExcludeSetting(Value);

impl SettingsHost for ExcludeSetting {
    fn list(&self) -> Vec<SettingInfo> {
        vec![SettingInfo {
            key: "ai.exclude".to_owned(),
            value: self.0.clone(),
            ..Default::default()
        }]
    }

    fn set(&mut self, _key: &str, _value: &Value) -> Result<(), SettingRefusal> {
        Err(SettingRefusal::Refused)
    }

    fn open(&mut self, _setting: &str, _project: bool) {}
}

#[test]
fn fonts_audit_handles_reset_tags_unused_styles_and_bold_italic_faux_accuracy() {
    let workspace = TempDir::new("audit-accuracy");
    let script = ass_script(
        &[
            "Style: Main,Noto Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: AltMono,Noto Sans Mono,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: UnusedBold,Noto Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &[
            "Dialogue: 0,0:00:00.00,0:00:01.00,Main,,0,0,0,,{\\b1}BoldOnly{\\r}{\\i1}ItalicOnly{\\r}{\\b1\\i1}BoldItalic",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Main,,0,0,0,,{\\fnGhostFont}X{\\r}Back{\\rAltMono}Code",
        ],
    );
    let mut docs = TestDocs::from_ass(&script);
    let line_ids: Vec<u64> = docs.session.document().lines().map(|l| l.id.0).collect();

    let font_host = TestFontHost {
        service: FixtureFontService::from_paths(&[
            fixture_path("assets/fonts/noto/NotoSans-Regular.ttf"),
            fixture_path("assets/fonts/noto/NotoSans-BoldItalic.ttf"),
            fixture_path("assets/fonts/noto/NotoSansMono-Regular.ttf"),
        ]),
        project_dirs: Vec::new(),
    };

    let mut api = Api::new();
    let caller = ai_caller(&workspace.path);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        fonts: Some(&font_host),
        ..ApiHost::default()
    };

    let audit = api
        .call(
            &mut host,
            &caller,
            "fonts.audit",
            &json!({ "includeUnusedStyles": false }),
        )
        .unwrap();
    assert_result_matches_schema("fonts.audit", &audit);

    let faux = audit["fauxStyles"].as_array().unwrap();
    assert_eq!(faux.len(), 2);
    let bold_faux = faux
        .iter()
        .find(|f| f["requestedWeight"] == json!(700) && f["requestedItalic"] == json!(false))
        .expect("Bold-only with only Regular + BoldItalic must flag fauxBold");
    assert_eq!(bold_faux["fauxBold"], json!(true));
    assert_eq!(bold_faux["fauxItalic"], json!(false));
    assert_eq!(bold_faux["lineIds"], json!([line_ids[0]]));

    let italic_faux = faux
        .iter()
        .find(|f| f["requestedWeight"] == json!(400) && f["requestedItalic"] == json!(true))
        .expect("Italic-only with only Regular + BoldItalic must flag fauxItalic");
    assert_eq!(italic_faux["fauxBold"], json!(false));
    assert_eq!(italic_faux["fauxItalic"], json!(true));

    assert!(
        !faux
            .iter()
            .any(|f| f["requestedWeight"] == json!(700) && f["requestedItalic"] == json!(true)),
        "BoldItalic is natively present"
    );

    let used_families: Vec<&str> = audit["usedFonts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["family"].as_str().unwrap())
        .collect();
    assert!(used_families.contains(&"Noto Sans Mono"));
    assert!(used_families.contains(&"GhostFont"));
    let mono_entry = audit["usedFonts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["family"] == json!("Noto Sans Mono"))
        .unwrap();
    assert_eq!(mono_entry["lineCount"], json!(1));

    let ghost_missing = audit["missingFamilies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["family"] == json!("GhostFont"))
        .unwrap();
    assert_eq!(ghost_missing["lineIds"], json!([line_ids[1]]));

    let unused_only_script = ass_script(
        &[
            "Style: Main,Noto Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: UnusedBold,Noto Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &["Dialogue: 0,0:00:00.00,0:00:01.00,Main,,0,0,0,,Plain"],
    );
    let mut docs2 = TestDocs::from_ass(&unused_only_script);
    let mut host2 = ApiHost {
        documents: Some(&mut docs2),
        fonts: Some(&font_host),
        ..ApiHost::default()
    };
    let clean_audit = api
        .call(
            &mut host2,
            &caller,
            "fonts.audit",
            &json!({ "includeUnusedStyles": false }),
        )
        .unwrap();
    assert_result_matches_schema("fonts.audit", &clean_audit);
    assert_eq!(clean_audit["fauxStyles"], json!([]));
    assert_eq!(clean_audit["ok"], json!(true));
}

#[test]
fn fonts_project_scan_enforces_grant_ai_exclude_and_collect_disambiguates_collisions() {
    let workspace = TempDir::new("grant-exclude-collide");
    workspace.copy_file(
        "fonts/public/NotoSansThaiLooped-Regular.ttf",
        &fixture_path("assets/fonts/noto/NotoSansThaiLooped-Regular.ttf"),
    );
    workspace.copy_file(
        "fonts/secret/NotoSansMono-Regular.ttf",
        &fixture_path("assets/fonts/noto/NotoSansMono-Regular.ttf"),
    );
    workspace.copy_file(
        "fonts/NotoSans-Regular.ttf",
        &fixture_path("assets/fonts/noto/NotoSans-Bold.ttf"),
    );

    let font_host = TestFontHost {
        service: FixtureFontService::from_paths(&[fixture_path(
            "assets/fonts/noto/NotoSans-Regular.ttf",
        )]),
        project_dirs: vec![workspace.path.join("fonts")],
    };
    let project_host = FakeProjectHost(workspace.path.clone());
    let mut exclude_setting = ExcludeSetting(json!(["fonts/secret/"]));
    let mut review = RecordingReview::default();
    let mut files = DiskFiles {
        app_places: AppPlaces {
            projects: vec![workspace.path.clone()],
            ..AppPlaces::default()
        },
    };

    let mut api = Api::new();
    let ungranted_ai = Caller {
        id: "ai:ungranted".to_owned(),
        label: "AI Ungranted".to_owned(),
        reviewed: true,
        project: String::new(),
        ..Caller::default()
    };
    let mut host = ApiHost {
        fonts: Some(&font_host),
        project: Some(&project_host),
        settings: Some(&mut exclude_setting),
        files: Some(&mut files),
        review: Some(&mut review),
        ..ApiHost::default()
    };

    let ungranted_list = api
        .call(
            &mut host,
            &ungranted_ai,
            "fonts.list",
            &json!({ "sources": ["project"] }),
        )
        .unwrap();
    assert_eq!(ungranted_list["total"], json!(0));
    assert_eq!(ungranted_list["projectFolders"], json!([]));

    let granted_ai = ai_caller(&workspace.path);
    let granted_list = api
        .call(
            &mut host,
            &granted_ai,
            "fonts.list",
            &json!({ "sources": ["project"] }),
        )
        .unwrap();
    let project_families: Vec<&str> = granted_list["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["family"].as_str().unwrap())
        .collect();
    assert!(project_families.contains(&"Noto Sans Thai Looped"));
    assert!(
        !project_families.contains(&"Noto Sans Mono"),
        "ai.exclude must hide fonts/secret/"
    );

    let collected = api
        .call(
            &mut host,
            &granted_ai,
            "fonts.collect",
            &json!({
                "families": ["Noto Sans"],
                "directory": "out_fonts",
            }),
        )
        .unwrap();
    let rel_paths: Vec<&str> = collected["collected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["relativePath"].as_str().unwrap())
        .collect();
    assert_eq!(
        rel_paths,
        vec![
            "out_fonts/NotoSans-Regular.ttf",
            "out_fonts/NotoSans-Regular-2.ttf"
        ]
    );
}

#[test]
fn fonts_collect_and_attach_enforce_strict_path_confinement() {
    let workspace = TempDir::new("confinement");
    let outside = TempDir::new("outside");
    let outside_font = outside.copy_file(
        "secret.ttf",
        &fixture_path("assets/fonts/noto/NotoSans-Regular.ttf"),
    );
    workspace.write("notes.txt", b"not a font");
    workspace.write("fonts/fake.ttf", b"not actually sfnt bytes");
    workspace.write(".env", b"SECRET_TOKEN=12345");
    workspace.write(".hikari/project.toml", b"fonts = [\"fonts\"]\n");

    #[cfg(unix)]
    {
        let _ = std::os::unix::fs::symlink(&outside_font, workspace.path.join("fonts/escape.ttf"));
        let _ = std::os::unix::fs::symlink(&outside.path, workspace.path.join("escape_dir"));
        let fifo_path = workspace.path.join("fonts/pipe.ttf");
        let _ = std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status();
    }

    let script = ass_script(
        &[
            "Style: Main,Noto Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &["Dialogue: 0,0:00:00.00,0:00:01.00,Main,,0,0,0,,Hello"],
    );
    let mut docs = TestDocs::from_ass(&script);
    let initial_rev = docs.session.revision();

    let font_host = TestFontHost {
        service: FixtureFontService::from_paths(&[fixture_path(
            "assets/fonts/noto/NotoSans-Regular.ttf",
        )]),
        project_dirs: vec![workspace.path.join("fonts")],
    };
    let mut files = DiskFiles {
        app_places: AppPlaces {
            projects: vec![workspace.path.clone()],
            ..AppPlaces::default()
        },
    };
    let mut review = RecordingReview::default();

    let mut api = Api::new();
    let caller = ai_caller(&workspace.path);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        fonts: Some(&font_host),
        files: Some(&mut files),
        review: Some(&mut review),
        ..ApiHost::default()
    };

    for bad_dir in [
        "/tmp/evil_fonts",
        "../outside",
        "fonts/../../outside",
        "fonts\\sub",
        ".hikari",
        ".hikari/fonts",
    ] {
        let err = api
            .call(
                &mut host,
                &caller,
                "fonts.collect",
                &json!({ "directory": bad_dir }),
            )
            .expect_err(&format!("expected collect to reject {bad_dir}"));
        assert!(
            err.code == errors::NOT_GRANTED || err.code == errors::REFUSED,
            "unexpected error for {bad_dir}: {err:?}"
        );
    }

    #[cfg(unix)]
    {
        let err = api
            .call(
                &mut host,
                &caller,
                "fonts.collect",
                &json!({ "directory": "escape_dir" }),
            )
            .expect_err("expected symlink escape_dir to be rejected");
        assert!(err.code == errors::NOT_GRANTED || err.code == errors::REFUSED);
    }

    let ok_collect = api
        .call(
            &mut host,
            &caller,
            "fonts.collect",
            &json!({ "directory": "collected_fonts" }),
        )
        .unwrap();
    assert_eq!(ok_collect["staged"], json!(true));
    assert_eq!(ok_collect["directory"], json!("collected_fonts"));
    let collected = ok_collect["collected"].as_array().unwrap();
    assert_eq!(collected.len(), 1);
    assert_eq!(collected[0]["status"], json!("staged"));
    assert!(
        !workspace
            .path
            .join("collected_fonts/NotoSans-Regular.ttf")
            .exists(),
        "reviewed AI collect must stage instead of writing directly to disk"
    );

    let bad_attach_files: Vec<Value> = [
        json!(outside_font.to_string_lossy()),
        json!("../outside/secret.ttf"),
        json!("fonts/../../secret.ttf"),
        json!(".env"),
        json!("notes.txt"),
        json!("fonts/fake.ttf"),
    ]
    .into_iter()
    .chain({
        #[cfg(unix)]
        {
            let mut extra = vec![json!("fonts/escape.ttf")];
            if workspace.path.join("fonts/pipe.ttf").exists() {
                extra.push(json!("fonts/pipe.ttf"));
            }
            extra
        }
        #[cfg(not(unix))]
        {
            Vec::<Value>::new()
        }
    })
    .collect();

    for bad_file in bad_attach_files {
        let err = api
            .call(
                &mut host,
                &caller,
                "fonts.attach",
                &json!({ "files": [bad_file] }),
            )
            .expect_err(&format!("expected attach to reject {bad_file}"));
        assert!(
            err.code == errors::NOT_GRANTED || err.code == errors::REFUSED,
            "unexpected error for {bad_file}: {err:?}"
        );
    }

    assert_eq!(review.staged.len(), 1);
    assert_eq!(docs.session.revision(), initial_rev);
    assert!(attachments(docs.session.parts()).is_empty());
}

#[test]
fn fonts_audit_flags_script_mismatches_and_suggests_installed_canonical_equivalents() {
    let workspace = TempDir::new("script-and-suggest");
    let latin_ttf = fixture_path("assets/fonts/noto/NotoSans-Regular.ttf");
    let thai_ttf = fixture_path("assets/fonts/noto/NotoSansThaiLooped-Regular.ttf");

    let mut faces = system_faces_from_files(&[latin_ttf.clone(), thai_ttf.clone()]);
    let aliased_face = |family: &str, backing: &Path| -> SystemFace {
        let mut f = system_faces_from_files(&[backing.to_path_buf()])
            .into_iter()
            .next()
            .unwrap();
        f.listed_family = family.to_owned();
        f.families = vec![family.to_owned()];
        f.postscript_name = family.replace(' ', "");
        f
    };
    faces.push(aliased_face("M PLUS 1p", &latin_ttf));
    faces.push(aliased_face("Sarabun", &thai_ttf));
    faces.push(aliased_face("Niramit", &thai_ttf));
    faces.push(aliased_face("Kodchasan", &thai_ttf));

    let dirs = vec![latin_ttf.parent().unwrap().to_string_lossy().into_owned()];
    let font_host = TestFontHost {
        service: FixtureFontService { faces, dirs },
        project_dirs: Vec::new(),
    };

    let script = ass_script(
        &[
            "Style: LatinOnThai,Noto Sans,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: CleanThai,Noto Sans Thai Looped,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: LegacyMplus,Mplus 1p,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: LegacySarabun,TH Sarabun New,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: LegacyNiramit,TH Niramit AS,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: LegacyKodchasal,TH Kodchasal,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: UninstalledThai,TH Krub,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &[
            "Dialogue: 0,0:00:00.00,0:00:02.00,LatinOnThai,,0,0,0,,สงครามของเหล่าไคจู",
            "Dialogue: 0,0:00:02.00,0:00:04.00,CleanThai,,0,0,0,,สงครามของเหล่าไคจู",
            "Dialogue: 0,0:00:04.00,0:00:06.00,LegacyMplus,,0,0,0,,Hello World",
            "Dialogue: 0,0:00:06.00,0:00:08.00,LegacySarabun,,0,0,0,,สวัสดี",
            "Dialogue: 0,0:00:08.00,0:00:10.00,LegacyNiramit,,0,0,0,,สวัสดี",
            "Dialogue: 0,0:00:10.00,0:00:12.00,LegacyKodchasal,,0,0,0,,สวัสดี",
            "Dialogue: 0,0:00:12.00,0:00:14.00,UninstalledThai,,0,0,0,,สวัสดี",
        ],
    );
    let mut docs = TestDocs::from_ass(&script);
    let line_ids: Vec<u64> = docs.session.document().lines().map(|l| l.id.0).collect();

    let mut api = Api::new();
    let caller = ai_caller(&workspace.path);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        fonts: Some(&font_host),
        ..ApiHost::default()
    };

    let audit = api
        .call(&mut host, &caller, "fonts.audit", &json!({}))
        .unwrap();
    assert_result_matches_schema("fonts.audit", &audit);
    assert_eq!(audit["ok"], json!(false));

    let mismatches = audit["scriptMismatches"].as_array().unwrap();
    assert_eq!(mismatches.len(), 1, "mismatches: {mismatches:?}");
    let mm = &mismatches[0];
    assert_eq!(mm["family"], json!("Noto Sans"));
    assert_eq!(mm["script"], json!("thai"));
    assert_eq!(mm["lineIds"], json!([line_ids[0]]));
    assert!(mm["missingCount"].as_u64().unwrap() >= 10);
    assert!(!mm["sampleMissingChars"].as_array().unwrap().is_empty());
    let mm_candidates: Vec<&str> = mm["suggestedFamilies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        mm_candidates.contains(&"Noto Sans Thai Looped") && mm_candidates.contains(&"Sarabun"),
        "expected Thai-covering installed candidates: {mm_candidates:?}"
    );
    assert!(
        !mm_candidates.contains(&"Noto Sans") && !mm_candidates.contains(&"M PLUS 1p"),
        "Latin-only fonts must not be suggested for Thai mismatch: {mm_candidates:?}"
    );

    let missing = audit["missingFamilies"].as_array().unwrap();
    let top_suggestion = |family: &str| -> Option<String> {
        missing
            .iter()
            .find(|m| m["family"] == json!(family))
            .and_then(|m| m["suggestions"].as_array())
            .and_then(|arr| arr.first())
            .and_then(|s| s["family"].as_str())
            .map(str::to_owned)
    };
    assert_eq!(top_suggestion("Mplus 1p").as_deref(), Some("M PLUS 1p"));
    assert_eq!(top_suggestion("TH Sarabun New").as_deref(), Some("Sarabun"));
    assert_eq!(top_suggestion("TH Niramit AS").as_deref(), Some("Niramit"));
    assert_eq!(top_suggestion("TH Kodchasal").as_deref(), Some("Kodchasan"));
    assert_eq!(
        top_suggestion("TH Krub"),
        None,
        "must never suggest uninstalled Krub"
    );

    let script_filtered = ass_script(
        &[
            "Style: MplusOnThai,Mplus 1p,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &["Dialogue: 0,0:00:00.00,0:00:02.00,MplusOnThai,,0,0,0,,สวัสดี"],
    );
    let mut docs_filtered = TestDocs::from_ass(&script_filtered);
    let mut host_filtered = ApiHost {
        documents: Some(&mut docs_filtered),
        fonts: Some(&font_host),
        ..ApiHost::default()
    };
    let filtered_audit = api
        .call(&mut host_filtered, &caller, "fonts.audit", &json!({}))
        .unwrap();
    assert_result_matches_schema("fonts.audit", &filtered_audit);
    let mplus_thai = &filtered_audit["missingFamilies"].as_array().unwrap()[0];
    assert!(
        mplus_thai.get("suggestions").is_none(),
        "Latin-only installed M PLUS 1p must be filtered out when text is Thai: {mplus_thai:?}"
    );

    struct BatchCoverOnlyService {
        faces: Vec<SystemFace>,
    }

    impl FontServicePort for BatchCoverOnlyService {
        fn resolve(
            &self,
            _environment: &FontServiceEnvironment,
            _requests: &[FontRequest],
        ) -> Result<FontReport, FontError> {
            Err(FontError::RendererUnavailable)
        }

        fn system_faces(&self) -> Vec<SystemFace> {
            self.faces.clone()
        }

        fn faces_cover(
            &self,
            faces: &[SystemFace],
            _environment: &FontServiceEnvironment,
            characters: &[char],
        ) -> Vec<bool> {
            faces
                .iter()
                .map(|f| {
                    if f.listed_family == "Sarabun" {
                        true
                    } else {
                        characters.iter().all(|c| c.is_ascii())
                    }
                })
                .collect()
        }

        fn collect(
            &self,
            _script: &[u8],
            _environment: &FontServiceEnvironment,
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

    struct BatchFontHost(BatchCoverOnlyService);
    impl FontHost for BatchFontHost {
        fn service(&self) -> Option<&dyn FontServicePort> {
            Some(&self.0)
        }
    }

    let virtual_faces = vec![
        SystemFace {
            listed_family: "Arial".to_owned(),
            families: vec!["Arial".to_owned()],
            weight: 400,
            width: 100,
            ..SystemFace::default()
        },
        SystemFace {
            listed_family: "Sarabun".to_owned(),
            families: vec!["Sarabun".to_owned()],
            weight: 400,
            width: 100,
            ..SystemFace::default()
        },
    ];
    let batch_host = BatchFontHost(BatchCoverOnlyService {
        faces: virtual_faces,
    });
    let batch_script = ass_script(
        &[
            "Style: Main,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
            "Style: Legacy,TH Sarabun New,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &[
            "Dialogue: 0,0:00:00.00,0:00:02.00,Main,,0,0,0,,สวัสดี",
            "Dialogue: 0,0:00:02.00,0:00:04.00,Legacy,,0,0,0,,สวัสดี",
        ],
    );
    let mut docs_batch = TestDocs::from_ass(&batch_script);
    let mut host_batch = ApiHost {
        documents: Some(&mut docs_batch),
        fonts: Some(&batch_host),
        ..ApiHost::default()
    };
    let batch_audit = api
        .call(&mut host_batch, &caller, "fonts.audit", &json!({}))
        .unwrap();
    assert_result_matches_schema("fonts.audit", &batch_audit);
    assert_eq!(
        batch_audit["scriptMismatches"][0]["suggestedFamilies"],
        json!(["Sarabun"])
    );
    assert_eq!(
        batch_audit["missingFamilies"][0]["suggestions"][0]["family"],
        json!("Sarabun")
    );
}

#[test]
fn fonts_audit_confined_path_and_search_dedups_variable_faces_with_category_fallback() {
    let workspace = TempDir::new("rc5-p4-fonts");
    let ass = ass_script(
        &[
            "Style: Default,Sarabun,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1",
        ],
        &["Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,สวัสดี"],
    );
    fs::write(workspace.path.join("ep01.ass"), &ass).unwrap();
    fs::write(workspace.path.join(".env"), "SECRET=1\n").unwrap();

    struct VariableFontService {
        faces: Vec<SystemFace>,
    }
    impl FontServicePort for VariableFontService {
        fn resolve(
            &self,
            _environment: &FontServiceEnvironment,
            _requests: &[FontRequest],
        ) -> Result<FontReport, FontError> {
            Err(FontError::RendererUnavailable)
        }
        fn system_faces(&self) -> Vec<SystemFace> {
            self.faces.clone()
        }
        fn collect(
            &self,
            _script: &[u8],
            _environment: &FontServiceEnvironment,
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
    struct WrapHost(VariableFontService);
    impl FontHost for WrapHost {
        fn service(&self) -> Option<&dyn FontServicePort> {
            Some(&self.0)
        }
    }

    let font_host = WrapHost(VariableFontService {
        faces: vec![
            SystemFace {
                listed_family: "Sarabun".to_owned(),
                families: vec!["Sarabun".to_owned()],
                style: String::new(),
                postscript_name: String::new(),
                path: "/fonts/Sarabun-VF.ttf".to_owned(),
                index: 0,
                weight: 400,
                width: 100,
                italic: false,
                ..SystemFace::default()
            },
            SystemFace {
                listed_family: "Sarabun".to_owned(),
                families: vec!["Sarabun".to_owned()],
                style: "Regular".to_owned(),
                postscript_name: "Sarabun-Regular".to_owned(),
                path: "/fonts/Sarabun-VF.ttf".to_owned(),
                index: 0,
                weight: 400,
                width: 100,
                italic: false,
                ..SystemFace::default()
            },
            SystemFace {
                listed_family: "Sarabun".to_owned(),
                families: vec!["Sarabun".to_owned()],
                style: "Bold".to_owned(),
                postscript_name: "Sarabun-Bold".to_owned(),
                path: "/fonts/Sarabun-VF.ttf".to_owned(),
                index: 1,
                weight: 700,
                width: 100,
                italic: false,
                ..SystemFace::default()
            },
            SystemFace {
                listed_family: "Yu Mincho".to_owned(),
                families: vec!["Yu Mincho".to_owned()],
                style: "Regular".to_owned(),
                postscript_name: "YuMincho-Regular".to_owned(),
                path: "/fonts/YuMincho.ttf".to_owned(),
                index: 0,
                weight: 400,
                width: 100,
                italic: false,
                ..SystemFace::default()
            },
            SystemFace {
                listed_family: "Consolas".to_owned(),
                families: vec!["Consolas".to_owned()],
                style: "Regular".to_owned(),
                postscript_name: "Consolas".to_owned(),
                path: "/fonts/Consolas.ttf".to_owned(),
                index: 0,
                weight: 400,
                width: 100,
                italic: false,
                ..SystemFace::default()
            },
        ],
    });

    let mut api = Api::new();
    api.grant_folder("ai:font-test", &workspace.path.to_string_lossy(), false);
    let caller = ai_caller(&workspace.path);
    let project = FakeProjectHost(workspace.path.clone());
    let mut settings = ExcludeSetting(json!([".env"]));
    let mut files = DiskFiles {
        app_places: AppPlaces::default(),
    };
    let mut host = ApiHost {
        project: Some(&project),
        settings: Some(&mut settings),
        files: Some(&mut files),
        fonts: Some(&font_host),
        ..ApiHost::default()
    };

    let search = api
        .call(
            &mut host,
            &caller,
            "fonts.search",
            &json!({ "query": "Sarabun" }),
        )
        .unwrap();
    assert_result_matches_schema("fonts.search", &search);
    let matches = search["matches"].as_array().unwrap();
    assert_eq!(
        matches.len(),
        2,
        "blank VF default instance must be deduplicated: {matches:?}"
    );
    assert!(
        matches
            .iter()
            .all(|m| !m["style"].as_str().unwrap().is_empty())
    );
    assert_eq!(matches[0]["category"], json!("sans"));

    let serif = api
        .call(
            &mut host,
            &caller,
            "fonts.search",
            &json!({ "category": "serif" }),
        )
        .unwrap();
    assert!(
        serif["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["family"] == json!("Yu Mincho"))
    );
    let mono = api
        .call(
            &mut host,
            &caller,
            "fonts.search",
            &json!({ "category": "monospace" }),
        )
        .unwrap();
    assert!(
        mono["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["family"] == json!("Consolas"))
    );

    let audit = api
        .call(
            &mut host,
            &caller,
            "fonts.audit",
            &json!({ "path": "ep01.ass" }),
        )
        .unwrap();
    assert_result_matches_schema("fonts.audit", &audit);
    assert_eq!(audit["path"], json!("ep01.ass"));
    assert_eq!(audit["document"], Value::Null);

    assert_eq!(
        api.call(
            &mut host,
            &caller,
            "fonts.audit",
            &json!({ "document": 1, "path": "ep01.ass" }),
        )
        .unwrap_err()
        .code,
        errors::INVALID_PARAMS
    );
    assert!(
        api.call(
            &mut host,
            &caller,
            "fonts.audit",
            &json!({ "path": ".env" })
        )
        .is_err()
    );
}

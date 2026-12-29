use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_api::{
    AiReviewHost, Api, ApiHost, AskedGit, AudioInfo, Caller, DocumentHost, FileHost, FontHost,
    GitHost, MediaHost, OpenDocumentOutcome, ProjectHost, ProjectList, ProjectState, SettingInfo,
    SettingRefusal, SettingsHost, StagedFile, TranslationHost, VcsFailure, VideoFrameData,
    WorkspaceDocument, WorkspaceHost, asked_git, errors,
};
use hikari_ass::load_ass;
use hikari_document::{ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_hss_session::open_hss_file;
use hikari_tools::resample::script_resolution;
use hikari_vcs::{GitEngine, GitWork, TrustMode, WorkAround};
use serde_json::{Value, json};

const SAMPLE_ASS: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720
YCbCr Matrix: TV.601

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,30,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Translator note
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,10,10,15,,{\\pos(640,360)\\bord2}Hello world
Dialogue: 0,0:00:03.50,0:00:05.00,Default,,0,0,0,,{\\p1}m 0 0 l 100 0 100 50{\\p0}
Dialogue: 0,0:00:05.50,0:00:06.50,Default,,0,0,0,,   
Dialogue: 0,0:00:07.00,0:00:09.00,Default,,0,0,0,,{\\i1}Second line{\\i0}
";

struct TempWorkspace {
    root: PathBuf,
    project: PathBuf,
    outside: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-workspace-ops-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let project = root.join("project");
        let outside = root.join("outside");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        let project = fs::canonicalize(&project).unwrap();
        let outside = fs::canonicalize(&outside).unwrap();
        Self {
            root,
            project,
            outside,
        }
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct MultiDocHost {
    docs: Vec<WorkspaceDocument>,
    sessions: HashMap<DocumentId, DocumentSession>,
    active: Option<DocumentId>,
    reference: Option<DocumentId>,
    next_id: u64,
}

impl MultiDocHost {
    fn new() -> Self {
        Self {
            docs: Vec::new(),
            sessions: HashMap::new(),
            active: None,
            reference: None,
            next_id: 1,
        }
    }

    fn add_ass(&mut self, title: &str, path: Option<&Path>, text: &str) -> DocumentId {
        let id = DocumentId(self.next_id);
        self.next_id += 1;
        let loaded = load_ass(text.as_bytes());
        let session = DocumentSession::new(SubtitleDocument::new(loaded.document), false);
        self.docs.push(WorkspaceDocument {
            id,
            title: title.to_owned(),
            path: path.map(|p| p.to_string_lossy().into_owned()),
            plugin_format: None,
        });
        self.sessions.insert(id, session);
        if self.active.is_none() {
            self.active = Some(id);
        }
        id
    }

    fn add_hss(&mut self, title: &str, path: &Path, project: &Path, text: &str) -> DocumentId {
        let id = DocumentId(self.next_id);
        self.next_id += 1;
        let loaded = open_hss_file(text.as_bytes(), path, Some(project));
        let session = DocumentSession::new(SubtitleDocument::new(loaded.document), false);
        self.docs.push(WorkspaceDocument {
            id,
            title: title.to_owned(),
            path: Some(path.to_string_lossy().into_owned()),
            plugin_format: None,
        });
        self.sessions.insert(id, session);
        if self.active.is_none() {
            self.active = Some(id);
        }
        id
    }
}

impl DocumentHost for MultiDocHost {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.docs.clone()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.active
    }

    fn reference(&self) -> Option<DocumentId> {
        self.reference
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.sessions.get_mut(&document)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        self.sessions
            .get_mut(&document)
            .is_some_and(|s| s.set_selection(selection))
    }

    fn committed(&mut self, _document: DocumentId) {}
}

struct MockWorkspace {
    active: Option<DocumentId>,
    open_ids: Vec<DocumentId>,
    opened_files: Vec<PathBuf>,
}

impl WorkspaceHost for MockWorkspace {
    fn activate_document(&mut self, document: DocumentId) -> bool {
        if self.open_ids.contains(&document) {
            self.active = Some(document);
            true
        } else {
            false
        }
    }

    fn open_file(&mut self, path: &Path) -> OpenDocumentOutcome {
        self.opened_files.push(path.to_path_buf());
        OpenDocumentOutcome::Queued {
            path: path.to_string_lossy().into_owned(),
        }
    }
}

struct StaticProjectHost {
    root: PathBuf,
    globs: Vec<String>,
}

impl ProjectHost for StaticProjectHost {
    fn project(&self) -> Option<ProjectState> {
        Some(ProjectState {
            name: "test-show".to_owned(),
            root: self.root.to_string_lossy().into_owned(),
            trusted: true,
        })
    }

    fn project_of(&self, _document: DocumentId) -> Option<ProjectState> {
        self.project()
    }

    fn kept_from_ai(&self, _folder: &Path) -> ProjectList {
        ProjectList::Globs(self.globs.clone())
    }

    fn unreadable_settings(&self, _settings_file: &Path) -> String {
        "unreadable settings".to_owned()
    }
}

struct StaticExcludeSettings {
    patterns: Vec<String>,
}

impl SettingsHost for StaticExcludeSettings {
    fn list(&self) -> Vec<SettingInfo> {
        vec![SettingInfo {
            key: "ai.exclude".to_owned(),
            value: Value::Array(
                self.patterns
                    .iter()
                    .map(|p| Value::String(p.clone()))
                    .collect(),
            ),
            ..SettingInfo::default()
        }]
    }

    fn set(&mut self, _key: &str, _value: &Value) -> Result<(), SettingRefusal> {
        Err(SettingRefusal::Refused)
    }

    fn open(&mut self, _setting: &str, _project: bool) {}
}

struct FakeMedia {
    video_path: PathBuf,
}

impl MediaHost for FakeMedia {
    fn video_open(&self) -> bool {
        true
    }
    fn video_size(&self) -> (u32, u32) {
        (1920, 1080)
    }
    fn video_path(&self) -> Option<String> {
        Some(self.video_path.to_string_lossy().into_owned())
    }
    fn video_fps(&self) -> Option<f64> {
        Some(23.976)
    }
    fn video_frame_count(&self) -> Option<u64> {
        Some(34560)
    }
    fn video_duration_ms(&self) -> Option<i64> {
        Some(1_441_440)
    }
    fn keyframes(&self) -> Option<Vec<i64>> {
        Some(vec![0, 240, 480])
    }
    fn frame_bgra(&mut self, _frame: u64, _with_subtitles: bool) -> Option<VideoFrameData> {
        None
    }
    fn audio_open(&self) -> bool {
        true
    }
    fn audio_info(&self) -> Option<AudioInfo> {
        Some(AudioInfo {
            ready: true,
            duration_ms: 1_441_440,
            sample_rate: 48_000,
            channels: 2,
        })
    }
}

struct StaticFonts {
    folders: Vec<PathBuf>,
}

impl FontHost for StaticFonts {
    fn project_font_folders(&self, _document: Option<DocumentId>) -> Vec<PathBuf> {
        self.folders.clone()
    }
}

struct StaticTranslationFolder(PathBuf);

impl TranslationHost for StaticTranslationFolder {
    fn project_folder(&self, _id: DocumentId, _document: &SubtitleDocument) -> Option<String> {
        Some(self.0.to_string_lossy().into_owned())
    }
}

struct DiskFileHost;

impl FileHost for DiskFileHost {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        let bytes = fs::read(path).ok()?;
        Some(bytes.into_iter().take(at_most).collect())
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        fs::write(path, bytes).is_ok()
    }

    fn app_places(&self) -> hikari_api::AppPlaces {
        hikari_api::AppPlaces::default()
    }
}

#[derive(Default)]
struct RecordingReview {
    staged: HashMap<String, Vec<u8>>,
    edits: Vec<(DocumentId, String, String)>,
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
        caller_id: &str,
        _caller_label: &str,
        name: &str,
        _before: &SubtitleDocument,
        _previous: ContentId,
        _session: &DocumentSession,
    ) {
        self.edits
            .push((document, caller_id.to_owned(), name.to_owned()));
    }
}

fn ai_caller(project: &Path) -> Caller {
    Caller {
        id: "ai:thread-1".to_owned(),
        label: "AI".to_owned(),
        reviewed: true,
        project: project.to_string_lossy().into_owned(),
        ..Caller::default()
    }
}

fn unreviewed_caller() -> Caller {
    Caller {
        id: "direct:test".to_owned(),
        label: "Direct".to_owned(),
        reviewed: false,
        all_documents: true,
        ..Caller::default()
    }
}

#[test]
fn project_status_confines_project_and_reports_tabs_media_and_fonts() {
    let ws = TempWorkspace::new("status");
    let ep1 = ws.project.join("ep01.ass");
    let ep2 = ws.project.join("ep02.ass");
    let secret = ws.outside.join("private.ass");
    let font_dir = ws.project.join("fonts");
    let video = ws.project.join("ep01.mkv");
    fs::create_dir_all(&font_dir).unwrap();
    fs::write(&ep1, SAMPLE_ASS).unwrap();
    fs::write(&ep2, SAMPLE_ASS).unwrap();
    fs::write(&secret, SAMPLE_ASS).unwrap();
    fs::write(&video, b"mkv").unwrap();

    let mut docs = MultiDocHost::new();
    let id1 = docs.add_ass("ep01.ass", Some(&ep1), SAMPLE_ASS);
    let id2 = docs.add_ass("ep02.ass", Some(&ep2), SAMPLE_ASS);
    let _id3 = docs.add_ass("private.ass", Some(&secret), SAMPLE_ASS);

    let project_host = StaticProjectHost {
        root: ws.project.clone(),
        globs: vec![],
    };
    let mut media = FakeMedia { video_path: video };
    let fonts = StaticFonts {
        folders: vec![font_dir, ws.outside.clone()],
    };
    let mut review = RecordingReview::default();

    let mut api = Api::new();
    let caller = ai_caller(&ws.project);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        project: Some(&project_host),
        media: Some(&mut media),
        fonts: Some(&fonts),
        review: Some(&mut review),
        ..ApiHost::default()
    };

    let status = api
        .call(&mut host, &caller, "project.status", &json!({}))
        .expect("project.status succeeds");
    assert_eq!(status["project"]["name"], "test-show");
    assert_eq!(status["activeDocument"], id1.0);
    let tabs = status["tabs"].as_array().unwrap();
    let tab_ids: Vec<u64> = tabs.iter().map(|t| t["id"].as_u64().unwrap()).collect();
    assert_eq!(tab_ids, vec![id1.0, id2.0]);
    assert_eq!(status["media"]["video"]["width"], 1920);
    assert_eq!(status["media"]["keyframesCount"], 3);
    assert_eq!(status["fonts"]["projectFolders"], json!(["fonts"]));

    let ungranted_ai = Caller {
        id: "ai:no-project".to_owned(),
        label: "AI".to_owned(),
        reviewed: true,
        project: String::new(),
        ..Caller::default()
    };
    let confined = api
        .call(&mut host, &ungranted_ai, "project.status", &json!({}))
        .expect("ungranted project.status succeeds");
    assert!(confined["project"].is_null());
}

#[test]
fn a_project_file_that_translation_cannot_read_is_never_replaced() {
    let ws = TempWorkspace::new("translation-write");
    let glossary = ws.project.join("GLOSSARY.md");
    let characters = ws.project.join("CHARACTERS.md");
    let shift_jis = b"# \x97\xb3 -> Dragon\n";
    fs::write(&glossary, shift_jis).unwrap();
    fs::write(&characters, "# Characters\n").unwrap();

    let mut docs = MultiDocHost::new();
    docs.add_ass("ep01.ass", None, SAMPLE_ASS);
    let mut files = DiskFileHost;
    let folder = StaticTranslationFolder(ws.project.clone());
    let mut host = ApiHost {
        documents: Some(&mut docs),
        files: Some(&mut files),
        translation: Some(&folder),
        ..ApiHost::default()
    };
    let mut api = Api::new();
    let caller = unreviewed_caller();
    let mut write = |file: &str| {
        let params = json!({ "file": file, "data": "new" });
        api.call(&mut host, &caller, "translation.project_write", &params)
    };

    let refused = write("GLOSSARY.md").unwrap_err();
    assert_eq!(refused.data["reason"], "not_written");
    assert_eq!(fs::read(&glossary).unwrap(), shift_jis);
    write("CHARACTERS.md").unwrap();
    assert_eq!(fs::read_to_string(&characters).unwrap(), "new");
}

#[test]
fn project_list_files_enforces_confinement_ai_exclude_and_symlink_filtering() {
    let ws = TempWorkspace::new("list");
    fs::create_dir_all(ws.project.join("episodes")).unwrap();
    fs::create_dir_all(ws.project.join(".git")).unwrap();
    fs::create_dir_all(ws.project.join(".hikari")).unwrap();
    fs::create_dir_all(ws.project.join("private")).unwrap();
    fs::write(ws.project.join("episodes/ep01.hss"), "HikariSub Source 1\n").unwrap();
    fs::write(ws.project.join("episodes/ep01.ass"), SAMPLE_ASS).unwrap();
    fs::write(ws.project.join(".git/config"), "[core]\n").unwrap();
    fs::write(ws.project.join(".hikari/credentials.toml"), "token = 'x'\n").unwrap();
    fs::write(ws.project.join(".env"), "API_KEY=secret\n").unwrap();
    fs::write(ws.project.join("private/secret.ass"), SAMPLE_ASS).unwrap();
    fs::write(ws.outside.join("leak.ass"), SAMPLE_ASS).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(ws.outside.join("leak.ass"), ws.project.join("escape.ass"))
            .unwrap();
        std::os::unix::fs::symlink(&ws.outside, ws.project.join("out_dir")).unwrap();
    }

    let project_host = StaticProjectHost {
        root: ws.project.clone(),
        globs: vec!["private/".to_owned()],
    };
    let mut settings = StaticExcludeSettings { patterns: vec![] };
    let mut api = Api::new();
    let caller = ai_caller(&ws.project);
    let mut host = ApiHost {
        project: Some(&project_host),
        settings: Some(&mut settings),
        ..ApiHost::default()
    };

    let listed = api
        .call(&mut host, &caller, "project.list_files", &json!({}))
        .expect("project.list_files succeeds");
    let paths: Vec<&str> = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].as_str().unwrap())
        .collect();
    assert!(paths.contains(&"episodes/ep01.hss"));
    assert!(paths.contains(&"episodes/ep01.ass"));
    for forbidden in [
        ".git",
        ".git/config",
        ".hikari",
        ".hikari/credentials.toml",
        ".env",
        "private",
        "private/secret.ass",
        "escape.ass",
        "out_dir",
    ] {
        assert!(!paths.contains(&forbidden), "leaked {forbidden}: {paths:?}");
    }

    for bad in ["../outside", "/etc", ".git", ".hikari", "out_dir"] {
        let err = api
            .call(
                &mut host,
                &caller,
                "project.list_files",
                &json!({ "path": bad }),
            )
            .unwrap_err();
        assert!(
            matches!(err.code.as_str(), errors::NOT_GRANTED | errors::NOT_FOUND),
            "expected refusal for {bad}, got {err:?}"
        );
    }

    fs::create_dir_all(ws.project.join("more")).unwrap();
    fs::write(ws.project.join("more/ep02.ass"), SAMPLE_ASS).unwrap();
    let capped = api
        .call(
            &mut host,
            &caller,
            "project.list_files",
            &json!({ "limit": 2, "includeDirectories": false }),
        )
        .expect("capped list succeeds");
    assert_eq!(capped["entries"].as_array().unwrap().len(), 2);
    assert_eq!(capped["truncated"], true);
}

#[test]
fn project_open_document_enforces_confinement_symlink_refusal_and_extension_allowlist() {
    let ws = TempWorkspace::new("open");
    let ep1 = ws.project.join("ep01.ass");
    let ep2 = ws.project.join("ep02.hss");
    let env_file = ws.project.join(".env");
    let script_file = ws.project.join("run.sh");
    let excluded_file = ws.project.join("secret.ass");
    let outside_file = ws.outside.join("other.ass");
    fs::write(&ep1, SAMPLE_ASS).unwrap();
    fs::write(&ep2, "HikariSub Source 1\n").unwrap();
    fs::write(&env_file, "SECRET=1\n").unwrap();
    fs::write(&script_file, "#!/bin/sh\n").unwrap();
    fs::write(&excluded_file, SAMPLE_ASS).unwrap();
    fs::write(&outside_file, SAMPLE_ASS).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside_file, ws.project.join("link_out.ass")).unwrap();
        std::os::unix::fs::symlink(&ep2, ws.project.join("link_in.hss")).unwrap();
    }

    let mut docs = MultiDocHost::new();
    let id1 = docs.add_ass("ep01.ass", Some(&ep1), SAMPLE_ASS);
    let mut mock_ws = MockWorkspace {
        active: Some(id1),
        open_ids: vec![id1],
        opened_files: Vec::new(),
    };
    let project_host = StaticProjectHost {
        root: ws.project.clone(),
        globs: vec!["secret.ass".to_owned()],
    };
    let mut api = Api::new();
    let caller = ai_caller(&ws.project);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        workspace: Some(&mut mock_ws),
        project: Some(&project_host),
        ..ApiHost::default()
    };

    let switched = api
        .call(
            &mut host,
            &caller,
            "project.open_document",
            &json!({ "document": id1.0 }),
        )
        .expect("switch to open tab");
    assert_eq!(switched["alreadyOpen"], true);
    assert_eq!(switched["document"], id1.0);

    let queued = api
        .call(
            &mut host,
            &caller,
            "project.open_document",
            &json!({ "path": "ep02.hss" }),
        )
        .expect("open confined subtitle");
    assert_eq!(queued["queued"], true);
    assert_eq!(queued["path"], "ep02.hss");

    for (bad_path, expected_code) in [
        ("../outside/other.ass", errors::NOT_GRANTED),
        ("/etc/passwd", errors::NOT_GRANTED),
        (".env", errors::NOT_GRANTED),
        ("secret.ass", errors::REFUSED),
        ("run.sh", errors::REFUSED),
    ] {
        let err = api
            .call(
                &mut host,
                &caller,
                "project.open_document",
                &json!({ "path": bad_path }),
            )
            .unwrap_err();
        assert_eq!(err.code, expected_code, "path={bad_path} err={err:?}");
    }

    #[cfg(unix)]
    for link in ["link_out.ass", "link_in.hss"] {
        let err = api
            .call(
                &mut host,
                &caller,
                "project.open_document",
                &json!({ "path": link }),
            )
            .unwrap_err();
        assert_eq!(err.code, errors::NOT_GRANTED, "link={link} err={err:?}");
    }
}

#[test]
fn document_resample_dry_run_apply_atomic_undo_and_ai_review() {
    let ws = TempWorkspace::new("resample");
    let ep1 = ws.project.join("ep01.ass");
    fs::write(&ep1, SAMPLE_ASS).unwrap();
    let mut docs = MultiDocHost::new();
    let id = docs.add_ass("ep01.ass", Some(&ep1), SAMPLE_ASS);
    let original_res = script_resolution(docs.session(id).unwrap().document());
    assert_eq!((original_res.width, original_res.height), (1280, 720));
    let original_texts: Vec<Vec<u8>> = docs
        .session(id)
        .unwrap()
        .document()
        .lines()
        .map(|l| l.text.clone())
        .collect();

    let mut review = RecordingReview::default();
    let mut api = Api::new();
    let caller = ai_caller(&ws.project);

    let preview = {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            review: Some(&mut review),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "document.resample",
            &json!({
                "width": 1920,
                "height": 1080,
                "matrix": "TV.709",
                "dryRun": true
            }),
        )
        .expect("dryRun resample succeeds")
    };
    assert_eq!(preview["dryRun"], true);
    assert_eq!(preview["applied"], false);
    assert_eq!(preview["from"]["width"], 1280);
    assert_eq!(preview["to"]["width"], 1920);
    assert!(preview["stylesChanged"].as_u64().unwrap() >= 1);
    assert!(preview["linesChanged"].as_u64().unwrap() >= 2);
    assert_eq!(
        script_resolution(docs.session(id).unwrap().document()).width,
        1280
    );
    assert!(review.edits.is_empty());

    let applied = {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            review: Some(&mut review),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "document.resample",
            &json!({
                "width": 1920,
                "height": 1080,
                "matrix": "TV.709",
                "name": "Upscale to 1080p"
            }),
        )
        .expect("apply resample succeeds")
    };
    assert_eq!(applied["applied"], true);
    assert_eq!(review.edits.len(), 1);
    assert_eq!(review.edits[0].2, "Upscale to 1080p");

    let session = docs.session_mut(id).unwrap();
    let resampled_res = script_resolution(session.document());
    assert_eq!((resampled_res.width, resampled_res.height), (1920, 1080));
    assert_eq!(
        session.document().script_info(b"YCbCr Matrix"),
        Some(&b"TV.709"[..])
    );
    let pos_line = session
        .document()
        .lines()
        .nth(1)
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .unwrap();
    assert!(pos_line.contains("\\pos(960,540)"), "got {pos_line}");

    assert!(session.undo());
    let undone_res = script_resolution(session.document());
    assert_eq!((undone_res.width, undone_res.height), (1280, 720));
    assert_eq!(
        session.document().script_info(b"YCbCr Matrix"),
        Some(&b"TV.601"[..])
    );
    let undone_texts: Vec<Vec<u8>> = session.document().lines().map(|l| l.text.clone()).collect();
    assert_eq!(undone_texts, original_texts);

    let no_matrix = {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            review: Some(&mut review),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "document.resample",
            &json!({
                "width": 1920,
                "height": 1080,
                "resample": false,
                "matrix": "TV.709",
                "dryRun": true
            }),
        )
        .expect("resample=false preview succeeds")
    };
    assert_eq!(no_matrix["to"]["matrix"], "TV.601");

    docs.reference = Some(id);
    let ref_err = {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            review: Some(&mut review),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "document.resample",
            &json!({ "width": 1920, "height": 1080 }),
        )
        .unwrap_err()
    };
    assert_eq!(ref_err.code, errors::PROTECTED);
}

#[test]
fn document_export_roundtrips_formats_filters_overwrite_and_confined_hss_includes() {
    let ws = TempWorkspace::new("export");
    let ep_ass = ws.project.join("ep01.ass");
    fs::write(&ep_ass, SAMPLE_ASS).unwrap();

    let mut docs = MultiDocHost::new();
    let ass_id = docs.add_ass("ep01.ass", Some(&ep_ass), SAMPLE_ASS);
    let mut files = DiskFileHost;
    let project_host = StaticProjectHost {
        root: ws.project.clone(),
        globs: vec!["secret.hss".to_owned()],
    };
    let mut api = Api::new();
    let direct = unreviewed_caller();
    let folder_handle = api.grant_folder(&direct.id, &ws.project.to_string_lossy(), true);

    for (fmt, rel, expected_snippet) in [
        ("ass", "out/ep01.ass", "Dialogue:"),
        ("srt", "out/ep01.srt", "00:00:01,000 --> 00:00:03,000"),
        ("vtt", "out/ep01.vtt", "WEBVTT"),
        ("srv3", "out/ep01.srv3", "<timedtext"),
    ] {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            files: Some(&mut files),
            project: Some(&project_host),
            ..ApiHost::default()
        };
        let res = api
            .call(
                &mut host,
                &direct,
                "document.export",
                &json!({
                    "document": ass_id.0,
                    "format": fmt,
                    "path": rel,
                    "folder": folder_handle,
                    "filters": {
                        "stripComments": true,
                        "stripEmpty": true
                    }
                }),
            )
            .unwrap_or_else(|e| panic!("export {fmt} failed: {e:?}"));
        assert_eq!(res["written"], true);
        let disk_text = fs::read_to_string(ws.project.join(rel)).unwrap();
        assert!(
            disk_text.contains(expected_snippet),
            "format {fmt} missing {expected_snippet}: {disk_text}"
        );
        assert!(
            !disk_text.contains("Translator note"),
            "stripComments missed in {fmt}"
        );
    }

    {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            files: Some(&mut files),
            project: Some(&project_host),
            ..ApiHost::default()
        };
        let plain = api
            .call(
                &mut host,
                &direct,
                "document.export",
                &json!({
                    "document": ass_id.0,
                    "format": "srt",
                    "path": "out/plain.srt",
                    "folder": folder_handle,
                    "filters": { "stripTags": true }
                }),
            )
            .unwrap();
        let losses = plain["losses"].as_array().unwrap();
        assert!(losses.contains(&json!("drawing")), "{plain}");
        let text = fs::read_to_string(ws.project.join("out/plain.srt")).unwrap();
        assert!(text.contains("Hello world"), "{text}");
        assert!(!text.contains("m 0 0"), "{text}");
    }

    {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            files: Some(&mut files),
            project: Some(&project_host),
            ..ApiHost::default()
        };
        let exists_err = api
            .call(
                &mut host,
                &direct,
                "document.export",
                &json!({
                    "document": ass_id.0,
                    "format": "srt",
                    "path": "out/ep01.srt",
                    "folder": folder_handle
                }),
            )
            .unwrap_err();
        assert_eq!(exists_err.code, errors::REFUSED);
        assert_eq!(exists_err.data["reason"], "exists");

        let replaced = api
            .call(
                &mut host,
                &direct,
                "document.export",
                &json!({
                    "document": ass_id.0,
                    "format": "srt",
                    "path": "out/ep01.srt",
                    "folder": folder_handle,
                    "overwrite": true
                }),
            )
            .expect("overwrite: true succeeds");
        assert_eq!(replaced["written"], true);
        assert_eq!(replaced["exists"], true);
    }

    let hss_good = "\
HikariSub Source 1
playres: 1920 1080
include: shared.hss

[style Default]
font: 48 Arial

@k3m5x2qa 1 3
style: Default
> Compiled body

@m7p4r2zb 4 6
style: Default
> Filtered second body
";
    let hss_shared = "\
HikariSub Source 1

[style Default]
font: 48 Arial

@b2b3c4d5 0 1
style: Default
> Included header line
";
    let hss_evil = "\
HikariSub Source 1
playres: 1920 1080
include: secret.hss

[style Default]
font: 48 Arial

@k3m5x2qa 1 3
style: Default
> Should refuse excluded include
";
    let hss_good_path = ws.project.join("ep.hss");
    let hss_evil_path = ws.project.join("evil.hss");
    fs::write(ws.project.join("shared.hss"), hss_shared).unwrap();
    fs::write(ws.project.join("secret.hss"), hss_shared).unwrap();
    fs::write(&hss_good_path, hss_good).unwrap();
    fs::write(&hss_evil_path, hss_evil).unwrap();

    let good_hss_id = docs.add_hss("ep.hss", &hss_good_path, &ws.project, hss_good);
    let evil_hss_id = docs.add_hss("evil.hss", &hss_evil_path, &ws.project, hss_evil);
    let second_hss_line_id = docs
        .session(good_hss_id)
        .unwrap()
        .document()
        .lines()
        .find(|line| line.text == b"Filtered second body")
        .expect("second hss line present")
        .id;

    let mut review = RecordingReview::default();
    let mut ai = ai_caller(&ws.project);
    ai.attached = vec![good_hss_id, evil_hss_id];
    let staged_hss = {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            files: Some(&mut files),
            project: Some(&project_host),
            review: Some(&mut review),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &ai,
            "document.export",
            &json!({
                "document": good_hss_id.0,
                "format": "ass",
                "path": "compiled/ep.ass"
            }),
        )
        .expect("confined HSS export stages cleanly")
    };
    assert_eq!(staged_hss["staged"], true);
    let staged_bytes = review
        .staged(&ws.project.join("compiled/ep.ass").to_string_lossy())
        .expect("compiled ASS staged");
    let staged_str = String::from_utf8(staged_bytes).unwrap();
    assert!(staged_str.contains("Included header line"));
    assert!(staged_str.contains("Compiled body"));
    assert!(staged_str.contains("Filtered second body"));

    {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            files: Some(&mut files),
            project: Some(&project_host),
            review: Some(&mut review),
            ..ApiHost::default()
        };
        let filtered_hss = api
            .call(
                &mut host,
                &ai,
                "document.export",
                &json!({
                    "document": good_hss_id.0,
                    "format": "srt",
                    "path": "compiled/only_second.srt",
                    "filters": {
                        "lineIds": [second_hss_line_id.0]
                    }
                }),
            )
            .expect("filtered HSS export succeeds");
        assert_eq!(filtered_hss["linesWritten"], 1);
    }
    let filtered_bytes = review
        .staged(
            &ws.project
                .join("compiled/only_second.srt")
                .to_string_lossy(),
        )
        .expect("filtered SRT staged");
    let filtered_str = String::from_utf8(filtered_bytes).unwrap();
    assert!(
        filtered_str.contains("Filtered second body"),
        "{filtered_str}"
    );
    assert!(!filtered_str.contains("Compiled body"), "{filtered_str}");
    assert!(
        !filtered_str.contains("Included header line"),
        "{filtered_str}"
    );

    let mut host = ApiHost {
        documents: Some(&mut docs),
        files: Some(&mut files),
        project: Some(&project_host),
        review: Some(&mut review),
        ..ApiHost::default()
    };

    let open_tab_err = api
        .call(
            &mut host,
            &ai,
            "document.export",
            &json!({
                "document": ass_id.0,
                "format": "ass",
                "path": "ep01.ass",
                "overwrite": true
            }),
        )
        .unwrap_err();
    assert_eq!(open_tab_err.code, errors::REFUSED);
    assert_eq!(open_tab_err.data["reason"], "open_document");

    let blocked = api
        .call(
            &mut host,
            &ai,
            "document.export",
            &json!({
                "document": evil_hss_id.0,
                "format": "ass",
                "path": "compiled/evil.ass"
            }),
        )
        .unwrap_err();
    assert_eq!(blocked.code, errors::REFUSED);
    assert_eq!(blocked.data["reason"], "include_refused");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&ws.outside, ws.project.join("escape_out")).unwrap();
        let sym_err = api
            .call(
                &mut host,
                &ai,
                "document.export",
                &json!({
                    "document": ass_id.0,
                    "format": "srt",
                    "path": "escape_out/leak.srt"
                }),
            )
            .unwrap_err();
        assert_eq!(sym_err.code, errors::NOT_GRANTED);
        assert_eq!(sym_err.data["reason"], "symlink");

        let fifo_path = ws.project.join("pipe.srt");
        let fifo_status = std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .expect("mkfifo runs");
        assert!(fifo_status.success());
        let fifo_err = api
            .call(
                &mut host,
                &ai,
                "document.export",
                &json!({
                    "document": ass_id.0,
                    "format": "srt",
                    "path": "pipe.srt",
                    "overwrite": true
                }),
            )
            .unwrap_err();
        assert_eq!(fifo_err.code, errors::REFUSED);
        assert_eq!(fifo_err.data["reason"], "not_regular_file");
    }
}

struct RealGitHost {
    repo: PathBuf,
    git: GitEngine,
    excluded: Vec<String>,
}

impl GitHost for RealGitHost {
    fn work(&mut self, asked: AskedGit) -> Option<Result<Value, VcsFailure>> {
        let excluded = self.excluded.clone();
        let around = WorkAround {
            line: None,
            is_kept_back: &|path: &str| {
                excluded.iter().any(|ex| path == ex || path.starts_with(ex))
            },
            trash: &|path: &Path| fs::remove_file(path),
        };
        Some(asked.work.run(&self.git, &self.repo, around))
    }
}

#[test]
fn vcs_security_boundary_and_semantic_ass_diff_stage_commit() {
    let ws = TempWorkspace::new("vcs");
    let mut git = GitEngine::new();
    git.set_trust(TrustMode::Trusted);
    git.init(&ws.project, "main").unwrap();
    for (k, v) in [
        ("user.name", "Hikari Test"),
        ("user.email", "test@hikari.local"),
        ("commit.gpgSign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git.config_set_local(&ws.project, k, v).unwrap();
    }

    let ep_path = ws.project.join("ep01.ass");
    fs::write(&ep_path, SAMPLE_ASS).unwrap();
    git.stage_files(&ws.project, &["ep01.ass"]).unwrap();
    git.commit(&ws.project, "Initial subtitles", false).unwrap();

    let updated = SAMPLE_ASS.replace("Hello world", "Hello semantic diff");
    fs::write(&ep_path, &updated).unwrap();
    fs::write(ws.project.join(".env"), "TOKEN=secret\n").unwrap();
    fs::write(ws.project.join("notes.txt"), "Episode QC notes\n").unwrap();
    fs::create_dir_all(ws.project.join("private")).unwrap();
    fs::write(ws.project.join("private/secret.ass"), SAMPLE_ASS).unwrap();
    fs::write(ws.outside.join("outside.ass"), SAMPLE_ASS).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(ws.outside.join("x.ass"), ws.project.join("bad_link.ass")).unwrap();

    let mut docs = MultiDocHost::new();
    docs.add_ass(
        "outside.ass",
        Some(&ws.outside.join("outside.ass")),
        SAMPLE_ASS,
    );

    let project_host = StaticProjectHost {
        root: ws.project.clone(),
        globs: vec!["private/".to_owned()],
    };
    let mut git_host = RealGitHost {
        repo: ws.project.clone(),
        git: git.clone(),
        excluded: vec![".env".to_owned(), "private/".to_owned()],
    };
    let mut api = Api::new();
    let ai = ai_caller(&ws.project);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        project: Some(&project_host),
        git: Some(&mut git_host),
        ..ApiHost::default()
    };

    let ungranted_ai = Caller {
        id: "ai:ungranted".to_owned(),
        label: "AI".to_owned(),
        reviewed: true,
        project: String::new(),
        ..Caller::default()
    };
    for (op, params) in [
        ("vcs.status", json!({})),
        (
            "vcs.status",
            json!({ "repository": ws.project.to_string_lossy() }),
        ),
        ("vcs.diff", json!({})),
        ("vcs.stage", json!({ "paths": ["ep01.ass"] })),
        ("vcs.commit", json!({ "message": "Should fail" })),
    ] {
        let err = api.call(&mut host, &ungranted_ai, op, &params).unwrap_err();
        assert_eq!(err.code, errors::NOT_GRANTED, "op={op} params={params}");
    }

    let outside_repo_err = api
        .call(
            &mut host,
            &ai,
            "vcs.status",
            &json!({ "repository": ws.outside.to_string_lossy() }),
        )
        .unwrap_err();
    assert_eq!(outside_repo_err.code, errors::NOT_GRANTED);

    let asked = asked_git(&host, &ai, "vcs.status", &json!({})).expect("asked_git succeeds");
    assert!(
        asked.file.is_none(),
        "outside active doc must not leak into AskedGit::file"
    );

    let status = api
        .call(&mut host, &ai, "vcs.status", &json!({}))
        .expect("vcs.status succeeds");
    assert_eq!(status["branch"], "main");
    assert!(status["commit"].as_str().is_some_and(|c| !c.is_empty()));
    assert_eq!(status["leftOut"], 2);
    let changed_paths: Vec<&str> = status["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert!(changed_paths.contains(&"ep01.ass"));
    assert!(changed_paths.contains(&"notes.txt"));
    assert!(!changed_paths.contains(&".env"));
    assert!(!changed_paths.contains(&"private/secret.ass"));

    let diff = api
        .call(
            &mut host,
            &ai,
            "vcs.diff",
            &json!({ "paths": ["ep01.ass"] }),
        )
        .expect("semantic vcs.diff succeeds");
    let diff_text = diff["text"].as_str().unwrap();
    assert!(diff_text.contains("ep01.ass"), "diff={diff_text}");
    assert!(
        diff_text.contains("Hello semantic diff"),
        "diff={diff_text}"
    );
    assert!(!diff_text.contains("TOKEN=secret"));

    let excluded_dir_diff = api
        .call(&mut host, &ai, "vcs.diff", &json!({ "paths": ["private"] }))
        .unwrap_err();
    assert_eq!(excluded_dir_diff.code, errors::REFUSED);

    #[cfg(unix)]
    {
        let symlink_diff = api
            .call(
                &mut host,
                &ai,
                "vcs.diff",
                &json!({ "paths": ["bad_link.ass"] }),
            )
            .unwrap_err();
        assert_eq!(symlink_diff.code, errors::NOT_GRANTED);
    }

    for bad_stage in [
        json!({ "paths": ["-A"] }),
        json!({ "paths": ["--all"] }),
        json!({ "paths": ["-c"] }),
        json!({ "paths": ["../outside/x.ass"] }),
        json!({ "paths": [".git/config"] }),
        json!({ "paths": [".env"] }),
    ] {
        assert!(
            api.call(&mut host, &ai, "vcs.stage", &bad_stage).is_err(),
            "expected refusal for {bad_stage}"
        );
    }
    #[cfg(unix)]
    assert!(
        api.call(
            &mut host,
            &ai,
            "vcs.stage",
            &json!({ "paths": ["bad_link.ass"] })
        )
        .is_err()
    );

    assert!(
        api.call(
            &mut host,
            &ai,
            "vcs.commit",
            &json!({ "message": "Try amend", "amend": true })
        )
        .is_err()
    );
    for bad_msg in [
        "Escape \x1b[31mred",
        "Bell \x07ring",
        "Carriage\rreturn",
        &"x".repeat(70_000),
    ] {
        let err = api
            .call(&mut host, &ai, "vcs.commit", &json!({ "message": bad_msg }))
            .unwrap_err();
        assert_eq!(err.code, errors::INVALID_PARAMS);
    }
    assert!(
        api.call(
            &mut host,
            &ai,
            "vcs.diff",
            &json!({ "commit": "--exec=sh" })
        )
        .is_err()
    );

    api.call(
        &mut host,
        &ai,
        "vcs.stage",
        &json!({ "paths": ["ep01.ass"] }),
    )
    .expect("confined vcs.stage succeeds");

    let direct_esc = GitWork::Commit {
        message: "Direct \x1b escape".to_owned(),
        amend: false,
        current: None,
        head: None,
        staged: None,
    }
    .run(
        &git,
        &ws.project,
        WorkAround {
            line: None,
            is_kept_back: &|_| false,
            trash: &|p| fs::remove_file(p),
        },
    );
    assert!(
        direct_esc.is_err(),
        "hikari-vcs commit must reject ESC directly"
    );

    let committed = api
        .call(
            &mut host,
            &ai,
            "vcs.commit",
            &json!({ "message": "Update dialogue wording\n\t- second line" }),
        )
        .expect("confined vcs.commit succeeds");
    assert!(committed["commit"].as_str().is_some_and(|c| c.len() >= 7));
}

#[test]
fn document_reload_export_ttml_and_formats_list_include_hss() {
    struct ReloadWorkspace {
        outcome: hikari_api::ReloadDocumentOutcome,
        last_force: Option<bool>,
    }

    impl WorkspaceHost for ReloadWorkspace {
        fn activate_document(&mut self, _document: DocumentId) -> bool {
            true
        }
        fn open_file(&mut self, path: &Path) -> OpenDocumentOutcome {
            OpenDocumentOutcome::Queued {
                path: path.to_string_lossy().into_owned(),
            }
        }
        fn reload_document(
            &mut self,
            _document: DocumentId,
            force: bool,
        ) -> Option<hikari_api::ReloadDocumentOutcome> {
            self.last_force = Some(force);
            Some(self.outcome.clone())
        }
    }

    let ws = TempWorkspace::new("reload-ttml");
    let ass_path = ws.project.join("ep01.ass");
    fs::write(&ass_path, SAMPLE_ASS).unwrap();
    let mut docs = MultiDocHost::new();
    let id = docs.add_ass("ep01.ass", Some(&ass_path), SAMPLE_ASS);
    let project_host = StaticProjectHost {
        root: ws.project.clone(),
        globs: Vec::new(),
    };
    let mut api = Api::new();
    let folder_handle = api.grant_folder("test:direct", &ws.project.to_string_lossy(), true);
    let caller = Caller {
        id: "test:direct".to_owned(),
        label: "Direct".to_owned(),
        all_documents: true,
        project: ws.project.to_string_lossy().into_owned(),
        ..Caller::default()
    };

    let mut reload_ws = ReloadWorkspace {
        outcome: hikari_api::ReloadDocumentOutcome::Reloaded {
            document: id,
            revision: 7,
            lines: 5,
        },
        last_force: None,
    };
    {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            workspace: Some(&mut reload_ws),
            project: Some(&project_host),
            ..ApiHost::default()
        };
        let formats = api
            .call(&mut host, &caller, "formats.list", &json!({}))
            .unwrap();
        let format_ids: Vec<&str> = formats["formats"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_str().unwrap())
            .collect();
        assert!(
            format_ids.contains(&"hss"),
            "formats.list missing hss: {format_ids:?}"
        );
        assert!(format_ids.contains(&"ttml"));

        let dry_ttml = api
            .call(
                &mut host,
                &caller,
                "document.export",
                &json!({
                    "document": id.0,
                    "format": "ttml",
                    "folder": folder_handle,
                    "path": "out/ep01.ttml",
                    "dryRun": true
                }),
            )
            .unwrap();
        assert_eq!(dry_ttml["format"], json!("ttml"));
        assert_eq!(dry_ttml["written"], json!(false));
        assert!(dry_ttml["bytes"].as_u64().unwrap() > 0);
        assert!(!ws.project.join("out/ep01.ttml").exists());

        let reloaded = api
            .call(
                &mut host,
                &caller,
                "document.reload",
                &json!({ "document": id.0 }),
            )
            .unwrap();
        assert_eq!(reloaded["reloaded"], json!(true));
        assert_eq!(reloaded["unchanged"], json!(false));
        assert_eq!(reloaded["revision"], json!(7));
        assert_eq!(reloaded["lines"], json!(5));
    }
    assert_eq!(reload_ws.last_force, Some(false));

    for (outcome, expected_reason) in [
        (hikari_api::ReloadDocumentOutcome::Dirty, "dirty"),
        (
            hikari_api::ReloadDocumentOutcome::PendingReview,
            "pending_review",
        ),
        (hikari_api::ReloadDocumentOutcome::NoFileOnDisk, "no_file"),
    ] {
        reload_ws.outcome = outcome;
        let mut host = ApiHost {
            documents: Some(&mut docs),
            workspace: Some(&mut reload_ws),
            project: Some(&project_host),
            ..ApiHost::default()
        };
        let err = api
            .call(
                &mut host,
                &caller,
                "document.reload",
                &json!({ "document": id.0 }),
            )
            .unwrap_err();
        assert_eq!(err.code, errors::REFUSED);
        assert_eq!(err.data["reason"], json!(expected_reason));
    }
}

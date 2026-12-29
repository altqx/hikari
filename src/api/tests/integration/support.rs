use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_api::{
    AiReviewHost, Api, AppPlaces, Caller, DocumentHost, FileHost, ProjectHost, ProjectList,
    ProjectState, SettingInfo, SettingRefusal, SettingsHost, StagedFile, WorkspaceDocument,
    validate,
};
use hikari_ass::load_ass;
use hikari_document::{ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::LineId;
use serde_json::Value;

const ALPHA: &[u8] = concat!(
    "[Script Info]\n",
    "Title: alpha\n",
    "ScriptType: v4.00+\n",
    "PlayResX: 1920\n",
    "\n",
    "[V4+ Styles]\n",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, ",
    "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, ",
    "MarginR, MarginV, Encoding\n",
    "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
    "Style: Sign,Verdana,32,&H0000FFFF,&H000000FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,3,0,0,8,0,0,40,1\n",
    "\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,Ann,0,0,0,,Hello there\n",
    "Comment: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,note,a sign note\n",
    "Dialogue: 1,0:00:05.00,0:00:06.50,Default,Bob,10,20,30,,General Kenobi\n",
)
.as_bytes();

const BETA: &[u8] = concat!(
    "[Script Info]\n",
    "Title: beta\n",
    "ScriptType: v4.00+\n",
    "\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,other\n",
)
.as_bytes();

pub(crate) const DEFAULT_STYLE: &str = "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1";

pub(crate) struct TempDir {
    pub(crate) path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-api-test-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    pub(crate) fn copy_file(&self, rel: &str, src: &Path) -> PathBuf {
        self.write(rel, fs::read(src).unwrap())
    }

    pub(crate) fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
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

#[derive(Default)]
pub(crate) struct DiskFiles {
    pub(crate) app_places: AppPlaces,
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

pub(crate) struct ExcludeSetting(pub(crate) Value);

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

pub(crate) struct TestProject {
    pub(crate) root: PathBuf,
    pub(crate) kept: ProjectList,
}

impl ProjectHost for TestProject {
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
        self.kept.clone()
    }

    fn unreadable_settings(&self, settings_file: &Path) -> String {
        format!("unreadable: {}", settings_file.display())
    }
}

#[derive(Default)]
pub(crate) struct RecordingReview {
    pub(crate) staged: HashMap<String, Vec<u8>>,
    pub(crate) edits: Vec<(DocumentId, String, String)>,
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

#[derive(Default)]
pub(crate) struct TestDocs {
    pub(crate) docs: Vec<WorkspaceDocument>,
    pub(crate) sessions: HashMap<DocumentId, DocumentSession>,
    pub(crate) active: Option<DocumentId>,
    pub(crate) reference: Option<DocumentId>,
    pub(crate) commits: usize,
    last_id: u64,
}

impl TestDocs {
    pub(crate) fn single(session: DocumentSession) -> Self {
        let mut docs = Self::default();
        docs.add("a.ass", Some(Path::new("/subs/a.ass")), session);
        docs
    }

    pub(crate) fn from_ass(text: impl AsRef<[u8]>) -> Self {
        Self::single(DocumentSession::from_loaded(load_ass(text.as_ref())))
    }

    pub(crate) fn alpha_and_beta() -> Self {
        let mut docs = Self::from_ass(ALPHA);
        docs.target_mut().set_selection(Selection {
            active: Some(LineId(3)),
            selected: BTreeSet::from([LineId(1), LineId(3)]),
            anchor: Some(LineId(3)),
            extent: Some(LineId(3)),
        });
        docs.add_ass("b.ass", None, BETA);
        docs
    }

    pub(crate) fn add(
        &mut self,
        title: &str,
        path: Option<&Path>,
        session: DocumentSession,
    ) -> DocumentId {
        self.last_id += 1;
        let id = DocumentId(self.last_id);
        self.docs.push(WorkspaceDocument {
            id,
            title: title.to_owned(),
            path: path.map(|p| p.to_string_lossy().into_owned()),
            plugin_format: None,
        });
        self.sessions.insert(id, session);
        self.active.get_or_insert(id);
        id
    }

    pub(crate) fn add_ass(
        &mut self,
        title: &str,
        path: Option<&Path>,
        text: impl AsRef<[u8]>,
    ) -> DocumentId {
        let session = DocumentSession::from_loaded(load_ass(text.as_ref()));
        self.add(title, path, session)
    }

    pub(crate) fn remove(&mut self, id: DocumentId) {
        self.docs.retain(|doc| doc.id != id);
        self.sessions.remove(&id);
        if self.active == Some(id) {
            self.active = self.docs.first().map(|doc| doc.id);
        }
    }

    pub(crate) fn target(&self) -> &DocumentSession {
        &self.sessions[&self.active.unwrap()]
    }

    pub(crate) fn target_mut(&mut self) -> &mut DocumentSession {
        self.sessions.get_mut(&self.active.unwrap()).unwrap()
    }
}

impl DocumentHost for TestDocs {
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
        let Some(session) = self.sessions.get_mut(&document) else {
            return false;
        };
        session.set_selection(selection);
        true
    }

    fn committed(&mut self, _document: DocumentId) {
        self.commits += 1;
    }
}

pub(crate) fn ass_script(styles: &[&str], events: &[&str]) -> String {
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

pub(crate) fn ai_caller() -> Caller {
    Caller {
        id: "test.ai".to_owned(),
        label: "Test AI".to_owned(),
        all_documents: true,
        skills: true,
        ..Caller::default()
    }
}

pub(crate) fn plugin_caller() -> Caller {
    Caller {
        id: "plugin:test".to_owned(),
        label: "Test plugin".to_owned(),
        ..Caller::default()
    }
}

pub(crate) fn assert_result_matches_schema(op_name: &str, result: &Value) {
    let registry = Api::registry();
    let spec = registry.find(op_name).expect("operation registered");
    assert_eq!(
        validate(&spec.result, result, registry.defs()),
        None,
        "{op_name} result failed schema validation: {result}"
    );
}

pub(crate) fn assert_subset(expected: &Value, actual: &Value, ctx: &str) {
    match (expected, actual) {
        (Value::Object(exp), Value::Object(act)) => {
            for (k, ev) in exp {
                let Some(av) = act.get(k) else {
                    panic!("{ctx}: missing key {k:?} in {actual}");
                };
                assert_subset(ev, av, &format!("{ctx}.{k}"));
            }
        }
        (Value::Array(exp), Value::Array(act)) => {
            assert_eq!(exp.len(), act.len(), "{ctx}: array length");
            for (i, (ev, av)) in exp.iter().zip(act.iter()).enumerate() {
                assert_subset(ev, av, &format!("{ctx}[{i}]"));
            }
        }
        _ => assert_eq!(expected, actual, "{ctx}"),
    }
}

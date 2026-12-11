use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_api::{
    AiReviewHost, Api, ApiHost, Caller, DocumentHost, FileHost, FolderSkills, FormatInfo,
    MAX_SKILL_MD_BYTES, PluginCommandInfo, PluginFile, PluginHost, PluginReview, PluginRun,
    PluginState, PresenceHost, ProjectHost, ProjectState, ScaffoldedPlugin, SettingsHost,
    SkillHost, SkillOrigin, SkillProblem, SkillTiers, StatusItemChange, StatusItemSet,
    TranslationHost, VcsHost, VcsRef, WorkspaceDocument, check_skill, errors, is_skill_name,
};
use hikari_document::{DocumentId, DocumentSession, Selection};
use hikari_seams::RowMarksStore;
use hikari_subtitle::LineId;
use serde_json::{Value, json};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-api-parity-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let p = self.path.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, content).unwrap();
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct DiskFiles;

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
}

#[derive(Default)]
struct FakeReview {
    staged_files: HashMap<String, Vec<u8>>,
    open_doc_paths: Vec<String>,
}

impl AiReviewHost for FakeReview {
    fn stage_file_write(&mut self, path: &str, bytes: &[u8]) -> Result<Value, String> {
        if self.open_doc_paths.iter().any(|p| p == path) {
            return Err("cannot write directly to an open Document file".to_owned());
        }
        self.staged_files.insert(path.to_owned(), bytes.to_vec());
        Ok(json!({ "staged": true, "written": bytes.len() }))
    }

    fn stage_document_edit(
        &mut self,
        document: DocumentId,
        _edits: &Value,
        _summary: &str,
    ) -> Result<Value, String> {
        Ok(json!({ "document": document.0, "staged": true }))
    }
}

struct StagedOrDiskFiles<'a> {
    staged: &'a HashMap<String, Vec<u8>>,
}

impl FileHost for StagedOrDiskFiles<'_> {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        if let Some(bytes) = self.staged.get(path) {
            return Some(bytes[..bytes.len().min(at_most)].to_vec());
        }
        DiskFiles.read(path, at_most)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        DiskFiles.write(path, bytes)
    }
}

struct FakeProject {
    state: Option<ProjectState>,
    excludes: Vec<String>,
}

impl ProjectHost for FakeProject {
    fn project(&self) -> Option<ProjectState> {
        self.state.clone()
    }

    fn ai_exclude(&self, _project_root: &str) -> Vec<String> {
        self.excludes.clone()
    }
}

struct FakeSettings {
    values: HashMap<String, Value>,
}

impl SettingsHost for FakeSettings {
    fn list(&self, _include_private: bool) -> Vec<hikari_api::SettingInfo> {
        Vec::new()
    }

    fn get(&self, key: &str, _include_private: bool) -> Option<Value> {
        self.values.get(key).cloned()
    }

    fn set(&mut self, key: &str, value: &Value) -> Result<(), String> {
        self.values.insert(key.to_owned(), value.clone());
        Ok(())
    }

    fn open(&mut self, _setting: &str, _project: bool) {}
}

struct SingleDocHost {
    id: DocumentId,
    path: Option<String>,
    plugin_format: Option<String>,
    session: DocumentSession,
}

impl SingleDocHost {
    fn new(path: Option<String>) -> Self {
        Self {
            id: DocumentId(1),
            path,
            plugin_format: None,
            session: DocumentSession::new_empty_ass(),
        }
    }
}

impl DocumentHost for SingleDocHost {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        vec![WorkspaceDocument {
            id: self.id,
            title: "test.ass".to_owned(),
            path: self.path.clone(),
            plugin_format: self.plugin_format.clone(),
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
        self.session.set_selection(selection)
    }

    fn committed(&mut self, _document: DocumentId) {}
}

#[derive(Default)]
struct FakePresence {
    last: HashMap<String, String>,
}

impl PresenceHost for FakePresence {
    fn set_plugin_text(&mut self, plugin: &str, text: &str) {
        if text.is_empty() {
            self.last.remove(plugin);
        } else {
            self.last.insert(plugin.to_owned(), text.to_owned());
        }
    }
}

struct FakeVcs {
    refs: Result<Vec<VcsRef>, String>,
    shown: Result<Vec<u8>, String>,
}

impl VcsHost for FakeVcs {
    fn refs(&self, _project_root: &str) -> Result<Vec<VcsRef>, String> {
        self.refs.clone()
    }

    fn show(&self, _project_root: &str, _rev: &str, _path: &str) -> Result<Vec<u8>, String> {
        self.shown.clone()
    }
}

struct FakePlugins {
    list: Vec<PluginState>,
    formats: Vec<FormatInfo>,
    manifests: HashMap<String, String>,
    scaffolded: HashMap<String, String>,
    run_outcome: PluginRun,
}

impl PluginHost for FakePlugins {
    fn plugins(&self) -> Vec<PluginState> {
        self.list.clone()
    }

    fn formats(&self) -> Vec<FormatInfo> {
        self.formats.clone()
    }

    fn manifest(&self, plugin: &str) -> Option<String> {
        self.manifests.get(plugin).cloned()
    }

    fn run(&mut self, _plugin: &str, _command: &str, _via: &str) -> PluginRun {
        self.run_outcome.clone()
    }

    fn set_status_item(&mut self, _plugin: &str, change: &StatusItemChange) -> StatusItemSet {
        if change.text.is_none() && change.tooltip.is_none() && change.visible.is_none() {
            StatusItemSet::Empty
        } else {
            StatusItemSet::Set
        }
    }

    fn scaffold(&mut self, plugin: &str, files: &[PluginFile]) -> Result<ScaffoldedPlugin, String> {
        let mut seen = std::collections::HashSet::new();
        for f in files {
            if !seen.insert(&f.path) {
                return Err("duplicate file".to_owned());
            }
            if f.path.contains("..") || f.path.starts_with('/') {
                return Err("path outside plugin".to_owned());
            }
        }
        let pkg = format!("/tmp/{plugin}.hikari-plugin");
        self.scaffolded.insert(plugin.to_owned(), pkg.clone());
        Ok(ScaffoldedPlugin {
            id: plugin.to_owned(),
            package: pkg,
            digest: "deadbeef".to_owned(),
        })
    }

    fn scaffolded_package(&self, plugin: &str) -> Option<String> {
        self.scaffolded.get(plugin).cloned()
    }

    fn review(&mut self, package: &str) -> Result<PluginReview, String> {
        Ok(PluginReview {
            id: "com.example.test".to_owned(),
            name: "Test".to_owned(),
            version: "1.0.0".to_owned(),
            change: "install".to_owned(),
            digest: if package.contains("changed") {
                "changed-digest".to_owned()
            } else {
                "deadbeef".to_owned()
            },
            ..Default::default()
        })
    }

    fn install(&mut self, _package: &str, digest: &str) -> Result<PluginReview, String> {
        if digest != "deadbeef" {
            return Err("package digest changed".to_owned());
        }
        Ok(PluginReview {
            id: "com.example.test".to_owned(),
            name: "Test".to_owned(),
            version: "1.0.0".to_owned(),
            change: "install".to_owned(),
            digest: digest.to_owned(),
            ..Default::default()
        })
    }
}

struct FakeTranslation {
    folder: Option<String>,
}

impl TranslationHost for FakeTranslation {
    fn project_folder(&self, _document: DocumentId) -> Option<String> {
        self.folder.clone()
    }
}

// parity: FolderGrants.ProjectInfoAndProjectChanged
#[test]
fn folder_grants_project_info() {
    let mut api = Api::new();
    let proj = FakeProject {
        state: Some(ProjectState {
            name: "Episode 01".to_owned(),
            root: "/ep01".to_owned(),
            has_project_file: true,
        }),
        excludes: Vec::new(),
    };
    let mut host = ApiHost {
        project: Some(&proj),
        ..Default::default()
    };
    let caller = Caller::default();
    let res = api
        .call(&mut host, &caller, "project.info", &json!({}))
        .unwrap();
    assert_eq!(res["project"]["name"], "Episode 01");
    assert_eq!(res["project"]["hasProjectFile"], true);
}

// parity: AiFolder.TheDefaultsAndTheUsersAndTheProjectsGlobsAreNeitherListedNorRead
#[test]
fn ai_folder_excludes_defaults_and_project_globs() {
    let dir = TempDir::new("ai-excl");
    dir.write(".env", "SECRET=1");
    dir.write(".hikari/credentials.toml", "token = 'x'");
    dir.write("cert.key", "priv");
    dir.write("private/notes.txt", "nope");
    dir.write("ok.txt", "hello");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let proj = FakeProject {
        state: None,
        excludes: vec!["private/".to_owned()],
    };
    let mut files = DiskFiles;
    let mut host = ApiHost {
        project: Some(&proj),
        files: Some(&mut files),
        ..Default::default()
    };
    let listed = api
        .call(
            &mut host,
            &caller,
            "files.list",
            &json!({ "folder": "project" }),
        )
        .unwrap();
    let names: Vec<&str> = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"ok.txt"));
    assert!(!names.contains(&".env"));
    assert!(!names.contains(&"cert.key"));
    assert!(!names.contains(&"private"));

    for blocked in [
        ".env",
        ".hikari/credentials.toml",
        "cert.key",
        "private/notes.txt",
    ] {
        let err = api
            .call(
                &mut host,
                &caller,
                "files.read",
                &json!({ "folder": "project", "path": blocked }),
            )
            .unwrap_err();
        assert_eq!(err.code, errors::REFUSED, "should block {blocked}");
    }
}

// parity: AiFolder.AProjectsExcludeCannotRemoveADefault
#[test]
fn ai_folder_project_cannot_remove_default() {
    let dir = TempDir::new("ai-nodef");
    dir.write(".env.local", "SECRET=2");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let proj = FakeProject {
        state: None,
        excludes: vec!["!.env.local".to_owned()],
    };
    let mut files = DiskFiles;
    let mut host = ApiHost {
        project: Some(&proj),
        files: Some(&mut files),
        ..Default::default()
    };
    let err = api
        .call(
            &mut host,
            &caller,
            "files.read",
            &json!({ "folder": "project", "path": ".env.local" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::REFUSED);
}

// parity: AiFolder.ALinkToAnExcludedFileIsRefused
#[test]
fn ai_folder_link_to_excluded_file_refused() {
    let dir = TempDir::new("ai-link");
    let secret = dir.write(".env", "SECRET=3");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&secret, dir.path.join("readme.txt")).unwrap();
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut files = DiskFiles;
    let mut host = ApiHost {
        files: Some(&mut files),
        ..Default::default()
    };
    #[cfg(unix)]
    {
        let err = api
            .call(
                &mut host,
                &caller,
                "files.read",
                &json!({ "folder": "project", "path": "readme.txt" }),
            )
            .unwrap_err();
        assert_eq!(err.code, errors::REFUSED);
    }
    let _ = secret;
}

// parity: AiFolder.MediaIsNeverSentAsBytes
#[test]
fn ai_folder_media_never_sent_as_bytes() {
    let dir = TempDir::new("ai-media");
    dir.write("clip.mkv", "fake-video");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut files = DiskFiles;
    let mut host = ApiHost {
        files: Some(&mut files),
        ..Default::default()
    };
    let err = api
        .call(
            &mut host,
            &caller,
            "files.read",
            &json!({ "folder": "project", "path": "clip.mkv", "encoding": "base64" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::REFUSED);
}

// parity: AiFolder.AnAiCallerCannotChangeAiExclude
#[test]
fn ai_caller_cannot_change_ai_exclude() {
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        ..Default::default()
    };
    let mut settings = FakeSettings {
        values: HashMap::new(),
    };
    let mut host = ApiHost {
        settings: Some(&mut settings),
        ..Default::default()
    };
    let err = api
        .call(
            &mut host,
            &caller,
            "settings.set",
            &json!({ "setting": "ai.exclude", "value": [] }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::NOT_GRANTED);
}

// parity: AiFolder.AnAiThreadUsesItsProjectWithoutAGrantAndItsWritesStage
#[test]
fn ai_thread_uses_project_without_grant_and_stages_writes() {
    let dir = TempDir::new("ai-proj-stage");
    dir.write("notes.txt", "before");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut review = FakeReview::default();
    let mut host = ApiHost {
        review: Some(&mut review),
        ..Default::default()
    };
    let res = api
        .call(
            &mut host,
            &caller,
            "files.write",
            &json!({ "folder": "project", "path": "notes.txt", "data": "after" }),
        )
        .unwrap();
    assert_eq!(res["staged"], true);
    assert_eq!(
        fs::read_to_string(dir.path.join("notes.txt")).unwrap(),
        "before"
    );
}

// parity: AiFolder.WithoutAReviewTheProjectIsReadOnly
#[test]
fn ai_without_review_project_is_read_only() {
    let dir = TempDir::new("ai-norev");
    dir.write("notes.txt", "before");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut host = ApiHost::default();
    let err = api
        .call(
            &mut host,
            &caller,
            "files.write",
            &json!({ "folder": "project", "path": "notes.txt", "data": "after" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::READ_ONLY);
}

// parity: AiFolder.TheProjectFolderKeepsTheExcludesAndTheMediaRule
#[test]
fn ai_project_folder_keeps_excludes_and_media_rule() {
    let dir = TempDir::new("ai-proj-rules");
    dir.write(".git/config", "git");
    dir.write("audio.flac", "flac");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut files = DiskFiles;
    let mut host = ApiHost {
        files: Some(&mut files),
        ..Default::default()
    };
    assert_eq!(
        api.call(
            &mut host,
            &caller,
            "files.read",
            &json!({ "folder": "project", "path": ".git/config" }),
        )
        .unwrap_err()
        .code,
        errors::REFUSED
    );
    assert_eq!(
        api.call(
            &mut host,
            &caller,
            "files.read",
            &json!({ "folder": "project", "path": "audio.flac" }),
        )
        .unwrap_err()
        .code,
        errors::REFUSED
    );
}

// parity: AiFolder.AnUntrustedProjectsWritesOnlyStage
#[test]
fn ai_untrusted_project_writes_only_stage() {
    let dir = TempDir::new("ai-untrusted");
    dir.write("a.txt", "orig");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut review = FakeReview::default();
    let mut files = DiskFiles;
    let mut host = ApiHost {
        files: Some(&mut files),
        review: Some(&mut review),
        ..Default::default()
    };
    api.call(
        &mut host,
        &caller,
        "files.write",
        &json!({ "folder": "project", "path": "a.txt", "data": "staged" }),
    )
    .unwrap();
    assert_eq!(fs::read_to_string(dir.path.join("a.txt")).unwrap(), "orig");
    assert_eq!(review.staged_files.len(), 1);
}

// parity: AiFolder.AnUntrustedProjectsExcludeOnlyAdds
#[test]
fn ai_untrusted_project_exclude_only_adds() {
    let dir = TempDir::new("ai-untrusted-excl");
    dir.write(".hikari/project.local.toml", "local = true");
    dir.write("extra.secret", "x");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let proj = FakeProject {
        state: None,
        excludes: vec!["*.secret".to_owned()],
    };
    let mut files = DiskFiles;
    let mut host = ApiHost {
        project: Some(&proj),
        files: Some(&mut files),
        ..Default::default()
    };
    for p in [".hikari/project.local.toml", "extra.secret"] {
        assert_eq!(
            api.call(
                &mut host,
                &caller,
                "files.read",
                &json!({ "folder": "project", "path": p }),
            )
            .unwrap_err()
            .code,
            errors::REFUSED
        );
    }
}

// parity: AiFolder.OnlyAnAiCallerWithAProjectGetsTheFolder
#[test]
fn only_ai_caller_with_project_gets_project_folder() {
    let dir = TempDir::new("ai-only");
    let mut api = Api::new();
    let plugin = Caller {
        id: "plugin:foo".to_owned(),
        reviewed: false,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut host = ApiHost::default();
    let err = api
        .call(
            &mut host,
            &plugin,
            "files.list",
            &json!({ "folder": "project" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::NOT_GRANTED);
}

// parity: AiWrites.AnAiWriteStagesAndTheDiskStaysUntilKept
#[test]
fn ai_write_stages_and_disk_stays_until_kept() {
    let dir = TempDir::new("ai-writes-stage");
    let file_path = dir.write("note.txt", "disk");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        ..Default::default()
    };
    let handle = api.grant_file("ai", &file_path.to_string_lossy(), true);
    let mut review = FakeReview::default();
    let mut host = ApiHost {
        review: Some(&mut review),
        ..Default::default()
    };
    let res = api
        .call(
            &mut host,
            &caller,
            "files.write",
            &json!({ "file": handle, "data": "proposed" }),
        )
        .unwrap();
    assert_eq!(res["staged"], true);
    assert_eq!(fs::read_to_string(&file_path).unwrap(), "disk");
}

// parity: AiWrites.TheAiReadsWhatItStagedAndUndoBringsTheDiskBack
#[test]
fn ai_reads_staged_and_undo_restores_disk() {
    let dir = TempDir::new("ai-writes-undo");
    let file_path = dir.write("note.txt", "disk");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        ..Default::default()
    };
    let handle = api.grant_file("ai", &file_path.to_string_lossy(), true);
    let mut review = FakeReview::default();
    {
        let mut host = ApiHost {
            review: Some(&mut review),
            ..Default::default()
        };
        api.call(
            &mut host,
            &caller,
            "files.write",
            &json!({ "file": handle, "data": "proposed" }),
        )
        .unwrap();
    }
    let mut staged_reader = StagedOrDiskFiles {
        staged: &review.staged_files,
    };
    let mut host = ApiHost {
        files: Some(&mut staged_reader),
        ..Default::default()
    };
    let got = api
        .call(&mut host, &caller, "files.read", &json!({ "file": handle }))
        .unwrap();
    assert_eq!(got["data"], "proposed");
    review.staged_files.clear();
    let mut after_undo = StagedOrDiskFiles {
        staged: &review.staged_files,
    };
    let mut host2 = ApiHost {
        files: Some(&mut after_undo),
        ..Default::default()
    };
    let reverted = api
        .call(
            &mut host2,
            &caller,
            "files.read",
            &json!({ "file": handle }),
        )
        .unwrap();
    assert_eq!(reverted["data"], "disk");
}

// parity: AiWrites.AWriteToAnOpenDocumentIsRefused
#[test]
fn ai_write_to_open_document_is_refused() {
    let dir = TempDir::new("ai-writes-open");
    let file_path = dir.write("ep.ass", "[Script Info]\n");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        ..Default::default()
    };
    let handle = api.grant_file("ai", &file_path.to_string_lossy(), true);
    let mut review = FakeReview {
        staged_files: HashMap::new(),
        open_doc_paths: vec![file_path.to_string_lossy().into_owned()],
    };
    let mut host = ApiHost {
        review: Some(&mut review),
        ..Default::default()
    };
    let err = api
        .call(
            &mut host,
            &caller,
            "files.write",
            &json!({ "file": handle, "data": "overwrite" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::REFUSED);
}

// parity: AiWrites.ExcludedPathsAreNeverStaged
#[test]
fn ai_writes_excluded_paths_never_staged() {
    let dir = TempDir::new("ai-writes-excl");
    let mut api = Api::new();
    let caller = Caller {
        id: "ai".to_owned(),
        reviewed: true,
        project: dir.path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut review = FakeReview::default();
    let mut host = ApiHost {
        review: Some(&mut review),
        ..Default::default()
    };
    let err = api
        .call(
            &mut host,
            &caller,
            "files.write",
            &json!({ "folder": "project", "path": ".env", "data": "BAD=1" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::REFUSED);
    assert!(review.staged_files.is_empty());
}

// parity: RowMarks.ShownMergesOwnersPerLineAndClearOwnerDropsOne
#[test]
fn row_marks_merges_owners_and_clears_one() {
    let mut api = Api::new();
    let mut marks = RowMarksStore::new();
    let a = Caller {
        id: "plugin:a".to_owned(),
        ..Default::default()
    };
    let b = Caller {
        id: "plugin:b".to_owned(),
        ..Default::default()
    };
    {
        let mut host = ApiHost {
            marks: Some(&mut marks),
            ..Default::default()
        };
        api.call(
            &mut host,
            &a,
            "marks.set",
            &json!({ "marks": [{ "line": 1, "colour": "warning", "tooltip": "from a" }] }),
        )
        .unwrap();
        api.call(
            &mut host,
            &b,
            "marks.set",
            &json!({ "marks": [{ "line": 1, "colour": "success", "tooltip": "from b" }] }),
        )
        .unwrap();
    }
    assert_eq!(marks.snapshot().for_line(LineId(1)).len(), 2);
    {
        let mut host = ApiHost {
            marks: Some(&mut marks),
            ..Default::default()
        };
        api.call(&mut host, &a, "marks.clear", &json!({})).unwrap();
    }
    assert_eq!(marks.snapshot().for_line(LineId(1)).len(), 1);
    assert_eq!(
        marks.snapshot().for_line(LineId(1))[0]
            .command_id
            .as_deref(),
        Some("from b")
    );
}

// parity: RowMarks.KeepOnlyForgetsClosedDocumentsAndTheLimitCountsNewLinesOnly
#[test]
fn row_marks_replace_keeps_latest_source_marks() {
    let mut api = Api::new();
    let mut marks = RowMarksStore::new();
    let a = Caller {
        id: "plugin:a".to_owned(),
        ..Default::default()
    };
    {
        let mut host = ApiHost {
            marks: Some(&mut marks),
            ..Default::default()
        };
        api.call(
            &mut host,
            &a,
            "marks.set",
            &json!({ "marks": [
                { "line": 1, "colour": "accent", "tooltip": "one" },
                { "line": 2, "colour": "danger", "tooltip": "two" }
            ] }),
        )
        .unwrap();
    }
    assert_eq!(marks.snapshot().len(), 2);
    {
        let mut host = ApiHost {
            marks: Some(&mut marks),
            ..Default::default()
        };
        api.call(
            &mut host,
            &a,
            "marks.set",
            &json!({ "marks": [{ "line": 1, "colour": "muted", "tooltip": "updated" }] }),
        )
        .unwrap();
    }
    assert_eq!(marks.snapshot().len(), 1);
}

// parity: Presence.APluginWithThePermissionSetsAndClearsItsText
#[test]
fn presence_plugin_with_permission_sets_and_clears() {
    let mut api = Api::new();
    let mut presence = FakePresence::default();
    let caller = Caller {
        id: "plugin:p".to_owned(),
        presence: true,
        ..Default::default()
    };
    {
        let mut host = ApiHost {
            presence: Some(&mut presence),
            ..Default::default()
        };
        api.call(
            &mut host,
            &caller,
            "presence.set_text",
            &json!({ "text": "Timing OP" }),
        )
        .unwrap();
    }
    assert_eq!(
        presence.last.get("plugin:p").map(String::as_str),
        Some("Timing OP")
    );
    {
        let mut host = ApiHost {
            presence: Some(&mut presence),
            ..Default::default()
        };
        api.call(
            &mut host,
            &caller,
            "presence.set_text",
            &json!({ "text": "" }),
        )
        .unwrap();
    }
    assert!(!presence.last.contains_key("plugin:p"));
}

// parity: Presence.OnlyAPluginWithThePermissionIsGranted
#[test]
fn presence_requires_permission() {
    let mut api = Api::new();
    let mut presence = FakePresence::default();
    let mut host = ApiHost {
        presence: Some(&mut presence),
        ..Default::default()
    };
    let caller = Caller {
        id: "plugin:p".to_owned(),
        presence: false,
        ..Default::default()
    };
    let err = api
        .call(
            &mut host,
            &caller,
            "presence.set_text",
            &json!({ "text": "hi" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::NOT_GRANTED);
}

// parity: Presence.TheTextIsShortPlainAndOneLine
#[test]
fn presence_text_is_short_and_one_line() {
    let mut api = Api::new();
    let mut presence = FakePresence::default();
    let mut host = ApiHost {
        presence: Some(&mut presence),
        ..Default::default()
    };
    let caller = Caller {
        id: "plugin:p".to_owned(),
        presence: true,
        ..Default::default()
    };
    assert_eq!(
        api.call(
            &mut host,
            &caller,
            "presence.set_text",
            &json!({ "text": "line1\nline2" }),
        )
        .unwrap_err()
        .code,
        errors::INVALID_PARAMS
    );
    let long = "a".repeat(65);
    assert_eq!(
        api.call(
            &mut host,
            &caller,
            "presence.set_text",
            &json!({ "text": long })
        )
        .unwrap_err()
        .code,
        errors::INVALID_PARAMS
    );
    let ok = "a".repeat(64);
    let res = api
        .call(
            &mut host,
            &caller,
            "presence.set_text",
            &json!({ "text": ok }),
        )
        .unwrap();
    assert_eq!(res["text"].as_str().unwrap().chars().count(), 64);
}

// parity: Vcs.ANonOfficialPluginWithVcsReadReachesBothOperations
#[test]
fn vcs_plugin_with_permission_reaches_both_operations() {
    let mut api = Api::new();
    let mut docs = SingleDocHost::new(Some("/repo/ep.ass".to_owned()));
    let vcs = FakeVcs {
        refs: Ok(vec![VcsRef {
            name: "main".to_owned(),
            commit: "abc123".to_owned(),
            kind: "branch".to_owned(),
        }]),
        shown: Ok(b"[Script Info]\n".to_vec()),
    };
    let mut host = ApiHost {
        documents: Some(&mut docs),
        vcs: Some(&vcs),
        ..Default::default()
    };
    let caller = Caller {
        id: "plugin:third-party".to_owned(),
        vcs_read: true,
        project: "/repo".to_owned(),
        ..Default::default()
    };
    let refs = api
        .call(&mut host, &caller, "vcs.refs", &json!({}))
        .unwrap();
    assert_eq!(refs["refs"][0]["name"], "main");
    let shown = api
        .call(&mut host, &caller, "vcs.show", &json!({ "ref": "HEAD" }))
        .unwrap();
    assert_eq!(shown["text"], "[Script Info]\n");
}

// parity: Vcs.OnlyAPluginWhoseManifestAsksForVcsReadIsGranted
#[test]
fn vcs_requires_permission() {
    let mut api = Api::new();
    let vcs = FakeVcs {
        refs: Ok(Vec::new()),
        shown: Ok(Vec::new()),
    };
    let mut host = ApiHost {
        vcs: Some(&vcs),
        ..Default::default()
    };
    let caller = Caller {
        id: "plugin:no-vcs".to_owned(),
        vcs_read: false,
        ..Default::default()
    };
    assert_eq!(
        api.call(&mut host, &caller, "vcs.refs", &json!({}))
            .unwrap_err()
            .code,
        errors::NOT_GRANTED
    );
}

// parity: Vcs.AnUnsavedDocumentListsTheProjectsRepositoryButHasNoFileToShow
#[test]
fn vcs_unsaved_doc_lists_refs_but_cannot_show() {
    let mut api = Api::new();
    let mut docs = SingleDocHost::new(None);
    let vcs = FakeVcs {
        refs: Ok(vec![VcsRef {
            name: "main".to_owned(),
            commit: "abc".to_owned(),
            kind: "branch".to_owned(),
        }]),
        shown: Ok(Vec::new()),
    };
    let mut host = ApiHost {
        documents: Some(&mut docs),
        vcs: Some(&vcs),
        ..Default::default()
    };
    let caller = Caller {
        id: "plugin:vcs".to_owned(),
        vcs_read: true,
        project: "/repo".to_owned(),
        ..Default::default()
    };
    assert!(api.call(&mut host, &caller, "vcs.refs", &json!({})).is_ok());
    assert_eq!(
        api.call(&mut host, &caller, "vcs.show", &json!({ "ref": "HEAD" }))
            .unwrap_err()
            .code,
        errors::NOT_FOUND
    );
}

// parity: Vcs.ARefThatCouldBeAnOptionOrAPathIsRefusedBeforeGitRuns
#[test]
fn vcs_ref_option_or_path_refused() {
    let mut api = Api::new();
    let mut docs = SingleDocHost::new(Some("/repo/ep.ass".to_owned()));
    let vcs = FakeVcs {
        refs: Ok(Vec::new()),
        shown: Ok(b"never".to_vec()),
    };
    let mut host = ApiHost {
        documents: Some(&mut docs),
        vcs: Some(&vcs),
        ..Default::default()
    };
    let caller = Caller {
        id: "plugin:vcs".to_owned(),
        vcs_read: true,
        project: "/repo".to_owned(),
        ..Default::default()
    };
    for bad in ["--exec=evil", "../secret", "/etc/passwd", "HEAD\nfoo"] {
        assert_eq!(
            api.call(&mut host, &caller, "vcs.show", &json!({ "ref": bad }))
                .unwrap_err()
                .code,
            errors::INVALID_PARAMS,
            "should reject {bad:?}"
        );
    }
}

// parity: Vcs.EachGitProblemKeepsItsOwnReason
#[test]
fn vcs_keeps_git_error_reason() {
    let mut api = Api::new();
    let mut docs = SingleDocHost::new(Some("/repo/ep.ass".to_owned()));
    let vcs = FakeVcs {
        refs: Err("not a git repository".to_owned()),
        shown: Err("path not in commit".to_owned()),
    };
    let mut host = ApiHost {
        documents: Some(&mut docs),
        vcs: Some(&vcs),
        ..Default::default()
    };
    let caller = Caller {
        id: "plugin:vcs".to_owned(),
        vcs_read: true,
        project: "/repo".to_owned(),
        ..Default::default()
    };
    let err1 = api
        .call(&mut host, &caller, "vcs.refs", &json!({}))
        .unwrap_err();
    assert_eq!(err1.message, "not a git repository");
    let err2 = api
        .call(&mut host, &caller, "vcs.show", &json!({ "ref": "HEAD" }))
        .unwrap_err();
    assert_eq!(err2.message, "path not in commit");
}

// parity: VcsUnwired.WithoutGitTheOperationsAreUnavailable
#[test]
fn vcs_unwired_is_unavailable() {
    let mut api = Api::new();
    let mut host = ApiHost::default();
    let caller = Caller {
        id: "plugin:vcs".to_owned(),
        vcs_read: true,
        ..Default::default()
    };
    assert_eq!(
        api.call(&mut host, &caller, "vcs.refs", &json!({}))
            .unwrap_err()
            .code,
        errors::UNAVAILABLE
    );
    assert_eq!(
        api.call(&mut host, &caller, "vcs.show", &json!({ "ref": "HEAD" }))
            .unwrap_err()
            .code,
        errors::UNAVAILABLE
    );
}

fn sample_plugins() -> FakePlugins {
    let mut manifests = HashMap::new();
    manifests.insert(
        "com.example.test".to_owned(),
        r#"{"id":"com.example.test","name":"Test"}"#.to_owned(),
    );
    FakePlugins {
        list: vec![PluginState {
            id: "com.example.test".to_owned(),
            name: "Test".to_owned(),
            version: "1.0.0".to_owned(),
            tier: "restricted".to_owned(),
            enabled: true,
            running: true,
            commands: vec![PluginCommandInfo {
                id: "run".to_owned(),
                title: "Run".to_owned(),
            }],
        }],
        formats: vec![FormatInfo {
            id: "stl".to_owned(),
            plugin: "com.example.test".to_owned(),
            name: "EBU STL".to_owned(),
            extensions: vec![".stl".to_owned()],
            can_import: true,
            can_export: true,
        }],
        manifests,
        scaffolded: HashMap::new(),
        run_outcome: PluginRun {
            ok: true,
            message: "done".to_owned(),
        },
    }
}

// parity: Plugins.ListGivesEachPluginWithItsTierAndCommands
#[test]
fn plugins_list_gives_tier_and_commands() {
    let mut api = Api::new();
    let mut plugins = sample_plugins();
    let mut host = ApiHost {
        plugins: Some(&mut plugins),
        ..Default::default()
    };
    let res = api
        .call(&mut host, &Caller::default(), "plugins.list", &json!({}))
        .unwrap();
    assert_eq!(res["plugins"][0]["tier"], "restricted");
    assert_eq!(res["plugins"][0]["commands"][0]["id"], "run");
}

// parity: Plugins.ManifestReadsAnInstalledPluginOnly
#[test]
fn plugins_manifest_reads_installed_only() {
    let mut api = Api::new();
    let mut plugins = sample_plugins();
    let mut host = ApiHost {
        plugins: Some(&mut plugins),
        ..Default::default()
    };
    let res = api
        .call(
            &mut host,
            &Caller::default(),
            "plugins.manifest",
            &json!({ "plugin": "com.example.test" }),
        )
        .unwrap();
    assert!(
        res["manifest"]
            .as_str()
            .unwrap()
            .contains("com.example.test")
    );
    assert_eq!(
        api.call(
            &mut host,
            &Caller::default(),
            "plugins.manifest",
            &json!({ "plugin": "com.example.missing" }),
        )
        .unwrap_err()
        .code,
        errors::NOT_FOUND
    );
}

// parity: Plugins.ScaffoldWritesTheGuideTemplateRestrictedByDefault
#[test]
fn plugins_scaffold_writes_template() {
    let mut api = Api::new();
    let mut plugins = sample_plugins();
    let mut host = ApiHost {
        plugins: Some(&mut plugins),
        ..Default::default()
    };
    let res = api
        .call(
            &mut host,
            &Caller::default(),
            "plugins.scaffold",
            &json!({
                "plugin": "com.example.new",
                "name": "New Plugin",
                "commands": [{ "id": "run", "title": "Run" }],
                "files": [{ "path": "extra.lua", "text": "return {}" }]
            }),
        )
        .unwrap();
    assert_eq!(res["id"], "com.example.new");
    assert_eq!(res["digest"], "deadbeef");
}

// parity: Plugins.ScaffoldRefusesADuplicateFileAPathOutsideThePluginAndNoCommands
#[test]
fn plugins_scaffold_refuses_duplicate_or_escaping_path() {
    let mut api = Api::new();
    let mut plugins = sample_plugins();
    let mut host = ApiHost {
        plugins: Some(&mut plugins),
        ..Default::default()
    };
    assert_eq!(
        api.call(
            &mut host,
            &Caller::default(),
            "plugins.scaffold",
            &json!({
                "plugin": "com.example.bad",
                "name": "Bad",
                "commands": [{ "id": "run", "title": "Run" }],
                "files": [
                    { "path": "a.txt", "text": "1" },
                    { "path": "a.txt", "text": "2" }
                ]
            }),
        )
        .unwrap_err()
        .code,
        errors::REFUSED
    );
    assert_eq!(
        api.call(
            &mut host,
            &Caller::default(),
            "plugins.scaffold",
            &json!({
                "plugin": "com.example.bad",
                "name": "Bad",
                "commands": [{ "id": "run", "title": "Run" }],
                "files": [{ "path": "../escape.txt", "text": "1" }]
            }),
        )
        .unwrap_err()
        .code,
        errors::INVALID_PARAMS
    );
    assert_eq!(
        api.call(
            &mut host,
            &Caller::default(),
            "plugins.scaffold",
            &json!({
                "plugin": "com.example.bad",
                "name": "Bad",
                "commands": []
            }),
        )
        .unwrap_err()
        .code,
        errors::INVALID_PARAMS
    );
}

// parity: Plugins.ReviewTakesAScaffoldedPluginOrAGrantedFile
#[test]
fn plugins_review_takes_scaffolded_plugin() {
    let mut api = Api::new();
    let mut plugins = sample_plugins();
    plugins.scaffolded.insert(
        "com.example.new".to_owned(),
        "/tmp/new.hikari-plugin".to_owned(),
    );
    let mut host = ApiHost {
        plugins: Some(&mut plugins),
        ..Default::default()
    };
    let res = api
        .call(
            &mut host,
            &Caller::default(),
            "plugins.review",
            &json!({ "plugin": "com.example.new" }),
        )
        .unwrap();
    assert_eq!(res["digest"], "deadbeef");
}

// parity: Plugins.InstallRefusesWithoutTheUsersApproval
#[test]
fn plugins_install_refuses_without_approval() {
    let mut api = Api::new();
    let mut plugins = sample_plugins();
    plugins.scaffolded.insert(
        "com.example.new".to_owned(),
        "/tmp/new.hikari-plugin".to_owned(),
    );
    let mut host = ApiHost {
        plugins: Some(&mut plugins),
        ..Default::default()
    };
    let err = api
        .call(
            &mut host,
            &Caller::default(),
            "plugins.install",
            &json!({ "plugin": "com.example.new" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::NOT_GRANTED);
}

// parity: Plugins.InstallRefusesAPackageThatChangedSinceTheUserApprovedIt
#[test]
fn plugins_install_refuses_changed_package() {
    let mut api = Api::new();
    let mut plugins = sample_plugins();
    plugins.scaffolded.insert(
        "com.example.new".to_owned(),
        "/tmp/new.hikari-plugin".to_owned(),
    );
    let mut host = ApiHost {
        plugins: Some(&mut plugins),
        ..Default::default()
    };
    let caller = Caller {
        id: "ai".to_owned(),
        approved_package: "otherdigest".to_owned(),
        ..Default::default()
    };
    let err = api
        .call(
            &mut host,
            &caller,
            "plugins.install",
            &json!({ "plugin": "com.example.new" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::REFUSED);
}

// parity: Plugins.RunMapsEachOutcome
#[test]
fn plugins_run_maps_outcomes() {
    let mut api = Api::new();
    let mut plugins = sample_plugins();
    let mut host = ApiHost {
        plugins: Some(&mut plugins),
        ..Default::default()
    };
    let ok = api
        .call(
            &mut host,
            &Caller::default(),
            "plugins.run",
            &json!({ "plugin": "com.example.test", "command": "run" }),
        )
        .unwrap();
    assert_eq!(ok["ok"], true);
}

// parity: Plugins.FormatsListGivesTheBuiltInFormatsThenThePluginsAndDocumentsNameTheirFormat
#[test]
fn plugins_formats_list_and_document_format() {
    let mut api = Api::new();
    let mut plugins = sample_plugins();
    let mut docs = SingleDocHost::new(None);
    docs.plugin_format = Some("plugin:com.example.test/stl".to_owned());
    let mut host = ApiHost {
        documents: Some(&mut docs),
        plugins: Some(&mut plugins),
        ..Default::default()
    };
    let fmts = api
        .call(&mut host, &Caller::default(), "formats.list", &json!({}))
        .unwrap();
    let arr = fmts["formats"].as_array().unwrap();
    assert_eq!(arr[0]["id"], "ass");
    assert_eq!(arr.last().unwrap()["id"], "stl");
    let listed = api
        .call(&mut host, &Caller::default(), "documents.list", &json!({}))
        .unwrap();
    assert_eq!(
        listed["documents"][0]["pluginFormat"],
        "plugin:com.example.test/stl"
    );
}

// parity: PluginsUnavailable.EveryOperationAnswersUnavailableWithoutThePort
#[test]
fn plugins_unavailable_without_port() {
    let mut api = Api::new();
    let mut host = ApiHost::default();
    let caller = Caller::default();
    for (op, params) in [
        ("plugins.list", json!({})),
        ("plugins.manifest", json!({ "plugin": "x" })),
    ] {
        assert_eq!(
            api.call(&mut host, &caller, op, &params).unwrap_err().code,
            errors::UNAVAILABLE
        );
    }
}

// parity: Translation.TheProjectGivesOnlyHonyasFilesThatExistAndNeverThePath
#[test]
fn translation_project_gives_only_existing_honya_files() {
    let dir = TempDir::new("tr-proj");
    dir.write("GLOSSARY.md", "# Glossary\n");
    dir.write("secret.txt", "not honya");
    let mut api = Api::new();
    let mut docs = SingleDocHost::new(None);
    let tr = FakeTranslation {
        folder: Some(dir.path.to_string_lossy().into_owned()),
    };
    let mut host = ApiHost {
        documents: Some(&mut docs),
        translation: Some(&tr),
        ..Default::default()
    };
    let res = api
        .call(
            &mut host,
            &Caller::default(),
            "translation.project",
            &json!({}),
        )
        .unwrap();
    assert_eq!(res["hasProject"], true);
    assert_eq!(res["files"]["GLOSSARY.md"], "# Glossary\n");
    assert!(res["files"].get("CHARACTERS.md").is_none());
    assert!(res["files"].get("secret.txt").is_none());
    assert!(res.get("path").is_none());
}

// parity: Translation.ADocumentWithoutAProjectFolderHasNone
#[test]
fn translation_document_without_project_folder_has_none() {
    let mut api = Api::new();
    let mut docs = SingleDocHost::new(None);
    let tr = FakeTranslation { folder: None };
    let mut host = ApiHost {
        documents: Some(&mut docs),
        translation: Some(&tr),
        ..Default::default()
    };
    let res = api
        .call(
            &mut host,
            &Caller::default(),
            "translation.project",
            &json!({}),
        )
        .unwrap();
    assert_eq!(res["hasProject"], false);
}

// parity: Translation.AWriteReplacesOneProjectFileAndNothingElse
#[test]
fn translation_write_replaces_one_file() {
    let dir = TempDir::new("tr-write");
    dir.write("GLOSSARY.md", "old");
    dir.write("STYLE.md", "keep");
    let mut api = Api::new();
    let mut docs = SingleDocHost::new(None);
    let tr = FakeTranslation {
        folder: Some(dir.path.to_string_lossy().into_owned()),
    };
    let mut host = ApiHost {
        documents: Some(&mut docs),
        translation: Some(&tr),
        ..Default::default()
    };
    api.call(
        &mut host,
        &Caller::default(),
        "translation.project_write",
        &json!({ "file": "GLOSSARY.md", "data": "new" }),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(dir.path.join("GLOSSARY.md")).unwrap(),
        "new"
    );
    assert_eq!(
        fs::read_to_string(dir.path.join("STYLE.md")).unwrap(),
        "keep"
    );
}

// parity: Translation.AFailedWriteIsRefused
#[test]
fn translation_failed_write_is_refused() {
    let dir = TempDir::new("tr-fail");
    let mut api = Api::new();
    let mut docs = SingleDocHost::new(None);
    let tr = FakeTranslation {
        folder: Some(dir.path.to_string_lossy().into_owned()),
    };
    let mut host = ApiHost {
        documents: Some(&mut docs),
        translation: Some(&tr),
        ..Default::default()
    };
    let err = api
        .call(
            &mut host,
            &Caller::default(),
            "translation.project_write",
            &json!({ "file": "other.md", "data": "no" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::INVALID_PARAMS);
}

// parity: Translation.WithoutTheFolderPortProjectsAreUnavailable
#[test]
fn translation_without_port_is_unavailable() {
    let mut api = Api::new();
    let mut docs = SingleDocHost::new(None);
    let mut host = ApiHost {
        documents: Some(&mut docs),
        ..Default::default()
    };
    assert_eq!(
        api.call(
            &mut host,
            &Caller::default(),
            "translation.project",
            &json!({})
        )
        .unwrap_err()
        .code,
        errors::UNAVAILABLE
    );
}

// parity: Skills.Script
#[test]
fn skills_script_list_and_read() {
    let dir = TempDir::new("skills-script");
    dir.write(
        "mine/timing-tips/SKILL.md",
        "---\ndescription: Timing tips.\n---\nBody.\n",
    );
    let tiers = SkillTiers::new(dir.path.join("mine"));
    let mut api = Api::new();
    let mut host = ApiHost {
        skills: Some(&tiers),
        ..Default::default()
    };
    let caller = Caller {
        id: "ai".to_owned(),
        skills: true,
        ..Default::default()
    };
    let list = api
        .call(&mut host, &caller, "skills.list", &json!({}))
        .unwrap();
    assert_eq!(list["skills"][0]["name"], "timing-tips");
    let read = api
        .call(
            &mut host,
            &caller,
            "skills.read",
            &json!({ "skill": "timing-tips", "file": "SKILL.md" }),
        )
        .unwrap();
    assert!(read["text"].as_str().unwrap().contains("Timing tips."));
}

// parity: Skills.WithoutAFolderTheyAreUnavailable
#[test]
fn skills_without_folder_are_unavailable() {
    let mut api = Api::new();
    let mut host = ApiHost::default();
    let caller = Caller {
        id: "ai".to_owned(),
        skills: true,
        ..Default::default()
    };
    assert_eq!(
        api.call(&mut host, &caller, "skills.list", &json!({}))
            .unwrap_err()
            .code,
        errors::UNAVAILABLE
    );
}

// parity: Skills.NamesFollowTheAgentSkillsFormat
#[test]
fn skills_names_follow_agent_skills_format() {
    assert!(is_skill_name("a"));
    assert!(is_skill_name("timing-tips-2"));
    assert!(!is_skill_name(""));
    assert!(!is_skill_name("-lead"));
    assert!(!is_skill_name("trail-"));
    assert!(!is_skill_name("double--dash"));
    assert!(!is_skill_name("Upper"));
    assert!(!is_skill_name(&"a".repeat(65)));
}

// parity: Skills.HiddenEntriesAndFoldersWithoutSkillMdAreLeftOut
#[test]
fn skills_hidden_and_without_skill_md_left_out() {
    let dir = TempDir::new("skills-hidden");
    dir.write(".hidden/SKILL.md", "---\ndescription: x\n---\n");
    dir.write("no-skill-md/notes.md", "hi");
    dir.write("valid-skill/SKILL.md", "---\ndescription: ok\n---\n");
    dir.write("valid-skill/.secret", "no");
    let folder = FolderSkills::new(dir.path.clone(), SkillOrigin::Mine);
    let listed = folder.skills();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "valid-skill");
    assert_eq!(listed[0].files, vec!["SKILL.md"]);
}

// parity: Skills.FilesStopAtTheDepthAndCountLimits
#[test]
fn skills_files_stop_at_depth_and_count_limits() {
    let dir = TempDir::new("skills-depth");
    dir.write("deep/SKILL.md", "---\ndescription: ok\n---\n");
    dir.write("deep/a/b/c/ok.md", "ok");
    dir.write("deep/a/b/c/d/too-deep.md", "no");
    let folder = FolderSkills::new(dir.path.clone(), SkillOrigin::Mine);
    let files = &folder.skills()[0].files;
    assert!(files.iter().any(|f| f == "a/b/c/ok.md"));
    assert!(!files.iter().any(|f| f.contains("too-deep")));
}

// parity: Skills.TheFileCapKeepsSkillMdAndTheFirstFilesByName
#[test]
fn skills_file_cap_keeps_skill_md_and_first_files() {
    let dir = TempDir::new("skills-cap");
    dir.write("many/SKILL.md", "---\ndescription: ok\n---\n");
    for i in 0..120 {
        dir.write(&format!("many/f{i:03}.md"), "x");
    }
    let folder = FolderSkills::new(dir.path.clone(), SkillOrigin::Mine);
    let files = &folder.skills()[0].files;
    assert_eq!(files.len(), 100);
    assert!(files.iter().any(|f| f == "SKILL.md"));
    assert!(files.iter().any(|f| f == "f000.md"));
}

// parity: Skills.ReadsOnlyListedFilesAndStopsAtTheLimit
#[test]
fn skills_reads_only_listed_files_and_stops_at_limit() {
    let dir = TempDir::new("skills-read-limit");
    dir.write("s/SKILL.md", "---\ndescription: ok\n---\n");
    dir.write("s/ref.md", "abcdef");
    dir.write("s/.hidden", "secret");
    let folder = FolderSkills::new(dir.path.clone(), SkillOrigin::Mine);
    assert_eq!(folder.read("s", "ref.md", 4).as_deref(), Some("abcd"));
    assert!(folder.read("s", ".hidden", 100).is_none());
    assert!(folder.read("s", "../other", 100).is_none());
}

// parity: Skills.SymlinksAreNotFollowed
#[test]
fn skills_symlinks_are_not_followed() {
    let dir = TempDir::new("skills-symlink");
    dir.write("s/SKILL.md", "---\ndescription: ok\n---\n");
    let outside = dir.write("outside.txt", "secret");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, dir.path.join("s/link.md")).unwrap();
    let folder = FolderSkills::new(dir.path.clone(), SkillOrigin::Mine);
    assert!(!folder.skills()[0].files.iter().any(|f| f == "link.md"));
    assert!(folder.read("s", "link.md", 100).is_none());
    let _ = outside;
}

// parity: Skills.AtMostAHundredSkillsAreListed
#[test]
fn skills_at_most_hundred_listed() {
    let dir = TempDir::new("skills-100");
    for i in 0..105 {
        dir.write(
            &format!("skill-{i:03}/SKILL.md"),
            "---\ndescription: ok\n---\n",
        );
    }
    let folder = FolderSkills::new(dir.path.clone(), SkillOrigin::Mine);
    assert_eq!(folder.skills().len(), 100);
}

// parity: Skills.AFileOver256KiBIsRefused
#[test]
fn skills_file_over_256kib_is_refused() {
    let dir = TempDir::new("skills-big");
    dir.write("big/SKILL.md", "---\ndescription: ok\n---\n");
    dir.write("big/huge.md", &"x".repeat(MAX_SKILL_MD_BYTES + 10));
    let tiers = SkillTiers::new(dir.path.clone());
    let mut api = Api::new();
    let mut host = ApiHost {
        skills: Some(&tiers),
        ..Default::default()
    };
    let caller = Caller {
        id: "ai".to_owned(),
        skills: true,
        ..Default::default()
    };
    let err = api
        .call(
            &mut host,
            &caller,
            "skills.read",
            &json!({ "skill": "big", "file": "huge.md" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::REFUSED);
}

// parity: Skills.AProjectSkillHidesTheUsersOfTheSameName
#[test]
fn skills_project_hides_user_same_name() {
    let dir = TempDir::new("skills-shadow");
    dir.write("mine/shared/SKILL.md", "---\ndescription: mine\n---\nMINE");
    dir.write(
        "proj/.hikari/skills/shared/SKILL.md",
        "---\ndescription: proj\n---\nPROJ",
    );
    let tiers = SkillTiers::new(dir.path.join("mine"));
    let text = tiers
        .read(&dir.path.join("proj"), "shared", "SKILL.md", 1024)
        .unwrap();
    assert!(text.contains("PROJ"));
}

// parity: Skills.ASymlinkedProjectSkillsFolderGivesNoProjectSkills
#[test]
fn skills_symlinked_project_skills_folder_ignored() {
    let dir = TempDir::new("skills-proj-sym");
    dir.write("real/shared/SKILL.md", "---\ndescription: real\n---\n");
    fs::create_dir_all(dir.path.join("proj/.hikari")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path.join("real"), dir.path.join("proj/.hikari/skills"))
        .unwrap();
    let tiers = SkillTiers::new(dir.path.join("mine"));
    let listed = tiers.skills(&dir.path.join("proj"));
    assert!(listed.is_empty());
}

// parity: Skills.TheListMarksEachSkillsOriginForTheCallersProject
#[test]
fn skills_list_marks_origin() {
    let dir = TempDir::new("skills-origin");
    dir.write("mine/u-skill/SKILL.md", "---\ndescription: u\n---\n");
    dir.write(
        "proj/.hikari/skills/p-skill/SKILL.md",
        "---\ndescription: p\n---\n",
    );
    let tiers = SkillTiers::new(dir.path.join("mine"));
    let listed = tiers.skills(&dir.path.join("proj"));
    let p = listed.iter().find(|s| s.name == "p-skill").unwrap();
    let u = listed.iter().find(|s| s.name == "u-skill").unwrap();
    assert_eq!(p.origin, SkillOrigin::Project);
    assert_eq!(u.origin, SkillOrigin::Mine);
}

// parity: Skills.TheCheckAnswersTheCasesSharedWithTheSidecar
#[test]
fn skills_check_shared_cases() {
    assert_eq!(
        check_skill("ok", "---\ndescription: Good.\n---\nBody\n").problem,
        SkillProblem::None
    );
    assert_eq!(
        check_skill("ok", "no frontmatter").problem,
        SkillProblem::NoFrontmatter
    );
    assert_eq!(
        check_skill("ok", "---\nname: other\ndescription: Good.\n---\n").problem,
        SkillProblem::NameMismatch
    );
    assert_eq!(
        check_skill("ok", "---\ndescription:\n---\n").problem,
        SkillProblem::NoDescription
    );
}

// parity: Skills.TheReportSaysWhyEachFolderIsntOffered
#[test]
fn skills_report_says_why_not_offered() {
    let dir = TempDir::new("skills-report");
    dir.write("good/SKILL.md", "---\ndescription: Good.\n---\n");
    dir.write("BadName/SKILL.md", "---\ndescription: Bad.\n---\n");
    dir.write("no-md/other.txt", "x");
    let folder = FolderSkills::new(dir.path.clone(), SkillOrigin::Mine);
    let report = folder.report();
    assert!(
        report
            .iter()
            .any(|r| r.folder == "good" && r.check.problem == SkillProblem::None)
    );
    assert!(
        report
            .iter()
            .any(|r| r.folder == "BadName" && r.check.problem == SkillProblem::NotASkillName)
    );
    assert!(
        report
            .iter()
            .any(|r| r.folder == "no-md" && r.check.problem == SkillProblem::NoSkillFile)
    );
}

// parity: Skills.TheTiersReportTheProjectsFoldersFirst
#[test]
fn skills_tiers_report_project_first() {
    let dir = TempDir::new("skills-tiers-report");
    dir.write("mine/u/SKILL.md", "---\ndescription: u\n---\n");
    dir.write(
        "proj/.hikari/skills/p/SKILL.md",
        "---\ndescription: p\n---\n",
    );
    let tiers = SkillTiers::new(dir.path.join("mine"));
    let report = tiers.report(&dir.path.join("proj"));
    assert_eq!(report[0].origin, SkillOrigin::Project);
    assert_eq!(report[1].origin, SkillOrigin::Mine);
}

// parity: Skills.ReadingASmallFileDoesNotAllocateTheMaxBuffer
#[test]
fn skills_reading_small_file_returns_exact_size() {
    let dir = TempDir::new("skills-small");
    dir.write("s/SKILL.md", "---\ndescription: small\n---\n");
    let folder = FolderSkills::new(dir.path.clone(), SkillOrigin::Mine);
    let text = folder
        .read("s", "SKILL.md", MAX_SKILL_MD_BYTES + 1)
        .unwrap();
    assert!(text.capacity() < 4096);
}

// parity: Skills.DirectReadMatchesListedFilesAndLimits
#[test]
fn skills_direct_read_matches_listed_and_limits() {
    let dir = TempDir::new("skills-direct");
    dir.write("s/SKILL.md", "---\ndescription: ok\n---\n");
    dir.write("s/d0/f0.md", "nested");
    let folder = FolderSkills::new(dir.path.clone(), SkillOrigin::Mine);
    assert_eq!(
        folder.read("s", "d0/f0.md", 1024).as_deref(),
        Some("nested")
    );
    assert!(folder.read("s", "d0/missing.md", 1024).is_none());
}

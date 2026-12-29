use std::collections::HashMap;
use std::fs;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(unix)]
use hikari_api::{
    AiReviewHost, AppPlaces, FileHost, SettingInfo, SettingRefusal, SettingsHost, StagedFile,
};
use hikari_api::{
    Api, ApiHost, Caller, FolderSkills, FormatInfo, PluginCommandInfo, PluginHost, PluginReview,
    PluginRun, PluginState, SkillOrigin, StatusItemChange, StatusItemSet, errors, is_skill_name,
};
#[cfg(unix)]
use serde_json::Value;
use serde_json::json;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("hikari-api-test-{tag}-{}-{n}", std::process::id()));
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

#[cfg(unix)]
struct DiskFiles;

#[cfg(unix)]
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
        AppPlaces::default()
    }
}

#[cfg(unix)]
struct ExcludeSetting(Value);

#[cfg(unix)]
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

struct FakePlugins {
    list: Vec<PluginState>,
    formats: Vec<FormatInfo>,
    manifests: HashMap<String, String>,
    reviewed: Vec<String>,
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
        self.run_outcome
    }

    fn set_status_item(&mut self, _plugin: &str, change: &StatusItemChange) -> StatusItemSet {
        if change.text.is_none() && change.tooltip.is_none() && change.visible.is_none() {
            StatusItemSet::Empty
        } else {
            StatusItemSet::Set
        }
    }

    fn review(&mut self, package: &str) -> Result<PluginReview, String> {
        self.reviewed.push(package.to_owned());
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

#[test]
fn ai_folder_links_count_as_the_file_behind_them() {
    let dir = TempDir::new("ai-link");
    let secret = dir.write(".env", "SECRET=3");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, dir.path.join("readme.txt")).unwrap();
        let mut api = Api::new();
        let caller = Caller {
            id: "ai".to_owned(),
            reviewed: true,
            project: dir.path.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let mut files = DiskFiles;
        let mut settings = ExcludeSetting(json!(["drafts/"]));
        let mut review = NamedInReview::default();
        let mut host = ApiHost {
            files: Some(&mut files),
            settings: Some(&mut settings),
            review: Some(&mut review),
            ..Default::default()
        };
        dir.write("drafts/ep1.txt", "unfinished");
        for path in ["readme.txt", "drafts/ep1.txt"] {
            let err = api
                .call(
                    &mut host,
                    &caller,
                    "files.read",
                    &json!({ "folder": "project", "path": path }),
                )
                .unwrap_err();
            assert_eq!(err.code, errors::REFUSED, "{path}");
            assert_eq!(err.data["reason"], "excluded", "{path}");
        }
        let listed = api
            .call(
                &mut host,
                &caller,
                "files.list",
                &json!({ "folder": "project" }),
            )
            .unwrap();
        assert_eq!(listed["entries"], json!([]));

        dir.write("top.txt", "unfinished");
        for (glob, path) in [("/drafts/", "drafts/ep1.txt"), ("**/top.txt", "top.txt")] {
            let mut settings = ExcludeSetting(json!([glob]));
            let mut host = ApiHost {
                files: Some(&mut files),
                settings: Some(&mut settings),
                review: Some(&mut review),
                ..Default::default()
            };
            let params = json!({ "folder": "project", "path": path });
            let read = api.call(&mut host, &caller, "files.read", &params);
            assert_eq!(read.unwrap_err().data["reason"], "excluded", "{glob}");
        }

        let mut settings = ExcludeSetting(json!(["drafts/"]));
        let mut host = ApiHost {
            files: Some(&mut files),
            settings: Some(&mut settings),
            review: Some(&mut review),
            ..Default::default()
        };
        let project = dir.write(".hikari/project.toml", "kept");
        std::os::unix::fs::symlink(&project, dir.path.join("notes.txt")).unwrap();
        api.call(
            &mut host,
            &caller,
            "files.write",
            &json!({ "folder": "project", "path": "notes.txt", "data": "changed" }),
        )
        .unwrap();
        assert_eq!(
            review.0,
            [fs::canonicalize(&project).unwrap().to_string_lossy()]
        );
        assert_eq!(fs::read_to_string(&project).unwrap(), "kept");
    }
    let _ = secret;
}

#[cfg(unix)]
#[derive(Default)]
struct NamedInReview(Vec<String>);

#[cfg(unix)]
impl AiReviewHost for NamedInReview {
    fn stage_file(&mut self, file: StagedFile<'_>) {
        self.0.push(file.name.to_owned());
    }

    fn staged(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }
}

#[test]
fn vcs_unwired_is_unavailable() {
    let mut api = Api::new();
    let mut host = ApiHost::default();
    let caller = Caller {
        id: "plugin:vcs".to_owned(),
        vcs_read: true,
        ..Default::default()
    };
    let not_a_plugin = Caller {
        id: "mcp:vcs".to_owned(),
        ..caller.clone()
    };
    for (op, params) in [
        ("vcs.refs", json!({})),
        ("vcs.show", json!({ "ref": "HEAD" })),
    ] {
        let unwired = api.call(&mut host, &caller, op, &params).unwrap_err();
        assert_eq!(unwired.code, errors::UNAVAILABLE);
        assert_eq!(unwired.message, "Git isn't available here.");
        let refused = api.call(&mut host, &not_a_plugin, op, &params).unwrap_err();
        assert_eq!(refused.code, errors::NOT_GRANTED);
    }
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
            source: "file".to_owned(),
            enabled: true,
            commands: vec![PluginCommandInfo {
                id: "run".to_owned(),
                title: "Run".to_owned(),
                enabled: true,
                ..Default::default()
            }],
            ..Default::default()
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
        reviewed: Vec::new(),
        run_outcome: PluginRun::Ran,
    }
}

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
    assert_eq!(
        res["plugins"][0]["commands"][0]["command"],
        "plugin.com.example.test.run"
    );
}

#[test]
fn a_granted_package_installs_only_with_the_digest_the_user_approved() {
    let mut api = Api::new();
    let mut plugins = sample_plugins();
    let mut caller = Caller {
        id: "ai:agent".to_owned(),
        label: "Hikari AI".to_owned(),
        ..Default::default()
    };
    let granted = api.grant_file(&caller.id, "/downloads/test.hikariplugin", false);
    let mut call = |caller: &Caller, op: &str, params: serde_json::Value| {
        let mut host = ApiHost {
            plugins: Some(&mut plugins),
            ..Default::default()
        };
        api.call(&mut host, caller, op, &params)
    };

    let plugin = json!({ "plugin": "com.example.test" });
    let package = json!({ "file": granted });
    let nothing = call(&caller, "plugins.review", plugin).unwrap_err();
    assert_eq!(nothing.code, errors::NOT_FOUND);
    let scaffold = json!({
        "plugin": "com.example.test",
        "name": "Test",
        "commands": [{ "id": "count", "title": "Count" }]
    });
    let made = call(&caller, "plugins.scaffold", scaffold).unwrap_err();
    assert_eq!(made.code, errors::UNAVAILABLE);

    call(&caller, "plugins.review", package.clone()).unwrap();
    let path = call(
        &caller,
        "plugins.review",
        json!({ "file": "/downloads/test.hikariplugin" }),
    )
    .unwrap_err();
    assert_eq!(path.code, errors::NOT_GRANTED);
    let unasked = call(&caller, "plugins.install", package.clone()).unwrap_err();
    assert_eq!(unasked.code, errors::NOT_GRANTED);
    caller.approved_package = "changed-digest".to_owned();
    let changed = call(&caller, "plugins.install", package.clone()).unwrap_err();
    assert_eq!(changed.data, json!({ "reason": "not_installed" }));
    caller.approved_package = "deadbeef".to_owned();
    let installed = call(&caller, "plugins.install", package).unwrap();
    assert_eq!(installed["installed"], json!(true));
    assert_eq!(installed["tier"], "restricted");

    assert_eq!(plugins.reviewed, ["/downloads/test.hikariplugin"]);
}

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

#[test]
fn skills_reads_only_listed_files_and_stops_at_limit() {
    let dir = TempDir::new("skills-read-limit");
    dir.write("s/SKILL.md", "---\ndescription: ok\n---\n");
    dir.write("s/ref.md", "abcdef");
    dir.write("s/.hidden", "secret");
    let folder = FolderSkills::new(dir.path.clone(), SkillOrigin::Mine);
    assert_eq!(folder.read("s", "ref.md", 4).as_deref(), Some(&b"abcd"[..]));
    assert!(folder.read("s", ".hidden", 100).is_none());
    assert!(folder.read("s", "../other", 100).is_none());

    dir.write("big/SKILL.md", "---\ndescription: ok\n---\n");
    dir.write("big/a-notes.md", "notes");
    for i in 0..99 {
        dir.write(&format!("big/a/{i:02}.md"), "part");
    }
    let skills = folder.skills();
    let listed = &skills[0].files;
    assert!(listed.iter().any(|file| file == "a-notes.md"));
    for i in 0..99 {
        let name = format!("a/{i:02}.md");
        assert_eq!(
            folder.read("big", &name, 100).is_some(),
            listed.contains(&name),
            "{name}"
        );
    }
    assert!(folder.read("big", "a-notes.md", 100).is_some());
}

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

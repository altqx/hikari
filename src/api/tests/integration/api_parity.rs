use std::collections::HashMap;
use std::fs;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(unix)]
use hikari_api::FileHost;
use hikari_api::{
    Api, ApiHost, Caller, FolderSkills, FormatInfo, PluginCommandInfo, PluginFile, PluginHost,
    PluginReview, PluginRun, PluginState, ScaffoldedPlugin, SkillOrigin, SkillTiers,
    StatusItemChange, StatusItemSet, errors, is_skill_name,
};
use serde_json::json;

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

// parity: AiFolder.ALinkToAnExcludedFileIsRefused
#[test]
fn ai_folder_link_to_excluded_file_refused() {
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
        let mut host = ApiHost {
            files: Some(&mut files),
            ..Default::default()
        };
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
                enabled: true,
                ..Default::default()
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
            reason: None,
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
    assert_eq!(
        res["plugins"][0]["commands"][0]["command"],
        "plugin.com.example.test.run"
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

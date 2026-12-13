use hikari_package_info::{compare_semver, parse_semver};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

pub const AUTOMATION_RESET_VERSION: &str = "0.1.0-beta.4";
pub const BUNDLED_MANIFEST_NAME: &str = "bundled-files.sha256";

const RECORD_FILE: &str = ".automation-reset";
const SEED_RECORD_FILE: &str = ".bundled-files";
const MAX_CONFIG_BYTES: usize = 16 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResetDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl ResetDate {
    pub const fn new(year: i32, month: u8, day: u8) -> Self {
        Self { year, month, day }
    }

    pub fn format_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AutomationResetOutcome {
    #[default]
    None,
    Cleared,
    Moved,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationReset {
    pub outcome: AutomationResetOutcome,
    pub backup: PathBuf,
    pub moved: Vec<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupScript {
    pub namespace: String,
    pub name: String,
    pub feed: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeScript {
    pub namespace: &'static str,
    pub command: &'static str,
}

pub const NATIVE_SCRIPTS: &[NativeScript] = &[
    NativeScript {
        namespace: "arch.Line2Fbf",
        command: "GRID_SPLIT_BY_FRAME",
    },
    NativeScript {
        namespace: "arch.PerspectiveMotion",
        command: "GLOBAL_PERSPECTIVE_TRACKING",
    },
    NativeScript {
        namespace: "Flux.DialogSwapper",
        command: "GLOBAL_SWAP_DIALOGUE_ALTERNATIVES",
    },
    NativeScript {
        namespace: "l0.CascadeTransforms",
        command: "GLOBAL_INTERPOLATE_LINES",
    },
    NativeScript {
        namespace: "lyger.FbfTransform",
        command: "GLOBAL_INTERPOLATE_LINES",
    },
    NativeScript {
        namespace: "phos.AutoFade",
        command: "GLOBAL_FIND_FADE",
    },
    NativeScript {
        namespace: "phos.RemoveTags",
        command: "GLOBAL_REMOVE_TAGS",
    },
    NativeScript {
        namespace: "zah.aegi-color-track",
        command: "GLOBAL_TRACK_COLOUR",
    },
];

pub fn native_scripts() -> &'static [NativeScript] {
    NATIVE_SCRIPTS
}

const ARCH_FEED: &str = "https://raw.githubusercontent.com/TypesettingTools/arch1t3cht-Aegisub-Scripts/main/DependencyControl.json";
const ARCH_PROJECT: &str = "https://github.com/TypesettingTools/arch1t3cht-Aegisub-Scripts";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecommendedScriptSpec {
    pub namespace: &'static str,
    pub file_name: &'static str,
    pub name: &'static str,
    pub group_ftl_id: &'static str,
    pub line_ftl_id: &'static str,
    pub about: &'static str,
    pub author: &'static str,
    pub licence: &'static str,
    pub requirement_ftl_id: Option<&'static str>,
    pub project: &'static str,
    pub feed: &'static str,
}

pub const RECOMMENDED_SCRIPT_SPECS: &[RecommendedScriptSpec] = &[
    RecommendedScriptSpec {
        namespace: "arch.DerivePerspTrack",
        file_name: "arch.DerivePerspTrack.moon",
        name: "Derive Perspective Track",
        group_ftl_id: "automation-typesetting",
        line_ftl_id: "automation-makes-a-power-pin-track",
        about: "Create a power-pin track file from the outer perspective quads of a set of lines.",
        author: "arch1t3cht",
        licence: "MIT",
        requirement_ftl_id: None,
        project: ARCH_PROJECT,
        feed: ARCH_FEED,
    },
    RecommendedScriptSpec {
        namespace: "arch.FocusLines",
        file_name: "arch.FocusLines.moon",
        name: "Focus Lines",
        group_ftl_id: "automation-typesetting",
        line_ftl_id: "automation-draws-moving-focus-lines-frame",
        about: "Draws moving focus lines.",
        author: "arch1t3cht",
        licence: "MIT",
        requirement_ftl_id: None,
        project: ARCH_PROJECT,
        feed: ARCH_FEED,
    },
    RecommendedScriptSpec {
        namespace: "arch.SplitSections",
        file_name: "arch.SplitSections.moon",
        name: "Split Tag Sections",
        group_ftl_id: "automation-typesetting",
        line_ftl_id: "automation-splits-a-line-at-its",
        about: "Split subtitle lines at tags, creating a separate event for each section",
        author: "arch1t3cht",
        licence: "MIT",
        requirement_ftl_id: None,
        project: ARCH_PROJECT,
        feed: ARCH_FEED,
    },
    RecommendedScriptSpec {
        namespace: "arch.RWTools",
        file_name: "arch.RWTools.lua",
        name: "Rewriting Tools",
        group_ftl_id: "automation-editing",
        line_ftl_id: "automation-keeps-earlier-rewrites-of-a",
        about: "Shortcuts for managing multiple rewrites of a line in one .ass event line.",
        author: "arch1t3cht",
        licence: "MIT",
        requirement_ftl_id: None,
        project: ARCH_PROJECT,
        feed: ARCH_FEED,
    },
    RecommendedScriptSpec {
        namespace: "arch.GitSigns",
        file_name: "arch.GitSigns.moon",
        name: "Git Signs",
        group_ftl_id: "automation-qc",
        line_ftl_id: "automation-marks-the-lines-changed-since",
        about: "Displays git diffs in Aegisub",
        author: "arch1t3cht",
        licence: "MIT",
        requirement_ftl_id: Some("automation-needs-git"),
        project: ARCH_PROJECT,
        feed: ARCH_FEED,
    },
    RecommendedScriptSpec {
        namespace: "arch.FixKFXBoilerplate",
        file_name: "arch.FixKFXBoilerplate.moon",
        name: "Fix KFX Boilerplate",
        group_ftl_id: "automation-karaoke",
        line_ftl_id: "automation-fixes-old-kfx-templates-so",
        about: "Fix certain errors in boilerplate lines in old KFX templates on new Aegisub versions",
        author: "arch1t3cht",
        licence: "MIT",
        requirement_ftl_id: None,
        project: ARCH_PROJECT,
        feed: ARCH_FEED,
    },
];

pub fn recommended_script_specs() -> &'static [RecommendedScriptSpec] {
    RECOMMENDED_SCRIPT_SPECS
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReinstallPlan {
    pub queued: Vec<BackupScript>,
    pub built_in: Vec<NativeScript>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedReport {
    pub copied: Vec<String>,
    pub updated: Vec<String>,
    pub failed: Vec<String>,
}

pub fn automation_reset_due(enabled: bool, version: &str) -> bool {
    if !enabled {
        return false;
    }
    let Some(running) = parse_semver(version) else {
        return false;
    };
    let Some(gate) = parse_semver(AUTOMATION_RESET_VERSION) else {
        return false;
    };
    compare_semver(&running, &gate).is_ge()
}

fn sha256_hex_bytes(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn sha256_hex_file(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(sha256_hex_bytes(&bytes))
}

fn entries_of(folder: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn is_safe_relative_path(rel: &str) -> bool {
    if rel.is_empty()
        || rel.contains('\\')
        || rel.contains('\0')
        || rel.starts_with('/')
        || rel.ends_with('/')
    {
        return false;
    }
    if rel
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return false;
    }
    let mut saw_normal = false;
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(seg) if !seg.is_empty() => saw_normal = true,
            _ => return false,
        }
    }
    saw_normal
}

fn seeded_versions(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(content) = fs::read_to_string(root.join(SEED_RECORD_FILE)) else {
        return out;
    };
    for raw in content.lines() {
        let line = raw.trim();
        if let Some((digest, rel)) = line.split_once(' ')
            && !digest.is_empty()
            && is_safe_relative_path(rel)
            && rel.starts_with("automation/")
        {
            out.insert(rel.to_owned(), digest.to_ascii_lowercase());
        }
    }
    out
}

fn normalize_rel(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for comp in rel.components() {
        parts.push(comp.as_os_str().to_string_lossy().into_owned());
    }
    Some(parts.join("/"))
}

fn collect_only_seeded(
    root: &Path,
    dir: &Path,
    seeded: &BTreeMap<String, String>,
    files: &mut Vec<String>,
) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    for entry in rd {
        let Ok(entry) = entry else {
            return false;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return false;
        };
        if meta.file_type().is_symlink() {
            return false;
        }
        if meta.is_dir() {
            if !collect_only_seeded(root, &path, seeded, files) {
                return false;
            }
            continue;
        }
        let Some(rel) = normalize_rel(root, &path) else {
            return false;
        };
        let Some(expected) = seeded.get(&rel) else {
            return false;
        };
        if sha256_hex_file(&path).as_deref() != Some(expected.as_str()) {
            return false;
        }
        files.push(rel);
    }
    true
}

fn only_seeded_files(root: &Path) -> Vec<String> {
    let seeded = seeded_versions(root);
    let mut files = Vec::new();
    let automation = root.join("automation");
    if collect_only_seeded(root, &automation, &seeded, &mut files) {
        files
    } else {
        Vec::new()
    }
}

fn remove_empty_folders(folder: &Path) {
    let Ok(rd) = fs::read_dir(folder) else {
        return;
    };
    for entry in rd.filter_map(Result::ok) {
        let path = entry.path();
        if let Ok(meta) = fs::symlink_metadata(&path)
            && !meta.file_type().is_symlink()
            && meta.is_dir()
        {
            remove_empty_folders(&path);
        }
    }
    let _ = fs::remove_dir(folder);
}

fn write_atomic(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp = PathBuf::from(tmp_os);
    let result = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(content)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn record_reset(root: &Path) -> bool {
    let body = format!("{AUTOMATION_RESET_VERSION}\n");
    write_atomic(&root.join(RECORD_FILE), body.as_bytes()).is_ok()
}

fn path_exists_or_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn free_backup_name(root: &Path, today: ResetDate) -> PathBuf {
    let base_name = format!("automation-backup-{}", today.format_iso());
    let mut candidate = root.join(&base_name);
    let mut n = 2usize;
    while path_exists_or_symlink(&candidate) {
        candidate = root.join(format!("{base_name}-{n}"));
        n += 1;
    }
    candidate
}

fn move_config_into(root: &Path, backup: &Path, moved: &mut Vec<String>) -> Result<(), String> {
    let config = root.join("config");
    if !config.is_dir() || entries_of(&config).is_empty() {
        return Ok(());
    }
    fs::rename(&config, backup.join("config")).map_err(|e| e.to_string())?;
    moved.push("config".to_owned());
    Ok(())
}

/// Runs the one-time automation folder reset for `root` before seeding bundled scripts.
pub fn reset_automation_folder(root: &Path, today: ResetDate) -> AutomationReset {
    let mut report = AutomationReset::default();
    if path_exists_or_symlink(&root.join(RECORD_FILE)) {
        return report;
    }
    let automation = root.join("automation");
    let top = entries_of(&automation);
    if top.is_empty() {
        record_reset(root);
        return report;
    }
    let seeded = only_seeded_files(root);
    if !seeded.is_empty() {
        for rel in &seeded {
            let _ = fs::remove_file(root.join(rel));
        }
        remove_empty_folders(&automation);
        let _ = fs::create_dir_all(&automation);
        record_reset(root);
        report.outcome = AutomationResetOutcome::Cleared;
        return report;
    }
    report.backup = free_backup_name(root, today);
    let fail = |mut r: AutomationReset, reason: String| {
        r.outcome = AutomationResetOutcome::Failed;
        r.reason = reason;
        r
    };
    if let Err(err) = fs::create_dir(&report.backup) {
        return fail(report, err.to_string());
    }
    if let Err(err) = fs::rename(&automation, report.backup.join("automation")) {
        let _ = fs::remove_dir(&report.backup);
        return fail(report, err.to_string());
    }
    for name in &top {
        report.moved.push(format!("automation/{name}"));
    }
    if let Err(err) = move_config_into(root, &report.backup, &mut report.moved) {
        if fs::rename(report.backup.join("automation"), &automation).is_ok() {
            let _ = fs::remove_dir(&report.backup);
        }
        report.moved.clear();
        return fail(report, err);
    }
    let _ = fs::create_dir_all(&automation);
    record_reset(root);
    report.outcome = AutomationResetOutcome::Moved;
    report
}

/// Builds a reinstall plan from a backed-up `l0.DependencyControl.json`.
pub fn reinstall_plan(config_file: &Path, bundled: &[&str]) -> ReinstallPlan {
    reinstall_plan_with_limit(config_file, bundled, MAX_CONFIG_BYTES)
}

fn reinstall_plan_with_limit(
    config_file: &Path,
    bundled: &[&str],
    max_bytes: usize,
) -> ReinstallPlan {
    let mut plan = ReinstallPlan::default();
    let Ok(file) = fs::File::open(config_file) else {
        return plan;
    };
    let mut bytes = Vec::new();
    if file
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > max_bytes
    {
        return plan;
    }
    let Ok(root) = serde_json::from_slice::<JsonValue>(&bytes) else {
        return plan;
    };
    let Some(macros) = root.get("macros").and_then(JsonValue::as_object) else {
        return plan;
    };
    for (ns, value) in macros {
        let Some(entry) = value.as_object() else {
            continue;
        };
        let record_type = entry
            .get("recordType")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        let feed = entry.get("feed").and_then(JsonValue::as_str).unwrap_or("");
        if record_type != "managed" || feed.is_empty() || bundled.iter().any(|b| *b == ns) {
            continue;
        }
        if let Some(native) = NATIVE_SCRIPTS.iter().find(|n| n.namespace == ns) {
            plan.built_in.push(*native);
            continue;
        }
        let name = entry.get("name").and_then(JsonValue::as_str).unwrap_or("");
        plan.queued.push(BackupScript {
            namespace: ns.clone(),
            name: if name.is_empty() {
                ns.clone()
            } else {
                name.to_owned()
            },
            feed: feed.to_owned(),
        });
    }
    plan
}

fn seeded_user_path(bundled_path: &str) -> Option<String> {
    if !is_safe_relative_path(bundled_path) {
        return None;
    }
    let candidate = if let Some(rest) = bundled_path.strip_prefix("Automation/automation/Autoload/")
    {
        format!("automation/autoload/{rest}")
    } else if let Some(rest) = bundled_path.strip_prefix("Automation/automation/Include/") {
        format!("automation/include/{rest}")
    } else {
        let rest = bundled_path.strip_prefix("Automation/automation/")?;
        format!("automation/{rest}")
    };
    is_safe_relative_path(&candidate).then_some(candidate)
}

fn read_seed_record(path: &Path) -> (String, BTreeMap<String, String>) {
    let mut manifest = String::new();
    let mut versions = BTreeMap::new();
    let Ok(content) = fs::read_to_string(path) else {
        return (manifest, versions);
    };
    for raw in content.lines() {
        let line = raw.trim();
        let Some((digest, rel)) = line.split_once(' ') else {
            continue;
        };
        if rel == "*" {
            manifest = digest.to_ascii_lowercase();
        } else if !digest.is_empty() && is_safe_relative_path(rel) && rel.starts_with("automation/")
        {
            versions.insert(rel.to_owned(), digest.to_ascii_lowercase());
        }
    }
    (manifest, versions)
}

fn write_seed_record(path: &Path, manifest: &str, versions: &BTreeMap<String, String>) {
    let mut out = format!("{manifest} *\n");
    for (rel, digest) in versions {
        out.push_str(digest);
        out.push(' ');
        out.push_str(rel);
        out.push('\n');
    }
    let _ = write_atomic(path, out.as_bytes());
}

/// Seeds shipped automation files listed in `<program_folder>/bundled-files.sha256` into `root`.
pub fn seed_bundled_automation(root: &Path, program_folder: &Path) -> SeedReport {
    let mut report = SeedReport::default();
    let manifest_path = program_folder.join(BUNDLED_MANIFEST_NAME);
    let Ok(listing) = fs::read(&manifest_path) else {
        return report;
    };
    let listing_digest = sha256_hex_bytes(&listing);
    let record_file = root.join(SEED_RECORD_FILE);
    let (prev_manifest, mut versions) = read_seed_record(&record_file);
    let same_bundle = prev_manifest == listing_digest;
    let mut changed = !same_bundle;
    let mut listed = BTreeSet::new();

    for raw in String::from_utf8_lossy(&listing).lines() {
        let line = raw.trim();
        let Some((digest, bundled_path)) = line.split_once(' ') else {
            continue;
        };
        if digest.is_empty() {
            continue;
        }
        let bundled = digest.to_ascii_lowercase();
        let Some(user_rel) = seeded_user_path(bundled_path) else {
            continue;
        };
        listed.insert(user_rel.clone());
        let source = program_folder.join(bundled_path);
        let target = root.join(&user_rel);

        let copy_over = |into: &mut Vec<String>,
                         versions: &mut BTreeMap<String, String>,
                         changed: &mut bool,
                         failed: &mut Vec<String>| {
            let ok = fs::read(&source)
                .and_then(|bytes| write_atomic(&target, &bytes))
                .is_ok();
            if ok {
                into.push(user_rel.clone());
                versions.insert(user_rel.clone(), bundled.clone());
                *changed = true;
            } else {
                failed.push(user_rel.clone());
            }
        };

        if !target.exists() {
            copy_over(
                &mut report.copied,
                &mut versions,
                &mut changed,
                &mut report.failed,
            );
            continue;
        }
        if same_bundle || versions.get(&user_rel).map(String::as_str) == Some(bundled.as_str()) {
            continue;
        }
        let have = sha256_hex_file(&target).unwrap_or_default();
        if have == bundled {
            versions.insert(user_rel, bundled);
            changed = true;
        } else if versions.get(&user_rel).map(String::as_str) == Some(have.as_str()) {
            copy_over(
                &mut report.updated,
                &mut versions,
                &mut changed,
                &mut report.failed,
            );
        }
    }

    versions.retain(|rel, _| listed.contains(rel));
    if changed {
        write_seed_record(&record_file, &listing_digest, &versions);
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-auto-reset-unit-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn path_traversal_is_rejected_in_seeded_paths_and_records() {
        for bad in [
            "Automation/automation/Autoload/../evil.lua",
            "Automation/automation/Include/../../outside.lua",
            "Automation/automation/Autoload/sub\\evil.lua",
            "Automation/automation/Autoload/bad\0name.lua",
            "Automation/automation/Autoload/",
            "/etc/passwd",
            "Automation/automation/./foo.lua",
        ] {
            assert!(
                seeded_user_path(bad).is_none(),
                "expected rejection for {bad:?}"
            );
        }
        assert_eq!(
            seeded_user_path("Automation/automation/Include/karaskel.lua").as_deref(),
            Some("automation/include/karaskel.lua")
        );

        let dir = temp_dir("traversal");
        let good_digest = sha256_hex_bytes(b"ok");
        let record = format!(
            "0 *\n\
             {good_digest} ../escape.lua\n\
             {good_digest} automation/../escape.lua\n\
             {good_digest} automation/include\\evil.lua\n\
             {good_digest} automation/include/bad\0.lua\n\
             {good_digest} config/settings.toml\n\
             {good_digest} automation/include/good.lua\n"
        );
        fs::write(dir.join(SEED_RECORD_FILE), record).unwrap();
        let versions = seeded_versions(&dir);
        assert_eq!(versions.len(), 1);
        assert!(versions.contains_key("automation/include/good.lua"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reinstall_plan_rejects_oversized_config_files() {
        let dir = temp_dir("oversized-config");
        let file = dir.join("l0.DependencyControl.json");
        let body = r#"{"macros":{"arch.GitSigns":{"recordType":"managed","feed":"https://example.invalid/feed.json","name":"Git Signs"}}}"#;
        fs::write(&file, body).unwrap();

        let ok = reinstall_plan_with_limit(&file, &[], body.len());
        assert_eq!(ok.queued.len(), 1);

        let capped = reinstall_plan_with_limit(&file, &[], body.len() - 1);
        assert!(capped.queued.is_empty());
        assert!(capped.built_in.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_i18n::I18n;
use hikari_panel_workspace::{ProjectWindowsCoordinator, ShellWindowId};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("hikari-proj1-{prefix}-{pid}-{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn file(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }

    fn folder(&self, name: &str, with_hikari: bool) -> PathBuf {
        let p = self.path.join(name);
        fs::create_dir_all(&p).expect("create folder");
        if with_hikari {
            fs::create_dir_all(p.join(".hikari")).expect("create .hikari");
        }
        p
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_all(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    let mut f = File::create(path).expect("create file");
    f.write_all(content.as_bytes()).expect("write file");
}

#[cfg(unix)]
#[test]
fn symlinked_skill_folder_and_file_are_rejected() {
    let dir = TempDirGuard::new("skill-symlink");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("dict"), I18n::bundled());
    let show = dir.folder("show", true);
    let outside = dir.file("outside-skill/SKILL.md");
    write_all(
        &outside,
        "---\nname: escaped-skill\ndescription: escaped\n---\nbody\n",
    );
    let skills_root = show.join(".hikari/skills");
    fs::create_dir_all(&skills_root).expect("create skills dir");
    std::os::unix::fs::symlink(dir.file("outside-skill"), skills_root.join("escaped-skill"))
        .expect("symlink skill dir");
    let file_link_dir = skills_root.join("linked-file");
    fs::create_dir_all(&file_link_dir).expect("create linked-file dir");
    std::os::unix::fs::symlink(&outside, file_link_dir.join("SKILL.md")).expect("symlink SKILL.md");

    coord.open_folder(&show, ShellWindowId(0));
    let rows: Vec<_> = coord
        .skills_groups(ShellWindowId(0))
        .into_iter()
        .flat_map(|g| g.rows)
        .collect();
    assert!(rows.iter().all(|r| r.name != "escaped-skill"));
    let linked = rows
        .iter()
        .find(|r| r.name == "linked-file")
        .expect("linked-file row");
    assert_eq!(
        linked.status,
        hikari_panel_workspace::SkillRowStatus::Broken
    );
}

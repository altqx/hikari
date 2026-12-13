use hikari_i18n::I18n;
use hikari_panel_workspace::{ProjectWindowsCoordinator, ShellWindowId};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDirGuard {
    root: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-project-windows-p2-{}-{}-{}",
            std::process::id(),
            n,
            tag
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create temp dir");
        Self { root }
    }

    fn folder(&self, name: &str, with_project: bool) -> PathBuf {
        let dir = self.root.join(name);
        fs::create_dir_all(&dir).expect("mkdir");
        if with_project {
            fs::create_dir_all(dir.join(".hikari")).expect("mkdir .hikari");
        }
        dir
    }

    fn file(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn style_catalog_path_rejects_path_traversal() {
    let dir = TempDirGuard::new("style-catalog-traversal");
    let user_dir = dir.file("user");
    let mut coord =
        ProjectWindowsCoordinator::new(&user_dir, dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("traversal", true);
    let w = coord.open_folder(&show, ShellWindowId(0)).window;

    for bad in ["", ".", "..", "../escape", "a/b", "a\\b", "nul\0name"] {
        assert!(!coord.create_style_catalog(w, bad), "should reject {bad:?}");
        assert!(
            !coord.create_style_catalog(ShellWindowId(0), bad),
            "should reject {bad:?} in user tier"
        );
    }
    assert!(!show.join(".hikari/escape.sty").exists());
    assert!(!user_dir.join("escape.sty").exists());
}

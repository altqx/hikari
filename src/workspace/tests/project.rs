use hikari_workspace::{
    FolderPlace, OpenKind, WindowRequest, folder_trusted, nearest_project_root, open_kind_of,
    place_folder, project_key, project_name,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-project-{tag}-{}-{stamp}-{seq}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn touch(&self, rel: &str) -> PathBuf {
        let path = self.0.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&path, b"x").unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// parity: ProjectFolders.AFolderOpensAsAFolderWhateverItsName
#[test]
fn a_folder_opens_as_a_folder_whatever_its_name() {
    let dir = TempDir::new("folder-kind");
    for name in ["show", "episode.ass", "clip.mkv", "a.hksession"] {
        let sub = dir.path().join(name);
        std::fs::create_dir_all(&sub).unwrap();
        let s = sub.to_string_lossy();
        assert_eq!(open_kind_of(&s, true, &[]), OpenKind::Folder, "{name}");
        assert_eq!(open_kind_of(&s, false, &[]), OpenKind::Folder, "{name}");
    }
    let file = dir.touch("plain.ass");
    assert_eq!(
        open_kind_of(&file.to_string_lossy(), true, &[]),
        OpenKind::Subtitles
    );
    let plugins = vec!["stl".to_owned()];
    assert_eq!(open_kind_of("/x/a.stl", false, &[]), OpenKind::Video);
    assert_eq!(
        open_kind_of("/x/a.STL", false, &plugins),
        OpenKind::Subtitles
    );
    assert_eq!(
        open_kind_of("/x/a.stl", true, &plugins),
        OpenKind::Subtitles
    );
}

// parity: ProjectFolders.TheNearestDotHikariFolderCounts
#[test]
fn the_nearest_dot_hikari_folder_counts() {
    let dir = TempDir::new("nearest");
    std::fs::create_dir_all(dir.path().join("show/.hikari")).unwrap();
    std::fs::create_dir_all(dir.path().join("show/01/.hikari")).unwrap();
    let episode = dir.touch("show/01/ep01.ass");
    let extra = dir.touch("show/extras/ncop/ncop.ass");
    let outside = dir.touch("other/a.ass");
    assert_eq!(
        nearest_project_root(&episode),
        Some(dir.path().join("show/01"))
    );
    assert_eq!(nearest_project_root(&extra), Some(dir.path().join("show")));
    assert_eq!(
        nearest_project_root(&dir.touch("show/top.ass")),
        Some(dir.path().join("show"))
    );
    assert_eq!(nearest_project_root(&outside), None);
}

// parity: ProjectFolders.AFileNamedDotHikariIsNoProject
#[test]
fn a_file_named_dot_hikari_is_no_project() {
    let dir = TempDir::new("file-dot-hikari");
    dir.touch("show/.hikari");
    assert_eq!(nearest_project_root(&dir.touch("show/ep01.ass")), None);
}

// parity: Project.TheNameIsTheFolders
#[test]
fn the_name_is_the_folders() {
    assert_eq!(project_name(Path::new("/subs/Show S01")), "Show S01");
    assert_eq!(project_name(Path::new("/subs/Show/")), "Show");
    assert_eq!(project_name(Path::new("/")), "/");
}

// parity: Project.ATrustedFolderCoversItsSubfolders
#[test]
fn a_trusted_folder_covers_its_subfolders() {
    let trusted = vec!["/subs/show".to_owned(), "/work/".to_owned()];
    assert!(folder_trusted("/subs/show", &trusted, false));
    assert!(folder_trusted("/subs/show/01", &trusted, false));
    assert!(folder_trusted("/work/a", &trusted, false));
    assert!(!folder_trusted("/subs/show2", &trusted, false));
    assert!(!folder_trusted("/subs", &trusted, false));
    assert!(!folder_trusted("/subs/show", &[], false));
    assert!(folder_trusted(
        r"C:\Subs\Show\01",
        &[r"c:\subs\show".to_owned()],
        true
    ));
}

// parity: Project.TheKeyIsStableAndDiffersPerFolder
#[test]
fn the_key_is_stable_and_differs_per_folder() {
    assert_eq!(project_key("/subs/show"), project_key("/subs/show"));
    assert_ne!(project_key("/subs/show"), project_key("/subs/show2"));
    assert_eq!(project_key("/subs/show").len(), 16);
}

// parity: Project.AnOpenProjectComesToTheFront
#[test]
fn an_open_project_comes_to_the_front() {
    for request in [
        WindowRequest::Default,
        WindowRequest::New,
        WindowRequest::Reuse,
    ] {
        for empty in [true, false] {
            assert_eq!(place_folder(true, empty, request), FolderPlace::Focus);
        }
    }
}

// parity: Project.AnEmptyWindowTakesTheFolderUnlessANewOneIsAskedFor
#[test]
fn an_empty_window_takes_the_folder_unless_a_new_one_is_asked_for() {
    assert_eq!(
        place_folder(false, true, WindowRequest::Default),
        FolderPlace::Current
    );
    assert_eq!(
        place_folder(false, false, WindowRequest::Default),
        FolderPlace::NewWindow
    );
    assert_eq!(
        place_folder(false, true, WindowRequest::New),
        FolderPlace::NewWindow
    );
    assert_eq!(
        place_folder(false, false, WindowRequest::Reuse),
        FolderPlace::Current
    );
    assert_eq!(
        place_folder(false, true, WindowRequest::Reuse),
        FolderPlace::Current
    );
}

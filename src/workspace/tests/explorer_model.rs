use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_document::DEFAULT_ASS_SCRIPT;
use hikari_workspace::explorer::FileKind;
use hikari_workspace::explorer_model::{ExplorerModel, ExplorerRowKind};

struct ExplorerFixture {
    root: PathBuf,
}

impl ExplorerFixture {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-explorer-model-{name}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create root");
        let fx = Self { root };
        for rel in [
            "ep01.ass",
            "ep01.mkv",
            "ep01_keyframes.txt",
            "ep01.mkv.lwi",
            "ep01.mkv.ffindex",
            "ep02.ass",
            "ep10.ass",
            "readme.md",
            ".notes.ass",
            "fonts/Font.ttf",
            "raws/ep02.mkv",
            "chapters.xml",
            "music.flac",
            "ep01_tc.txt",
            ".hikari/project.toml",
            ".git/HEAD",
        ] {
            fx.touch(rel);
        }
        fx
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn touch(&self, rel: &str) {
        let path = self.at(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(path, b"x").expect("write fixture file");
    }
}

impl Drop for ExplorerFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn names(model: &ExplorerModel) -> Vec<String> {
    model
        .rows()
        .iter()
        .map(|r| format!("{}{}", "  ".repeat(r.depth), r.name))
        .collect()
}

fn row_named(model: &ExplorerModel, name: &str) -> Option<usize> {
    model.rows().iter().position(|r| r.name == name)
}

fn kind_of(model: &ExplorerModel, name: &str) -> Option<ExplorerRowKind> {
    model.rows().iter().find(|r| r.name == name).map(|r| r.kind)
}

// parity: ExplorerModelTests::aScanListsEveryShownFileAtAnyDepthByPath
#[test]
fn a_scan_lists_every_shown_file_at_any_depth_by_path() {
    let fx = ExplorerFixture::new("scan");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());

    let files = model.scan_files();
    let relative: Vec<&str> = files.iter().map(|f| f.relative.as_str()).collect();
    assert!(relative.contains(&"raws/ep02.mkv"));
    assert!(!relative.contains(&"readme.md"));
    assert!(!relative.contains(&"ep01.mkv.lwi"));
    assert!(!relative.contains(&".notes.ass"));
    assert!(!relative.contains(&".hikari/project.toml"));
    let pos_ep02 = relative.iter().position(|r| *r == "ep02.ass").unwrap();
    let pos_ep10 = relative.iter().position(|r| *r == "ep10.ass").unwrap();
    assert!(pos_ep02 < pos_ep10);

    let first = files.iter().find(|f| f.relative == "ep01.ass").unwrap();
    assert_eq!(first.kind, FileKind::Subtitles);
    assert_eq!(first.name, "ep01.ass");
    assert_eq!(first.path, fx.at("ep01.ass"));
}

// parity: ExplorerModelTests::theDefaultFilterShowsHikariSubFilesFoldersFirst
#[test]
fn the_default_filter_shows_hikari_sub_files_folders_first() {
    let fx = ExplorerFixture::new("default_filter");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    assert_eq!(
        names(&model),
        vec![
            "Project settings",
            "fonts",
            "raws",
            "chapters.xml",
            "ep01.ass",
            "ep01.mkv",
            "ep01_keyframes.txt",
            "ep01_tc.txt",
            "ep02.ass",
            "ep10.ass",
            "music.flac",
        ]
    );
    assert_eq!(
        kind_of(&model, "Project settings"),
        Some(ExplorerRowKind::ProjectSettings)
    );
    assert_eq!(kind_of(&model, "fonts"), Some(ExplorerRowKind::Folder));
    assert_eq!(
        kind_of(&model, "ep01.ass"),
        Some(ExplorerRowKind::Subtitles)
    );
    assert_eq!(kind_of(&model, "ep01.mkv"), Some(ExplorerRowKind::Video));
    assert_eq!(
        kind_of(&model, "ep01_keyframes.txt"),
        Some(ExplorerRowKind::Keyframes)
    );
    assert_eq!(
        kind_of(&model, "ep01_tc.txt"),
        Some(ExplorerRowKind::Timecodes)
    );
    assert_eq!(
        kind_of(&model, "chapters.xml"),
        Some(ExplorerRowKind::Chapters)
    );
    assert_eq!(kind_of(&model, "music.flac"), Some(ExplorerRowKind::Audio));
    assert_eq!(model.row_at(0).unwrap().path, fx.at(".hikari"));
}

// parity: ExplorerModelTests::allFilesShowsOtherFilesButNotHiddenOrExcludedOnes
#[test]
fn all_files_shows_other_files_but_not_hidden_or_excluded_ones() {
    let fx = ExplorerFixture::new("all_files");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    model.set_all_files(true);
    assert_eq!(model.filter_change_count(), 1);
    assert!(row_named(&model, "readme.md").is_some());
    assert!(row_named(&model, "ep01.mkv.lwi").is_none());
    assert!(row_named(&model, "ep01.mkv.ffindex").is_none());
    assert!(row_named(&model, ".notes.ass").is_none());
    assert!(row_named(&model, ".git").is_none());
    model.set_all_files(false);
    assert!(row_named(&model, "readme.md").is_none());
}

// parity: ExplorerModelTests::excludesFollowTheSettingAndReachFolders
#[test]
fn excludes_follow_the_setting_and_reach_folders() {
    let fx = ExplorerFixture::new("excludes");
    let mut model = ExplorerModel::new();
    assert_eq!(model.excludes(), &["*.lwi", "*.ffindex"]);
    model.set_folder(fx.root());
    model.set_all_files(true);
    model.set_excludes(vec!["raws".into(), "*.md".into(), " ".into()]);
    assert!(row_named(&model, "raws").is_none());
    assert!(row_named(&model, "readme.md").is_none());
    assert!(row_named(&model, "ep01.mkv.lwi").is_some());
    model.set_excludes(vec!["fonts/*.ttf".into()]);
    let fonts = row_named(&model, "fonts").unwrap();
    model.set_expanded(fonts, true);
    assert!(row_named(&model, "Font.ttf").is_none());
    assert!(row_named(&model, "raws").is_some());
}

// parity: ExplorerModelTests::foldersExpandAndCollapse
#[test]
fn folders_expand_and_collapse() {
    let fx = ExplorerFixture::new("expand");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    let fonts = row_named(&model, "fonts").unwrap();
    assert!(model.row_at(fonts).unwrap().expandable);
    assert!(!model.row_at(fonts).unwrap().expanded);
    let before = model.row_insertion_count();
    model.toggle(fonts);
    assert_eq!(model.row_insertion_count(), before + 1);
    assert_eq!(
        &names(&model)[fonts..fonts + 3],
        &["fonts", "  Font.ttf", "raws"]
    );
    assert_eq!(model.folder_at(Some(fonts + 1)), fx.at("fonts"));
    assert_eq!(model.folder_at(Some(fonts)), fx.at("fonts"));
    assert_eq!(model.folder_at(Some(0)), fx.root());
    model.toggle(fonts);
    assert!(row_named(&model, "Font.ttf").is_none());
}

// parity: ExplorerModelTests::groupByNameGathersTheEpisodeFiles
#[test]
fn group_by_name_gathers_the_episode_files() {
    let fx = ExplorerFixture::new("group");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    model.set_group_by_name(true);
    assert_eq!(
        names(&model),
        vec![
            "Project settings",
            "fonts",
            "raws",
            "chapters.xml",
            "ep01.ass",
            "ep02.ass",
            "ep10.ass",
            "music.flac",
        ]
    );
    let lead = row_named(&model, "ep01.ass").unwrap();
    assert!(model.row_at(lead).unwrap().expandable);
    assert!(
        !model
            .row_at(row_named(&model, "ep02.ass").unwrap())
            .unwrap()
            .expandable
    );
    model.set_expanded(lead, true);
    assert_eq!(
        &names(&model)[lead..lead + 5],
        &[
            "ep01.ass",
            "  ep01.mkv",
            "  ep01_keyframes.txt",
            "  ep01_tc.txt",
            "ep02.ass",
        ]
    );
    assert_eq!(model.folder_at(Some(lead + 1)), fx.root());
    model.set_group_by_name(false);
    assert!(
        !model
            .row_at(row_named(&model, "ep01.ass").unwrap())
            .unwrap()
            .expandable
    );
    assert_eq!(
        model
            .row_at(row_named(&model, "ep01.mkv").unwrap())
            .unwrap()
            .depth,
        0
    );
}

// parity: ExplorerModelTests::namesAreChecked
#[test]
fn names_are_checked() {
    let fx = ExplorerFixture::new("names");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    assert!(model.name_problem(fx.root(), " ", None).is_some());
    assert!(model.name_problem(fx.root(), "..", None).is_some());
    assert!(model.name_problem(fx.root(), "a/b.ass", None).is_some());
    assert!(model.name_problem(fx.root(), "a\\b.ass", None).is_some());
    assert_eq!(
        model.name_problem(fx.root(), "bad\0name.ass", None),
        Some(hikari_workspace::explorer_model::NameProblem::InvalidCharacters)
    );
    assert!(model.name_problem(fx.root(), "ep02.ass", None).is_some());
    assert!(
        model
            .name_problem(fx.root(), "ep02.ass", Some(&fx.at("ep02.ass")))
            .is_none()
    );
    assert!(model.name_problem(fx.root(), "ep03.ass", None).is_none());
}

// parity: ExplorerModelTests::renameKeepsTheSelectionAndOpenFolders
#[test]
fn rename_keeps_the_selection_and_open_folders() {
    let fx = ExplorerFixture::new("rename");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    let fonts = row_named(&model, "fonts").unwrap();
    model.set_expanded(fonts, true);
    model.set_current_row(row_named(&model, "Font.ttf"));
    assert_eq!(
        model.current_path(),
        Some(fx.at("fonts/Font.ttf").as_path())
    );

    let renamed = model
        .rename(&fx.at("fonts"), "typefaces")
        .expect("rename folder");
    assert_eq!(renamed, fx.at("typefaces"));
    assert!(fx.at("typefaces/Font.ttf").exists());
    assert!(
        model
            .row_at(row_named(&model, "typefaces").unwrap())
            .unwrap()
            .expanded
    );
    assert_eq!(
        model.current_path(),
        Some(fx.at("typefaces/Font.ttf").as_path())
    );
    assert_eq!(model.current_row(), row_named(&model, "Font.ttf"));

    assert!(model.rename(&fx.at("ep02.ass"), "ep10.ass").is_err());
    assert!(fx.at("ep02.ass").exists());

    let renamed_file = model
        .rename(&fx.at("ep02.ass"), "ep03.ass")
        .expect("rename file");
    assert_eq!(renamed_file, fx.at("ep03.ass"));
    assert!(row_named(&model, "ep03.ass").is_some());
    assert!(row_named(&model, "ep02.ass").is_none());
}

// parity: ExplorerModelTests::moveToTrashTakesTheRowAway
#[test]
fn move_to_trash_takes_the_row_away() {
    let fx = ExplorerFixture::new("trash");
    let trash_bin = ExplorerFixture::new("trash_bin");
    let mut model = ExplorerModel::new();
    let bin_root = trash_bin.root().to_path_buf();
    model.set_trash_handler(std::sync::Arc::new(move |path| {
        std::fs::symlink_metadata(path)
            .map_err(|_| hikari_workspace::explorer_model::ExplorerOpError::TrashFailed)?;
        let name = path
            .file_name()
            .ok_or(hikari_workspace::explorer_model::ExplorerOpError::TrashFailed)?;
        std::fs::rename(path, bin_root.join(name))
            .map_err(|_| hikari_workspace::explorer_model::ExplorerOpError::TrashFailed)
    }));
    model.set_folder(fx.root());
    let ep02 = row_named(&model, "ep02.ass").unwrap();
    model.set_current_row(Some(ep02));
    assert!(model.move_to_trash(&fx.at("ep02.ass")).is_ok());
    assert!(!fx.at("ep02.ass").exists());
    assert!(trash_bin.at("ep02.ass").exists());
    assert!(row_named(&model, "ep02.ass").is_none());
    assert_eq!(model.current_row(), Some(ep02));
    assert_eq!(model.current_path(), Some(fx.at("ep10.ass").as_path()));
    assert!(model.move_to_trash(&fx.at("missing.ass")).is_err());
}

#[test]
fn move_to_trash_error_leaves_file_and_row_intact() {
    let fx = ExplorerFixture::new("trash_fail_closed");
    let mut model = ExplorerModel::new();
    model.set_trash_handler(std::sync::Arc::new(|_| {
        Err(hikari_workspace::explorer_model::ExplorerOpError::TrashFailed)
    }));
    model.set_folder(fx.root());
    assert_eq!(
        model.move_to_trash(&fx.at("ep02.ass")),
        Err(hikari_workspace::explorer_model::ExplorerOpError::TrashFailed)
    );
    assert!(fx.at("ep02.ass").exists());
    assert!(row_named(&model, "ep02.ass").is_some());
}

// parity: ExplorerModelTests::newSubtitleFileWritesTheUntitledScript
#[test]
fn new_subtitle_file_writes_the_untitled_script() {
    let fx = ExplorerFixture::new("new_sub");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    let created = model
        .new_subtitle_file(&fx.at("raws"), "ep02.ass")
        .expect("create new subtitle file");
    assert_eq!(created, fx.at("raws/ep02.ass"));
    let bytes = std::fs::read(&created).expect("read created file");
    assert_eq!(bytes, DEFAULT_ASS_SCRIPT);
    assert!(
        model
            .row_at(row_named(&model, "raws").unwrap())
            .unwrap()
            .expanded
    );
    assert_eq!(model.current_path(), Some(created.as_path()));
    assert_eq!(
        model.new_subtitle_file(&fx.at("raws"), "ep02.ass"),
        Err(
            hikari_workspace::explorer_model::ExplorerOpError::InvalidName(
                hikari_workspace::explorer_model::NameProblem::AlreadyExists
            )
        )
    );
    assert_eq!(
        std::fs::read(&created).expect("existing file preserved"),
        DEFAULT_ASS_SCRIPT
    );
}

// parity: ExplorerModelTests::theTreeFollowsTheDisk
#[test]
fn the_tree_follows_the_disk() {
    let fx = ExplorerFixture::new("follow");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    model.set_expanded(row_named(&model, "raws").unwrap(), true);

    fx.touch("ep03.ass");
    model.notify_folder_changed(fx.root());
    model.rescan_pending();
    assert!(row_named(&model, "ep03.ass").is_some());

    fx.touch("raws/ep03.mkv");
    model.notify_folder_changed(&fx.at("raws"));
    model.rescan_pending();
    assert_eq!(
        model
            .row_at(row_named(&model, "ep03.mkv").unwrap())
            .unwrap()
            .depth,
        1
    );

    std::fs::remove_file(fx.at("ep01.ass")).expect("remove ep01.ass");
    model.notify_folder_changed(fx.root());
    model.rescan_pending();
    assert!(row_named(&model, "ep01.ass").is_none());

    std::fs::remove_dir_all(fx.at(".hikari")).expect("remove .hikari");
    model.notify_folder_changed(fx.root());
    model.rescan_pending();
    assert!(row_named(&model, "Project settings").is_none());

    std::fs::remove_dir_all(fx.at("raws")).expect("remove raws");
    model.notify_folder_changed(fx.root());
    model.rescan_pending();
    assert!(row_named(&model, "raws").is_none());

    fx.touch("raws/ep04.mkv");
    model.notify_folder_changed(fx.root());
    model.rescan_pending();
    let raws = row_named(&model, "raws").expect("raws recreated");
    assert!(model.row_at(raws).unwrap().expanded);
    assert!(row_named(&model, "ep04.mkv").is_some());
}

// parity: ExplorerModelTests::aRemovedOpenFolderLeavesItsParentEvenWhenOnlyItsOwnWatchHears
#[test]
fn a_removed_open_folder_leaves_its_parent_even_when_only_its_own_watch_hears() {
    let fx = ExplorerFixture::new("removed_open");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    model.set_expanded(row_named(&model, "raws").unwrap(), true);
    assert!(model.unwatch_path(fx.root()));
    std::fs::remove_dir_all(fx.at("raws")).expect("remove raws");
    model.notify_folder_changed(&fx.at("raws"));
    model.rescan_pending();
    assert!(row_named(&model, "raws").is_none());
}

// parity: ExplorerModelTests::aNewRootStartsOverAndNoRootIsEmpty
#[test]
fn a_new_root_starts_over_and_no_root_is_empty() {
    let fx = ExplorerFixture::new("new_root");
    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    model.set_expanded(row_named(&model, "fonts").unwrap(), true);
    model.set_current_row(Some(1));
    model.clear_folder();
    assert_eq!(model.count(), 0);
    assert_eq!(model.current_path(), None);

    model.set_folder(fx.root());
    assert!(
        !model
            .row_at(row_named(&model, "fonts").unwrap())
            .unwrap()
            .expanded
    );

    model.set_folder(fx.at("missing"));
    assert_eq!(model.count(), 0);
}

#[test]
fn scan_files_caps_directory_depth() {
    let fx = ExplorerFixture::new("dc");
    let mut deep = fx.root().to_path_buf();
    for depth in 0..66 {
        deep.push("d");
        std::fs::create_dir_all(&deep).expect("create nested dir");
        if depth == 2 {
            std::fs::write(deep.join("shallow.ass"), b"").expect("write shallow");
        }
    }
    std::fs::write(deep.join("deep.ass"), b"").expect("write deep");

    let mut model = ExplorerModel::new();
    model.set_folder(fx.root());
    let scanned: Vec<String> = model.scan_files().into_iter().map(|f| f.name).collect();
    assert!(scanned.contains(&String::from("shallow.ass")));
    assert!(!scanned.contains(&String::from("deep.ass")));
}

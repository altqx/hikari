use std::fs;

use hikari_vcs::{
    AttributesCommit, LeftBecause, LeftFile, find_git_executable, install_gitattributes_and_drivers,
};

use crate::guards_tests::Repo;

/// Git for Windows converts line endings by default.
#[test]
fn installing_the_drivers_restores_unchanged_subtitles_and_touches_no_work() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    git.config_set_local(root, "core.autocrlf", "true").unwrap();
    let converted = "one\r\ntwo\r\n";
    let names = [
        "[v2] a.ass",
        "b.hss",
        "edited.ass",
        "open.ass",
        "staged.ass",
        "notes.txt",
    ];
    repo.write(".gitattributes", "* text=auto\n");
    for name in names {
        repo.write(name, converted);
    }
    repo.commit(&[".gitattributes"]);
    repo.commit(&names);
    repo.write("edited.ass", "one\r\nmine\r\n");
    repo.write("staged.ass", "one\r\nstaged\r\n");
    git.stage_files(root, &["staged.ass"]).unwrap();
    repo.write("new.ass", converted);

    let exe = find_git_executable(None, None).unwrap();
    let done =
        install_gitattributes_and_drivers(git, root, &exe, &|path| path.ends_with("open.ass"))
            .unwrap();

    assert_eq!(done.commit, AttributesCommit::Done);
    assert_eq!(done.line_ends.problem, None);
    assert_eq!(done.line_ends.checked_out, ["[v2] a.ass", "b.hss"]);
    let left = |path: &str, because| LeftFile {
        path: path.to_owned(),
        because,
    };
    let mut seen = done.line_ends.left;
    seen.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(
        seen,
        [
            left("edited.ass", LeftBecause::HasChanges),
            left("open.ass", LeftBecause::HasUnsavedEdits),
            left("staged.ass", LeftBecause::HasChanges),
        ]
    );
    for (name, text) in [
        ("[v2] a.ass", "one\ntwo\n"),
        ("b.hss", "one\ntwo\n"),
        ("edited.ass", "one\r\nmine\r\n"),
        ("open.ass", converted),
        ("staged.ass", "one\r\nstaged\r\n"),
        ("new.ass", converted),
        ("notes.txt", converted),
    ] {
        assert_eq!(repo.read(name), text, "{name}");
    }
    assert!(repo.entry("[v2] a.ass").is_none() && repo.entry("b.hss").is_none());
    assert!(
        repo.is_staged("staged.ass"),
        "only .gitattributes is committed"
    );
    assert!(!root.join(".git/hikari-line-endings").exists());

    fs::write(root.join("b.hss"), "one\ndiscarded\n").unwrap();
    git.discard_files(root, &["b.hss"]).unwrap();
    assert_eq!(repo.read("b.hss"), "one\ntwo\n");
}

#[test]
fn a_new_repository_keeps_line_ends_from_the_start() {
    let repo = Repo::new();
    let root = repo.root.join("new");
    fs::create_dir_all(&root).unwrap();
    let old: &[u8] = b"# caf\xe9\r\n*.png binary\r\n";
    fs::write(root.join(".gitattributes"), old).unwrap();
    repo.engine.start_repository(&root, None).unwrap();

    let written = fs::read(root.join(".gitattributes")).unwrap();
    assert!(written.starts_with(old));
    let added = String::from_utf8(written[old.len()..].to_vec()).unwrap();
    assert_eq!(
        added,
        "*.ass -text\r\n*.hss text eol=lf linguist-language=HikariSub-Source\r\n"
    );
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_replaced_is_named_and_keeps_its_text() {
    use std::os::unix::fs::PermissionsExt as _;

    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    git.config_set_local(root, "core.autocrlf", "true").unwrap();
    let folder = root.join("closed");
    fs::create_dir_all(&folder).unwrap();
    let names = ["a.ass", "closed/b.ass", "z.ass"];
    for name in names {
        repo.write(name, "one\r\n");
    }
    repo.commit(&names);

    let allow = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o555);
    let exe = find_git_executable(None, None).unwrap();
    let done = install_gitattributes_and_drivers(git, root, &exe, &|_| false);
    allow(0o755);

    let done = done.unwrap();
    assert_eq!(done.line_ends.checked_out, ["a.ass", "z.ass"]);
    assert_eq!(
        done.line_ends.left,
        [LeftFile {
            path: "closed/b.ass".to_owned(),
            because: LeftBecause::CheckOutFailed,
        }]
    );
    assert_eq!(repo.read("closed/b.ass"), "one\r\n");
    assert_eq!(done.commit, AttributesCommit::Done);
}

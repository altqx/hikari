use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_workspace::legacy_dir::{self, LegacyDirFlags, match_wild};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-legacy-dir-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn touch(&self, name: &str) {
        std::fs::write(self.0.join(name), b"x").expect("touch file");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn names(folder: &Path, listed: Option<Vec<PathBuf>>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(paths) = listed {
        for path in paths {
            assert_eq!(path.parent(), Some(folder));
            out.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    out
}

// parity: LegacyMatchWild.PortsWxMatchWild
#[test]
fn ports_wx_match_wild() {
    assert!(match_wild("*.dic", "en_US.dic", true));
    assert!(match_wild("*.dic", "a.b.dic", true));
    assert!(!match_wild("*.dic", "x.dicx", true));
    assert!(!match_wild("*.dic", "EN.DIC", true));
    assert!(!match_wild("*.dic", ".hidden.dic", true));
    assert!(match_wild("*.dic", ".hidden.dic", false));
    assert!(match_wild("?.dic", "\u{1F600}.dic", true));
    assert!(!match_wild("?.dic", ".dic", false));
    assert!(match_wild("a\\*", "a*", true));
    assert!(!match_wild("a\\*", "ab", true));
    assert!(!match_wild("a\\", "a", true));
    assert!(match_wild("a*", "a", true));
    assert!(match_wild("*", "anything", true));
    assert!(!match_wild("*", "", true));
    assert!(match_wild("", "", true));
    assert!(!match_wild("[a].ass", "a.ass", true));
    assert!(match_wild("[a].ass", "[a].ass", true));
}

// parity: LegacyDir.AMissingFolderIsNotOpened
#[test]
fn a_missing_folder_is_not_opened() {
    let dir = TempDir::new("missing");
    assert!(
        legacy_dir::entries(&dir.path().join("missing"), "*.dic", LegacyDirFlags::FILES).is_none()
    );
    dir.touch("file.dic");
    assert!(legacy_dir::entries(&dir.path().join("file.dic"), "", LegacyDirFlags::FILES).is_none());
}

#[cfg(windows)]
fn system_order(folder: &Path) -> Vec<String> {
    std::fs::read_dir(folder)
        .expect("read_dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

// parity: LegacyDir.WindowsListsAsFindFirstFileWithWxsLongNameCheck
#[cfg(windows)]
#[test]
fn windows_lists_as_find_first_file_with_wxs_long_name_check() {
    use std::process::Command;

    let dir = TempDir::new("win");
    dir.touch("b.dic");
    dir.touch("A.DIC");
    dir.touch("x.dicx");
    dir.touch("readme.txt");
    dir.touch("hidden.dic");
    dir.touch("system.dic");
    std::fs::create_dir_all(dir.path().join("folder.dic")).expect("create folder");
    assert!(
        Command::new("attrib")
            .arg("+H")
            .arg(dir.path().join("hidden.dic"))
            .status()
            .expect("run attrib +H")
            .success()
    );
    assert!(
        Command::new("attrib")
            .arg("+S")
            .arg(dir.path().join("system.dic"))
            .status()
            .expect("run attrib +S")
            .success()
    );

    let raw = system_order(dir.path());
    let expected_visible: Vec<String> = raw
        .iter()
        .filter(|name| *name == "b.dic" || *name == "A.DIC")
        .cloned()
        .collect();
    assert_eq!(
        names(
            dir.path(),
            legacy_dir::entries(dir.path(), "*.dic", LegacyDirFlags::FILES),
        ),
        expected_visible
    );

    let expected_with_hidden: Vec<String> = raw
        .iter()
        .filter(|name| {
            matches!(
                name.as_str(),
                "b.dic" | "A.DIC" | "hidden.dic" | "system.dic"
            )
        })
        .cloned()
        .collect();
    assert_eq!(
        names(
            dir.path(),
            legacy_dir::entries(
                dir.path(),
                "*.dic",
                LegacyDirFlags::FILES | LegacyDirFlags::HIDDEN,
            ),
        ),
        expected_with_hidden
    );
    assert_eq!(
        names(
            dir.path(),
            legacy_dir::entries(dir.path(), "", LegacyDirFlags::DIRS),
        ),
        vec!["folder.dic"]
    );
}

#[cfg(unix)]
fn readdir_order(folder: &Path) -> Vec<String> {
    std::fs::read_dir(folder)
        .expect("read_dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

// parity: LegacyDir.LinuxListsInReaddirOrderWithWxMatchWild
#[cfg(unix)]
#[test]
fn linux_lists_in_readdir_order_with_wx_match_wild() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new("unix");
    for name in [
        "b.dic",
        "a.dic",
        "c.dic",
        "EN.DIC",
        "x.dicx",
        ".hidden.dic",
        "notes.txt",
        "z.dic",
    ] {
        dir.touch(name);
    }
    std::fs::create_dir_all(dir.path().join("folder.dic")).expect("create folder.dic");
    std::fs::create_dir_all(dir.path().join(".hiddenfolder")).expect("create .hiddenfolder");
    symlink(dir.path().join("folder.dic"), dir.path().join("link.dic")).expect("dir symlink");
    symlink(dir.path().join("nowhere"), dir.path().join("broken.dic")).expect("broken symlink");

    let order = readdir_order(dir.path());
    let pick = |keep: fn(&str) -> bool| -> Vec<String> {
        order.iter().filter(|n| keep(n)).cloned().collect()
    };

    assert_eq!(
        names(
            dir.path(),
            legacy_dir::entries(dir.path(), "*.dic", LegacyDirFlags::FILES),
        ),
        pick(|n| matches!(n, "b.dic" | "a.dic" | "c.dic" | "z.dic" | "broken.dic"))
    );
    assert_eq!(
        names(
            dir.path(),
            legacy_dir::entries(
                dir.path(),
                "*.dic",
                LegacyDirFlags::FILES | LegacyDirFlags::HIDDEN,
            ),
        ),
        pick(|n| matches!(
            n,
            "b.dic" | "a.dic" | "c.dic" | "z.dic" | "broken.dic" | ".hidden.dic"
        ))
    );
    assert_eq!(
        names(
            dir.path(),
            legacy_dir::entries(dir.path(), "", LegacyDirFlags::DIRS),
        ),
        pick(|n| matches!(n, "folder.dic" | "link.dic"))
    );
    assert_eq!(
        names(
            dir.path(),
            legacy_dir::entries(
                dir.path(),
                "",
                LegacyDirFlags::DIRS | LegacyDirFlags::HIDDEN,
            ),
        ),
        pick(|n| matches!(n, "folder.dic" | "link.dic" | ".hiddenfolder"))
    );
    assert_eq!(
        names(
            dir.path(),
            legacy_dir::entries(
                dir.path(),
                "",
                LegacyDirFlags::FILES | LegacyDirFlags::DIRS | LegacyDirFlags::HIDDEN,
            ),
        ),
        order
    );
}

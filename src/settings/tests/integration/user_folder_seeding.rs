#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_settings::{MANIFEST_NAME, OldAppFolders, SeedReport, UserFolder, UserFolderEnv};
use sha2::{Digest, Sha256};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-user-folder-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn join(&self, rel: &str) -> PathBuf {
        let mut p = self.0.clone();
        for seg in rel.split('/') {
            if !seg.is_empty() {
                p.push(seg);
            }
        }
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkpath");
    }
    fs::write(path, bytes).expect("write");
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn bundle(program: &Path, files: &[(&str, &[u8])]) {
    let mut manifest = String::new();
    for &(rel, bytes) in files {
        let mut dest = program.to_path_buf();
        for seg in rel.split('/') {
            dest.push(seg);
        }
        write_file(&dest, bytes);
        manifest.push_str(&format!("{} {rel}\n", sha256_hex(bytes)));
    }
    write_file(&program.join(MANIFEST_NAME), manifest.as_bytes());
}

fn seed(folder: &UserFolder, program: &Path) -> SeedReport {
    folder
        .seed_automation(program)
        .and(folder.seed_dictionaries(program))
}

fn entries(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(base: &Path, cur: &Path, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(cur) else {
            return;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let rel = p
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push(rel);
            if p.is_dir() {
                walk(base, &p, out);
            }
        }
    }
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn bundled_paths_map_into_the_layout() {
    assert_eq!(
        UserFolder::seeded_path("Automation/automation/Autoload/strip-tags.lua").as_deref(),
        Some("automation/autoload/strip-tags.lua")
    );
    assert_eq!(
        UserFolder::seeded_path("Automation/automation/Include/l0/DependencyControl.moon")
            .as_deref(),
        Some("automation/include/l0/DependencyControl.moon")
    );
    assert_eq!(
        UserFolder::seeded_path("Dictionary/en_US.dic").as_deref(),
        Some("dictionaries/en_US.dic")
    );
    assert_eq!(
        UserFolder::seeded_path("Dictionary/en_US.aff").as_deref(),
        Some("dictionaries/en_US.aff")
    );
    assert_eq!(
        UserFolder::seeded_path("Dictionary/unidic-lite/sys.dic"),
        None
    );
    assert_eq!(UserFolder::seeded_path("Dictionary/README"), None);
    assert_eq!(UserFolder::seeded_path("Themes/Dark.txt"), None);
    assert_eq!(
        UserFolder::seeded_path("Automation/automation/Autoload/"),
        None
    );
    assert_eq!(
        UserFolder::seeded_path("Automation/automation/Include/../../../evil.lua"),
        None
    );
}

#[test]
fn seeding_copies_updates_and_keeps() {
    let program = TempDir::new("seed-prog");
    let user = TempDir::new("seed-user");
    let folder = UserFolder::new(user.path().to_path_buf(), user.join("cache"));
    let a = "Automation/automation/Autoload/a.lua";
    let b = "Automation/automation/Include/l0/b.moon";
    let dic = "Dictionary/en_US.dic";
    bundle(program.path(), &[(a, b"a 1"), (b, b"b 1"), (dic, b"dic 1")]);

    let r = seed(&folder, program.path());
    assert_eq!(
        r.copied,
        vec![
            "automation/autoload/a.lua",
            "automation/include/l0/b.moon",
            "dictionaries/en_US.dic"
        ]
    );
    assert!(r.updated.is_empty() && r.kept.is_empty() && r.failed.is_empty());
    assert_eq!(
        fs::read(user.join("automation/autoload/a.lua")).unwrap(),
        b"a 1"
    );
    assert_eq!(
        fs::read(user.join("dictionaries/en_US.dic")).unwrap(),
        b"dic 1"
    );

    fs::remove_file(user.join("automation/include/l0/b.moon")).unwrap();
    write_file(&user.join("automation/autoload/a.lua"), b"mine");
    let r = seed(&folder, program.path());
    assert_eq!(r.copied, vec!["automation/include/l0/b.moon"]);
    assert!(r.updated.is_empty() && r.kept.is_empty());
    assert_eq!(
        fs::read(user.join("automation/autoload/a.lua")).unwrap(),
        b"mine"
    );

    bundle(program.path(), &[(a, b"a 2"), (b, b"b 2"), (dic, b"dic 2")]);
    let r = seed(&folder, program.path());
    assert!(r.copied.is_empty());
    assert_eq!(
        r.updated,
        vec!["automation/include/l0/b.moon", "dictionaries/en_US.dic"]
    );
    assert_eq!(r.kept, vec!["automation/autoload/a.lua"]);
    assert_eq!(
        fs::read(user.join("automation/autoload/a.lua")).unwrap(),
        b"mine"
    );
    assert_eq!(
        fs::read(user.join("automation/include/l0/b.moon")).unwrap(),
        b"b 2"
    );
    assert_eq!(
        fs::read(user.join("dictionaries/en_US.dic")).unwrap(),
        b"dic 2"
    );

    let r = seed(&folder, program.path());
    assert!(r.copied.is_empty() && r.updated.is_empty() && r.kept.is_empty());

    write_file(&user.join("automation/autoload/a.lua"), b"a 3");
    bundle(program.path(), &[(a, b"a 3"), (b, b"b 2"), (dic, b"dic 2")]);
    let r = seed(&folder, program.path());
    assert!(r.copied.is_empty() && r.updated.is_empty() && r.kept.is_empty());
    bundle(program.path(), &[(a, b"a 4"), (b, b"b 2"), (dic, b"dic 2")]);
    let r = seed(&folder, program.path());
    assert_eq!(r.updated, vec!["automation/autoload/a.lua"]);
    assert_eq!(
        fs::read(user.join("automation/autoload/a.lua")).unwrap(),
        b"a 4"
    );
}

#[test]
fn an_update_from_the_qt_app_replaces_untouched_files_and_keeps_changed_ones() {
    let program = TempDir::new("beta6-prog");
    let user = TempDir::new("beta6-user");
    let folder = UserFolder::new(user.path().to_path_buf(), user.join("cache"));
    let mut record = format!("{} *\n", sha256_hex(b"the listing of beta.6"));
    for (rel, bundled, now) in [
        ("automation/autoload/untouched.lua", "old", "old"),
        ("automation/autoload/changed.lua", "old", "mine"),
        ("automation/include/dropped.lua", "old", "old"),
        ("automation/include/dropped-changed.lua", "old", "mine"),
        ("dictionaries/en_US.dic", "old", "old"),
        ("dictionaries/de_DE.dic", "old", "old"),
    ] {
        write_file(&user.join(rel), now.as_bytes());
        record.push_str(&format!("{} {rel}\n", sha256_hex(bundled.as_bytes())));
    }
    write_file(&user.join("automation/autoload/own.lua"), b"own");
    write_file(&user.join(".bundled-files"), record.as_bytes());
    bundle(
        program.path(),
        &[
            ("Automation/automation/Autoload/untouched.lua", b"new"),
            ("Automation/automation/Autoload/changed.lua", b"new"),
            ("Dictionary/en_US.dic", b"new"),
        ],
    );
    let read = |rel: &str| fs::read_to_string(user.join(rel)).ok();

    let scripts = folder.seed_automation(program.path());
    assert_eq!(scripts.updated, vec!["automation/autoload/untouched.lua"]);
    assert_eq!(scripts.kept, vec!["automation/autoload/changed.lua"]);
    assert_eq!(scripts.removed, vec!["automation/include/dropped.lua"]);
    assert!(scripts.copied.is_empty() && scripts.failed.is_empty());
    assert_eq!(
        read("automation/autoload/changed.lua").as_deref(),
        Some("mine")
    );
    assert_eq!(
        read("automation/include/dropped-changed.lua").as_deref(),
        Some("mine")
    );
    assert_eq!(read("automation/autoload/own.lua").as_deref(), Some("own"));
    assert_eq!(read("dictionaries/de_DE.dic").as_deref(), Some("old"));

    let dictionaries = folder.seed_dictionaries(program.path());
    assert_eq!(dictionaries.updated, vec!["dictionaries/en_US.dic"]);
    assert_eq!(dictionaries.removed, vec!["dictionaries/de_DE.dic"]);
    assert_eq!(seed(&folder, program.path()), SeedReport::default());
}

#[test]
fn a_listing_without_dictionaries_leaves_the_seeded_ones() {
    let program = TempDir::new("no-dic-prog");
    let user = TempDir::new("no-dic-user");
    let folder = UserFolder::new(user.path().to_path_buf(), user.join("cache"));
    let script = "Automation/automation/Autoload/a.lua";
    bundle(
        program.path(),
        &[(script, b"1"), ("Dictionary/en_US.dic", b"1")],
    );
    seed(&folder, program.path());
    bundle(program.path(), &[(script, b"2")]);
    assert!(seed(&folder, program.path()).removed.is_empty());
    assert!(user.join("dictionaries/en_US.dic").exists());
}

#[test]
fn a_large_read_only_bundled_file_seeds_whole() {
    let program = TempDir::new("ro-prog");
    let user = TempDir::new("ro-user");
    let folder = UserFolder::new(user.path().to_path_buf(), user.join("cache"));
    let dic = "Dictionary/en_GB.dic";
    let mut words = Vec::new();
    let mut i = 0;
    while words.len() < 300_000 {
        words.extend_from_slice(format!("word{i}\n").as_bytes());
        i += 1;
    }
    bundle(program.path(), &[(dic, &words)]);
    let bundled = program.join(dic);
    let orig_perms = fs::metadata(&bundled).unwrap().permissions();
    let mut ro = orig_perms.clone();
    ro.set_readonly(true);
    fs::set_permissions(&bundled, ro).unwrap();

    let r = seed(&folder, program.path());
    fs::set_permissions(&bundled, orig_perms).unwrap();
    assert_eq!(r.copied, vec!["dictionaries/en_GB.dic"]);
    let seeded = user.join("dictionaries/en_GB.dic");
    assert_eq!(fs::read(&seeded).unwrap(), words);
    assert!(!fs::metadata(&seeded).unwrap().permissions().readonly());
    assert!(!user.join("dictionaries/en_GB.dic.hikari-part").exists());
}

#[test]
fn a_failed_update_is_retried() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let program = TempDir::new("retry-prog");
        let user = TempDir::new("retry-user");
        let folder = UserFolder::new(user.path().to_path_buf(), user.join("cache"));
        let a = "Automation/automation/Include/BM/BadMutex/a.so";
        bundle(program.path(), &[(a, b"a 1")]);
        assert_eq!(seed(&folder, program.path()).copied.len(), 1);
        bundle(program.path(), &[(a, b"a 2")]);

        let locked = user.join("automation/include/BM/BadMutex");
        let orig = fs::metadata(&locked).unwrap().permissions();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
        let probe = locked.join("probe");
        if fs::write(&probe, b"").is_ok() {
            let _ = fs::remove_file(&probe);
            let _ = fs::set_permissions(&locked, orig);
            return;
        }
        let r = seed(&folder, program.path());
        fs::set_permissions(&locked, orig).unwrap();
        assert_eq!(r.failed, vec!["automation/include/BM/BadMutex/a.so"]);
        let r = seed(&folder, program.path());
        assert_eq!(r.updated, vec!["automation/include/BM/BadMutex/a.so"]);
        assert_eq!(
            fs::read(user.join("automation/include/BM/BadMutex/a.so")).unwrap(),
            b"a 2"
        );
    }
}

#[test]
fn a_user_folder_with_settings_is_recorded_as_moved_into() {
    let home = TempDir::new("with-settings");
    let config = home.join("old-config");
    let folder = UserFolder::new(home.join("user"), home.join("cache"));
    write_file(&folder.settings_file(), b"mine");
    write_file(&config.join("hikari.ini"), b"older");
    let old = OldAppFolders {
        config: Some(config.clone()),
        data: None,
        ..Default::default()
    };
    let first = folder.move_in(&old, false);
    assert!(first.from.is_empty());
    assert_eq!(first.earlier_settings, Some(config.clone()));
    fs::remove_file(folder.settings_file()).unwrap();
    assert!(folder.move_in(&old, false).from.is_empty());
    assert_eq!(fs::read(config.join("hikari.ini")).unwrap(), b"older");
}

#[test]
fn a_new_portable_copy_names_the_normal_profile_once_and_changes_neither() {
    let home = TempDir::new("portable-other-profile");
    let program = home.join("program");
    let env = UserFolderEnv {
        portable: true,
        program_folder: Some(program.clone()),
        windows: cfg!(windows),
        app_data: Some(home.join("config").to_string_lossy().into_owned()),
        xdg_config_home: Some(home.join("config").to_string_lossy().into_owned()),
        xdg_data_home: Some(home.join("data").to_string_lossy().into_owned()),
        ..Default::default()
    };
    let profile = home.join("config").join(if cfg!(windows) {
        "HikariSub"
    } else {
        "hikarisub"
    });
    write_file(&profile.join("settings.toml"), b"theirs");
    let folder = UserFolder::locate(&env);
    let old = OldAppFolders::of(&env);

    let first = folder.move_in(&old, true);
    assert_eq!(first.normal_profile, Some(profile.clone()));
    assert!(first.from.is_empty());
    assert_eq!(
        entries(folder.root()),
        vec![".old-folders", ".settings.lock"]
    );
    assert_eq!(entries(&profile), vec!["settings.toml"]);
    assert_eq!(fs::read(profile.join("settings.toml")).unwrap(), b"theirs");
    assert_eq!(folder.move_in(&old, true).normal_profile, None);
}

#[test]
fn windows_left_overs_are_named_old() {
    let home = TempDir::new("win-old");
    let env = UserFolderEnv {
        windows: true,
        app_data: Some(home.join("Roaming").to_string_lossy().into_owned()),
        local_app_data: Some(home.join("Local").to_string_lossy().into_owned()),
        ..Default::default()
    };
    let folder = UserFolder::locate(&env);
    let old = OldAppFolders::of(&env);
    let old_cfg = old.config.clone().unwrap();
    let old_data = old.data.clone().unwrap();
    assert_eq!(old_data, folder.root().join("HikariSub"));

    let scripts = old_data.join("Automation").join("automation");
    write_file(&old_cfg.join("hikari.ini"), b"settings");
    write_file(
        &old_data.join("Recovery").join("sessions").join("s.json"),
        b"session",
    );
    write_file(
        &scripts
            .join("include")
            .join("l0")
            .join("DependencyControl.moon"),
        b"0.8.1",
    );

    let r = folder.move_in(&old, false);
    assert_eq!(r.from, vec![old_cfg.clone(), old_data.clone()]);
    let renamed = folder.root().join("old-HikariSub");
    let expected_kept = renamed
        .join("Automation")
        .join("automation")
        .join("include")
        .join("l0")
        .join("DependencyControl.moon");
    assert_eq!(r.kept_back, vec![expected_kept.clone()]);
    assert_eq!(fs::read(&expected_kept).unwrap(), b"0.8.1");
    assert!(!old_data.exists());
    assert_eq!(
        fs::read(folder.recovery().join("sessions").join("s.json")).unwrap(),
        b"session"
    );
    assert_eq!(
        fs::read(folder.root().join("hikari.ini")).unwrap(),
        b"settings"
    );

    let other = TempDir::new("win-clean");
    let env2 = UserFolderEnv {
        windows: true,
        app_data: Some(other.join("Roaming").to_string_lossy().into_owned()),
        local_app_data: Some(other.join("Local").to_string_lossy().into_owned()),
        ..Default::default()
    };
    let clean = UserFolder::locate(&env2);
    write_file(
        &clean
            .root()
            .join("HikariSub")
            .join("Recovery")
            .join("s.json"),
        b"session",
    );
    assert!(
        clean
            .move_in(&OldAppFolders::of(&env2), false)
            .kept_back
            .is_empty()
    );
    assert_eq!(
        entries(clean.root()),
        vec![
            ".old-folders",
            ".settings.lock",
            "recovery",
            "recovery/s.json"
        ]
    );
}

#[test]
fn an_interrupted_move_is_finished_by_one_of_two_copies_and_retries_what_failed() {
    let home = TempDir::new("interrupted");
    let env = UserFolderEnv {
        windows: true,
        app_data: Some(home.join("Roaming").to_string_lossy().into_owned()),
        local_app_data: Some(home.join("Local").to_string_lossy().into_owned()),
        ..Default::default()
    };
    let folder = UserFolder::locate(&env);
    let old = OldAppFolders::of(&env);
    let config = old.config.clone().unwrap();
    let root = folder.root();
    let read = |path: PathBuf| fs::read_to_string(path).ok();

    write_file(&root.join(".old-folders-started"), b"");
    write_file(&root.join("hikari.ini"), b"moved before");
    write_file(&root.join("dictionaries/user.dic.hikari-part"), b"ha");
    write_file(&config.join("Dictionary/user.dic"), b"half");
    write_file(&config.join("FontCatalogs1.txt"), b"fonts");
    write_file(&root.join("catalogs"), b"in the way");
    write_file(&config.join("layouts.json"), b"old layouts");
    write_file(&root.join("presets/layouts.json"), b"new layouts");
    write_file(&root.join("old-HikariSub/Recovery/s.json"), b"session");

    let reports = std::thread::scope(|scope| {
        let copies = [(); 2].map(|()| scope.spawn(|| folder.move_in(&old, false)));
        copies.map(|copy| copy.join().unwrap())
    });
    assert!(reports.iter().any(|report| report.any_moved));
    assert_eq!(read(root.join("hikari.ini")).unwrap(), "moved before");
    assert_eq!(read(root.join("dictionaries/user.dic")).unwrap(), "half");
    assert_eq!(read(root.join("recovery/s.json")).unwrap(), "session");
    assert_eq!(
        read(root.join("presets/layouts.json")).unwrap(),
        "new layouts"
    );
    assert_eq!(read(config.join("layouts.json")).unwrap(), "old layouts");
    assert_eq!(read(config.join("FontCatalogs1.txt")).unwrap(), "fonts");
    assert!(!root.join(".old-folders").exists());

    write_file(&folder.settings_file(), b"saved since");
    fs::remove_file(root.join("presets/layouts.json")).unwrap();
    fs::remove_file(root.join("catalogs")).unwrap();
    let retried = folder.move_in(&old, false);
    assert!(retried.any_moved && retried.failed.is_empty() && retried.left_over.is_empty());
    assert_eq!(
        read(root.join("catalogs/FontCatalogs1.txt")).unwrap(),
        "fonts"
    );
    assert_eq!(read(config.join("layouts.json")).unwrap(), "old layouts");
    assert!(root.join(".old-folders").exists());
    assert!(!root.join(".old-folders-started").exists());
}

#[test]
fn tampered_seed_record_and_oversized_manifest_cannot_escape_user_folder() {
    let sandbox = TempDir::new("seed-escape");
    let program = TempDir::new("seed-escape-prog");
    let user_root = sandbox.join("user");
    fs::create_dir_all(&user_root).unwrap();
    let outside = sandbox.join("outside.txt");
    write_file(&outside, b"do not delete");

    let outside_hash = sha256_hex(b"do not delete");
    let tampered = format!(
        "0000000000000000000000000000000000000000000000000000000000000000 *\n\
         {outside_hash} ../outside.txt\n\
         {outside_hash} /etc/passwd\n\
         {outside_hash} C:\\Windows\\win.ini\n\
         {outside_hash} automation\\autoload\\bad.lua\n"
    );
    write_file(&user_root.join(".bundled-files"), tampered.as_bytes());
    bundle(
        program.path(),
        &[("Automation/automation/Autoload/ok.lua", b"ok")],
    );

    let folder = UserFolder::new(user_root.clone(), sandbox.join("cache"));
    let report = seed(&folder, program.path());
    assert_eq!(report.copied, vec!["automation/autoload/ok.lua"]);
    assert!(report.removed.is_empty());
    assert_eq!(fs::read(&outside).unwrap(), b"do not delete");

    assert!(UserFolder::seeded_path("Automation/automation/Autoload/../escape.lua").is_none());
    assert!(UserFolder::seeded_path("Automation/automation/Autoload/a\\b.lua").is_none());
    assert!(UserFolder::seeded_path("Automation/automation/Autoload/a\0b.lua").is_none());
    assert!(UserFolder::seeded_path("Automation/automation/Autoload/a//b.lua").is_none());
    assert!(UserFolder::seeded_path("Automation/automation/Autoload/C:evil.lua").is_none());

    let huge_prog = TempDir::new("huge-manifest");
    write_file(
        &huge_prog.join(MANIFEST_NAME),
        &vec![b'a'; 1024 * 1024 + 64],
    );
    let huge_report = seed(&folder, huge_prog.path());
    assert!(huge_report.copied.is_empty());
    assert!(huge_report.removed.is_empty());
}

#[test]
fn move_in_moves_links_without_touching_what_they_point_to_and_caps_depth() {
    let sandbox = TempDir::new("move-safety");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let config = sandbox.join("old-config");
        let data = sandbox.join("old-data");
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&data).unwrap();
        write_file(&sandbox.join("dotfiles/hikari.ini"), b"ok");
        symlink("../dotfiles/hikari.ini", config.join("hikari.ini")).unwrap();
        let outside = sandbox.join("outside");
        write_file(&outside.join("secret.txt"), b"keep outside");
        write_file(&outside.join("dir/nested.txt"), b"keep dir");
        symlink(outside.join("secret.txt"), config.join("link-file.txt")).unwrap();
        symlink("../outside/dir", config.join("link-dir")).unwrap();
        symlink(outside.join("dir"), data.join("Automation")).unwrap();

        let folder = UserFolder::new(sandbox.join("user"), sandbox.join("cache"));
        let report = folder.move_in(
            &OldAppFolders {
                config: Some(config.clone()),
                data: Some(data.clone()),
                ..Default::default()
            },
            false,
        );
        assert_eq!(report.linked_scripts, vec![data.join("Automation")]);
        let linked = ["hikari.ini", "link-file.txt"].map(|name| config.join(name));
        assert_eq!(report.left_over, linked);
        assert!(report.failed.is_empty());
        let copy = folder.root().join("link-file.txt");
        assert!(fs::symlink_metadata(&copy).unwrap().is_file());
        assert_eq!(fs::read(&copy).unwrap(), b"keep outside");
        assert!(fs::symlink_metadata(config.join("link-dir")).is_err());
        assert_eq!(
            fs::canonicalize(folder.root().join("link-dir")).unwrap(),
            fs::canonicalize(outside.join("dir")).unwrap()
        );
        assert!(!folder.root().join("Automation").exists());
        assert_eq!(
            fs::read(outside.join("secret.txt")).unwrap(),
            b"keep outside"
        );
        assert_eq!(
            fs::read(outside.join("dir/nested.txt")).unwrap(),
            b"keep dir"
        );
        let ini = folder.root().join("hikari.ini");
        assert!(fs::symlink_metadata(&ini).unwrap().is_file());
        assert_eq!(fs::read(&ini).unwrap(), b"ok");

        let full = UserFolder::new(sandbox.join("full"), sandbox.join("cache"));
        write_file(&sandbox.join("full"), b"no folder can be made here");
        let nothing_moved = full.move_in(
            &OldAppFolders {
                config: Some(config.clone()),
                ..Default::default()
            },
            false,
        );
        assert_eq!(nothing_moved.failed, vec![config.clone()]);
    }

    let deep_root = sandbox.join("deep-config");
    let deep_user = UserFolder::new(sandbox.join("deep-user"), sandbox.join("deep-cache"));
    let mut src_cursor = deep_root.join("nest");
    let mut dst_cursor = deep_user.root().join("nest");
    for i in 0..70 {
        let seg = format!("d{i}");
        src_cursor = src_cursor.join(&seg);
        dst_cursor = dst_cursor.join(&seg);
    }
    write_file(&src_cursor.join("leaf.txt"), b"deep");
    fs::create_dir_all(&dst_cursor).unwrap();

    let deep_report = deep_user.move_in(
        &OldAppFolders {
            config: Some(deep_root),
            data: None,
            ..Default::default()
        },
        false,
    );
    assert!(!deep_report.failed.is_empty());
}

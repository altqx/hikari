#![forbid(unsafe_code)]

use hikari_minisign::sha256_hex;
use hikari_updates::{
    APPLY_BAD_ARGUMENTS, APPLY_FAILED, APPLY_MISMATCH, APPLY_NO_SUMS, APPLY_OK, ApplyEnv,
    ApplyRequest, DELETE, FILE_ADD_SUBDIRECTORY, FILE_APPEND_DATA, FILE_DELETE_CHILD,
    FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_WRITE_DATA, TreeEntry, WRITE_DAC, WRITE_OWNER,
    apply, command_line, is_protected, parse_apply_arguments, parse_windows_command_line,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const VERSION: &str = "0.2.0";
const ASSET: &str = "HikariSub-0.2.0-windows-x64-setup.exe";
const OFFICIAL: &[u8] = b"the release's own installer";
const FORGED: &[u8] = b"an installer someone else made";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-updates-apply-{}-{n}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn listed(bytes: &[u8], name: &str) -> String {
    format!(
        "{}  {name}\n{}  hikarisub-0.2.0-linux-amd64.deb\n",
        sha256_hex(bytes),
        "b".repeat(64)
    )
}

struct Fixture {
    _root: TempDir,
    staging: PathBuf,
    file: PathBuf,
}

impl Fixture {
    fn new(name: &str, content: &[u8]) -> Self {
        let root = TempDir::new(name);
        let downloads = root.path().join("downloads");
        let staging = root.path().join("staging");
        fs::create_dir_all(&downloads).unwrap();
        fs::create_dir_all(&staging).unwrap();
        let file = downloads.join(ASSET);
        fs::write(&file, content).unwrap();
        Self {
            _root: root,
            staging,
            file,
        }
    }

    fn request(&self) -> ApplyRequest {
        ApplyRequest {
            version: VERSION.to_owned(),
            file: format!(r"C:\Downloads\{ASSET}"),
            pid: 4242,
            relaunch: true,
        }
    }

    fn staged_folders(&self) -> usize {
        fs::read_dir(&self.staging)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("HikariSub-update-")
            })
            .count()
    }
}

struct FakeDisk {
    rights: BTreeMap<String, u32>,
    folders: BTreeMap<String, Vec<TreeEntry>>,
}

impl FakeDisk {
    fn is_protected(&self, dir: &str) -> bool {
        is_protected(dir, &|path| self.rights.get(path).copied(), &|folder| {
            self.folders.get(folder).cloned()
        })
    }
}

fn program_files() -> FakeDisk {
    let read = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
    let mut disk = FakeDisk {
        rights: BTreeMap::new(),
        folders: BTreeMap::new(),
    };
    disk.rights
        .insert(r"C:\".into(), read | FILE_ADD_SUBDIRECTORY);
    disk.rights.insert(r"C:\Program Files".into(), read);
    disk.rights
        .insert(r"C:\Program Files\HikariSub".into(), read);
    disk.rights
        .insert(r"C:\Program Files\HikariSub\HikariSub.exe".into(), read);
    disk.rights
        .insert(r"C:\Program Files\HikariSub\Qt6Core.dll".into(), read);
    disk.rights
        .insert(r"C:\Program Files\HikariSub\platforms".into(), read);
    disk.rights.insert(
        r"C:\Program Files\HikariSub\platforms\qwindows.dll".into(),
        read,
    );
    disk.folders.insert(
        r"C:\Program Files\HikariSub".into(),
        vec![
            TreeEntry {
                name: "HikariSub.exe".into(),
                folder: false,
                reparse: false,
            },
            TreeEntry {
                name: "Qt6Core.dll".into(),
                folder: false,
                reparse: false,
            },
            TreeEntry {
                name: "platforms".into(),
                folder: true,
                reparse: false,
            },
        ],
    );
    disk.folders.insert(
        r"C:\Program Files\HikariSub\platforms".into(),
        vec![TreeEntry {
            name: "qwindows.dll".into(),
            folder: false,
            reparse: false,
        }],
    );
    disk
}

// parity: UpdateApplyTest::theCommandLineReadsBack
#[test]
fn update_apply_the_command_line_reads_back() {
    let request = ApplyRequest {
        version: "0.2.0-beta.1".into(),
        file: r"C:\Users\a b\AppData\Local\HikariSub\Updates\0.2.0-beta.1\setup.exe".into(),
        pid: 7,
        relaunch: false,
    };
    let line = format!("HikariSub.exe {}", command_line(&request));
    let argv = parse_windows_command_line(&line);
    assert_eq!(argv.len(), 6);
    assert_eq!(argv[1], "--hikari-apply-update");
    let rest: Vec<&str> = argv[2..].iter().map(String::as_str).collect();
    let parsed = parse_apply_arguments(&rest).expect("parsed");
    assert_eq!(parsed, request);
}

// parity: UpdateApplyTest::aForgedInstallerIsRefusedBeforeItRuns
#[test]
fn update_apply_a_forged_installer_is_refused_before_it_runs() {
    let f = Fixture::new("forged", FORGED);
    let sums = listed(OFFICIAL, ASSET);
    let mut ran = 0usize;
    for all_users in [true, false] {
        let mut env = ApplyEnv {
            installed: "0.1.0".into(),
            install_dir: r"C:\Program Files\HikariSub".into(),
            all_users,
            staging_parent: Some(f.staging.clone()),
            source_override: Some(f.file.clone()),
            fetch_sums: Box::new(|v| (v == VERSION).then(|| sums.clone())),
            stage_private_copy: None,
            run: Box::new(|_, _| {
                ran += 1;
                true
            }),
        };
        assert_eq!(apply(&f.request(), &mut env), APPLY_MISMATCH);
    }
    assert_eq!(ran, 0);
    assert_eq!(f.staged_folders(), 0);
}

// parity: UpdateApplyTest::aDigestListedUnderAnotherNameIsRefused
#[test]
fn update_apply_a_digest_listed_under_another_name_is_refused() {
    let f = Fixture::new("other-name", FORGED);
    let sums1 = format!(
        "{}{}  HikariSub-0.2.0-windows-x64.zip\n",
        listed(OFFICIAL, ASSET),
        sha256_hex(FORGED)
    );
    let sums2 = format!(
        "{}  HikariSub-0.3.0-windows-x64-setup.exe\n",
        sha256_hex(FORGED)
    );
    let mut ran = 0usize;
    for sums in [&sums1, &sums2] {
        let mut env = ApplyEnv {
            installed: "0.1.0".into(),
            install_dir: r"C:\Program Files\HikariSub".into(),
            all_users: true,
            staging_parent: Some(f.staging.clone()),
            source_override: Some(f.file.clone()),
            fetch_sums: Box::new(move |_| Some(sums.clone())),
            stage_private_copy: None,
            run: Box::new(|_, _| {
                ran += 1;
                true
            }),
        };
        assert_eq!(apply(&f.request(), &mut env), APPLY_MISMATCH);
    }
    assert_eq!(ran, 0);
    assert_eq!(f.staged_folders(), 0);
}

// parity: UpdateApplyTest::nothingRunsWithoutTheReleaseSums
#[test]
fn update_apply_nothing_runs_without_the_release_sums() {
    let f = Fixture::new("no-sums", OFFICIAL);
    let mut ran = 0usize;
    let mut env = ApplyEnv {
        installed: "0.1.0".into(),
        install_dir: r"C:\Program Files\HikariSub".into(),
        all_users: true,
        staging_parent: Some(f.staging.clone()),
        source_override: Some(f.file.clone()),
        fetch_sums: Box::new(|_| None),
        stage_private_copy: None,
        run: Box::new(|_, _| {
            ran += 1;
            true
        }),
    };
    assert_eq!(apply(&f.request(), &mut env), APPLY_NO_SUMS);
    drop(env);
    assert_eq!(ran, 0);
    assert_eq!(f.staged_folders(), 0);
}

// parity: UpdateApplyTest::aVersionThatIsNotNewerIsRefused
#[test]
fn update_apply_a_version_that_is_not_newer_is_refused() {
    let f = Fixture::new("not-newer", OFFICIAL);
    let sums = listed(OFFICIAL, ASSET);
    let fetches = std::cell::Cell::new(0usize);
    let mut ran = 0usize;
    for (installed, req_ver) in [
        ("0.2.0", VERSION),
        ("0.3.0", VERSION),
        ("0.1.0", "0.2.0+evil"),
    ] {
        let mut req = f.request();
        req.version = req_ver.into();
        let mut env = ApplyEnv {
            installed: installed.into(),
            install_dir: r"C:\Program Files\HikariSub".into(),
            all_users: true,
            staging_parent: Some(f.staging.clone()),
            source_override: Some(f.file.clone()),
            fetch_sums: Box::new(|_| {
                fetches.set(fetches.get() + 1);
                Some(sums.clone())
            }),
            stage_private_copy: None,
            run: Box::new(|_, _| {
                ran += 1;
                true
            }),
        };
        assert_eq!(apply(&req, &mut env), APPLY_BAD_ARGUMENTS);
    }
    assert_eq!(fetches.get(), 0);
    assert_eq!(ran, 0);
}

// parity: UpdateApplyTest::userScopeVerifiesTheDownloadWhereItIs
#[test]
fn update_apply_user_scope_verifies_the_download_where_it_is() {
    let f = Fixture::new("user-scope", OFFICIAL);
    let sums = listed(OFFICIAL, ASSET);
    let mut ran_installer = PathBuf::new();
    let mut ran_args = String::new();
    let mut ran_content = Vec::new();
    let mut ran_count = 0usize;
    let mut env = ApplyEnv {
        installed: "0.1.0".into(),
        install_dir: r"C:\Program Files\HikariSub".into(),
        all_users: false,
        staging_parent: Some(f.staging.clone()),
        source_override: Some(f.file.clone()),
        fetch_sums: Box::new(|_| Some(sums.clone())),
        stage_private_copy: None,
        run: Box::new(|installer, args| {
            ran_count += 1;
            ran_installer = installer.to_path_buf();
            ran_args = args.to_owned();
            ran_content = fs::read(installer).unwrap();
            true
        }),
    };
    assert_eq!(apply(&f.request(), &mut env), APPLY_OK);
    drop(env);
    assert_eq!(ran_count, 1);
    assert_eq!(ran_installer, f.file);
    assert_eq!(ran_content, OFFICIAL);
    assert_eq!(
        ran_args,
        r"/S /UPDATE /WAITPID=4242 /RELAUNCH /CURRENTUSER /D=C:\Program Files\HikariSub"
    );
    assert_eq!(f.staged_folders(), 0);
}

// parity: UpdateApplyTest::anInstallerThatDoesNotStartIsReported
#[test]
fn update_apply_an_installer_that_does_not_start_is_reported() {
    let f = Fixture::new("start-fail", OFFICIAL);
    let sums = listed(OFFICIAL, ASSET);
    let mut env = ApplyEnv {
        installed: "0.1.0".into(),
        install_dir: r"C:\Program Files\HikariSub".into(),
        all_users: true,
        staging_parent: Some(f.staging.clone()),
        source_override: Some(f.file.clone()),
        fetch_sums: Box::new(|_| Some(sums.clone())),
        stage_private_copy: None,
        run: Box::new(|_, _| false),
    };
    assert_eq!(apply(&f.request(), &mut env), APPLY_FAILED);
    assert_eq!(f.staged_folders(), 0);
}

// parity: UpdateApplyTest::elevatesOnlyAProgramTheUserCannotChange
#[test]
fn update_apply_elevates_only_a_program_the_user_cannot_change() {
    let dir = r"C:\Program Files\HikariSub";
    assert!(program_files().is_protected(dir));
    assert!(program_files().is_protected(&format!(r"{dir}\")));

    let changes = [
        FILE_WRITE_DATA,
        FILE_APPEND_DATA,
        DELETE,
        WRITE_DAC,
        WRITE_OWNER,
    ];
    for change in changes {
        let mut dll = program_files();
        *dll.rights.get_mut(&format!(r"{dir}\Qt6Core.dll")).unwrap() |= change;
        assert!(!dll.is_protected(dir));

        let mut plugin = program_files();
        *plugin
            .rights
            .get_mut(&format!(r"{dir}\platforms\qwindows.dll"))
            .unwrap() |= change;
        assert!(!plugin.is_protected(dir));

        let mut folder = program_files();
        *folder.rights.get_mut(&format!(r"{dir}\platforms")).unwrap() |= change;
        assert!(!folder.is_protected(dir));
    }

    let replaces = [FILE_DELETE_CHILD, DELETE, WRITE_DAC, WRITE_OWNER];
    for replace in replaces {
        let mut way = program_files();
        *way.rights.get_mut(r"C:\Program Files").unwrap() |= replace;
        assert!(!way.is_protected(dir));

        let mut root = program_files();
        *root.rights.get_mut(r"C:\").unwrap() |= replace;
        assert!(!root.is_protected(dir));
    }

    let mut unknown = program_files();
    unknown.rights.remove(&format!(r"{dir}\Qt6Core.dll"));
    assert!(!unknown.is_protected(dir));

    let mut unlisted = program_files();
    unlisted.folders.remove(&format!(r"{dir}\platforms"));
    assert!(!unlisted.is_protected(dir));

    let mut link = program_files();
    link.folders.get_mut(dir).unwrap().push(TreeEntry {
        name: "qml".into(),
        folder: true,
        reparse: true,
    });
    assert!(!link.is_protected(dir));

    let disk = program_files();
    assert!(!disk.is_protected(r"\\server\share\HikariSub"));
    assert!(!disk.is_protected(r"\\?\C:\Program Files\HikariSub"));
    assert!(!disk.is_protected(r"C:\Program Files\..\Program Files\HikariSub"));
    assert!(!disk.is_protected(r"C:\"));
    assert!(!disk.is_protected(""));
}

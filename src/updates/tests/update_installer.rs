#![forbid(unsafe_code)]

use hikari_minisign::sha256_hex;
use hikari_updates::{
    DownloadOutcome, InstallerState, PackageInfo, PackageKind, UpdateEnvironment, UpdateInstaller,
    UpdatePackage, appimage_staging_path, update_copy_key,
};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(unix)]
use std::time::Instant;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-updates-installer-{}-{n}-{name}",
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

fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    if raw.starts_with('/') {
        format!("file://{raw}")
    } else {
        format!("file:///{raw}")
    }
}

fn write_file(path: &Path, bytes: &[u8], executable: bool) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = executable;
}

fn serve(root: &Path, name: &str, bytes: &[u8]) -> String {
    let path = root.join("served").join(name);
    write_file(&path, bytes, false);
    file_url(&path)
}

fn copy_file(
    root: &Path,
    prefix: &str,
    suffix: &str,
    kind: PackageKind,
    app_image: &str,
) -> PathBuf {
    let key = update_copy_key(kind.token(false), app_image);
    root.join("cache").join(format!("{prefix}{key}{suffix}"))
}

fn pending_of(root: &Path, kind: PackageKind, app_image: &str) -> PathBuf {
    copy_file(root, "pending-", ".json", kind, app_image)
}

#[cfg(unix)]
fn at_start_of(root: &Path, app_image: &str) -> PathBuf {
    copy_file(root, "at-start-", "", PackageKind::AppImage, app_image)
}

#[cfg(unix)]
fn staged_of(app_image: &str, version: &str) -> PathBuf {
    PathBuf::from(appimage_staging_path(app_image, version))
}

fn make_pkg(name: &str, bytes: &[u8]) -> UpdatePackage {
    UpdatePackage {
        name: name.to_owned(),
        size: bytes.len() as i64,
        sha256: sha256_hex(bytes),
        min_os: String::new(),
        min_glibc: String::new(),
    }
}

fn make_env(kind: PackageKind, root: &Path) -> UpdateEnvironment {
    UpdateEnvironment {
        package: PackageInfo {
            kind,
            app_image: None,
            aur_channel: None,
        },
        cache_dir: root.join("cache").to_string_lossy().into_owned(),
        glibc_version: "2.39".into(),
        executable: root.join("old-hikarisub").to_string_lossy().into_owned(),
        pkexec: "/bin/false".into(),
        windows: false,
        ..UpdateEnvironment::default()
    }
}

#[cfg(unix)]
fn pid_running(pid: u32) -> bool {
    let stat_path = format!("/proc/{pid}/stat");
    match fs::read_to_string(&stat_path) {
        Ok(line) => match line.rfind(')') {
            Some(close) => line
                .as_bytes()
                .get(close + 2)
                .map(|&b| b != b'Z')
                .unwrap_or(true),
            None => true,
        },
        Err(_) => false,
    }
}

// parity: UpdateInstallerTest::downloadsVerifiesAndRecords
#[test]
fn update_installer_downloads_verifies_and_records() {
    let dir = TempDir::new("download");
    let root = dir.path();
    let bytes = b"the new deb";
    let name = "hikarisub-0.2.0-linux-amd64.deb";

    let revealed = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let revealed_cb = Arc::clone(&revealed);
    let mut env = make_env(PackageKind::Deb, root);
    env.reveal = Some(Arc::new(move |path| {
        revealed_cb.lock().unwrap().push(path.to_path_buf());
    }));

    let mut installer = UpdateInstaller::new(env, "0.1.0");
    assert!(installer.can_install());
    assert_eq!(
        installer.download(
            "0.2.0",
            &make_pkg(name, bytes),
            &serve(root, name, bytes),
            true
        ),
        DownloadOutcome::Ready
    );
    assert_eq!(installer.state(), InstallerState::Ready);
    let expected_file = format!("{}/deb/0.2.0/{name}", installer.environment().cache_dir);
    assert_eq!(installer.ready_file(), expected_file);
    assert_eq!(fs::read(&expected_file).unwrap(), bytes);

    installer.show_in_folder();
    assert_eq!(
        *revealed.lock().unwrap(),
        vec![PathBuf::from(&expected_file)]
    );
    assert!(!PathBuf::from(format!("{expected_file}.part")).exists());

    let pending: Value =
        serde_json::from_slice(&fs::read(pending_of(root, PackageKind::Deb, "")).unwrap()).unwrap();
    assert_eq!(pending["schema"], 1);
    assert_eq!(pending["version"], "0.2.0");
    assert_eq!(pending["kind"], "deb");
    assert_eq!(pending["file"], expected_file);
    assert_eq!(pending["sha256"], sha256_hex(bytes));
    assert_eq!(pending["size"], bytes.len() as i64);
    assert!(!pending["downloaded"].as_str().unwrap().is_empty());

    let mut again = UpdateInstaller::new(make_env(PackageKind::Deb, root), "0.1.0");
    assert_eq!(
        again.download(
            "0.2.0",
            &make_pkg(name, bytes),
            &file_url(&root.join("nowhere")),
            true
        ),
        DownloadOutcome::Ready
    );

    let newer_dir = TempDir::new("newer");
    let mut newer = UpdateInstaller::new(make_env(PackageKind::Deb, newer_dir.path()), "0.2.0");
    assert_eq!(
        newer.download(
            "0.2.0",
            &make_pkg(name, bytes),
            &serve(root, name, bytes),
            true
        ),
        DownloadOutcome::Ignored
    );
    assert_eq!(newer.state(), InstallerState::Idle);
}

// parity: UpdateInstallerTest::aMismatchIsDeletedAndReportedWhenAsked
#[test]
fn update_installer_a_mismatch_is_deleted_and_reported_when_asked() {
    let dir = TempDir::new("mismatch");
    let root = dir.path();
    let name = "hikarisub-0.2.0-linux-amd64.deb";
    let url = serve(root, name, b"tampered");

    let mut installer = UpdateInstaller::new(make_env(PackageKind::Deb, root), "0.1.0");
    let outcome = installer.download("0.2.0", &make_pkg(name, b"the real deb"), &url, true);
    assert!(matches!(
        outcome,
        DownloadOutcome::Failed { report: true, .. }
    ));
    assert_eq!(installer.state(), InstallerState::Idle);
    assert!(!root.join(format!("cache/deb/0.2.0/{name}")).exists());
    assert!(!root.join(format!("cache/deb/0.2.0/{name}.part")).exists());
    assert!(!pending_of(root, PackageKind::Deb, "").exists());

    let mut quiet = UpdateInstaller::new(make_env(PackageKind::Deb, root), "0.1.0");
    let quiet_outcome = quiet.download("0.2.0", &make_pkg(name, b"the real deb"), &url, false);
    assert!(matches!(
        quiet_outcome,
        DownloadOutcome::Failed { report: false, .. }
    ));
    assert_eq!(quiet.state(), InstallerState::Idle);

    let mut small = make_pkg(name, b"the real deb");
    small.size = 3;
    let mut longer = UpdateInstaller::new(make_env(PackageKind::Deb, root), "0.1.0");
    let longer_outcome = longer.download("0.2.0", &small, &url, true);
    assert!(matches!(
        longer_outcome,
        DownloadOutcome::Failed { report: true, .. }
    ));
}

// parity: UpdateInstallerTest::startDropsWhatAnInstalledUpdateLeft
#[test]
fn update_installer_start_drops_what_an_installed_update_left() {
    let dir = TempDir::new("start-drop");
    let root = dir.path();
    let cache = root.join("cache");
    let deb_record = pending_of(root, PackageKind::Deb, "");
    let deb_dir = cache.join("deb");

    let record = |version: &str, kind: &str, file: &Path, bytes: &[u8], at: &Path| {
        write_file(file, bytes, false);
        let body = serde_json::to_vec(&json!({
            "schema": 1,
            "version": version,
            "kind": kind,
            "file": file.to_string_lossy(),
            "sha256": sha256_hex(bytes),
            "size": bytes.len() as i64
        }))
        .unwrap();
        write_file(at, &body, false);
    };

    record(
        "0.2.0",
        "deb",
        &deb_dir.join("0.2.0/x.deb"),
        b"x",
        &deb_record,
    );
    fs::create_dir_all(deb_dir.join("0.1.9")).unwrap();
    fs::create_dir_all(deb_dir.join("0.3.0")).unwrap();
    fs::create_dir_all(deb_dir.join("other")).unwrap();
    fs::create_dir_all(cache.join("rpm/0.1.9")).unwrap();
    write_file(
        &copy_file(root, "last-result-", ".json", PackageKind::Rpm, ""),
        b"{}",
        false,
    );
    write_file(
        &copy_file(root, "last-result-", ".json", PackageKind::Deb, ""),
        &serde_json::to_vec(
            &json!({"version": "0.2.0", "ok": false, "code": 4, "message": "It failed"}),
        )
        .unwrap(),
        false,
    );

    let mut installed = UpdateInstaller::new(make_env(PackageKind::Deb, root), "0.2.0");
    assert_eq!(installed.start(), "It failed");
    assert_eq!(installed.state(), InstallerState::Idle);
    assert!(!deb_record.exists());
    assert!(!deb_dir.join("0.2.0").exists());
    assert!(!deb_dir.join("0.1.9").exists());
    assert!(deb_dir.join("0.3.0").exists());
    assert!(deb_dir.join("other").exists());
    assert!(cache.join("rpm/0.1.9").exists());
    assert!(copy_file(root, "last-result-", ".json", PackageKind::Rpm, "").exists());
    assert!(!copy_file(root, "last-result-", ".json", PackageKind::Deb, "").exists());
    assert_eq!(installed.start(), "");

    let y_path = deb_dir.join("0.3.0/y.deb");
    record("0.3.0", "deb", &y_path, b"y", &deb_record);
    let mut waiting = UpdateInstaller::new(make_env(PackageKind::Deb, root), "0.2.0");
    waiting.start();
    assert_eq!(waiting.state(), InstallerState::Ready);
    assert_eq!(waiting.ready_version(), "0.3.0");

    let mut manual_env = make_env(PackageKind::Deb, root);
    manual_env.pkexec.clear();
    let helper = manual_env.helper.clone();
    let mut manual = UpdateInstaller::new(manual_env, "0.2.0");
    manual.start();
    assert_eq!(manual.state(), InstallerState::Manual);
    assert!(manual.manual_command().contains(&helper));
    assert!(manual.manual_command().contains("0.3.0"));

    let mut rpm = UpdateInstaller::new(make_env(PackageKind::Rpm, root), "0.2.0");
    rpm.start();
    assert_eq!(rpm.state(), InstallerState::Idle);
    assert!(deb_record.exists());
    assert!(y_path.exists());

    let rpm_bytes = b"the new rpm";
    let rpm_name = "hikarisub-0.3.0-linux-x86_64.rpm";
    assert_eq!(
        rpm.download(
            "0.3.0",
            &make_pkg(rpm_name, rpm_bytes),
            &serve(root, rpm_name, rpm_bytes),
            true
        ),
        DownloadOutcome::Ready
    );
    assert!(pending_of(root, PackageKind::Rpm, "").exists());
    assert!(deb_record.exists());

    let mut deb_again = UpdateInstaller::new(make_env(PackageKind::Deb, root), "0.2.0");
    deb_again.start();
    assert_eq!(deb_again.ready_file(), y_path.to_string_lossy());

    record(
        "0.3.0",
        "rpm",
        &deb_dir.join("0.3.0/z.rpm"),
        b"z",
        &deb_record,
    );
    let mut deb = UpdateInstaller::new(make_env(PackageKind::Deb, root), "0.2.0");
    deb.start();
    assert_eq!(deb.state(), InstallerState::Idle);
    assert!(deb_record.exists());

    record("0.3.0", "snap", &y_path, b"y", &deb_record);
    let mut unknown = UpdateInstaller::new(make_env(PackageKind::Deb, root), "0.2.0");
    unknown.start();
    assert_eq!(unknown.state(), InstallerState::Idle);
    assert!(!deb_record.exists());
}

// parity: UpdateInstallerTest::pkexecRunsTheHelper
#[test]
fn update_installer_pkexec_runs_the_helper() {
    #[cfg(not(unix))]
    return;

    #[cfg(unix)]
    {
        let dir = TempDir::new("pkexec");
        let root = dir.path();
        let name = "hikarisub-0.2.0-linux-x86_64.rpm";
        let bytes = b"the new rpm";
        let pkexec = root.join("pkexec");
        write_file(
            &pkexec,
            b"#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$(dirname \"$0\")/args\"\nexit $(cat \"$(dirname \"$0\")/code\")\n",
            true,
        );

        let run = |code: i32, restart: bool| {
            write_file(&root.join("code"), code.to_string().as_bytes(), false);
            let mut env = make_env(PackageKind::Rpm, root);
            env.pkexec = pkexec.to_string_lossy().into_owned();
            let mut installer = UpdateInstaller::new(env, "0.1.0");
            installer.start();
            if installer.state() != InstallerState::Ready {
                assert_eq!(
                    installer.download(
                        "0.2.0",
                        &make_pkg(name, bytes),
                        &serve(root, name, bytes),
                        true
                    ),
                    DownloadOutcome::Ready
                );
            }
            if restart {
                installer.restart_now();
            }
            let mut busy = false;
            let action = installer.install_at_exit(Some(&mut || busy = true));
            (action, busy)
        };

        let (action, busy) = run(0, true);
        assert!(busy);
        assert_eq!(action.program, "/usr/bin/hikarisub");
        assert_eq!(action.arguments, vec!["--hikari-updated-from=0.1.0"]);
        let file = format!("{}/cache/rpm/0.2.0/{name}", root.display());
        let args: Vec<String> = fs::read_to_string(root.join("args"))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(
            args,
            vec![
                "/opt/hikarisub/libexec/hikarisub-update-helper",
                "install",
                &file,
                "0.2.0"
            ]
        );
        assert!(
            !fs::read_to_string(root.join("args"))
                .unwrap()
                .contains(&sha256_hex(bytes))
        );

        let (again, _) = run(126, true);
        assert_eq!(again.program, root.join("old-hikarisub").to_string_lossy());
        assert!(pending_of(root, PackageKind::Rpm, "").exists());

        let (none, _) = run(126, false);
        assert!(none.program.is_empty());

        let _ = run(6, false);
        assert!(pending_of(root, PackageKind::Rpm, "").exists());
        let mut told = UpdateInstaller::new(make_env(PackageKind::Rpm, root), "0.1.0");
        assert!(told.start().contains("GitHub"));

        let _ = run(3, false);
        assert!(!pending_of(root, PackageKind::Rpm, "").exists());
        let mut next = UpdateInstaller::new(make_env(PackageKind::Rpm, root), "0.1.0");
        assert!(next.start().contains("0.2.0"));
        assert_eq!(next.state(), InstallerState::Idle);
    }
}

// parity: UpdateInstallerTest::anAppImageReplacesItselfKeepingTheOld
#[test]
fn update_installer_an_appimage_replaces_itself_keeping_the_old() {
    #[cfg(not(unix))]
    return;

    #[cfg(unix)]
    {
        let dir = TempDir::new("appimage-replace");
        let root = dir.path();
        let image = root.join("apps/My HikariSub.AppImage");
        let image_str = image.to_string_lossy().into_owned();
        let old = b"#!/bin/sh\nexit 0\n";
        write_file(&image, old, true);
        let fresh = format!(
            "#!/bin/sh\nfor a; do case \"$a\" in --hikari-health=*) : > \"${{a#--hikari-health=}}\";; esac; done\nprintf '%s\\n' \"$@\" > \"{}/args\"\n",
            root.display()
        )
        .into_bytes();

        let mut env = make_env(PackageKind::AppImage, root);
        env.package.app_image = Some(image.clone());
        let mut installer = UpdateInstaller::new(env.clone(), "0.1.0");
        assert!(installer.can_install());
        let name = "HikariSub-0.2.0-linux-x86_64.AppImage";
        assert_eq!(
            installer.download(
                "0.2.0",
                &make_pkg(name, &fresh),
                &serve(root, name, &fresh),
                true
            ),
            DownloadOutcome::Ready
        );
        let staged = root.join("apps/.My HikariSub.AppImage.0.2.0.update");
        assert_eq!(installer.ready_file(), staged.to_string_lossy());
        installer.install_at_exit(None);
        assert_eq!(fs::read(&image).unwrap(), old);
        assert!(staged.exists());
        assert_eq!(fs::read(at_start_of(root, &image_str)).unwrap(), b"0.2.0");

        let mut at_start = UpdateInstaller::new(env.clone(), "0.1.0");
        assert!(at_start.install_appimage_at_start(&["/subs/ep 1.ass".into()]));
        assert_eq!(fs::read(&image).unwrap(), fresh);
        assert_eq!(fs::read(format!("{image_str}.old")).unwrap(), old);
        assert!(!staged.exists());
        assert!(!at_start_of(root, &image_str).exists());
        assert!(
            !copy_file(
                root,
                "last-result-",
                ".json",
                PackageKind::AppImage,
                &image_str
            )
            .exists()
        );

        let args = fs::read_to_string(root.join("args")).unwrap();
        assert!(args.lines().any(|l| l == "--hikari-updated-from=0.1.0"));
        assert!(args.lines().any(|l| l == "/subs/ep 1.ass"));

        let mut again = UpdateInstaller::new(env.clone(), "0.1.0");
        assert!(!again.install_appimage_at_start(&[]));

        let mut started = UpdateInstaller::new(env, "0.2.0");
        started.start();
        assert!(!PathBuf::from(format!("{image_str}.old")).exists());
        assert!(!pending_of(root, PackageKind::AppImage, &image_str).exists());
    }
}

// parity: UpdateInstallerTest::aRestartThatCannotReplaceTheImageStartsTheOldOne
#[test]
fn update_installer_a_restart_that_cannot_replace_the_image_starts_the_old_one() {
    #[cfg(not(unix))]
    return;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("appimage-ro");
        let root = dir.path();
        let apps = root.join("apps");
        let image = apps.join("HikariSub.AppImage");
        let image_str = image.to_string_lossy().into_owned();
        let old = b"#!/bin/sh\nexit 0\n";
        write_file(&image, old, true);
        let fresh = b"#!/bin/sh\nexit 0\n# 0.2.0\n";

        let mut env = make_env(PackageKind::AppImage, root);
        env.package.app_image = Some(image.clone());
        let mut installer = UpdateInstaller::new(env.clone(), "0.1.0");
        let name = "HikariSub-0.2.0-linux-x86_64.AppImage";
        assert_eq!(
            installer.download(
                "0.2.0",
                &make_pkg(name, fresh),
                &serve(root, name, fresh),
                true
            ),
            DownloadOutcome::Ready
        );
        fs::set_permissions(&apps, fs::Permissions::from_mode(0o500)).unwrap();
        let probe = apps.join(".root-probe");
        let root_bypass = fs::File::create(&probe).is_ok();
        let _ = fs::remove_file(&probe);
        if root_bypass {
            fs::set_permissions(&apps, fs::Permissions::from_mode(0o700)).unwrap();
            return;
        }
        installer.restart_now();
        let action = installer.install_at_exit(None);
        fs::set_permissions(&apps, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(action.program, env.executable);
        assert!(action.arguments.is_empty());
        assert_eq!(fs::read(&image).unwrap(), old);
        assert!(!PathBuf::from(format!("{image_str}.old")).exists());
        let result = fs::read_to_string(copy_file(
            root,
            "last-result-",
            ".json",
            PackageKind::AppImage,
            &image_str,
        ))
        .unwrap();
        assert!(result.contains("Cannot keep a copy"));
    }
}

// parity: UpdateInstallerTest::anAppImageThatCannotStartIsPutBackAtTheNextStart
#[test]
fn update_installer_an_appimage_that_cannot_start_is_put_back_at_the_next_start() {
    #[cfg(not(unix))]
    return;

    #[cfg(unix)]
    {
        let dir = TempDir::new("appimage-broken");
        let root = dir.path();
        let image = root.join("HikariSub.AppImage");
        let image_str = image.to_string_lossy().into_owned();
        let old = b"#!/bin/sh\nexit 0\n";
        write_file(&image, old, true);
        let broken = b"#!/bin/sh\nexit 1\n";

        let mut env = make_env(PackageKind::AppImage, root);
        env.package.app_image = Some(image.clone());
        env.health_timeout_ms = 10_000;
        let mut installer = UpdateInstaller::new(env.clone(), "0.1.0");
        let name = "HikariSub-0.2.0-linux-x86_64.AppImage";
        assert_eq!(
            installer.download(
                "0.2.0",
                &make_pkg(name, broken),
                &serve(root, name, broken),
                true
            ),
            DownloadOutcome::Ready
        );
        installer.install_at_exit(None);
        assert_eq!(fs::read(&image).unwrap(), old);

        let mut at_start = UpdateInstaller::new(env.clone(), "0.1.0");
        let started = Instant::now();
        assert!(at_start.install_appimage_at_start(&[]));
        assert!(started.elapsed().as_millis() < 9000);
        assert_eq!(fs::read(&image).unwrap(), old);
        assert!(!PathBuf::from(format!("{image_str}.old")).exists());

        let mut next = UpdateInstaller::new(env, "0.1.0");
        assert!(next.start().contains("0.2.0"));
        assert_eq!(next.state(), InstallerState::Idle);
    }
}

// parity: UpdateInstallerTest::theStartInstallsOnlyWhatTheQuitLeft
#[test]
fn update_installer_the_start_installs_only_what_the_quit_left() {
    #[cfg(not(unix))]
    return;

    #[cfg(unix)]
    {
        let dir = TempDir::new("appimage-at-start");
        let root = dir.path();
        let image = root.join("HikariSub.AppImage");
        let image_str = image.to_string_lossy().into_owned();
        let old = b"#!/bin/sh\nexit 0\n";
        write_file(&image, old, true);
        let fresh = b"#!/bin/sh\nexit 0\n# new\n";

        let mut env = make_env(PackageKind::AppImage, root);
        env.package.app_image = Some(image.clone());
        let mut installer = UpdateInstaller::new(env.clone(), "0.1.0");
        let name = "HikariSub-0.2.0-linux-x86_64.AppImage";
        assert_eq!(
            installer.download(
                "0.2.0",
                &make_pkg(name, fresh),
                &serve(root, name, fresh),
                true
            ),
            DownloadOutcome::Ready
        );

        let mut no_quit = UpdateInstaller::new(env.clone(), "0.1.0");
        assert!(!no_quit.install_appimage_at_start(&[]));

        write_file(&at_start_of(root, &image_str), b"0.3.0", false);
        let mut other = UpdateInstaller::new(env.clone(), "0.1.0");
        assert!(!other.install_appimage_at_start(&[]));
        assert!(!at_start_of(root, &image_str).exists());

        installer.install_at_exit(None);
        write_file(
            Path::new(installer.ready_file()),
            b"#!/bin/sh\nexit 0\n# changed\n",
            true,
        );
        let mut changed = UpdateInstaller::new(env, "0.1.0");
        assert!(!changed.install_appimage_at_start(&[]));
        assert_eq!(fs::read(&image).unwrap(), old);
        assert!(!PathBuf::from(format!("{image_str}.old")).exists());

        write_file(&at_start_of(root, &image_str), b"0.2.0", false);
        let mut deb = UpdateInstaller::new(make_env(PackageKind::Deb, root), "0.1.0");
        assert!(!deb.install_appimage_at_start(&[]));
    }
}

// parity: UpdateInstallerTest::anAppImageCopyLeavesAnothersUpdateAlone
#[test]
fn update_installer_an_appimage_copy_leaves_anothers_update_alone() {
    #[cfg(not(unix))]
    return;

    #[cfg(unix)]
    {
        let dir = TempDir::new("appimage-copies");
        let root = dir.path();
        let mine = root.join("apps/HikariSub.AppImage");
        let other = root.join("other/HikariSub.AppImage");
        let beside = root.join("apps/HikariSub-test.AppImage");
        let mine_str = mine.to_string_lossy().into_owned();
        let beside_str = beside.to_string_lossy().into_owned();
        let old = b"#!/bin/sh\nexit 0\n";
        write_file(&mine, old, true);
        write_file(&other, old, true);
        write_file(&beside, old, true);
        let fresh = b"#!/bin/sh\nfor a; do case \"$a\" in --hikari-health=*) : > \"${a#--hikari-health=}\";; esac; done\n";

        let mut env = make_env(PackageKind::AppImage, root);
        env.package.app_image = Some(mine.clone());
        let mut installer = UpdateInstaller::new(env.clone(), "0.1.0");
        let name = "HikariSub-0.2.0-linux-x86_64.AppImage";
        assert_eq!(
            installer.download(
                "0.2.0",
                &make_pkg(name, fresh),
                &serve(root, name, fresh),
                true
            ),
            DownloadOutcome::Ready
        );
        installer.install_at_exit(None);
        let staged = staged_of(&mine_str, "0.2.0");
        assert_eq!(staged, root.join("apps/.HikariSub.AppImage.0.2.0.update"));

        for img in [&other, &beside] {
            let mut other_env = env.clone();
            other_env.package.app_image = Some(img.clone());
            let mut other_start = UpdateInstaller::new(other_env, "0.1.0");
            assert!(!other_start.install_appimage_at_start(&[]));
            other_start.start();
            assert_eq!(other_start.state(), InstallerState::Idle);
            assert_eq!(fs::read(img).unwrap(), old);
        }
        assert!(staged.exists());
        assert!(pending_of(root, PackageKind::AppImage, &mine_str).exists());
        assert!(at_start_of(root, &mine_str).exists());

        let mut beside_env = env.clone();
        beside_env.package.app_image = Some(beside.clone());
        let mut beside_copy = UpdateInstaller::new(beside_env, "0.1.0");
        assert_eq!(
            beside_copy.download(
                "0.2.0",
                &make_pkg(name, fresh),
                &serve(root, name, fresh),
                true
            ),
            DownloadOutcome::Ready
        );
        assert_eq!(
            beside_copy.ready_file(),
            staged_of(&beside_str, "0.2.0").to_string_lossy()
        );
        assert!(pending_of(root, PackageKind::AppImage, &beside_str).exists());

        let mut at_start = UpdateInstaller::new(env, "0.1.0");
        assert!(at_start.install_appimage_at_start(&[]));
        assert_eq!(fs::read(&mine).unwrap(), fresh);
        assert_eq!(fs::read(&other).unwrap(), old);
        assert_eq!(fs::read(&beside).unwrap(), old);
        assert!(staged_of(&beside_str, "0.2.0").exists());
        assert!(pending_of(root, PackageKind::AppImage, &beside_str).exists());
    }
}

// parity: UpdateInstallerTest::theWatchdogStopsAHungUpdateBeforePuttingTheOldOneBack
#[test]
fn update_installer_the_watchdog_stops_a_hung_update_before_putting_the_old_one_back() {
    #[cfg(not(unix))]
    return;

    #[cfg(unix)]
    {
        let dir = TempDir::new("watchdog-hung");
        let root = dir.path();
        let image = root.join("HikariSub.AppImage");
        let old = b"#!/bin/sh\nexit 0\n";
        write_file(&image, old, true);
        let hung = format!(
            "#!/bin/sh\ntrap '' TERM\necho $$ > \"{0}/pid\"\nsleep 60 &\necho $! > \"{0}/child\"\nwait\n",
            root.display()
        )
        .into_bytes();

        let mut env = make_env(PackageKind::AppImage, root);
        env.package.app_image = Some(image.clone());
        env.health_timeout_ms = 1200;
        let mut installer = UpdateInstaller::new(env.clone(), "0.1.0");
        let name = "HikariSub-0.2.0-linux-x86_64.AppImage";
        assert_eq!(
            installer.download(
                "0.2.0",
                &make_pkg(name, &hung),
                &serve(root, name, &hung),
                true
            ),
            DownloadOutcome::Ready
        );
        installer.restart_now();
        installer.install_at_exit(None);
        assert_eq!(fs::read(&image).unwrap(), old);

        for file in ["pid", "child"] {
            let pid: u32 = fs::read_to_string(root.join(file))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            assert!(pid > 0, "{file}");
            assert!(!pid_running(pid), "{file} pid {pid} still alive");
        }
        let mut next = UpdateInstaller::new(env, "0.1.0");
        assert!(next.start().contains("0.2.0"));
    }
}

// parity: UpdateInstallerTest::theWatchdogKeepsAnUpdateThatStarts
#[test]
fn update_installer_the_watchdog_keeps_an_update_that_starts() {
    #[cfg(not(unix))]
    return;

    #[cfg(unix)]
    {
        let dir = TempDir::new("watchdog-keeps");
        let root = dir.path();
        let image = root.join("HikariSub.AppImage");
        let image_str = image.to_string_lossy().into_owned();
        write_file(&image, b"#!/bin/sh\nexit 0\n", true);
        let fresh = b"#!/bin/sh\nfor a; do case \"$a\" in --hikari-health=*) : > \"${a#--hikari-health=}\";; esac; done\n";

        let mut env = make_env(PackageKind::AppImage, root);
        env.package.app_image = Some(image.clone());
        let mut installer = UpdateInstaller::new(env, "0.1.0");
        let name = "HikariSub-0.2.0-linux-x86_64.AppImage";
        assert_eq!(
            installer.download(
                "0.2.0",
                &make_pkg(name, fresh),
                &serve(root, name, fresh),
                true
            ),
            DownloadOutcome::Ready
        );
        installer.restart_now();
        assert!(installer.restart_requested());
        installer.install_at_exit(None);
        assert_eq!(fs::read(&image).unwrap(), fresh);
        assert!(
            !copy_file(
                root,
                "last-result-",
                ".json",
                PackageKind::AppImage,
                &image_str
            )
            .exists()
        );
    }
}

// parity: UpdateInstallerTest::theWatchdogPutsTheOldOneBack
#[test]
fn update_installer_the_watchdog_puts_the_old_one_back() {
    #[cfg(not(unix))]
    return;

    #[cfg(unix)]
    {
        let dir = TempDir::new("watchdog-rollback");
        let root = dir.path();
        let image = root.join("HikariSub.AppImage");
        let image_str = image.to_string_lossy().into_owned();
        let old = b"#!/bin/sh\nexit 0\n";
        write_file(&image, old, true);
        let broken = b"#!/bin/sh\nexit 1\n";

        let mut env = make_env(PackageKind::AppImage, root);
        env.package.app_image = Some(image.clone());
        env.health_timeout_ms = 10_000;
        let mut installer = UpdateInstaller::new(env.clone(), "0.1.0");
        let name = "HikariSub-0.2.0-linux-x86_64.AppImage";
        assert_eq!(
            installer.download(
                "0.2.0",
                &make_pkg(name, broken),
                &serve(root, name, broken),
                true
            ),
            DownloadOutcome::Ready
        );
        installer.restart_now();
        let started = Instant::now();
        installer.install_at_exit(None);
        assert!(started.elapsed().as_millis() < 9000);
        assert_eq!(fs::read(&image).unwrap(), old);
        assert!(!PathBuf::from(format!("{image_str}.old")).exists());
        let mut next = UpdateInstaller::new(env, "0.1.0");
        assert!(next.start().contains("0.2.0"));
    }
}

// parity: UpdateInstallerTest::healthIsReportedOnlyInTheCache
#[test]
fn update_installer_health_is_reported_only_in_the_cache() {
    let dir = TempDir::new("health-cache");
    let root = dir.path();
    let image = root.join("HikariSub.AppImage");
    let old_image = PathBuf::from(format!("{}.old", image.display()));
    write_file(&image, b"new", false);
    write_file(&old_image, b"old", false);
    let mut env = make_env(PackageKind::AppImage, root);
    env.package.app_image = Some(image);
    fs::create_dir_all(&env.cache_dir).unwrap();

    let installer = UpdateInstaller::new(env.clone(), "0.2.0");
    let outside = root.join("health-0.2.0");
    let wrong_name = PathBuf::from(&env.cache_dir).join("other");
    installer.report_healthy(&outside.to_string_lossy());
    installer.report_healthy(&wrong_name.to_string_lossy());
    assert!(!outside.exists());
    assert!(!wrong_name.exists());
    assert!(old_image.exists());

    let valid = PathBuf::from(&env.cache_dir).join("health-0.2.0");
    installer.report_healthy(&valid.to_string_lossy());
    assert!(valid.exists());
    assert!(!old_image.exists());
}

// parity: UpdateInstallerTest::aHandedOffUpdateThatDidNotInstallIsTold
#[test]
fn update_installer_a_handed_off_update_that_did_not_install_is_told() {
    let dir = TempDir::new("handed-off");
    let root = dir.path();
    let env = make_env(PackageKind::NsisMachine, root);
    let marker = copy_file(root, "installing-", "", PackageKind::NsisMachine, "");

    write_file(&marker, b"0.2.0", false);
    let mut failed = UpdateInstaller::new(env.clone(), "0.1.0");
    let msg = failed.start();
    assert!(msg.contains("0.2.0"));
    assert!(msg.contains("did not finish"));
    assert!(!marker.exists());

    write_file(&marker, b"0.2.0", false);
    let mut installed = UpdateInstaller::new(env.clone(), "0.2.0");
    assert_eq!(installed.start(), "");
    assert!(!marker.exists());

    write_file(&marker, b"0.2.0", false);
    write_file(
        &copy_file(root, "last-result-", ".json", PackageKind::NsisMachine, ""),
        br#"{"version":"0.2.0","ok":false,"code":3,"message":"HikariSub is still running."}"#,
        false,
    );
    let mut reported = UpdateInstaller::new(env.clone(), "0.1.0");
    assert_eq!(reported.start(), "HikariSub is still running.");

    write_file(&marker, b"../0.2.0", false);
    let mut junk = UpdateInstaller::new(env, "0.1.0");
    assert_eq!(junk.start(), "");
}

// parity: UpdateInstallerTest::theOldImageStaysUntilTheReportIsWritten
#[test]
fn update_installer_the_old_image_stays_until_the_report_is_written() {
    let dir = TempDir::new("old-stays");
    let root = dir.path();
    let image = root.join("HikariSub.AppImage");
    let image_str = image.to_string_lossy().into_owned();
    let old_image = PathBuf::from(format!("{image_str}.old"));
    write_file(&image, b"new", true);
    write_file(&old_image, b"old", true);

    let mut env = make_env(PackageKind::AppImage, root);
    env.package.app_image = Some(image);
    let staged = appimage_staging_path(&image_str, "0.2.0");
    write_file(
        &pending_of(root, PackageKind::AppImage, &image_str),
        &serde_json::to_vec(&json!({
            "schema": 1,
            "version": "0.2.0",
            "kind": "appimage",
            "file": staged,
            "sha256": "",
            "size": 3
        }))
        .unwrap(),
        false,
    );

    let mut watched = UpdateInstaller::new(env.clone(), "0.2.0");
    watched.expect_health_report();
    watched.start();
    assert!(!pending_of(root, PackageKind::AppImage, &image_str).exists());
    assert!(old_image.exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let cache = Path::new(&env.cache_dir);
        fs::set_permissions(cache, fs::Permissions::from_mode(0o500)).unwrap();
        let probe = cache.join(".root-probe");
        let root_bypass = fs::File::create(&probe).is_ok();
        let _ = fs::remove_file(&probe);
        if !root_bypass {
            let health = cache.join("health-0.2.0");
            watched.report_healthy(&health.to_string_lossy());
            fs::set_permissions(cache, fs::Permissions::from_mode(0o700)).unwrap();
            assert!(!health.exists());
            assert!(old_image.exists());
        } else {
            fs::set_permissions(cache, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }

    let health = Path::new(&env.cache_dir).join("health-0.2.0");
    watched.report_healthy(&health.to_string_lossy());
    assert!(!old_image.exists());
}

// parity: UpdateInstallerTest::theFileIsCheckedAgainBeforeTheHandOff
#[test]
fn update_installer_the_file_is_checked_again_before_the_hand_off() {
    #[cfg(not(unix))]
    return;

    #[cfg(unix)]
    {
        let dir = TempDir::new("recheck");
        let root = dir.path();
        let name = "hikarisub-0.2.0-linux-amd64.deb";
        let bytes = b"the new deb";
        let pkexec = root.join("pkexec");
        write_file(&pkexec, b"#!/bin/sh\n: > \"$(dirname \"$0\")/ran\"\n", true);
        let mut env = make_env(PackageKind::Deb, root);
        env.pkexec = pkexec.to_string_lossy().into_owned();

        let mut installer = UpdateInstaller::new(env.clone(), "0.1.0");
        assert_eq!(
            installer.download(
                "0.2.0",
                &make_pkg(name, bytes),
                &serve(root, name, bytes),
                true
            ),
            DownloadOutcome::Ready
        );
        write_file(
            Path::new(installer.ready_file()),
            b"the new deb, changed",
            false,
        );
        assert!(installer.install_at_exit(None).program.is_empty());
        assert!(!root.join("ran").exists());
        assert!(!pending_of(root, PackageKind::Deb, "").exists());
        assert_eq!(installer.state(), InstallerState::Idle);

        let mut next = UpdateInstaller::new(env.clone(), "0.1.0");
        assert!(next.start().contains("changed or went missing"));

        let mut restarting = UpdateInstaller::new(env.clone(), "0.1.0");
        assert_eq!(
            restarting.download(
                "0.2.0",
                &make_pkg(name, bytes),
                &serve(root, name, bytes),
                true
            ),
            DownloadOutcome::Ready
        );
        fs::remove_file(restarting.ready_file()).unwrap();
        restarting.restart_now();
        let action = restarting.install_at_exit(None);
        assert_eq!(action.program, env.executable);
        assert!(!root.join("ran").exists());
    }
}

// parity: UpdateInstallerTest::theAurAndPortableCopiesInstallNothing
#[test]
fn update_installer_the_aur_and_portable_copies_install_nothing() {
    let dir = TempDir::new("no-install");
    let root = dir.path();
    for kind in [PackageKind::Arch, PackageKind::Portable] {
        let mut installer = UpdateInstaller::new(make_env(kind, root), "0.1.0");
        assert!(!installer.can_install());
        assert_eq!(
            installer.download("0.2.0", &make_pkg("x", b"x"), "", true),
            DownloadOutcome::Ignored
        );
        assert_eq!(installer.state(), InstallerState::Idle);
    }
    assert!(!root.join("cache").exists());
}

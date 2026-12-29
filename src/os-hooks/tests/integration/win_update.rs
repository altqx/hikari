#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_os_hooks::{is_protected_from_user, is_release_host_url, stage_private_verified_copy};
use sha2::{Digest, Sha256};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hk-wu-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

#[test]
fn all_users_runs_a_verified_copy_from_a_private_folder() {
    let dir = TempDir::new("stage-private");
    let source = dir.join("downloaded.exe");
    let official = b"official installer bytes";
    fs::write(&source, official).expect("write source");
    let staging = dir.join("staging");
    fs::create_dir_all(&staging).expect("create staging");

    let expected = sha256_hex(official);
    let staged = stage_private_verified_copy(
        &source,
        &staging,
        "HikariSub-0.2.0-windows-x64-setup.exe",
        &expected,
    )
    .expect("stage verified copy");

    assert_ne!(staged.file, source);
    assert_eq!(staged.folder.parent(), Some(staging.as_path()));
    assert_eq!(fs::read(&staged.file).unwrap(), official);
    assert_eq!(staged.sha256, expected);

    #[cfg(windows)]
    {
        assert!(
            fs::OpenOptions::new()
                .write(true)
                .open(&staged.file)
                .is_err()
        );
        let moved = staged.folder.join("moved.exe");
        assert!(fs::rename(&staged.file, &moved).is_err());
        for forbidden in [";;;BU)", ";;;WD)", ";;;AU)", ";;;IU)"] {
            assert!(
                !staged.dacl_sddl.contains(forbidden),
                "unexpected SID {forbidden} in {}",
                staged.dacl_sddl
            );
        }
        assert!(
            staged.dacl_sddl.contains(";;;SY)"),
            "missing SY in {}",
            staged.dacl_sddl
        );
        assert!(
            staged.dacl_sddl.contains(";;;BA)"),
            "missing BA in {}",
            staged.dacl_sddl
        );
    }
}

#[test]
fn the_users_own_folder_is_changeable() {
    let dir = TempDir::new("user-folder");
    fs::write(dir.join("HikariSub.exe"), b"exe").expect("write exe");
    assert!(!is_protected_from_user(dir.path()));
}

#[test]
fn only_release_hosts_over_https_are_allowed() {
    assert!(is_release_host_url(
        "https://github.com/altqx/hikari/releases/download/v0.1.0/SHA256SUMS"
    ));
    assert!(is_release_host_url(
        "https://objects.githubusercontent.com/release/SHA256SUMS"
    ));
    assert!(is_release_host_url(
        "https://release-assets.githubusercontent.com/release/SHA256SUMS"
    ));
    assert!(!is_release_host_url(
        "https://evil.example/releases/download/v0.1.0/SHA256SUMS"
    ));
    assert!(!is_release_host_url(
        "http://github.com/altqx/hikari/releases/download/v0.1.0/SHA256SUMS"
    ));
}

#[test]
fn the_app_and_the_installer_use_the_same_kernel_object_names() {
    let script = include_str!("../../../../packaging/windows/hikarisub.nsi");
    let defined = |name: &str| {
        script
            .lines()
            .filter_map(|line| line.strip_prefix("!define "))
            .find_map(|line| line.strip_prefix(name)?.trim().strip_prefix('"'))
            .and_then(|value| value.strip_suffix('"'))
            .expect("the installer script defines the name")
    };
    assert_eq!(defined("HS_MUTEX "), hikari_os_hooks::RUNNING_MUTEX_NAME);
    assert_eq!(
        defined("HS_SETUP_MUTEX "),
        hikari_os_hooks::SETUP_MUTEX_NAME
    );
    assert_eq!(
        defined("HS_START_EVENT "),
        hikari_os_hooks::START_AFTER_SETUP_EVENT
    );
}

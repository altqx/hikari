#![forbid(unsafe_code)]

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use hikari_os_hooks::{
    fetch_http_loopback_with_policy, is_protected_from_user, is_release_host_url,
    stage_private_verified_copy,
};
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

// parity: UpdateApplyTest::allUsersRunsAVerifiedCopyFromAPrivateFolder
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

// parity: UpdateApplyTest::theUsersOwnFolderIsChangeable
#[test]
fn the_users_own_folder_is_changeable() {
    let dir = TempDir::new("user-folder");
    fs::write(dir.join("HikariSub.exe"), b"exe").expect("write exe");
    assert!(!is_protected_from_user(dir.path()));
}

// parity: UpdateApplyTest::aStartDuringTheSetupWaitsForIt
#[test]
fn a_start_during_the_setup_waits_for_it() {
    #[cfg(windows)]
    {
        use hikari_os_hooks::win_update::{OwnedNamedEvent, OwnedNamedMutex};
        use hikari_os_hooks::{ask_start_after_named_setup, named_setup_running};
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let mutex_name = format!(r"Local\HikariSub-Test-Setup-{}-{id}", std::process::id());
        let event_name = format!(r"Local\HikariSub-Test-Event-{}-{id}", std::process::id());

        assert!(!named_setup_running(&mutex_name));
        let held = OwnedNamedMutex::create(&mutex_name).expect("create mutex");
        assert!(named_setup_running(&mutex_name));
        drop(held);
        assert!(!named_setup_running(&mutex_name));

        assert!(!ask_start_after_named_setup(&event_name));
        let ev = OwnedNamedEvent::create(&event_name).expect("create event");
        assert!(!ev.is_signaled());
        assert!(ask_start_after_named_setup(&event_name));
        assert!(ev.is_signaled());
        drop(ev);

        let mut child = Command::new(env!("CARGO_BIN_EXE_hikari-os-hooks-test-helper"))
            .args(["setup-mutex", &mutex_name, "400"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn setup-mutex helper");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !named_setup_running(&mutex_name) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(named_setup_running(&mutex_name));
        let _ = child.wait();
        let deadline = Instant::now() + Duration::from_secs(5);
        while named_setup_running(&mutex_name) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!named_setup_running(&mutex_name));
    }
}

// parity: UpdateApplyTest::theRealFetchFollowsOnlyAllowedHosts
#[test]
fn the_real_fetch_follows_only_allowed_hosts() {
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

    let target_listener = TcpListener::bind("127.0.0.1:0").expect("bind target");
    let target_addr = target_listener.local_addr().unwrap();
    let target_thread = thread::spawn(move || {
        if let Ok((mut s, _)) = target_listener.accept() {
            let mut req = [0u8; 512];
            let _ = s.read(&mut req);
            let body = b"deadbeef  HikariSub-0.0.1-windows-x64.zip\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes());
            let _ = s.write_all(body);
        }
    });

    let redirect_listener = TcpListener::bind("127.0.0.1:0").expect("bind redirect");
    let redirect_addr = redirect_listener.local_addr().unwrap();
    let target_url = format!("http://{target_addr}/SHA256SUMS");
    let loc_copy = target_url.clone();
    let redirect_thread = thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut s, _)) = redirect_listener.accept() {
                let mut req = [0u8; 512];
                let _ = s.read(&mut req);
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {loc_copy}\r\nConnection: close\r\n\r\n"
                );
                let _ = s.write_all(resp.as_bytes());
            }
        }
    });

    let start_url = format!("http://{redirect_addr}/download/v0.0.1/SHA256SUMS");
    let both_allowed = fetch_http_loopback_with_policy(
        &start_url,
        &|u| u.starts_with(&format!("http://{redirect_addr}/")) || u == target_url,
        65_536,
    )
    .expect("allowed redirect succeeds");
    assert!(String::from_utf8_lossy(&both_allowed).contains("HikariSub-0.0.1-windows-x64.zip"));

    let blocked = fetch_http_loopback_with_policy(
        &start_url,
        &|u| u.starts_with(&format!("http://{redirect_addr}/")),
        65_536,
    );
    assert!(blocked.is_none());

    let denied_all = fetch_http_loopback_with_policy(&start_url, &|_| false, 65_536);
    assert!(denied_all.is_none());

    let _ = target_thread.join();
    let _ = redirect_thread.join();
}

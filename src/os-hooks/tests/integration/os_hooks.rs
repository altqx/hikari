use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hikari_os_hooks::{
    AcquireOutcome, CrashGuard, InstanceEndpoint, SingleInstancePayload, acquire_if_free,
    acquire_or_forward, discover_pending_dumps, run_crash_monitor_server, session_scope_key,
    write_panic_record,
};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "hikari-os-hooks-{tag}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn single_instance_primary_receives_forwarded_launches_and_wakes() {
    let dir = unique_temp_dir("single");
    let scope = format!("test-scope-{}", dir.display());
    let endpoint = InstanceEndpoint::for_scope(&dir, &scope).expect("endpoint");

    let wakes = Arc::new((Mutex::new(0usize), Condvar::new()));
    let wakes_cb = Arc::clone(&wakes);
    let primary = match acquire_or_forward(
        endpoint.clone(),
        &SingleInstancePayload::default(),
        Some(Arc::new(move || {
            let (lock, cv) = &*wakes_cb;
            *lock.lock().expect("lock wakes") += 1;
            cv.notify_all();
        })),
    )
    .expect("acquire primary")
    {
        AcquireOutcome::Primary(server) => server,
        AcquireOutcome::Forwarded => panic!("expected primary instance"),
    };

    let forwarded_payload = SingleInstancePayload {
        files: vec![
            "/tmp/episode01.ass".to_owned(),
            "hikarisub://settings/theme".to_owned(),
        ],
        activation_token: "xdg-token-42".to_owned(),
        window_mode: "new".to_owned(),
        pick_folder: true,
    };

    let second =
        acquire_or_forward(endpoint.clone(), &forwarded_payload, None).expect("forward to primary");
    assert!(matches!(second, AcquireOutcome::Forwarded));

    let (lock, cv) = &*wakes;
    let (guard, timeout) = cv
        .wait_timeout_while(
            lock.lock().expect("lock wakes"),
            Duration::from_secs(5),
            |count| *count == 0,
        )
        .expect("wait for wake");
    assert!(!timeout.timed_out(), "primary wake callback timed out");
    assert!(*guard >= 1);
    drop(guard);

    let received = primary.drain();
    assert_eq!(received, vec![forwarded_payload]);

    let refused = acquire_if_free(endpoint.clone(), None).expect("look for a primary");
    assert!(refused.is_none(), "the running instance keeps its place");
    drop(primary);
    let free = acquire_if_free(endpoint.clone(), None).expect("acquire a free endpoint");
    drop(free.expect("nobody listens any more"));

    // After primary drops cleanly, a new instance can acquire the same endpoint.
    let reacquired = acquire_or_forward(endpoint, &SingleInstancePayload::default(), None)
        .expect("reacquire after drop");
    assert!(matches!(reacquired, AcquireOutcome::Primary(_)));
    drop(reacquired);

    let _ = fs::remove_dir_all(&dir);
}

/// A process has one crash handler, so tests that attach it take turns.
fn the_one_crash_handler() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn attach_to_monitor(socket: &Path) -> CrashGuard {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match CrashGuard::attach_to_server(socket) {
            Ok(guard) => return guard,
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
            Err(err) => panic!("failed to attach to crash monitor: {err}"),
        }
    }
}

#[test]
fn crash_monitor_ends_when_the_app_does_even_with_a_client_attached() {
    let _turn = the_one_crash_handler();
    let dir = unique_temp_dir("crash-app-ends");
    let socket = dir.join("crash.sock");
    let (app_input, app) = std::io::pipe().expect("app pipe");
    let stop = Arc::new(AtomicBool::new(false));
    let (socket_srv, dumps, stop_srv) = (socket.clone(), dir.join("dumps"), Arc::clone(&stop));
    let server_thread =
        thread::spawn(move || run_crash_monitor_server(&socket_srv, &dumps, &stop_srv, app_input));
    let guard = attach_to_monitor(&socket);
    assert!(!stop.load(Ordering::Acquire));

    drop(app);
    server_thread
        .join()
        .expect("join monitor thread")
        .expect("monitor exits cleanly");
    assert!(stop.load(Ordering::Acquire));
    drop(guard);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn crash_monitor_round_trip_and_pending_dump_discovery() {
    let _turn = the_one_crash_handler();
    let dir = unique_temp_dir("crash");
    let socket = dir.join("crash.sock");
    let dumps = dir.join("dumps");

    let (app_input, app) = std::io::pipe().expect("app pipe");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let socket_srv = socket.clone();
    let dumps_srv = dumps.clone();
    let server_thread = thread::spawn(move || {
        run_crash_monitor_server(&socket_srv, &dumps_srv, &stop_srv, app_input)
    });
    let guard = attach_to_monitor(&socket);

    drop(guard);
    server_thread
        .join()
        .expect("join monitor thread")
        .expect("monitor exits cleanly");
    assert!(
        stop.load(Ordering::Acquire),
        "MSG_SHUTDOWN must set the server stop flag"
    );
    drop(app);
    #[cfg(unix)]
    assert!(
        !socket.exists(),
        "monitor must remove unix socket file on clean exit"
    );

    let record_path = dir.join("panic-record.txt");
    write_panic_record(&record_path, "0.1.0-beta.7").expect("write panic record");
    let record_text = fs::read_to_string(&record_path).expect("read panic record");
    assert!(record_text.starts_with("hikari-crash 1\n"));
    assert!(record_text.contains("type rust-panic\n"));
    assert!(record_text.contains("mechanism panic\n"));

    fs::create_dir_all(&dumps).expect("create dumps dir");
    fs::write(dumps.join("b.dmp"), b"MDMP").expect("write b.dmp");
    fs::write(dumps.join("a.dmp"), b"MDMP").expect("write a.dmp");
    fs::write(dumps.join("ignore.txt"), b"nope").expect("write ignore.txt");

    let found = discover_pending_dumps(&dumps);
    assert_eq!(found.len(), 2);
    assert!(found[0].ends_with("a.dmp"));
    assert!(found[1].ends_with("b.dmp"));

    let scope = session_scope_key(&dir);
    assert!(scope.contains(&dir.to_string_lossy().into_owned()));

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(windows)]
fn query_explorer_selected(dir: &std::path::Path) -> Vec<Vec<String>> {
    use std::process::Command;

    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$target = [System.IO.Path]::GetFullPath($env:HIKARI_REVEAL_TEST_DIR).TrimEnd('\')
$shell = New-Object -ComObject Shell.Application
$rows = @()
foreach ($w in @($shell.Windows())) {
    try {
        $folder = $w.Document.Folder.Self.Path
        if ($folder -and [System.String]::Equals([System.IO.Path]::GetFullPath($folder).TrimEnd('\'), $target, [System.StringComparison]::OrdinalIgnoreCase)) {
            $sel = @($w.Document.SelectedItems() | ForEach-Object { $_.Path })
            $rows += ($sel -join "`t")
        }
    } catch {}
}
$rows -join "`n"
"#;
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("HIKARI_REVEAL_TEST_DIR", dir)
        .output()
        .expect("run PowerShell Shell.Application query");
    assert!(
        out.status.success(),
        "PowerShell Explorer query failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout).replace('\r', "");
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|line| {
            line.split('\t')
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .collect()
}

#[cfg(windows)]
fn close_explorer_windows_on(dir: &std::path::Path) {
    use std::process::Command;

    const SCRIPT: &str = r#"
$target = [System.IO.Path]::GetFullPath($env:HIKARI_REVEAL_TEST_DIR).TrimEnd('\')
$shell = New-Object -ComObject Shell.Application
foreach ($w in @($shell.Windows())) {
    try {
        $folder = $w.Document.Folder.Self.Path
        if ($folder -and [System.String]::Equals([System.IO.Path]::GetFullPath($folder).TrimEnd('\'), $target, [System.StringComparison]::OrdinalIgnoreCase)) {
            $w.Quit()
        }
    } catch {}
}
"#;
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("HIKARI_REVEAL_TEST_DIR", dir)
        .output();
}

#[test]
fn explorer_shows_the_file_selected() {
    use hikari_os_hooks::{explorer_unavailable_reason, select_in_folder, wide_native_path};
    use std::path::Path;

    let wide = wide_native_path(Path::new("C:/media/ep 01 (ä).mkv"));
    assert_eq!(*wide.last().unwrap(), 0);
    let decoded = String::from_utf16(&wide[..wide.len() - 1]).unwrap();
    assert_eq!(decoded, r"C:\media\ep 01 (ä).mkv");

    let missing = std::env::temp_dir().join("hikari-no-such-reveal-target-xyz");
    let err = select_in_folder(&missing).expect_err("missing or non-Windows path errors");
    #[cfg(not(windows))]
    {
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
        assert!(explorer_unavailable_reason().is_some());
    }
    #[cfg(windows)]
    {
        use hikari_os_hooks::can_resolve_shell_item;

        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        let dir = unique_temp_dir("reveal");
        let first = dir.join("ep 00.mkv");
        let target = dir.join("ep 01 (ä).mkv");
        fs::write(&first, b"0").expect("write ep 00.mkv");
        fs::write(&target, b"1").expect("write ep 01 (ä).mkv");

        assert!(can_resolve_shell_item(&first).expect("COM resolve first"));
        assert!(can_resolve_shell_item(&target).expect("COM resolve non-ASCII target"));
        assert!(!can_resolve_shell_item(&missing).expect("COM missing path"));

        if std::env::var("HIKARI_SHOW_IN_FOLDER_EXPLORER").as_deref() == Ok("1")
            && explorer_unavailable_reason().is_none()
        {
            struct CloseExplorerOnDrop(PathBuf);
            impl Drop for CloseExplorerOnDrop {
                fn drop(&mut self) {
                    close_explorer_windows_on(&self.0);
                }
            }
            let _close = CloseExplorerOnDrop(dir.clone());
            assert!(query_explorer_selected(&dir).is_empty());
            select_in_folder(&target).expect("SHOpenFolderAndSelectItems");
            let deadline = Instant::now() + Duration::from_secs(30);
            let mut shown = Vec::new();
            while Instant::now() < deadline {
                shown = query_explorer_selected(&dir);
                if shown.len() == 1 && !shown[0].is_empty() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            assert_eq!(
                shown.len(),
                1,
                "expected 1 Explorer window on {}",
                dir.display()
            );
            assert_eq!(
                shown[0].len(),
                1,
                "expected 1 selected item: {:?}",
                shown[0]
            );
            let want = fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
            let got =
                fs::canonicalize(&shown[0][0]).unwrap_or_else(|_| PathBuf::from(&shown[0][0]));
            assert_eq!(
                got.to_string_lossy().to_lowercase(),
                want.to_string_lossy().to_lowercase()
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }
}

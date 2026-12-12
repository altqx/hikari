use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hikari_os_hooks::{
    AcquireOutcome, CrashGuard, InstanceEndpoint, SingleInstancePayload, acquire_or_forward,
    discover_pending_dumps, run_crash_monitor_server_with_poll_timeout, session_scope_key,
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

    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_cb = Arc::clone(&wakes);
    let primary = match acquire_or_forward(
        endpoint.clone(),
        &SingleInstancePayload::default(),
        Some(Arc::new(move || {
            wakes_cb.fetch_add(1, Ordering::Relaxed);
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

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut received = Vec::new();
    while Instant::now() < deadline {
        received.extend(primary.drain());
        if !received.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(received, vec![forwarded_payload]);
    assert!(wakes.load(Ordering::Relaxed) >= 1);

    drop(primary);

    // After primary drops cleanly, a new instance can acquire the same endpoint.
    let reacquired = acquire_or_forward(endpoint, &SingleInstancePayload::default(), None)
        .expect("reacquire after drop");
    assert!(matches!(reacquired, AcquireOutcome::Primary(_)));
    drop(reacquired);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn crash_monitor_round_trip_and_pending_dump_discovery() {
    let dir = unique_temp_dir("crash");
    let socket = dir.join("crash.sock");
    let dumps = dir.join("dumps");

    let poll_timeout = Duration::from_secs(5);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let socket_srv = socket.clone();
    let dumps_srv = dumps.clone();
    let server_thread = thread::spawn(move || {
        run_crash_monitor_server_with_poll_timeout(&socket_srv, &dumps_srv, &stop_srv, poll_timeout)
    });

    let deadline = Instant::now() + Duration::from_secs(2);
    let guard = loop {
        match CrashGuard::attach_to_server(&socket, None) {
            Ok(g) => break g,
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
            Err(err) => panic!("failed to attach to crash monitor: {err}"),
        }
    };
    guard.ping().expect("ping crash monitor");

    let drop_start = Instant::now();
    drop(guard);
    server_thread
        .join()
        .expect("join monitor thread")
        .expect("monitor exits cleanly");
    let elapsed = drop_start.elapsed();
    assert!(
        stop.load(Ordering::Acquire),
        "MSG_SHUTDOWN must set the server stop flag"
    );
    let max_shutdown = poll_timeout / 2;
    assert!(
        elapsed < max_shutdown,
        "clean monitor shutdown took {elapsed:?}, expected < {max_shutdown:?} (poll timeout {poll_timeout:?})"
    );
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

// parity: HelperHostTest.HelperStdoutNeverReachesTheProtocol
#[test]
fn helper_stdout_never_reaches_the_protocol() {
    use hikari_helper_framing::{Outcome, kind};
    use hikari_helper_host::{Event, HelperHost, HostError, Limits, State};
    use std::sync::Mutex;

    let wait_for = |mut cond: Box<dyn FnMut() -> bool>, timeout: Duration| {
        let deadline = Instant::now() + timeout;
        while !cond() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        cond()
    };

    let host = HelperHost::new(
        env!("CARGO_BIN_EXE_hikari-os-hooks-test-helper"),
        Vec::<&str>::new(),
        1,
        Limits::default(),
    );
    host.start();
    assert!(wait_for(
        Box::new(|| host.state() == State::Ready),
        Duration::from_secs(10),
    ));

    let noisy: Arc<Mutex<Vec<Result<Event, HostError>>>> = Arc::new(Mutex::new(Vec::new()));
    let echo: Arc<Mutex<Vec<Result<Event, HostError>>>> = Arc::new(Mutex::new(Vec::new()));
    let noisy_cb = Arc::clone(&noisy);
    let echo_cb = Arc::clone(&echo);
    assert!(
        host.request(1, b"noisy", move |ev| noisy_cb.lock().unwrap().push(ev))
            .is_ok()
    );
    assert!(
        host.request(1, b"echo:intact", move |ev| {
            echo_cb.lock().unwrap().push(ev)
        })
        .is_ok()
    );

    let is_resolved = |events: &Arc<Mutex<Vec<Result<Event, HostError>>>>| {
        matches!(
            events.lock().unwrap().last(),
            Some(Err(_))
                | Some(Ok(Event {
                    kind: kind::TERMINAL,
                    ..
                }))
        )
    };
    assert!(wait_for(
        Box::new(|| is_resolved(&noisy) && is_resolved(&echo)),
        Duration::from_secs(10),
    ));
    assert_eq!(
        noisy
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .as_ref()
            .unwrap()
            .outcome,
        Outcome::Ok
    );
    assert_eq!(echo.lock().unwrap()[0].as_ref().unwrap().payload, b"intact");
    assert_eq!(host.rejected_frames(), 0);

    assert!(wait_for(
        Box::new(|| {
            let diag = String::from_utf8_lossy(&host.diagnostics()).into_owned();
            diag.contains("junk on stderr") && diag.contains("HKRI junk on stdout")
        }),
        Duration::from_secs(10),
    ));
}

#[test]
fn wide_native_path_and_reveal_error_handling() {
    use hikari_os_hooks::{select_in_folder, wide_native_path};
    use std::path::Path;

    let wide = wide_native_path(Path::new("C:/media/ep 01 (ä).mkv"));
    assert_eq!(*wide.last().unwrap(), 0);
    let decoded = String::from_utf16(&wide[..wide.len() - 1]).unwrap();
    assert_eq!(decoded, r"C:\media\ep 01 (ä).mkv");

    let missing = std::env::temp_dir().join("hikari-no-such-reveal-target-xyz");
    let err = select_in_folder(&missing).expect_err("missing or non-Windows path errors");
    #[cfg(windows)]
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    #[cfg(not(windows))]
    assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
}

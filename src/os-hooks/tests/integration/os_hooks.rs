use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hikari_os_hooks::{CrashGuard, discover_pending_dumps, run_crash_monitor_server};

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
    let server_thread = thread::spawn(move || {
        run_crash_monitor_server(&socket_srv, &dumps, "0.1.0", &stop_srv, app_input)
    });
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
        run_crash_monitor_server(&socket_srv, &dumps_srv, "0.1.0", &stop_srv, app_input)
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

    fs::create_dir_all(&dumps).expect("create dumps dir");
    fs::write(dumps.join("b.dmp"), b"MDMP").expect("write b.dmp");
    fs::write(dumps.join("a.dmp"), b"MDMP").expect("write a.dmp");
    fs::write(dumps.join("ignore.txt"), b"nope").expect("write ignore.txt");

    let found = discover_pending_dumps(&dumps);
    assert_eq!(found.len(), 2);
    assert!(found[0].ends_with("a.dmp"));
    assert!(found[1].ends_with("b.dmp"));

    let _ = fs::remove_dir_all(&dir);
}

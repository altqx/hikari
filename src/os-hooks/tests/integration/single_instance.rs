#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use hikari_os_hooks::{
    HANDOFF_ACK, HANDOFF_MAGIC, RawServerListener, SingleInstance, SingleInstanceLocation,
    SingleInstanceRequest, SingleInstanceRole, WindowRequest, connect_raw_client, encode_commit,
    encode_options_request, encode_request, launch_files, save_handed_on, take_handed_on,
};

const HELPER_BIN: &str = env!("CARGO_BIN_EXE_hikari-os-hooks-test-helper");

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hk-si-{tag}-{}-{id}", std::process::id()));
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

fn make_location(dir: &TempDir, name: &str) -> SingleInstanceLocation {
    let unique = format!(
        "hk-{name}-{}-{}",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    );
    #[cfg(windows)]
    {
        let _ = dir;
        SingleInstanceLocation {
            server: unique.clone(),
            lock: format!(r"Local\{unique}"),
        }
    }
    #[cfg(not(windows))]
    {
        SingleInstanceLocation {
            server: dir
                .join(&format!("{unique}.sock"))
                .to_string_lossy()
                .into_owned(),
            lock: dir
                .join(&format!("{unique}.lock"))
                .to_string_lossy()
                .into_owned(),
        }
    }
}

fn role_code(role: SingleInstanceRole) -> i32 {
    match role {
        SingleInstanceRole::Primary => 10,
        SingleInstanceRole::Forwarded => 11,
        SingleInstanceRole::Alone => 12,
    }
}

fn spawn_child(
    loc: &SingleInstanceLocation,
    mode: &str,
    files: &[String],
    token: &str,
    window: WindowRequest,
    pick_folder: bool,
) -> Child {
    let mut cmd = Command::new(HELPER_BIN);
    cmd.args(files)
        .env("HIKARI_SINGLE_INSTANCE_CHILD", mode)
        .env("HIKARI_SINGLE_INSTANCE_SERVER", &loc.server)
        .env("HIKARI_SINGLE_INSTANCE_LOCK", &loc.lock)
        .env("HIKARI_SINGLE_INSTANCE_TOKEN", token)
        .env("HIKARI_SINGLE_INSTANCE_WINDOW", (window as i32).to_string())
        .env(
            "HIKARI_SINGLE_INSTANCE_PICK_FOLDER",
            if pick_folder { "1" } else { "0" },
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd.spawn().expect("spawn single-instance helper")
}

fn send_and_accept(
    holder: &SingleInstance,
    loc: &SingleInstanceLocation,
    files: &[String],
    token: &str,
) -> (i32, Vec<SingleInstanceRequest>) {
    let mut child = spawn_child(loc, "send", files, token, WindowRequest::Default, false);
    let received = wait_requests(holder, 1);
    let status = child.wait().expect("wait sender");
    (status.code().unwrap_or(-1), received)
}

fn wait_requests(holder: &SingleInstance, expected: usize) -> Vec<SingleInstanceRequest> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut collected = Vec::new();
    while collected.len() < expected && Instant::now() < deadline {
        collected.extend(holder.drain_requests());
        if collected.len() >= expected {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    collected
}

fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::new();
    for b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b':' | b'~') {
            encoded.push(*b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut encoded, "%{b:02X}");
        }
    }
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

fn wait_disconnected(client: &mut hikari_os_hooks::RawClientStream, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 16];
    while Instant::now() < deadline {
        match client.read_chunk_timeout(&mut buf, Duration::from_millis(25)) {
            Ok(0) => return true,
            Ok(_) => return false,
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return true,
        }
    }
    false
}

#[test]
fn launch_files_keep_files_only() {
    let dir = TempDir::new("keep-files");
    let cwd = dir.join("work");
    let abs = dir.join("abs").join("b.ass");
    let accented = dir.join("ü").join("é.ass");
    let args = vec![
        "a.ass".to_owned(),
        "--hikari-health=/x".to_owned(),
        "--hikari-updated-from=0.1.0".to_owned(),
        "sub/../c d.srt".to_owned(),
        abs.to_string_lossy().into_owned(),
        file_url(&accented),
        String::new(),
        "字幕.ass".to_owned(),
    ];
    let files = launch_files(&args, &cwd);
    assert_eq!(
        files,
        vec![
            cwd.join("a.ass").to_string_lossy().into_owned(),
            cwd.join("c d.srt").to_string_lossy().into_owned(),
            abs.to_string_lossy().into_owned(),
            accented.to_string_lossy().into_owned(),
            cwd.join("字幕.ass").to_string_lossy().into_owned(),
        ]
    );
    assert!(launch_files(&["--version".to_owned()], &cwd).is_empty());
}

#[test]
fn launch_files_decode_file_urls() {
    let dir = TempDir::new("decode-urls");
    let files = launch_files(
        &["file:///tmp/a%20b/%E5%AD%97%E5%B9%95.ass".to_owned()],
        dir.path(),
    );
    assert_eq!(files.len(), 1);
    assert!(files[0].ends_with("a b/字幕.ass") || files[0].ends_with(r"a b\字幕.ass"));
}

#[test]
fn a_later_start_hands_its_files_over() {
    let dir = TempDir::new("handover");
    let loc = make_location(&dir, "handover");
    let holder = SingleInstance::new(loc.clone());
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    assert!(holder.listening());
    drop(SingleInstance::new(loc.clone()));
    let files = vec![
        dir.join("a.ass").to_string_lossy().into_owned(),
        dir.join("字幕 b.ass").to_string_lossy().into_owned(),
    ];
    let (role, received) = send_and_accept(&holder, &loc, &files, "token-1");
    assert_eq!(role, role_code(SingleInstanceRole::Forwarded));
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].files, files);
    assert_eq!(received[0].activation_token, "token-1");
    assert_eq!(received[0].window, WindowRequest::Default);
}

#[test]
fn a_start_during_closing_opens_its_files_itself() {
    let dir = TempDir::new("closing");
    let loc = make_location(&dir, "closing");
    let holder = SingleInstance::new(loc.clone());
    let nothing = SingleInstanceRequest::default();
    assert_eq!(
        holder.claim(&nothing, true, Duration::ZERO),
        SingleInstanceRole::Primary
    );
    let (asked, waiting) = mpsc::channel();
    holder.set_on_request(Arc::new(move || {
        let _ = asked.send(());
    }));
    let late = SingleInstance::new(loc);
    let request = SingleInstanceRequest {
        files: vec![dir.join("late.ass").to_string_lossy().into_owned()],
        ..SingleInstanceRequest::default()
    };
    thread::scope(|scope| {
        let role = scope.spawn(|| late.claim(&request, true, Duration::from_secs(60)));
        waiting
            .recv_timeout(Duration::from_secs(30))
            .expect("the late start asked");
        holder.release();
        assert_eq!(role.join().unwrap(), SingleInstanceRole::Primary);
    });
    assert!(holder.drain_requests().is_empty());
}

#[test]
fn an_app_that_does_not_answer_in_time_cannot_open_the_files_later() {
    let dir = TempDir::new("no-answer");
    let loc = make_location(&dir, "noanswer");
    let holder = SingleInstance::new(loc.clone());
    let nothing = SingleInstanceRequest::default();
    assert_eq!(
        holder.claim(&nothing, true, Duration::ZERO),
        SingleInstanceRole::Primary
    );
    let late = SingleInstance::new(loc.clone());
    assert_eq!(
        late.claim(&nothing, true, Duration::from_millis(300)),
        SingleInstanceRole::Alone
    );

    let mut client = connect_raw_client(&loc.server, Duration::from_secs(2)).expect("connect");
    client
        .write_all_timeout(&encode_request(&nothing), Duration::from_secs(2))
        .expect("write request");
    let mut ack = [0u8; 1];
    client
        .read_chunk_timeout(&mut ack, Duration::from_secs(5))
        .expect("read ack");
    assert_eq!(ack[0], HANDOFF_ACK);
    client
        .write_all_timeout(&encode_commit(200), Duration::from_secs(2))
        .expect("write commit");
    assert!(wait_disconnected(&mut client, Duration::from_secs(30)));
    assert!(holder.drain_requests().is_empty());
}

#[test]
fn a_saved_list_has_one_taker_and_outlives_a_start_that_died() {
    let dir = TempDir::new("kept");
    let path = dir.join("HandedOn-test.json");
    let take = || take_handed_on(&path, 3600);
    let names = |list: &[&str]| list.iter().map(|&n| n.to_owned()).collect::<Vec<_>>();

    assert!(save_handed_on(&path, &names(&["a.ass"])));
    let first = take();
    assert_eq!(first.to_open.files(), names(&["a.ass"]));
    assert!(take().to_open.files().is_empty());
    assert!(save_handed_on(&path, &names(&["b.ass"])));
    drop(first);
    let second = take();
    assert_eq!(second.to_open.files(), names(&["a.ass", "b.ass"]));
    second.to_open.finish();
    assert!(take().to_open.files().is_empty());

    assert!(save_handed_on(&path, &names(&["crashes.ass"])));
    for _ in 0..2 {
        assert_eq!(take().to_open.files(), names(&["crashes.ass"]));
    }
    for _ in 0..2 {
        let taken = take();
        assert!(taken.to_open.files().is_empty());
        assert_eq!(taken.given_up.files(), names(&["crashes.ass"]));
    }
    take().given_up.finish();
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_holder_that_closes_before_the_commit_is_not_trusted() {
    let dir = TempDir::new("drop-commit");
    let loc = make_location(&dir, "dropc");
    let lock_holder = SingleInstance::new(SingleInstanceLocation {
        server: format!("{}-elsewhere", loc.server),
        lock: loc.lock.clone(),
    });
    assert_eq!(
        lock_holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );

    let mut listener = RawServerListener::bind(&loc.server).expect("bind dropping server");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let dropped = Arc::new(AtomicUsize::new(0));
    let dropped_srv = Arc::clone(&dropped);
    let server_thread = thread::spawn(move || {
        while !stop_srv.load(Ordering::Acquire) {
            let Ok(mut conn) = listener.accept() else {
                break;
            };
            if stop_srv.load(Ordering::Acquire) {
                break;
            }
            let mut buf = Vec::new();
            let mut chunk = [0u8; 512];
            let header_len = HANDOFF_MAGIC.len() + 4;
            while let Ok(n) = conn.read_chunk_timeout(&mut chunk, Duration::from_millis(200)) {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() >= header_len {
                    let size = u32::from_be_bytes(
                        buf[HANDOFF_MAGIC.len()..header_len].try_into().unwrap(),
                    ) as usize;
                    if buf.len() >= header_len + size {
                        let _ = conn.write_all(&[HANDOFF_ACK]);
                        let mut commit = [0u8; 16];
                        let _ = conn.read_chunk_timeout(&mut commit, Duration::from_millis(500));
                        dropped_srv.fetch_add(1, Ordering::Relaxed);
                        break;
                    }
                }
            }
        }
    });

    let sender = SingleInstance::new(loc.clone());
    assert_eq!(
        sender.claim(
            &SingleInstanceRequest {
                files: vec![dir.join("g.ass").to_string_lossy().into_owned()],
                ..SingleInstanceRequest::default()
            },
            true,
            Duration::from_millis(500),
        ),
        SingleInstanceRole::Alone
    );
    assert!(dropped.load(Ordering::Relaxed) > 0);
    stop.store(true, Ordering::Release);
    let _ = connect_raw_client(&loc.server, Duration::from_millis(50));
    let _ = server_thread.join();
}

#[test]
fn options_it_does_not_know_are_ignored() {
    let dir = TempDir::new("unknown-opts");
    let loc = make_location(&dir, "opts");
    let holder = SingleInstance::new(loc.clone());
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    let mut client = connect_raw_client(&loc.server, Duration::from_secs(2)).expect("connect");
    let mut options = BTreeMap::new();
    options.insert("pick-folder".to_owned(), "1".to_owned());
    options.insert("window".to_owned(), "2".to_owned());
    options.insert("from-a-later-version".to_owned(), "x".to_owned());
    client
        .write_all_timeout(
            &encode_options_request(&[], "", &options),
            Duration::from_secs(2),
        )
        .expect("write options");
    let mut ack = [0u8; 1];
    assert_eq!(
        client
            .read_chunk_timeout(&mut ack, Duration::from_secs(2))
            .expect("read ack"),
        1
    );
    assert_eq!(ack[0], HANDOFF_ACK);
    client
        .write_all_timeout(&encode_commit(10_000), Duration::from_secs(2))
        .expect("write commit");
    let received = wait_requests(&holder, 1);
    assert_eq!(received.len(), 1);
    assert!(received[0].pick_folder);
    assert_eq!(received[0].window, WindowRequest::Reuse);
}

#[test]
fn a_lower_integrity_start_hands_nothing_over() {
    #[cfg(windows)]
    {
        use hikari_os_hooks::single_instance_host::spawn_at_low_integrity;
        let dir = TempDir::new("low-il");
        let loc = make_location(&dir, "lowil");
        let holder = SingleInstance::new(loc.clone());
        assert_eq!(
            holder.claim(
                &SingleInstanceRequest::default(),
                true,
                Duration::from_secs(3)
            ),
            SingleInstanceRole::Primary
        );
        let cmd_line = format!(
            "\"{}\" single-instance-send \"{}\" \"{}\" \"{}\"",
            HELPER_BIN,
            loc.server,
            loc.lock,
            dir.join("low.ass").to_string_lossy()
        );
        let status = spawn_at_low_integrity(Path::new(HELPER_BIN), &cmd_line)
            .expect("spawn low-integrity child");
        assert_eq!(status as i32, role_code(SingleInstanceRole::Alone));
        assert!(holder.drain_requests().is_empty());
        assert!(holder.listening());
    }
}

#[test]
fn malformed_requests_are_dropped() {
    let dir = TempDir::new("malformed");
    let loc = make_location(&dir, "badreq");
    let holder = SingleInstance::new(loc.clone());
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );

    let mut too_long = HANDOFF_MAGIC.to_vec();
    too_long.extend_from_slice(&0x7fff_ffffu32.to_be_bytes());
    let mut bad_body = HANDOFF_MAGIC.to_vec();
    bad_body.extend_from_slice(&2u32.to_be_bytes());
    bad_body.extend_from_slice(b"xy");

    for bytes in [b"GET / HTTP/1.0\r\n\r\n".to_vec(), too_long, bad_body] {
        let mut client = connect_raw_client(&loc.server, Duration::from_secs(2)).expect("connect");
        client
            .write_all_timeout(&bytes, Duration::from_secs(2))
            .expect("write malformed");
        assert!(wait_disconnected(&mut client, Duration::from_secs(2)));
    }
    assert!(holder.drain_requests().is_empty());
    let (role, received) = send_and_accept(&holder, &loc, &[], "");
    assert_eq!(role, role_code(SingleInstanceRole::Forwarded));
    assert_eq!(received, [SingleInstanceRequest::default()]);
}

#[test]
fn each_session_has_its_own() {
    let shared = SingleInstance::for_session().expect("session location");
    let [one, other] = ["one", "other"]
        .map(|name| SingleInstance::for_session_and_folder(Path::new(name)).expect("own folder"));
    for (a, b) in [(&shared, &one), (&shared, &other), (&one, &other)] {
        assert_ne!(a.server, b.server);
        assert_ne!(a.lock, b.lock);
        assert_ne!(a.tag(), b.tag());
    }
    #[cfg(windows)]
    {
        use hikari_os_hooks::single_instance_host::{
            current_process_is_elevated, current_session_id,
        };
        let here = SingleInstance::for_session().expect("session location");
        assert!(
            here.lock
                .starts_with(r"Local\io.github.altqx.HikariSub.Instance-S-1-")
        );
        let session = current_session_id().expect("session id");
        assert!(here.server.ends_with(&format!("-{session}")));
        let elevated = current_process_is_elevated().expect("elevation");
        assert_eq!(here.lock.contains("-IL"), elevated);
        assert_eq!(SingleInstance::trusts_user_files(), !elevated);
        assert!(here.server.starts_with(&here.lock[6..]));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let runtime_dir = TempDir::new("rt");
        fs::set_permissions(runtime_dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let rt = runtime_dir.path().to_string_lossy().into_owned();

        assert!(SingleInstance::trusts_user_files());
        let x0 = SingleInstance::for_session_with_env(None, Some(":0"), Some(&rt)).unwrap();
        assert!(x0.server.starts_with(&format!("{rt}/")));
        assert!(x0.lock.starts_with(&format!("{rt}/")));

        let x1 = SingleInstance::for_session_with_env(None, Some(":1"), Some(&rt)).unwrap();
        let w1 =
            SingleInstance::for_session_with_env(Some("wayland-1"), Some(":1"), Some(&rt)).unwrap();
        assert_ne!(x0.server, x1.server);
        assert_ne!(x0.lock, x1.lock);
        assert_ne!(w1.server, x1.server);
        assert_ne!(w1.server, x0.server);

        let w1_abs = SingleInstance::for_session_with_env(
            Some(&format!("{rt}/wayland-1")),
            Some(":1"),
            Some(&rt),
        )
        .unwrap();
        assert_eq!(w1_abs.server, w1.server);

        for same in [":0.0", ":0.1", "unix:0", "unix:0.0"] {
            let candidate =
                SingleInstance::for_session_with_env(None, Some(same), Some(&rt)).unwrap();
            assert_eq!(candidate.server, x0.server);
        }
        let x10 = SingleInstance::for_session_with_env(None, Some(":10"), Some(&rt)).unwrap();
        assert_ne!(x10.server, x1.server);

        let deep = runtime_dir.join(&"r".repeat(100));
        fs::create_dir(&deep).unwrap();
        fs::set_permissions(&deep, fs::Permissions::from_mode(0o700)).unwrap();
        let too_long = SingleInstance::for_session_with_env(
            Some("wayland-1"),
            Some(":1"),
            Some(&deep.to_string_lossy()),
        )
        .unwrap();
        assert!(too_long.server.len() < 108);
        assert!(too_long.server.contains("hikarisub-"));

        for bad_mode in [0o755, 0o500, 0o600] {
            fs::set_permissions(runtime_dir.path(), fs::Permissions::from_mode(bad_mode)).unwrap();
            let fallback =
                SingleInstance::for_session_with_env(Some("wayland-1"), Some(":1"), Some(&rt))
                    .unwrap();
            assert!(fallback.server.contains("hikarisub-"));
        }
        fs::set_permissions(runtime_dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    }
}

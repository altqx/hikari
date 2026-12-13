#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hikari_os_hooks::{
    HANDOFF_ACK, HANDOFF_MAGIC, HANDOFF_TAKEN, RawServerListener, SingleInstance,
    SingleInstanceLocation, SingleInstanceRequest, SingleInstanceRole, SingleInstanceTimings,
    WindowRequest, connect_raw_client, encode_commit, encode_options_request, encode_request,
    is_app_link, launch_files, save_handed_on, save_handed_on_at, take_handed_on,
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

fn run_sender(
    loc: &SingleInstanceLocation,
    files: &[String],
    token: &str,
    window: WindowRequest,
    pick_folder: bool,
) -> i32 {
    let mut child = spawn_child(loc, "send", files, token, window, pick_folder);
    let status = child.wait().expect("wait sender");
    status.code().unwrap_or(-1)
}

fn wait_holding(child: &mut Child) {
    let stdout = child.stdout.take().expect("helper stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read holding line");
    assert_eq!(line.trim(), "holding");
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

// parity: SingleInstanceTests::launchFilesKeepFilesOnly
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

// parity: SingleInstanceTests::launchFilesKeepLinksAsGiven
#[test]
fn launch_files_keep_links_as_given() {
    let dir = TempDir::new("keep-links");
    let cwd = dir.join("work");
    let link = "hikarisub://plugin/install?id=com.example.hello".to_owned();
    let odd = "HikariSub:whatever?x=1".to_owned();
    let files = launch_files(
        &[link.clone(), "hikarisub.ass".to_owned(), odd.clone()],
        &cwd,
    );
    assert_eq!(
        files,
        vec![
            link.clone(),
            cwd.join("hikarisub.ass").to_string_lossy().into_owned(),
            odd.clone(),
        ]
    );
    assert!(is_app_link(&link) && is_app_link(&odd));
    assert!(!is_app_link(&cwd.join("hikarisub.ass").to_string_lossy()));
    assert!(!is_app_link("file:///tmp/a.ass"));
}

// parity: SingleInstanceTests::launchFilesDecodeFileUrls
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

// parity: SingleInstanceTests::aLaterStartHandsItsFilesOver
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
    let files = vec![
        dir.join("a.ass").to_string_lossy().into_owned(),
        dir.join("字幕 b.ass").to_string_lossy().into_owned(),
    ];
    assert_eq!(
        run_sender(&loc, &files, "token-1", WindowRequest::Default, false),
        role_code(SingleInstanceRole::Forwarded)
    );
    let received = wait_requests(&holder, 1);
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].files, files);
    assert_eq!(received[0].activation_token, "token-1");
    assert_eq!(received[0].window, WindowRequest::Default);
}

// parity: SingleInstanceTests::aWindowFlagTravelsWithTheFiles
#[test]
fn a_window_flag_travels_with_the_files() {
    let dir = TempDir::new("window-flag");
    let loc = make_location(&dir, "window");
    let holder = SingleInstance::new(loc.clone());
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    let folder = vec![dir.join("show").to_string_lossy().into_owned()];
    for w in [WindowRequest::New, WindowRequest::Reuse] {
        assert_eq!(
            run_sender(&loc, &folder, "", w, false),
            role_code(SingleInstanceRole::Forwarded)
        );
    }
    let received = wait_requests(&holder, 2);
    assert_eq!(received.len(), 2);
    assert_eq!(received[0].window, WindowRequest::New);
    assert_eq!(received[1].window, WindowRequest::Reuse);
    assert_eq!(received[1].files, folder);
}

// parity: SingleInstanceTests::aFolderPickerRequestTravelsWithTheWindowFlag
#[test]
fn a_folder_picker_request_travels_with_the_window_flag() {
    let dir = TempDir::new("pick-folder");
    let loc = make_location(&dir, "pick");
    let holder = SingleInstance::new(loc.clone());
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    assert_eq!(
        run_sender(&loc, &[], "", WindowRequest::New, true),
        role_code(SingleInstanceRole::Forwarded)
    );
    assert_eq!(
        run_sender(&loc, &[], "", WindowRequest::Default, false),
        role_code(SingleInstanceRole::Forwarded)
    );
    let received = wait_requests(&holder, 2);
    assert_eq!(received.len(), 2);
    assert!(received[0].pick_folder);
    assert_eq!(received[0].window, WindowRequest::New);
    assert!(received[0].files.is_empty());
    assert!(!received[1].pick_folder);
}

// parity: SingleInstanceTests::aStartWithoutFilesHandsOverToo
#[test]
fn a_start_without_files_hands_over_too() {
    let dir = TempDir::new("no-files");
    let loc = make_location(&dir, "nofiles");
    let holder = SingleInstance::new(loc.clone());
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    assert_eq!(
        run_sender(&loc, &[], "", WindowRequest::Default, false),
        role_code(SingleInstanceRole::Forwarded)
    );
    let received = wait_requests(&holder, 1);
    assert_eq!(received.len(), 1);
    assert!(received[0].files.is_empty());
}

// parity: SingleInstanceTests::aCrashedHolderDoesNotBlockTheNextStart
#[test]
fn a_crashed_holder_does_not_block_the_next_start() {
    let dir = TempDir::new("crashed");
    let loc = make_location(&dir, "crashed");
    let mut crashed = spawn_child(&loc, "hold", &[], "", WindowRequest::Default, false);
    wait_holding(&mut crashed);
    crashed.kill().expect("kill holder");
    let _ = crashed.wait();
    #[cfg(not(windows))]
    assert!(Path::new(&loc.server).exists());

    let next = SingleInstance::new(loc.clone());
    assert_eq!(
        next.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    assert!(next.listening());
    let f = vec![dir.join("c.ass").to_string_lossy().into_owned()];
    assert_eq!(
        run_sender(&loc, &f, "", WindowRequest::Default, false),
        role_code(SingleInstanceRole::Forwarded)
    );
    assert_eq!(wait_requests(&next, 1).len(), 1);
}

// parity: SingleInstanceTests::aStaleSocketFileIsReplaced
#[test]
fn a_stale_socket_file_is_replaced() {
    #[cfg(not(windows))]
    {
        let dir = TempDir::new("stale-sock");
        let loc = make_location(&dir, "stale");
        fs::write(&loc.server, b"stale").expect("write stale file");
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
        assert_eq!(
            run_sender(&loc, &[], "", WindowRequest::Default, false),
            role_code(SingleInstanceRole::Forwarded)
        );
    }
}

// parity: SingleInstanceTests::aHolderThatDoesNotAnswerIsLeftAlone
#[test]
fn a_holder_that_does_not_answer_is_left_alone() {
    let dir = TempDir::new("hung");
    let loc = make_location(&dir, "hung");
    let mut hung = spawn_child(&loc, "hang", &[], "", WindowRequest::Default, false);
    wait_holding(&mut hung);

    let second = SingleInstance::new(loc);
    let started = Instant::now();
    assert_eq!(
        second.claim(
            &SingleInstanceRequest {
                files: vec![dir.join("d.ass").to_string_lossy().into_owned()],
                ..SingleInstanceRequest::default()
            },
            true,
            Duration::from_millis(600),
        ),
        SingleInstanceRole::Alone
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!second.listening());

    let no_handover = Instant::now();
    assert_eq!(
        second.claim(
            &SingleInstanceRequest::default(),
            false,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Alone
    );
    assert!(no_handover.elapsed() < Duration::from_secs(1));

    let _ = hung.kill();
    let _ = hung.wait();
}

// parity: SingleInstanceTests::aStartThatGaveUpIsNotOpenedLater
#[test]
fn a_start_that_gave_up_is_not_opened_later() {
    let dir = TempDir::new("gave-up");
    let loc = make_location(&dir, "gaveup");
    let holder = SingleInstance::new(loc.clone());
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    holder.set_reads_paused(true);

    let late = SingleInstance::new(loc.clone());
    assert_eq!(
        late.claim(
            &SingleInstanceRequest {
                files: vec![dir.join("e.ass").to_string_lossy().into_owned()],
                ..SingleInstanceRequest::default()
            },
            true,
            Duration::from_millis(300),
        ),
        SingleInstanceRole::Alone
    );
    holder.set_reads_paused(false);
    thread::sleep(Duration::from_millis(200));
    assert!(holder.drain_requests().is_empty());

    let next = vec![dir.join("f.ass").to_string_lossy().into_owned()];
    assert_eq!(
        run_sender(&loc, &next, "", WindowRequest::Default, false),
        role_code(SingleInstanceRole::Forwarded)
    );
    let received = wait_requests(&holder, 1);
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].files, next);
    thread::sleep(Duration::from_millis(150));
    assert!(holder.drain_requests().is_empty());
}

// parity: SingleInstanceTests::aHolderThatClosesBeforeTheCommitIsNotTrusted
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

// parity: SingleInstanceTests::aStartWaitsNoLongerThanItsTimeout
#[test]
fn a_start_waits_no_longer_than_its_timeout() {
    let dir = TempDir::new("silent-ack");
    let loc = make_location(&dir, "silent");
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

    let mut listener = RawServerListener::bind(&loc.server).expect("bind silent server");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let server_thread = thread::spawn(move || {
        let mut held = Vec::new();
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
                        break;
                    }
                }
            }
            held.push(conn);
        }
    });

    let sender = SingleInstance::new(loc.clone());
    let started = Instant::now();
    assert_eq!(
        sender.claim(
            &SingleInstanceRequest {
                files: vec![dir.join("j.ass").to_string_lossy().into_owned()],
                ..SingleInstanceRequest::default()
            },
            true,
            Duration::from_millis(600),
        ),
        SingleInstanceRole::Alone
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    stop.store(true, Ordering::Release);
    let _ = connect_raw_client(&loc.server, Duration::from_millis(50));
    let _ = server_thread.join();
}

// parity: SingleInstanceTests::optionsItDoesNotKnowAreIgnored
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

// parity: SingleInstanceTests::aMalformedOptionIsRefused
#[test]
fn a_malformed_option_is_refused() {
    let dir = TempDir::new("bad-opt");
    let loc = make_location(&dir, "badopt");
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
    options.insert("pick-folder".to_owned(), "yes".to_owned());
    client
        .write_all_timeout(
            &encode_options_request(&[], "", &options),
            Duration::from_secs(2),
        )
        .expect("write bad option");
    assert!(wait_disconnected(&mut client, Duration::from_secs(2)));
    assert!(holder.drain_requests().is_empty());
}

// parity: SingleInstanceTests::releaseDropsWhatItHasNotTaken
#[test]
fn release_drops_what_it_has_not_taken() {
    let dir = TempDir::new("release-drop");
    let loc = make_location(&dir, "reldrop");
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
    let frame = encode_request(&SingleInstanceRequest {
        files: vec![dir.join("h.ass").to_string_lossy().into_owned()],
        ..SingleInstanceRequest::default()
    });
    client
        .write_all_timeout(&frame, Duration::from_secs(2))
        .expect("write req");
    let mut ack = [0u8; 1];
    assert_eq!(
        client
            .read_chunk_timeout(&mut ack, Duration::from_secs(2))
            .expect("read ack"),
        1
    );
    assert_eq!(ack[0], HANDOFF_ACK);
    holder.release();
    let _ = client.write_all_timeout(&encode_commit(10_000), Duration::from_millis(200));
    assert!(wait_disconnected(&mut client, Duration::from_secs(2)));
    assert!(holder.drain_requests().is_empty());
}

// parity: SingleInstanceTests::aTakenRequestIsLeftForItsSenderToClose
#[test]
fn a_taken_request_is_left_for_its_sender_to_close() {
    let dir = TempDir::new("taken-stay");
    let loc = make_location(&dir, "taken");
    let timings = SingleInstanceTimings {
        read_timeout: Duration::from_millis(350),
        max_commit_window: Duration::from_millis(350),
        min_receipt_wait: Duration::from_millis(100),
    };
    let holder = SingleInstance::with_timings(loc.clone(), timings);
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    let mut client = connect_raw_client(&loc.server, Duration::from_secs(2)).expect("connect");
    thread::sleep(Duration::from_millis(200));
    let frame = encode_request(&SingleInstanceRequest {
        files: vec![dir.join("t.ass").to_string_lossy().into_owned()],
        ..SingleInstanceRequest::default()
    });
    client
        .write_all_timeout(&frame, Duration::from_secs(2))
        .expect("write req");
    let mut ack = [0u8; 1];
    assert_eq!(
        client
            .read_chunk_timeout(&mut ack, Duration::from_secs(2))
            .expect("read ack"),
        1
    );
    assert_eq!(ack[0], HANDOFF_ACK);
    client
        .write_all_timeout(&encode_commit(700), Duration::from_secs(2))
        .expect("write commit");
    assert_eq!(wait_requests(&holder, 1).len(), 1);
    thread::sleep(Duration::from_millis(450));
    let mut receipt = [0u8; 1];
    assert_eq!(
        client
            .read_chunk_timeout(&mut receipt, Duration::from_secs(1))
            .expect("read receipt"),
        1
    );
    assert_eq!(receipt[0], HANDOFF_TAKEN);
}

// parity: SingleInstanceTests::aReleaseRightAfterTakingKeepsTheReceipt
#[test]
fn a_release_right_after_taking_keeps_the_receipt() {
    let dir = TempDir::new("release-after-take");
    let loc = make_location(&dir, "reltake");
    let holder = Arc::new(SingleInstance::new(loc.clone()));
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    let holder_cb = Arc::clone(&holder);
    let got = Arc::new(Mutex::new(Vec::new()));
    let got_cb = Arc::clone(&got);
    holder.set_on_request(Arc::new(move |req| {
        got_cb.lock().unwrap().push(req);
        holder_cb.release();
    }));
    let files = vec![dir.join("r.ass").to_string_lossy().into_owned()];
    assert_eq!(
        run_sender(&loc, &files, "", WindowRequest::Default, false),
        role_code(SingleInstanceRole::Forwarded)
    );
    assert_eq!(got.lock().unwrap().len(), 1);
    assert!(!holder.listening());
}

// parity: SingleInstanceTests::aLowerIntegrityStartHandsNothingOver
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

// parity: SingleInstanceTests::aLateCommitIsNotTaken
#[test]
fn a_late_commit_is_not_taken() {
    let dir = TempDir::new("late-commit");
    let loc = make_location(&dir, "late");
    let timings = SingleInstanceTimings {
        read_timeout: Duration::from_secs(2),
        max_commit_window: Duration::from_millis(250),
        min_receipt_wait: Duration::from_millis(100),
    };
    let holder = SingleInstance::with_timings(loc.clone(), timings);
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    let mut client = connect_raw_client(&loc.server, Duration::from_secs(2)).expect("connect");
    let frame = encode_request(&SingleInstanceRequest {
        files: vec![dir.join("i.ass").to_string_lossy().into_owned()],
        ..SingleInstanceRequest::default()
    });
    client
        .write_all_timeout(&frame, Duration::from_secs(2))
        .expect("write req");
    let mut ack = [0u8; 1];
    assert_eq!(
        client
            .read_chunk_timeout(&mut ack, Duration::from_secs(2))
            .expect("read ack"),
        1
    );
    assert_eq!(ack[0], HANDOFF_ACK);
    holder.set_reads_paused(true);
    client
        .write_all_timeout(&encode_commit(10_000), Duration::from_secs(2))
        .expect("write commit");
    thread::sleep(Duration::from_millis(350));
    holder.set_reads_paused(false);
    assert!(wait_disconnected(&mut client, Duration::from_secs(2)));
    assert!(holder.drain_requests().is_empty());
}

// parity: SingleInstanceTests::handedOnFilesWaitForTheNextStart
#[test]
fn handed_on_files_wait_for_the_next_start() {
    let dir = TempDir::new("handed-on");
    let kept = dir.join("handed/HandedOn.txt");
    let a = dir.join("a.ass").to_string_lossy().into_owned();
    let b = dir.join("字幕 b.ass").to_string_lossy().into_owned();
    assert!(take_handed_on(&kept, 3600).is_empty());
    assert!(save_handed_on(&kept, std::slice::from_ref(&a)));
    assert!(save_handed_on(&kept, &[b.clone(), a.clone()]));
    assert_eq!(take_handed_on(&kept, 3600), vec![a.clone(), b]);
    assert!(!kept.exists());
    assert!(take_handed_on(&kept, 3600).is_empty());

    let odd = dir.join("two\nlines.ass").to_string_lossy().into_owned();
    assert!(save_handed_on(&kept, std::slice::from_ref(&odd)));
    assert_eq!(take_handed_on(&kept, 3600), vec![odd]);

    let old_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        - 7200;
    assert!(save_handed_on_at(&kept, std::slice::from_ref(&a), old_ts));
    assert!(take_handed_on(&kept, 3600).is_empty());
    assert!(!kept.exists());

    let plain = dir.join("plain");
    fs::write(&plain, b"").expect("write plain file");
    assert!(!save_handed_on(&plain.join("HandedOn.txt"), &[a]));
}

// parity: SingleInstanceTests::aStartThatCannotListenGivesTheInstanceUp
#[test]
fn a_start_that_cannot_listen_gives_the_instance_up() {
    let dir = TempDir::new("deaf");
    let loc = make_location(&dir, "deaf");
    #[cfg(windows)]
    let refused = format!("hikari-test-{}", "x".repeat(300));
    #[cfg(not(windows))]
    let refused = dir
        .join(&format!("{}.sock", "x".repeat(200)))
        .to_string_lossy()
        .into_owned();

    let deaf = SingleInstance::new(SingleInstanceLocation {
        server: refused,
        lock: loc.lock.clone(),
    });
    assert_eq!(
        deaf.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Alone
    );
    assert!(!deaf.listening());

    let next = SingleInstance::new(loc);
    assert_eq!(
        next.claim(
            &SingleInstanceRequest::default(),
            false,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    assert!(next.listening());
}

// parity: SingleInstanceTests::anAloneStartTakesTheInstanceOnceFree
#[test]
fn an_alone_start_takes_the_instance_once_free() {
    let dir = TempDir::new("reclaim");
    let loc = make_location(&dir, "reclaim");
    let mut first = spawn_child(&loc, "hold", &[], "", WindowRequest::Default, false);
    wait_holding(&mut first);

    let watched = SingleInstance::new(loc.clone());
    assert_eq!(
        watched.claim(
            &SingleInstanceRequest::default(),
            false,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Alone
    );
    assert!(!watched.reclaim());
    assert!(!watched.listening());

    first.kill().expect("kill first");
    let _ = first.wait();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !watched.reclaim() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(watched.listening());
    let f = vec![dir.join("k.ass").to_string_lossy().into_owned()];
    assert_eq!(
        run_sender(&loc, &f, "", WindowRequest::Default, false),
        role_code(SingleInstanceRole::Forwarded)
    );
    assert_eq!(wait_requests(&watched, 1).len(), 1);
}

// parity: SingleInstanceTests::releaseLetsTheNextStartClaim
#[test]
fn release_lets_the_next_start_claim() {
    let dir = TempDir::new("release-claim");
    let loc = make_location(&dir, "relclaim");
    let holder = SingleInstance::new(loc.clone());
    assert_eq!(
        holder.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
    holder.release();
    assert!(!holder.listening());
    assert_eq!(
        run_sender(&loc, &[], "", WindowRequest::Default, false),
        role_code(SingleInstanceRole::Primary)
    );
    let again = SingleInstance::new(loc);
    assert_eq!(
        again.claim(
            &SingleInstanceRequest::default(),
            true,
            Duration::from_secs(3)
        ),
        SingleInstanceRole::Primary
    );
}

// parity: SingleInstanceTests::malformedRequestsAreDropped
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
    assert_eq!(
        run_sender(&loc, &[], "", WindowRequest::Default, false),
        role_code(SingleInstanceRole::Forwarded)
    );
}

// parity: SingleInstanceTests::eachSessionHasItsOwn
#[test]
fn each_session_has_its_own() {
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

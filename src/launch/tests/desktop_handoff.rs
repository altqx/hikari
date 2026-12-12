#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use hikari_launch::{
    DesktopHandoff, RECORDED_SCHEMES, RecordingDesktopGuard, StartedProcess, UNHANDLED_EXIT_CODE,
    file_url_from_path, issue_report_url, open_user_folder, user_guide_url,
};

const PROBE_BIN: &str = env!("CARGO_BIN_EXE_hikari-launch-desktop-guard-probe");

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hk-dh-{tag}-{}-{id}", std::process::id()));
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

// parity: DesktopHandoffTests::theRecordingHandlersTakeFileHttpAndHttps
#[test]
fn the_recording_handlers_take_file_http_and_https() {
    assert_eq!(
        RecordingDesktopGuard::recorded_schemes(),
        &["file", "http", "https"]
    );
    assert_eq!(RECORDED_SCHEMES, &["file", "http", "https"]);

    let dir = TempDir::new("schemes");
    let urls = vec![
        file_url_from_path(dir.path()),
        "http://example.invalid/a".to_owned(),
        "https://example.invalid/b".to_owned(),
    ];
    let mut handoff = DesktopHandoff::new(RecordingDesktopGuard::new());
    for url in &urls {
        assert!(handoff.open_url(url));
    }
    assert_eq!(handoff.routes().opened(), urls.as_slice());
    assert!(handoff.routes().refused().is_empty());
    assert_eq!(handoff.routes().exit_code(), 0);
}

// parity: DesktopHandoffTests::qmlOpensThroughTheRecordingHandlers
#[test]
fn qml_opens_through_the_recording_handlers() {
    let mut handoff = DesktopHandoff::new(RecordingDesktopGuard::new());
    let ui_open_externally =
        |handoff: &mut DesktopHandoff<RecordingDesktopGuard>, url: &str| handoff.open_url(url);
    assert!(ui_open_externally(
        &mut handoff,
        "https://example.invalid/qml"
    ));
    assert_eq!(
        handoff.routes().opened(),
        &["https://example.invalid/qml".to_owned()]
    );
    assert!(handoff.routes().refused().is_empty());
}

// parity: DesktopHandoffTests::theApplicationsHandOffsAreRecorded
#[test]
fn the_applications_hand_offs_are_recorded() {
    let dir = TempDir::new("app-handoff");
    let mut handoff = DesktopHandoff::new(RecordingDesktopGuard::new());

    let page = "https://example.invalid/c";
    assert!(handoff.open_url(page));
    assert_eq!(handoff.routes().opened(), &[page.to_owned()]);

    let file = dir.join("y.ass");
    handoff.select_in_folder(&file);
    assert_eq!(handoff.routes().revealed(), &[file]);

    let args = vec!["script.lua".to_owned()];
    assert!(handoff.start_detached("editor", &args));
    handoff.routes_mut().set_start_result(false);
    assert!(!handoff.start_detached("editor", &args));

    let expected = StartedProcess {
        program: "editor".to_owned(),
        arguments: args,
    };
    assert_eq!(handoff.routes().started(), &[expected.clone(), expected]);
    assert!(handoff.routes().refused().is_empty());
}

// parity: DesktopHandoffTests::anotherSchemeIsRefusedBeforeTheDesktop
#[test]
fn another_scheme_is_refused_before_the_desktop() {
    let reported = Arc::new(Mutex::new(Vec::<String>::new()));
    let reported_cb = Arc::clone(&reported);

    let mut handoff = DesktopHandoff::new(RecordingDesktopGuard::new());
    let previous = handoff
        .routes_mut()
        .replace_refusal_report(Some(Box::new(move |url| {
            reported_cb.lock().unwrap().push(url.to_owned());
        })));
    assert!(previous.is_none());

    let mail = "mailto:someone@example.invalid";
    let custom = "hikari-guard-probe:reported";
    assert!(!handoff.open_url(mail));
    assert!(!handoff.open_url(custom));

    assert_eq!(
        *reported.lock().unwrap(),
        vec![mail.to_owned(), custom.to_owned()]
    );
    assert_eq!(
        handoff.routes().refused(),
        &[mail.to_owned(), custom.to_owned()]
    );
    assert!(handoff.routes().opened().is_empty());
    assert_eq!(handoff.routes().exit_code(), 0);
}

// parity: DesktopHandoffTests::aRefusalFailsTheRun
#[test]
fn a_refusal_fails_the_run() {
    let dir = TempDir::new("refusal-child");
    let log = dir.join("child-log.txt");
    let output = Command::new(PROBE_BIN)
        .arg("hikari-guard-probe:child")
        .arg(&log)
        .output()
        .expect("spawn desktop guard probe");
    let text = fs::read_to_string(&log).expect("read child log");
    assert!(text.contains("PASS   : DesktopHandoffTests::refuseInTheChild()"));
    assert!(text.contains("hikari-guard-probe:child was not opened"));
    assert_eq!(output.status.code(), Some(UNHANDLED_EXIT_CODE));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("hikari-guard-probe:child"));
}

// parity: DesktopHandoffTests::refuseInTheChild
#[test]
fn refuse_in_the_child() {
    let mut handoff = DesktopHandoff::new(RecordingDesktopGuard::new());
    assert!(!handoff.open_url("hikari-guard-probe:child"));
    assert_eq!(
        handoff.routes().ever_refused(),
        &["hikari-guard-probe:child".to_owned()]
    );
    assert_eq!(handoff.routes().exit_code(), UNHANDLED_EXIT_CODE);
}

// parity: DesktopHandoffTests::theShellsHandOffsAreRecorded
#[test]
fn the_shells_hand_offs_are_recorded() {
    let dir = TempDir::new("shell-handoff");
    let file = dir.join("tabs/a.ass");
    fs::create_dir_all(file.parent().unwrap()).expect("mkdir");
    fs::write(&file, "[Script Info]\nScriptType: v4.00+\n").expect("write ass");

    let mut handoff = DesktopHandoff::new(RecordingDesktopGuard::new());
    assert!(handoff.open_url(&user_guide_url("en-US")));
    assert_eq!(handoff.routes().opened().len(), 1);
    assert!(handoff.routes().opened()[0].starts_with("https://hikarisub.org/en/docs"));

    let issue = issue_report_url("Handles jump", "They jump.");
    assert!(handoff.open_url(&issue));
    assert_eq!(handoff.routes().opened().len(), 2);
    assert!(handoff.routes().opened()[1].starts_with(
        "https://github.com/altqx/hikari/issues/new?template=bug.yml&title=Handles%20jump"
    ));

    handoff.select_in_folder(&file);
    assert_eq!(handoff.routes().revealed(), &[file]);
    assert_eq!(handoff.routes().opened().len(), 2);
    assert!(handoff.routes().started().is_empty());
    assert!(handoff.routes().refused().is_empty());
}

// parity: DesktopHandoffTests::openUserFolderOpensItInTheFileManager
#[test]
fn open_user_folder_opens_it_in_the_file_manager() {
    let dir = TempDir::new("user-folder");
    let folder = dir.join("user folder");
    let mut handoff = DesktopHandoff::new(RecordingDesktopGuard::new());

    assert!(open_user_folder(Some(&folder), handoff.routes_mut()));
    assert!(folder.is_dir());
    let expected = file_url_from_path(&folder);
    assert_eq!(handoff.routes().opened(), std::slice::from_ref(&expected));

    assert!(open_user_folder(Some(&folder), handoff.routes_mut()));
    assert_eq!(handoff.routes().opened(), &[expected.clone(), expected]);

    handoff.routes_mut().clear();
    assert!(!open_user_folder(None, handoff.routes_mut()));
    assert!(!open_user_folder(Some(Path::new("")), handoff.routes_mut()));
    assert!(handoff.routes().opened().is_empty());
    assert!(handoff.routes().refused().is_empty());
}
